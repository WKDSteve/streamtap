//! One `SourceBuffer` over its quality changes: the pieces of its parts (`streamtap_core::splice`) as files, joined
//! by ffmpeg's concat demuxer without encoding anything again.

use super::*;
use streamtap_core::splice::{splice, Piece, Spliced, TimedRow};

/// Pieces per `SourceBuffer`: each one is a file and an ffprobe run, and the page decides how often it switches.
pub(crate) const MAX_PIECES: usize = 200;

/// Files that are gone once the mux is done with them.
#[derive(Debug, Default)]
pub(crate) struct TempFiles(pub(crate) Vec<PathBuf>);

impl Drop for TempFiles {
    fn drop(&mut self) {
        for f in &self.0 {
            discard_sorted(f);
        }
    }
}

/// What the joins of a mux leave behind.
#[derive(Debug, Default)]
pub(crate) struct Joins {
    pub(crate) files: TempFiles,
    /// What was joined and what the result does not have, for the user.
    pub(crate) notes: Vec<String>,
}

/// A part that can be laid on the timeline of its `SourceBuffer`: MP4 with one track, every segment with a time and
/// a duration.
struct TimedPart<'a> {
    part: u32,
    init: Vec<&'a IndexRow>,
    entry: SampleEntry,
    raw_tracks: usize,
    track_ts: HashMap<u32, u32>,
    ts: u32,
    rows: Vec<TimedRow<'a>>,
}

impl TimedPart<'_> {
    fn clock<'c>(&'c self, lift_ns: i64, seq_moves: Option<&'c SeqMoves>) -> PartClock<'c> {
        PartClock {
            part: self.part,
            ts: Some(self.ts),
            lift_ns,
            seq_moves,
            raw_tracks: self.raw_tracks,
            track_ts: &self.track_ts,
        }
    }
}

