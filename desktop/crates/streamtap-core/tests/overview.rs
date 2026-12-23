//! The overview of a capture: parts, changes of quality and gaps.

use streamtap_core::overview::{codecs, overview};
use streamtap_core::wire::IndexRow;
use streamtap_testkit::{init_row, row};

/// A segment of `part` at `start` ms that lasts `dur` ms.
fn media(part: u32, start: u64, dur: u64) -> IndexRow {
    IndexRow {
        part,
        dur: Some(dur),
        ..row(start, 100, false, Some(start), None)
    }
}

#[test]
fn a_change_of_quality_is_a_new_part_and_no_gap() {
    let rows = [
        init_row(0),
        media(0, 0, 2000),
        init_row(1),
        media(1, 2000, 2000),
        media(1, 4000, 2000),
        media(0, 6000, 2000),
    ];
    let seen = overview(&rows);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].order, [0, 1, 0], "there and back are two changes");
    assert_eq!(seen[0].gaps, Some(vec![]));
    assert_eq!(seen[0].parts.len(), 2);
    assert_eq!(seen[0].parts[1].segments, 2);
    assert_eq!(seen[0].parts[1].range, Some((2_000_000, 6_000_000)));
}

#[test]
fn a_range_nobody_covers_is_a_gap_until_something_fills_it() {
    let mut rows = vec![init_row(0), media(0, 0, 2000), media(0, 10_000, 2000)];
    let gap = Some(vec![(2_000_000, 10_000_000)]);
    assert_eq!(overview(&rows)[0].gaps, gap);
    // Another quality fills it as well as the same one.
    rows.push(media(3, 2000, 8000));
    assert_eq!(overview(&rows)[0].gaps, Some(vec![]));
}

#[test]
fn rounding_between_two_segments_is_no_gap() {
    let rows = [init_row(0), media(0, 0, 1990), media(0, 2000, 2000)];
    assert_eq!(overview(&rows)[0].gaps, Some(vec![]));
}

#[test]
fn an_offset_moves_the_media() {
    let mut late = media(0, 0, 2000);
    late.tso = Some(10.0);
    late.offset = 500;
    let rows = [init_row(0), media(0, 0, 2000), late];
    assert_eq!(overview(&rows)[0].gaps, Some(vec![(2_000_000, 10_000_000)]));
}

#[test]
fn without_durations_nobody_can_say_where_the_gaps_are() {
    let mut open = media(0, 2000, 1);
    open.dur = None;
    let seen = overview(&[init_row(0), media(0, 0, 2000), open]);
    assert_eq!(seen[0].gaps, None);
    // The rest of a segment that came in pieces has no time: that changes nothing.
    let rest = row(300, 50, false, None, None);
    let seen = overview(&[init_row(0), media(0, 0, 2000), rest]);
    assert_eq!(seen[0].gaps, Some(vec![]));
}

#[test]
fn a_repeated_segment_counts_once() {
    let mut mark = media(0, 0, 2000);
    mark.mark = true;
    let seen = overview(&[init_row(0), media(0, 0, 2000), mark]);
    assert_eq!(
        (seen[0].parts[0].segments, seen[0].parts[0].bytes),
        (1, 110)
    );
}

#[test]
fn hostile_numbers_do_not_overflow() {
    let mut far = media(0, u64::MAX, u64::MAX);
    far.timescale = Some(1);
    far.tso = Some(f64::MAX);
    let seen = overview(&[media(0, 0, 1), far]);
    assert!(seen[0].gaps.is_some());
    assert_eq!(overview(&[]), []);
}

#[test]
fn codecs_come_out_of_the_mime_type() {
    let none: [&str; 0] = [];
    assert_eq!(
        codecs("video/mp4; codecs=\"avc1.64001f, mp4a.40.2\""),
        ["avc1.64001f", "mp4a.40.2"]
    );
    assert_eq!(codecs("audio/webm; codecs=opus"), ["opus"]);
    assert_eq!(codecs("video/mp4"), none);
    assert_eq!(codecs("video/mp4; codecs=\""), none);
}
