//! Reads the index of a running capture as it grows and keeps the last minutes of it in the order of the stream.

use super::*;
use crate::ring::Places;
use crate::stream::Capture;
use streamtap_core::join::{join, starts_with_key, Joined, Unfit};
use streamtap_core::live::{Next, Order, Segment, Window, WAIT_MS};

/// How often the index is looked at. It is one read at its end.
const FOLLOW_POLL: Duration = Duration::from_millis(40);
/// How often a capture that is only watched lets go of what fell out of the window.
const RELEASE_EVERY: Duration = Duration::from_secs(1);
/// Most of the index that is read in one go.
const INDEX_CHUNK: u64 = 4 * 1024 * 1024;
/// Most of a `moof` that is read to see how a segment begins.
const MAX_MOOF: u64 = 1024 * 1024;

/// What the readers of a capture see.
pub(crate) struct View {
    pub(crate) window: Window,
    /// The init of every section the window still holds; `None` when its tracks do not go into one.
    sections: VecDeque<(u64, Option<Arc<Joined>>)>,
    count: u64,
    /// The index was read to its end once and all of it is in the window. Before that the newest segment in the window
    /// is not the newest of the capture, and who began there would be far behind.
    caught_up: bool,
    /// The capture is over and all of it was read.
    pub(crate) done: bool,
}

impl View {
    pub(crate) fn new(window: i64) -> Self {
        Self {
            window: Window::new(window),
            sections: VecDeque::new(),
            count: 0,
            caught_up: false,
            done: false,
        }
    }

    /// Where a reader begins: the number of the entry, its section and the init of that. `None` also while the capture
    /// is still read in.
    pub(crate) fn start(&self, back: i64) -> Option<(u64, u64, Option<Arc<Joined>>)> {
        if !self.caught_up {
            return None;
        }
        let at = self.window.start(back)?;
        let streamtap_core::live::Read::Entry(entry) = self.window.read(at) else {
            return None;
        };
        let (_, joined) = self.sections.iter().find(|(n, _)| *n == entry.section)?;
        Some((at, entry.section, joined.clone()))
    }
}

/// `len` bytes of a part file.
pub(crate) fn read_at(
    dir: &Path,
    sb: u32,
    part: u32,
    offset: u64,
    len: u64,
) -> io::Result<Vec<u8>> {
    use std::io::Seek;
    let mut file = File::open(dir.join(format!("sb{sb}.p{part}.bin")))?;
    file.seek(io::SeekFrom::Start(offset))?;
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0).min(MAX_MESSAGE));
    file.take(len).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(bytes)
}

/// A media segment that may still be arriving: an append can end in the middle of it, and what follows has no time.
struct Piece {
    row: IndexRow,
    /// How far its boxes were read, from its beginning.
    at: u64,
    moof: Option<(u64, u64)>,
    /// A `moof` whose data has not come.
    open: bool,
    fragments: u32,
    /// It came in more than one append, so what the first one says about its length is not the whole.
    many: bool,
}

/// How a segment looks after its boxes were read as far as they came.
#[derive(Debug, PartialEq, Eq)]
enum Shape {
    Whole,
    /// More has to come.
    Cut,
    /// Not a run of boxes.
    Broken,
}

impl Piece {
    fn new(row: IndexRow) -> Self {
        Self {
            row,
            at: 0,
            moof: None,
            open: false,
            fragments: 0,
            many: false,
        }
    }

    /// Reads on from box to box, only their headers.
    fn look(&mut self, capture: &Capture) -> io::Result<Shape> {
        let (sb, part, offset) = (self.row.sb, self.row.part, self.row.offset);
        while self.at < self.row.len {
            let left = self.row.len - self.at;
            if left < 8 {
                return Ok(Shape::Cut);
            }
            let head = capture.read(sb, part, offset + self.at, left.min(16))?;
            let field = |from: usize, len: usize| be_uint(&head, from, len);
            let size = match field(0, 4) {
                Some(1) if head.len() < 16 => return Ok(Shape::Cut),
                Some(1) => field(8, 8),
                size => size,
            };
            let Some(size) = size.filter(|s| *s >= 8) else {
                return Ok(Shape::Broken);
            };
            if size > left {
                return Ok(Shape::Cut);
            }
            match &head[4..8] {
                b"moof" => {
                    self.moof.get_or_insert((self.at, size));
                    self.open = true;
                }
                b"mdat" if self.open => {
                    self.open = false;
                    self.fragments += 1;
                }
                _ => {}
            }
            self.at += size;
        }
        Ok(if self.open || self.fragments == 0 {
            Shape::Cut
        } else {
            Shape::Whole
        })
    }
}