/// `m:ss.s` of microseconds.
fn clock_time(us: i64) -> String {
    let tenths = us.max(0) / 100_000;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

fn ranges_text(ranges: &[(i64, i64)]) -> String {
    const SHOWN: usize = 8;
    let mut text: Vec<String> = ranges
        .iter()
        .take(SHOWN)
        .map(|r| format!("{} to {}", clock_time(r.0), clock_time(r.1)))
        .collect();
    if ranges.len() > SHOWN {
        text.push(format!("{} more", ranges.len() - SHOWN));
    }
    text.join(", ")
}

impl PartPicker<'_> {
    /// `part` of `sb` on the timeline, or why it has no place there.
    fn timed_part(&self, sb: u32, part: u32, lift_ns: i64) -> Result<TimedPart<'_>, String> {
        let rows: Vec<&IndexRow> = self
            .stored
            .iter()
            .copied()
            .filter(|r| r.sb == sb && r.part == part)
            .collect();
        let init_rows = init_run(&rows);
        let kind = init_rows.first().map_or("", |r| r.kind.as_str());
        if Container::from_kind(kind) != Container::Mp4 {
            return Err("only MP4 parts can be joined".into());
        }
        let raw = self.dir.join(format!("sb{sb}.p{part}.bin"));
        let init = read_init(&raw, &rows).map_err(|e| format!("cannot read its init: {e}"))?;
        let entry = sample_entry(&init).ok_or("not exactly one track")?;
        let media: Vec<&IndexRow> = rows.iter().copied().filter(|r| !r.is_init).collect();
        let ts = media
            .iter()
            .chain(&init_rows)
            .find_map(|r| r.timescale)
            .filter(|ts| *ts > 0)
            .ok_or("no timescale")?;
        let mut timed = TimedPart {
            part,
            init: init_rows,
            entry,
            raw_tracks: trak_count(&init),
            track_ts: trak_timescales(&init),
            ts,
            rows: Vec::new(),
        };
        let clock = timed.clock(lift_ns, self.layouts.get(&sb));
        let ordered = order_media(&clock, &media);
        if !ordered.timed || !ordered.durations_known || !clock.can_shift() {
            return Err("not every segment has a time and a duration".into());
        }
        let micros = |ticks: i128| i64::try_from(ticks * 1_000_000 / i128::from(ts)).ok();
        let rows = ordered
            .rows
            .iter()
            .filter_map(|r| {
                let start = clock.pts(r);
                Some(TimedRow {
                    part,
                    start: micros(start)?,
                    end: micros(start + i128::from(r.dur?))?,
                    row: r,
                })
            })
            // What lies before 0 cannot be written; only a part that did not set the lift has such rows.
            .filter(|r| r.start >= 0)
            .collect();
        timed.rows = rows;
        Ok(timed)
    }

    /// Fills what the muxed part `main` of `c` does not cover from the other parts of its `SourceBuffer`. The input
    /// that replaces the one of `main` alone, `None` when there is nothing to fill or it cannot be done. Says what
    /// was joined, and which captured ranges the result does not have.
    pub(crate) fn join(
        &self,
        c: &Candidates,
        main: u32,
        lift: i64,
        prober: &mut Prober<'_>,
        joins: &mut Joins,
    ) -> Option<MuxInput> {
        let sb = c.sb;
        if c.ranked.len() < 2 {
            return None;
        }
        let first = match self.timed_part(sb, main, lift) {
            Ok(p) => p,
            Err(why) => {
                joins.notes.push(format!("sb{sb}: only part {main} is in the result, its {} other part(s) are not joined to it: {why}",
                    c.ranked.len() - 1));
                return None;
            }
        };
        let entry = first.entry;
        let (mut parts, mut foreign) = (vec![first], Vec::new());
        for (part, _, _) in c.ranked.iter().filter(|r| r.0 != main) {
            match self.timed_part(sb, *part, lift) {
                Ok(p) if can_join(entry, p.entry) => parts.push(p),
                Ok(p) => {
                    joins.notes.push(format!(
                        "sb{sb}.p{part}: another codec than part {main}; not joined to it"
                    ));
                    foreign.push(p);
                }
                Err(why) => joins
                    .notes
                    .push(format!("sb{sb}.p{part} not joined to part {main}: {why}")),
            }
        }
        // A piece that turns out unusable takes its part out, and the rest is laid out again; only a few times, as
        // with the fallback parts: each round may cost a copy of everything and an ffprobe run per piece.
        let mut joined = None;
        let mut left_out = 0;
        loop {
            let rows: Vec<Vec<TimedRow<'_>>> = parts.iter().map(|p| p.rows.clone()).collect();
            let done = splice(&rows);
            if done.pieces.len() < 2 {
                break;
            }
            match self.write_join(sb, &parts, &done, lift, prober, joins) {
                Ok(input) => {
                    joined = Some((input, done));
                    break;
                }
                Err((part, why)) if part != main && left_out < MAX_FALLBACK_PARTS => {
                    left_out += 1;
                    joins
                        .notes
                        .push(format!("sb{sb}.p{part} not joined to part {main}: {why}"));
                    let at = parts.iter().position(|p| p.part == part);
                    foreign.push(parts.remove(at.expect("a part of the pieces")));
                }
                Err((_, why)) => {
                    joins
                        .notes
                        .push(format!("sb{sb}: only part {main} is in the result: {why}"));
                    foreign.extend(parts.drain(1..));
                    break;
                }
            }
        }
        // Everything captured against what the result has of it.
        let rows = |p: &TimedPart<'_>| p.rows.iter().map(|r| (r.start, r.end)).collect::<Vec<_>>();
        let all = union(parts.iter().chain(&foreign).flat_map(rows).collect());
        let have = match &joined {
            Some((_, done)) => {
                let known = union(parts.iter().flat_map(rows).collect());
                uncovered(&known, &done.missing)
            }
            None => rows(&parts[0]),
        };
        let missing = uncovered(&all, &union(have));
        if let Some((_, done)) = &joined {
            say_joined(sb, main, done, &mut joins.notes);
        }
        if !missing.is_empty() {
            joins.notes.push(format!(
                "sb{sb}: captured in another part, but missing in the result: {}",
                ranges_text(&missing)
            ));
        }
        joined.map(|(input, _)| input)
    }

    /// Writes the pieces and the list that joins them. An error names the part whose piece cannot be used.
    fn write_join(
        &self,
        sb: u32,
        parts: &[TimedPart<'_>],
        done: &Spliced<'_>,
        lift: i64,
        prober: &mut Prober<'_>,
        joins: &mut Joins,
    ) -> Result<MuxInput, (u32, String)> {
        let main = parts[0].part;
        if done.pieces.len() > MAX_PIECES {
            return Err((
                main,
                format!("{} pieces, more than {MAX_PIECES}", done.pieces.len()),
            ));
        }
        let mut heads = Vec::with_capacity(done.pieces.len());
        for (i, piece) in done.pieces.iter().enumerate() {
            let fail = |why: String| (piece.part, why);
            let part = parts
                .iter()
                .find(|p| p.part == piece.part)
                .expect("a piece of one of the parts");
            let path = self.dir.join(format!("sb{sb}.join{i}.bin"));
            joins.files.0.push(path.clone());
            self.write_piece(sb, part, piece, lift, &path)
                .map_err(|e| fail(format!("cannot write a piece: {e}")))?;
            let name = format!("sb{sb}.p{} from {}", piece.part, clock_time(piece.start));
            match prober.probe_piece(&path, &name) {
                Some(head) if head.key => heads.push(head),
                Some(_) => {
                    return Err(fail(format!(
                        "its piece from {} does not start with a key frame",
                        clock_time(piece.start)
                    )))
                }
                None => {
                    return Err(fail(format!(
                        "ffprobe cannot tell where its piece from {} starts",
                        clock_time(piece.start)
                    )))
                }
            }
        }
        let list_file = self.dir.join(format!("sb{sb}.join.ffconcat"));
        joins.files.0.push(list_file.clone());
        fs::write(&list_file, join_list(sb, &done.pieces, &heads))
            .map_err(|e| (main, format!("cannot write the list of pieces: {e}")))?;
        Ok(MuxInput {
            path: list_file,
            format: JOIN_FORMAT,
            start: heads.first().map(|head| head.start),
        })
    }

    /// The init of `part` and the rows of `piece` as a file of their own, on the common timeline.
    fn write_piece(
        &self,
        sb: u32,
        part: &TimedPart<'_>,
        piece: &Piece<'_>,
        lift: i64,
        path: &Path,
    ) -> io::Result<()> {
        let clock = part.clock(lift, self.layouts.get(&sb));
        let mut src = File::open(self.dir.join(format!("sb{sb}.p{}.bin", part.part)))?;
        let mut dst = io::BufWriter::new(File::create(path)?);
        let mut buf = Vec::new();
        for r in part.init.iter().chain(&piece.rows) {
            read_segment(&mut src, r, &mut buf)?;
            if clock.shift_for(r, None) != 0
                && !shift_tfdt_by(&mut buf, &|tid| clock.shift_for(r, tid))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a segment cannot be moved to its place",
                ));
            }
            dst.write_all(&buf)?;
        }
        dst.flush()
    }
}

