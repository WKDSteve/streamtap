//! A `SourceBuffer` whose quality changed, as one timeline: the pieces of its parts, one after the other.
//!
//! An adaptive player switches the quality within one `SourceBuffer`; every switch brings a new init and so a new
//! part. The best part ([`crate::parts`]) is the main one, and the others fill the time it does not cover. Where two
//! pieces overlap the later one wins from its start on, as it does in the browser: a piece can end anywhere, but it
//! can only start where one of its segments starts.

use crate::wire::IndexRow;

/// What overlaps or misses less than this (microseconds) is rounding between two renditions, not a hole.
pub const TOLERANCE_US: i64 = 50_000;

/// One media row with its place on the timeline, in microseconds.
#[derive(Debug, Clone, Copy)]
pub struct TimedRow<'a> {
    pub part: u32,
    pub start: i64,
    pub end: i64,
    pub row: &'a IndexRow,
}

/// Consecutive rows of one part.
#[derive(Debug)]
pub struct Piece<'a> {
    pub part: u32,
    pub start: i64,
    /// Where its media ends, or where the next piece starts if that is earlier.
    pub end: i64,
    /// Its media goes on after `end`: the next piece cuts it off.
    pub cut: bool,
    pub rows: Vec<&'a IndexRow>,
}

/// What [`splice`] made of the parts.
#[derive(Debug)]
pub struct Spliced<'a> {
    pub pieces: Vec<Piece<'a>>,
    /// The ranges some part covers and the pieces do not.
    pub missing: Vec<(i64, i64)>,
}

/// Merges ranges to sorted ones that neither touch nor overlap.
pub fn union(mut ranges: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    ranges.retain(|(start, end)| start < end);
    ranges.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        match out.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out
}

/// The ranges of `all` outside `covered` (both from [`union`]) that are longer than the tolerance.
pub fn uncovered(all: &[(i64, i64)], covered: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    for &(start, end) in all {
        let mut at = start;
        let first = covered.partition_point(|c| c.1 <= start);
        for &(from, to) in covered[first..].iter().take_while(|c| c.0 < end) {
            if from.saturating_sub(at) > TOLERANCE_US {
                out.push((at, from));
            }
            at = at.max(to);
        }
        if end.saturating_sub(at) > TOLERANCE_US {
            out.push((at, end));
        }
    }
    out
}

fn ranges(rows: &[TimedRow<'_>]) -> Vec<(i64, i64)> {
    rows.iter().map(|r| (r.start, r.end)).collect()
}

/// Joins `parts`, the main one first and the others in the order they may fill what is left open. The rows of each
/// part are those the mux keeps of it, in any order.
pub fn splice<'a>(parts: &[Vec<TimedRow<'a>>]) -> Spliced<'a> {
    let mut chosen: Vec<TimedRow<'a>> = Vec::new();
    for rows in parts {
        let covered = union(ranges(&chosen));
        let fills = |r: &&TimedRow<'a>| !uncovered(&[(r.start, r.end)], &covered).is_empty();
        chosen.extend(rows.iter().filter(fills).copied().collect::<Vec<_>>());
    }
    // The longer one first at the same start, as in `order_media`.
    chosen.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));

    let mut pieces: Vec<Piece<'a>> = Vec::new();
    // What is seen of each row: up to the start of the next piece.
    let mut seen: Vec<(i64, i64)> = Vec::new();
    let mut first_of_piece = 0;
    for r in chosen {
        match pieces.last_mut() {
            Some(piece) if piece.part == r.part => {
                piece.end = piece.end.max(r.end);
                piece.rows.push(r.row);
            }
            last => {
                if let Some(piece) = last {
                    piece.cut = piece.end.saturating_sub(r.start) > TOLERANCE_US;
                    piece.end = piece.end.min(r.start);
                    for range in &mut seen[first_of_piece..] {
                        range.1 = range.1.min(r.start);
                    }
                    first_of_piece = seen.len();
                }
                pieces.push(Piece {
                    part: r.part,
                    start: r.start,
                    end: r.end,
                    cut: false,
                    rows: vec![r.row],
                });
            }
        }
        seen.push((r.start, r.end));
    }
    let all = union(parts.iter().flat_map(|rows| ranges(rows)).collect());
    Spliced {
        pieces,
        missing: uncovered(&all, &union(seen)),
    }
}
