//! The media of a running capture as one stream that only goes forward.
//!
//! A capture arrives per `SourceBuffer`, ahead of the picture by different lengths, and out of order after a jump. A
//! player that watches along needs both tracks in turn. [`Order`] takes the segments as they arrive and says what
//! comes next; [`Window`] remembers what came, so a reader can start a few minutes back. Neither holds media: a
//! segment is a place in the files of the capture.
//!
//! The stream consists of sections. A section has one init, and nothing in it goes back in time. A new one begins
//! where the quality changes, where the page plays another `MediaSource`, and where the viewer went back to something
//! the stream does not have. The caller brings the clock (milliseconds that only grow).
//!
//! The times come from the page and can be anything: sums are cut off at the ends of their type.

use std::collections::{BTreeMap, VecDeque};

use crate::fmp4::Container;
use crate::overview::micros;
use crate::timeline::shift_ticks;
use crate::wire::IndexRow;

/// How long a segment waits for the other tracks, and how long nothing but older media has to come until the stream
/// follows the viewer back.
pub const WAIT_MS: u64 = 2_000;

/// How far two segments may miss or overlap each other and still count as one after the other (microseconds).
pub const TOLERANCE_US: i64 = 50_000;

/// Segments kept waiting per track, and entries of a window: more is a page that does what no player does.
const MAX_WAITING: usize = 4_096;
const MAX_ENTRIES: usize = 100_000;

/// One segment of a capture: when it plays (microseconds, in decode order) and where it lies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub sb: u32,
    pub ms: Option<u32>,
    pub part: u32,
    pub start: i64,
    /// `None` when the segment does not say how long it is: then no gap can be told after it.
    pub end: Option<i64>,
    /// It begins with a sample a decoder can start at.
    pub sync: bool,
    pub offset: u64,
    pub len: u64,
    /// The `timestampOffset` it was appended with (seconds); `start` and `end` hold it already, its bytes do not.
    pub tso: Option<f64>,
}

impl Segment {
    /// The place of `row` in the video. `None` for what the stream cannot carry: `WebM`, the sequence mode of a
    /// `SourceBuffer` (the browser decides there where a segment goes), and a row without a time, which is the rest of
    /// a segment that came in pieces.
    pub fn of_row(row: &IndexRow, sync: bool) -> Option<Self> {
        let scale = row.timescale.filter(|t| *t > 0)?;
        if row.is_init || row.mark || row.seq_mode || Container::from_kind(&row.kind).is_webm() {
            return None;
        }
        let start = i128::from(row.tfdt?) + i128::from(shift_ticks(row.tso, Some(scale)));
        let end = row.dur.filter(|d| *d > 0).map(|d| start + i128::from(d));
        Some(Self {
            sb: row.sb,
            ms: row.ms,
            part: row.part,
            start: micros(start, scale),
            end: end.map(|end| micros(end, scale)),
            sync,
            offset: row.offset,
            len: row.len,
            tso: row.tso,
        })
    }
}

/// What comes next in the stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// A new init, of these parts: (`SourceBuffer`, part), in order of the `SourceBuffer`.
    Section(Vec<(u32, u32)>),
    /// Nothing of this `SourceBuffer` between these two moments; its next segment follows.
    Gap { sb: u32, start: i64, end: i64 },
    /// A segment of the section.
    Media(Segment),
}

#[derive(Debug, Clone, Copy)]
struct Waiting {
    segment: Segment,
    since: u64,
}

#[derive(Debug, Default)]
struct Track {
    /// The part of its latest init.
    announced: u32,
    /// The part the section has of it; `None` while it is in no section.
    part: Option<u32>,
    waiting: VecDeque<Waiting>,
    /// Start and end of the last segment that was taken.
    last: Option<(i64, Option<i64>)>,
    /// The end of the last segment that was handed out.
    out: Option<i64>,
    /// Nothing is handed out until a decoder can start.
    needs_sync: bool,
}

impl Track {
    /// Whether `segment` comes after everything taken so far.
    fn goes_on(&self, segment: &Segment) -> bool {
        self.last.is_none_or(|(start, end)| {
            segment.start > start
                && end.is_none_or(|end| segment.start >= end.saturating_sub(TOLERANCE_US))
        })
    }
}

/// The order of the stream of one capture.
#[derive(Debug, Default)]
pub struct Order {
    /// The `MediaSource` the stream plays, from the first thing that arrived on.
    ms: Option<u32>,
    begun: bool,
    tracks: BTreeMap<u32, Track>,
    /// Media the stream cannot go on with: behind it, or of another `MediaSource`.
    aside: VecDeque<Waiting>,
    /// When the last segment was taken that went on.
    went_on: u64,
    /// Segments left out because no decoder could have started with them.
    pub skipped: u64,
}

impl Order {
    /// An init of `sb` arrived: its media from now on belongs to `part`.
    pub fn init(&mut self, sb: u32, ms: Option<u32>, part: u32) {
        if self.plays(ms) {
            self.tracks.entry(sb).or_default().announced = part;
        }
    }