struct Follower<'a> {
    capture: &'a Capture,
    /// How much of the index was read.
    pos: u64,
    order: Order,
    /// Where the init of a part lies.
    inits: HashMap<(u32, u32), (u64, u64)>,
    /// The init of each `SourceBuffer` that was used last.
    init: HashMap<u32, (u32, Vec<u8>)>,
    pieces: HashMap<u32, Piece>,
    began: Instant,
    /// Milliseconds the clock of the order is ahead: what lies in the past waits for nothing.
    ahead: u64,
    /// How far the media of each part was seen in the index.
    seen: Places,
    released: Instant,
}

/// Follows `capture` until it is over, has no stream any more, or `wanted` says that nobody watches it.
pub(crate) fn follow(capture: &Capture, wanted: impl Fn() -> bool) {
    let mut f = Follower {
        capture,
        pos: 0,
        order: Order::default(),
        inits: HashMap::new(),
        init: HashMap::new(),
        pieces: HashMap::new(),
        began: Instant::now(),
        ahead: 0,
        seen: Places::new(),
        released: Instant::now(),
    };
    let mut caught_up = false;
    loop {
        // Before the index is read: what was written before the end is then in this look.
        let over = capture.over.load(Ordering::SeqCst);
        let more = f.read_index();
        if more == Ok(true) {
            continue;
        }
        // An index that cannot be read now (another program holds it) is read the next time.
        let end = over;
        if end || !std::mem::replace(&mut caught_up, true) {
            f.ahead += WAIT_MS;
        }
        f.hand_out();
        f.release();
        if more.is_ok() {
            capture.view().caught_up = true;
        }
        if end {
            capture.view().done = true;
        }
        capture.news.notify_all();
        if end || !wanted() {
            return;
        }
        std::thread::sleep(FOLLOW_POLL);
    }
}

/// The place of a segment in the video. What came in several appends does not say how long it is: its row has the
/// length of the first piece, and going by that there would be a gap behind it.
fn place(row: &IndexRow, sync: bool, many: bool) -> Option<Segment> {
    let segment = Segment::of_row(row, sync)?;
    let end = segment.end.filter(|_| !many);
    Some(Segment { end, ..segment })
}

