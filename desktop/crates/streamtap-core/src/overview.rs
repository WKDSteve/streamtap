//! What a capture holds, read from its index: the parts of every `SourceBuffer`, the changes of quality and the
//! ranges nobody covers.
//!
//! This is the view for somebody outside (the capture API), not the plan of the mux: it says where media lies, it does
//! not choose a part. It can be asked while the capture still grows.

use std::collections::{BTreeMap, HashMap};

use crate::splice::{uncovered, union};
use crate::timeline::{seq_layout, shift_ticks, SeqMoves};
use crate::wire::IndexRow;

/// One quality of a `SourceBuffer`: what follows one init segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartView {
    pub part: u32,
    pub mime: String,
    pub bytes: u64,
    pub segments: u64,
    /// First and last moment its media covers (microseconds); None while no segment has a place.
    pub range: Option<(i64, i64)>,
}

/// One `SourceBuffer` of a capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferView {
    pub sb: u32,
    pub ms: Option<u32>,
    pub kind: String,
    pub parts: Vec<PartView>,
    /// The part of each run of media in order of arrival: every entry after the first is a change of quality.
    pub order: Vec<u32>,
    /// The ranges (microseconds) between the first and the last media that no part covers. None when a segment has a
    /// time but no duration: then nobody can say.
    pub gaps: Option<Vec<(i64, i64)>>,
}

pub(crate) fn micros(ticks: i128, timescale: u32) -> i64 {
    let us = ticks * 1_000_000 / i128::from(timescale.max(1));
    i64::try_from(us.clamp(i128::from(i64::MIN), i128::from(i64::MAX))).expect("clamped")
}

/// The `SourceBuffer`s of a capture, in order of their number.
pub fn overview(rows: &[IndexRow]) -> Vec<BufferView> {
    let mut by_sb: BTreeMap<u32, Vec<&IndexRow>> = BTreeMap::new();
    for row in rows {
        by_sb.entry(row.sb).or_default().push(row);
    }
    by_sb
        .into_iter()
        .map(|(sb, rows)| buffer(sb, &rows))
        .collect()
}

fn buffer(sb: u32, rows: &[&IndexRow]) -> BufferView {
    let (moves, _) = seq_layout(rows, &SeqMoves::new());
    let mut parts: BTreeMap<u32, PartView> = BTreeMap::new();
    let mut ranges: HashMap<u32, Vec<(i64, i64)>> = HashMap::new();
    let mut order: Vec<u32> = Vec::new();
    let mut known = true;
    // A mark repeats bytes that were stored once: it holds a place in the arrival, no media of its own.
    for row in rows.iter().filter(|r| !r.mark) {
        let part = parts.entry(row.part).or_insert_with(|| PartView {
            part: row.part,
            mime: String::new(),
            bytes: 0,
            segments: 0,
            range: None,
        });
        part.bytes = part.bytes.saturating_add(row.len);
        if !row.mime.is_empty() {
            part.mime.clone_from(&row.mime);
        }
        if row.is_init {
            continue;
        }
        part.segments += 1;
        if order.last() != Some(&row.part) {
            order.push(row.part);
        }
        // Without a time it is the rest of a segment that came in pieces.
        let Some(tfdt) = row.tfdt else { continue };
        let (Some(dur), Some(ts)) = (row.dur.filter(|d| *d > 0), row.timescale.filter(|t| *t > 0))
        else {
            known = false;
            continue;
        };
        let shift = if row.seq_mode {
            moves.get(&(row.part, row.offset)).copied().unwrap_or(0)
        } else {
            shift_ticks(row.tso, Some(ts))
        };
        let start = i128::from(tfdt) + i128::from(shift);
        ranges
            .entry(row.part)
            .or_default()
            .push((micros(start, ts), micros(start + i128::from(dur), ts)));
    }
    for (number, part) in &mut parts {
        if let Some(r) = ranges.get(number) {
            let start = r.iter().map(|x| x.0).min();
            let end = r.iter().map(|x| x.1).max();
            part.range = start.zip(end);
        }
    }
    let covered = union(ranges.into_values().flatten().collect());
    let gaps = known.then(|| match (covered.first(), covered.last()) {
        (Some(first), Some(last)) => uncovered(&[(first.0, last.1)], &covered),
        _ => Vec::new(),
    });
    BufferView {
        sb,
        ms: rows.iter().find_map(|r| r.ms),
        kind: rows
            .iter()
            .map(|r| &r.kind)
            .find(|k| !k.is_empty())
            .cloned()
            .unwrap_or_default(),
        parts: parts.into_values().collect(),
        order,
        gaps,
    }
}

/// The codecs a MIME type names (`video/mp4; codecs="avc1.64001f, mp4a.40.2"`), at most eight.
pub fn codecs(mime: &str) -> Vec<String> {
    let Some((_, rest)) = mime.split_once("codecs=") else {
        return Vec::new();
    };
    let list = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next().unwrap_or(""),
        None => rest.split(';').next().unwrap_or(""),
    };
    list.split(',')
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .take(8)
        .map(str::to_owned)
        .collect()
}