/// The ffmpeg demuxer of a joined `SourceBuffer`.
pub(crate) const JOIN_FORMAT: &str = "concat";

/// The first packet of a piece, in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Head {
    /// Where the piece starts.
    pub(crate) start: f64,
    /// How long before it is shown its first picture is decoded (pictures out of order).
    pub(crate) lead: f64,
    pub(crate) key: bool,
}

/// The list for ffmpeg's concat demuxer: every piece starts where the timeline has it. One the next piece cuts off
/// ends there; `outpoint` goes by decode times, so it lies earlier by the lead of the piece, or the key frame at the
/// cut would come from both. The names are the sink's own (letters, digits, dots), relative to the list.
pub(crate) fn join_list(sb: u32, pieces: &[Piece<'_>], heads: &[Head]) -> String {
    use std::fmt::Write as _;
    let mut list = String::from("ffconcat version 1.0\n");
    for (i, piece) in pieces.iter().enumerate() {
        let _ = writeln!(list, "file sb{sb}.join{i}.bin");
        if let (Some(head), Some(next)) = (heads.get(i), heads.get(i + 1)) {
            if piece.cut {
                let _ = writeln!(list, "outpoint {:.6}", next.start - head.lead);
            }
            let _ = writeln!(list, "duration {:.6}", next.start - head.start);
        }
    }
    list
}

fn say_joined(sb: u32, main: u32, done: &Spliced<'_>, notes: &mut Vec<String>) {
    let mut others: Vec<u32> = done.pieces.iter().map(|p| p.part).collect();
    others.sort_unstable();
    others.dedup();
    for part in others.into_iter().filter(|p| *p != main) {
        let ranges: Vec<(i64, i64)> = done
            .pieces
            .iter()
            .filter(|p| p.part == part)
            .map(|p| (p.start, p.end))
            .collect();
        notes.push(format!("sb{sb}: {} filled from part {part}; part {main} does not have it (gaps named above are closed there)",
            ranges_text(&ranges)));
    }
}

impl Prober<'_> {
    /// How a piece starts; `None` when ffprobe cannot tell.
    pub(crate) fn probe_piece(&mut self, path: &Path, name: &str) -> Option<Head> {
        if self.missing {
            return None;
        }
        let mut args: Vec<std::ffi::OsString> = [
            "-v",
            "error",
            "-f",
            "mp4",
            "-protocol_whitelist",
            "file",
            "-read_intervals",
            "%+#1",
            "-show_entries",
            "packet=pts_time,dts_time,flags:format=start_time",
            "-of",
            "default=noprint_wrappers=1",
        ]
        .iter()
        .map(Into::into)
        .collect();
        args.push(path.into());
        let out = match proc::run(&Spec {
            tool: Tool::Ffprobe,
            program: self.tools.program(Tool::Ffprobe),
            args,
            extra_env: Vec::new(),
            timeout: PROBE_TIMEOUT,
        }) {
            Ok(out) => out,
            Err(SinkError::ToolFailed { .. }) => return None,
            Err(e) => {
                self.note_error(&e, name);
                return None;
            }
        };
        self.timeouts = 0;
        parse_piece(&String::from_utf8_lossy(&out.stdout))
    }
}

pub(crate) fn parse_piece(text: &str) -> Option<Head> {
    let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key));
    let number = |key: &str| {
        let number = value(key)?.trim().parse::<f64>().ok()?;
        number.is_finite().then_some(number)
    };
    let lead = number("pts_time=").zip(number("dts_time="));
    Some(Head {
        start: number("start_time=")?,
        lead: lead.map_or(0.0, |(pts, dts)| (pts - dts).max(0.0)),
        key: value("flags=")?.starts_with('K'),
    })
}