    /// The segments that still wait: the stream may need them.
    pub fn waiting(&self) -> impl Iterator<Item = &Segment> {
        let tracks = self.tracks.values().flat_map(|t| &t.waiting);
        tracks.chain(&self.aside).map(|w| &w.segment)
    }

    /// Whether the stream plays `ms`; the first one it hears of is the one.
    fn plays(&mut self, ms: Option<u32>) -> bool {
        if !std::mem::replace(&mut self.begun, true) {
            self.ms = ms;
        }
        self.ms == ms
    }

    /// A segment arrived.
    pub fn push(&mut self, segment: Segment, now: u64) {
        let new = Waiting {
            segment,
            since: now,
        };
        if self.plays(segment.ms) {
            let track = self.tracks.entry(segment.sb).or_default();
            if track.goes_on(&segment) && track.waiting.len() < MAX_WAITING {
                track.last = Some((segment.start, segment.end));
                track.waiting.push_back(new);
                self.went_on = now;
                // What lies behind is not needed any more; another `MediaSource` may be the next to play.
                self.aside.retain(|w| w.segment.ms != segment.ms);
                return;
            }
        }
        if self.aside.len() == MAX_WAITING {
            self.aside.pop_front();
        }
        self.aside.push_back(new);
    }

    /// What comes next, or `None` while the stream has to wait. Ask again when media arrives, and every now and then:
    /// a segment does not wait for ever for another track.
    pub fn next(&mut self, now: u64) -> Option<Next> {
        loop {
            let Some(sb) = self.first() else {
                if !self.turn_back(now) {
                    return None;
                }
                continue;
            };
            let head = *self.tracks[&sb].waiting.front()?;
            if !self.ready(sb, &head, now) {
                return None;
            }
            if self.tracks[&sb].part != Some(head.segment.part) {
                return Some(Next::Section(self.new_section()));
            }
            let track = self.tracks.get_mut(&sb)?;
            let gap = track
                .out
                .filter(|out| head.segment.start > out.saturating_add(TOLERANCE_US));
            if gap.is_some() {
                track.needs_sync = true;
            }
            if track.needs_sync && !head.segment.sync {
                track.waiting.pop_front();
                self.skipped += 1;
                continue;
            }
            if let Some(start) = gap {
                track.out = Some(head.segment.start);
                return Some(Next::Gap {
                    sb,
                    start,
                    end: head.segment.start,
                });
            }
            track.waiting.pop_front();
            track.needs_sync = false;
            track.out = head.segment.end;
            return Some(Next::Media(head.segment));
        }
    }

    /// The track whose next segment plays first.
    fn first(&self) -> Option<u32> {
        let heads = self
            .tracks
            .iter()
            .filter_map(|(sb, track)| Some((track.waiting.front()?.segment.start, *sb)));
        heads.min().map(|(_, sb)| sb)
    }

    /// Whether `head` can go out: every other track has media waiting (which then plays later) or is that far
    /// already, or the wait is over. A track is only heard of with its first media, so one that is alone at the
    /// beginning waits too: else every stream would begin with a short section of one track.
    fn ready(&self, sb: u32, head: &Waiting, now: u64) -> bool {
        let alone = self.tracks.len() == 1 && self.tracks[&sb].part.is_none();
        now.saturating_sub(head.since) >= WAIT_MS
            || !alone
                && self.tracks.iter().all(|(other, track)| {
                    *other == sb
                        || !track.waiting.is_empty()
                        || track.out.is_some_and(|out| out >= head.segment.start)
                })
    }

    /// Begins a section with what waits now, else with what each track last had.
    fn new_section(&mut self) -> Vec<(u32, u32)> {
        let mut section = Vec::with_capacity(self.tracks.len());
        for (sb, track) in &mut self.tracks {
            let waiting = track.waiting.front().map(|w| w.segment.part);
            let part = waiting.or(track.part).unwrap_or(track.announced);
            track.part = Some(part);
            track.needs_sync = true;
            section.push((*sb, part));
        }
        section
    }

    /// Nothing that goes on has come for a while, but other media has: the stream follows it, in a new section.
    fn turn_back(&mut self, now: u64) -> bool {
        let Some(first) = self.aside.front().copied() else {
            return false;
        };
        if now.saturating_sub(first.since.max(self.went_on)) < WAIT_MS {
            return false;
        }
        // Another `MediaSource` only when nothing of the current one came.
        let ms = self.aside.back().map_or(first.segment.ms, |w| w.segment.ms);
        if self.ms != ms {
            self.tracks.clear();
            self.ms = ms;
        }
        for track in self.tracks.values_mut() {
            track.part = None;
            track.last = None;
            track.out = None;
        }
        for waiting in std::mem::take(&mut self.aside) {
            if waiting.segment.ms != ms {
                continue;
            }
            let track = self.tracks.entry(waiting.segment.sb).or_default();
            if track.goes_on(&waiting.segment) {
                track.last = Some((waiting.segment.start, waiting.segment.end));
                track.waiting.push_back(waiting);
            }
        }
        true
    }
}