impl Follower<'_> {
    fn now(&self) -> u64 {
        let ms = u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX);
        ms.saturating_add(self.ahead)
    }

    /// Reads what the index gained, whole lines only. Whether there is more of it already.
    fn read_index(&mut self) -> Result<bool, ()> {
        use std::io::Seek;
        let mut data = Vec::new();
        File::open(self.capture.dir.join("index.jsonl"))
            .and_then(|mut index| {
                index.seek(io::SeekFrom::Start(self.pos))?;
                index.take(INDEX_CHUNK).read_to_end(&mut data)
            })
            .map_err(|_| ())?;
        let end = data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        for line in data[..end].split(|b| *b == b'\n') {
            if let Ok(row) = serde_json::from_slice::<IndexRow>(line) {
                self.row(row);
            }
        }
        self.pos += end as u64;
        Ok(data.len() as u64 == INDEX_CHUNK && end > 0)
    }

    fn row(&mut self, row: IndexRow) {
        let (sb, part) = (row.sb, row.part);
        if !row.is_init && !row.mark {
            self.seen.insert((sb, part), row.offset + row.len);
        }
        if row.is_init {
            self.pieces.remove(&sb);
            self.init.remove(&sb);
            let at = self.inits.entry((sb, part)).or_insert((row.offset, 0));
            // An init can come in several rows, one behind the other.
            if at.0 + at.1 == row.offset {
                at.1 += row.len;
            }
            self.order.init(sb, row.ms, part);
            return;
        }
        if row.mark {
            return;
        }
        if row.tfdt.is_some() {
            self.pieces.insert(sb, Piece::new(row));
        } else {
            let Some(piece) = self.pieces.get_mut(&sb) else {
                return;
            };
            if piece.row.part != part || piece.row.offset + piece.row.len != row.offset {
                self.pieces.remove(&sb);
                return;
            }
            piece.row.len += row.len;
            piece.many = true;
        }
        let Some(mut piece) = self.pieces.remove(&sb) else {
            return;
        };
        match piece.look(self.capture) {
            Ok(Shape::Whole) => self.whole(piece),
            Ok(Shape::Cut) if piece.row.len <= MAX_MESSAGE as u64 => {
                self.pieces.insert(sb, piece);
            }
            _ => {}
        }
    }

    /// A segment is there in full: it takes its place in the order.
    fn whole(&mut self, piece: Piece) {
        let (row, many) = (piece.row, piece.many);
        let sync = piece.moof.is_some_and(|(at, len)| {
            let at = row.offset + at;
            let moof = self.capture.read(row.sb, row.part, at, len.min(MAX_MOOF));
            let init = self.init_of(row.sb, row.part);
            moof.is_ok_and(|moof| init.is_some_and(|init| starts_with_key(init, &moof)))
        });
        if let Some(segment) = place(&row, sync, many) {
            let now = self.now();
            self.order.push(segment, now);
            self.hand_out();
        }
    }

    /// The init of a part, read once for as long as its `SourceBuffer` stays with it.
    fn init_of(&mut self, sb: u32, part: u32) -> Option<&[u8]> {
        if self.init.get(&sb).is_none_or(|(p, _)| *p != part) {
            let &(offset, len) = self.inits.get(&(sb, part))?;
            let bytes = self.capture.read(sb, part, offset, len).ok()?;
            self.init.insert(sb, (part, bytes));
        }
        self.init.get(&sb).map(|(_, bytes)| bytes.as_slice())
    }

    fn joined(&mut self, parts: &[(u32, u32)]) -> Result<Joined, Unfit> {
        let mut inits = Vec::with_capacity(parts.len());
        for (sb, part) in parts {
            let init = self.init_of(*sb, *part).ok_or(Unfit::Init)?;
            inits.push((*sb, init.to_vec()));
        }
        let inits: Vec<(u32, &[u8])> = inits.iter().map(|(sb, i)| (*sb, i.as_slice())).collect();
        join(&inits)
    }

    /// A capture that is only watched: lets go of the media nobody can ask for any more.
    fn release(&mut self) {
        let Some(ring) = &self.capture.ring else {
            return;
        };
        if ring.lost.swap(false, Ordering::SeqCst) {
            let lost = |s: &Segment| !ring.has(s.sb, s.part, s.offset);
            self.capture.view().window.cut(lost);
        }
        if self.released.elapsed() < RELEASE_EVERY {
            return;
        }
        self.released = Instant::now();
        let mut keeps = Places::new();
        let mut keep = |sb, part, offset| {
            let first = keeps.entry((sb, part)).or_insert(offset);
            *first = offset.min(*first);
        };
        for segment in self.capture.view().window.segments() {
            keep(segment.sb, segment.part, segment.offset);
        }
        for segment in self.order.waiting() {
            keep(segment.sb, segment.part, segment.offset);
        }
        for piece in self.pieces.values() {
            keep(piece.row.sb, piece.row.part, piece.row.offset);
        }
        ring.release(&keeps, &self.seen);
    }

    /// Moves what is due into the window.
    fn hand_out(&mut self) {
        while let Some(next) = self.order.next(self.now()) {
            let joined = if let Next::Section(parts) = &next {
                let joined = self.joined(parts);
                if joined == Err(Unfit::Encrypted) {
                    self.capture.drm.store(true, Ordering::SeqCst);
                }
                Some(joined.ok().map(Arc::new))
            } else {
                None
            };
            let mut view = self.capture.view();
            view.window.add(&next);
            if let Some(joined) = joined {
                view.count += 1;
                let count = view.count;
                view.sections.push_back((count, joined));
            }
            while let Some((n, _)) = view.sections.front() {
                if view.window.section(*n).is_some() {
                    break;
                }
                view.sections.pop_front();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_in_pieces_has_no_length() {
        let row = |dur| IndexRow {
            timescale: Some(1000),
            dur,
            ..streamtap_testkit::row(0, 90, false, Some(4000), None)
        };
        let end = |many| place(&row(Some(500)), true, many).expect("a segment").end;
        assert_eq!(end(false), Some(4_500_000));
        assert_eq!(end(true), None);
    }

    /// The follower hands the capture out piece by piece, and a reader can come between two of them.
    #[test]
    fn nobody_begins_before_the_capture_is_read_in() {
        let mut view = View::new(60_000_000);
        view.window.add(&Next::Section(vec![(0, 0)]));
        view.count = 1;
        view.sections.push_back((1, None));
        for second in 0..3 {
            let row = IndexRow {
                timescale: Some(1000),
                dur: Some(1000),
                ..streamtap_testkit::row(0, 90, false, Some(second * 1000), None)
            };
            let segment = place(&row, true, false).expect("a segment");
            view.window.add(&Next::Media(segment));
        }
        assert!(view.start(0).is_none(), "more is to come");
        view.caught_up = true;
        let (at, section, _) = view.start(0).expect("a place");
        assert_eq!((at, section), (2, 1), "the newest");
    }
}