/// One entry of a [`Window`]: a segment and the section it belongs to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entry {
    pub section: u64,
    pub segment: Segment,
    /// How far into the stream it is (microseconds): the time of the video without the jumps between sections.
    at: i64,
}

/// What a reader finds at its place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Read {
    Entry(Entry),
    /// It has everything there is.
    Wait,
    /// The window went on without it: it was too slow.
    Behind,
}

/// The last minutes of the stream, as places in the files of the capture. A reader keeps the number of the entry it
/// reads next; numbers only grow.
#[derive(Debug)]
pub struct Window {
    length: i64,
    entries: VecDeque<Entry>,
    /// The number of the first entry kept.
    first: u64,
    /// The sections that still have entries, and the current one.
    sections: VecDeque<(u64, Vec<(u32, u32)>)>,
    count: u64,
    /// The furthest start in the current section, and how far into the stream that is.
    front: Option<i64>,
    at: i64,
    /// The end of the segment there.
    end: i64,
}

impl Window {
    /// A window of `length` microseconds.
    pub fn new(length: i64) -> Self {
        Self {
            length: length.max(0),
            entries: VecDeque::new(),
            first: 0,
            sections: VecDeque::new(),
            count: 0,
            front: None,
            at: 0,
            end: 0,
        }
    }

    /// Adds what [`Order::next`] said.
    pub fn add(&mut self, next: &Next) {
        match next {
            Next::Section(parts) => {
                self.count += 1;
                // The last segment is time of the stream too.
                let last = self.front.take().map_or(0, |f| self.end.saturating_sub(f));
                self.at = self.at.saturating_add(last.max(0));
                self.sections.push_back((self.count, parts.clone()));
            }
            Next::Gap { .. } => {}
            Next::Media(segment) => {
                let front = self.front.map_or(segment.start, |f| f.max(segment.start));
                let step = front.saturating_sub(self.front.unwrap_or(front));
                self.at = self.at.saturating_add(step);
                if self.front != Some(front) {
                    self.end = segment.end.unwrap_or(front);
                }
                self.front = Some(front);
                self.entries.push_back(Entry {
                    section: self.count,
                    segment: *segment,
                    at: self.at,
                });
                self.trim();
            }
        }
    }

    /// Lets go of what lies further back than the window is long.
    fn trim(&mut self) {
        let oldest = self.at.saturating_sub(self.length);
        while self.entries.len() > MAX_ENTRIES
            || self.entries.front().is_some_and(|e| e.at < oldest)
        {
            self.entries.pop_front();
            self.first += 1;
        }
        self.trim_sections();
    }

    fn trim_sections(&mut self) {
        let oldest = self.entries.front().map_or(self.count, |e| e.section);
        self.sections.retain(|(section, _)| *section >= oldest);
    }

    /// How far back from the newest segment it goes (microseconds).
    pub fn held(&self) -> i64 {
        let first = self.entries.front().map_or(self.at, |e| e.at);
        self.at.saturating_sub(first)
    }

    /// The segments a reader can still ask for.
    pub fn segments(&self) -> impl Iterator<Item = &Segment> {
        self.entries.iter().map(|e| &e.segment)
    }

    /// Media is gone before its time: lets go of everything up to the last segment that is `lost`.
    pub fn cut(&mut self, lost: impl Fn(&Segment) -> bool) {
        let newest = self.entries.iter().rposition(|e| lost(&e.segment));
        let gone = newest.map_or(0, |at| at + 1);
        self.entries.drain(..gone);
        self.first += gone as u64;
        self.trim_sections();
    }

    /// Where a reader starts who wants to be `back` microseconds behind the newest media: at a segment every decoder
    /// can start with. `None` while there is nothing to read.
    pub fn start(&self, back: i64) -> Option<u64> {
        let newest = self.entries.back()?;
        let (section, wanted) = (newest.section, newest.segment.start.saturating_sub(back));
        // Only a picture has segments a decoder cannot start with, and it is the track that is slow to start.
        let in_section = || {
            let from = self.entries.iter().enumerate();
            from.filter(move |(_, e)| e.section == section)
        };
        let lead = in_section()
            .find(|(_, e)| !e.segment.sync)
            .or_else(|| in_section().next())
            .map(|(_, e)| e.segment.sb)?;
        let mut starts = in_section().filter(|(_, e)| e.segment.sb == lead && e.segment.sync);
        let first = starts.next()?;
        let (at, _) = starts
            .take_while(|(_, e)| e.segment.start <= wanted)
            .last()
            .unwrap_or(first);
        Some(self.first + at as u64)
    }

    /// The entry of number `at`.
    pub fn read(&self, at: u64) -> Read {
        let Some(place) = at.checked_sub(self.first) else {
            return Read::Behind;
        };
        let entry = usize::try_from(place)
            .ok()
            .and_then(|p| self.entries.get(p));
        entry.map_or(Read::Wait, |entry| Read::Entry(*entry))
    }

    /// The parts a section has: what its init is made of.
    pub fn section(&self, number: u64) -> Option<&[(u32, u32)]> {
        let found = self.sections.iter().find(|(section, _)| *section == number);
        found.map(|(_, parts)| parts.as_slice())
    }
}
