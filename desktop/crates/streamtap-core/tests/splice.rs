//! The pieces of a `SourceBuffer` whose quality changed.

use streamtap_core::fmp4::{can_join, sample_entry, SampleEntry};
use streamtap_core::splice::{splice, uncovered, union, TimedRow};
use streamtap_core::wire::IndexRow;
use streamtap_testkit::{mp4_box, row};

const S: i64 = 1_000_000;

/// The rows of a part from (start, end) in seconds.
fn part(part: u32, rows: &[(i64, i64)]) -> Vec<(u32, i64, i64, IndexRow)> {
    let new =
        |&(start, end): &(i64, i64)| (part, start * S, end * S, row(0, 1, false, Some(0), None));
    rows.iter().map(new).collect()
}

fn timed(rows: &[(u32, i64, i64, IndexRow)]) -> Vec<TimedRow<'_>> {
    rows.iter()
        .map(|(part, start, end, row)| TimedRow {
            part: *part,
            start: *start,
            end: *end,
            row,
        })
        .collect()
}

/// (part, start, end, rows) of every piece and the missing ranges, in seconds.
#[allow(clippy::type_complexity)]
fn joined(
    parts: &[Vec<(u32, i64, i64, IndexRow)>],
) -> (Vec<(u32, i64, i64, usize)>, Vec<(i64, i64)>) {
    let done = splice(&parts.iter().map(|rows| timed(rows)).collect::<Vec<_>>());
    (
        done.pieces
            .iter()
            .map(|p| (p.part, p.start / S, p.end / S, p.rows.len()))
            .collect(),
        done.missing.iter().map(|m| (m.0 / S, m.1 / S)).collect(),
    )
}

#[test]
fn the_low_start_comes_before_the_main_part() {
    let main = part(1, &[(4, 8), (8, 12)]);
    let low = part(0, &[(0, 4)]);
    assert_eq!(
        joined(&[main, low]),
        (vec![(0, 0, 4, 1), (1, 4, 12, 2)], vec![])
    );
}

#[test]
fn a_dip_in_the_middle_is_filled_and_the_main_part_goes_on() {
    let main = part(1, &[(0, 4), (12, 16)]);
    // 0 to 4 and 12 to 16 were fetched in the low quality too: the main part has them.
    let low = part(2, &[(0, 4), (4, 8), (8, 12), (12, 16)]);
    assert_eq!(
        joined(&[main, low]),
        (vec![(1, 0, 4, 1), (2, 4, 12, 2), (1, 12, 16, 1)], vec![])
    );
}

#[test]
fn the_first_part_that_has_a_range_fills_it() {
    let parts = [
        part(1, &[(0, 4)]),
        part(3, &[(4, 8)]),
        part(2, &[(4, 8), (8, 12)]),
    ];
    assert_eq!(
        joined(&parts),
        (vec![(1, 0, 4, 1), (3, 4, 8, 1), (2, 8, 12, 1)], vec![])
    );
}

#[test]
fn segments_cut_elsewhere_end_where_the_next_piece_starts() {
    // The filling segment starts inside a main one and ends inside another.
    let main = part(1, &[(0, 5), (8, 12)]);
    let low = part(2, &[(4, 10)]);
    assert_eq!(
        joined(&[main, low]),
        (vec![(1, 0, 4, 1), (2, 4, 8, 1), (1, 8, 12, 1)], vec![])
    );
}

#[test]
fn only_a_piece_that_reaches_into_the_next_is_cut() {
    let cuts = |low: &(u32, i64, i64, IndexRow)| -> Vec<bool> {
        let main = part(1, &[(0, 5), (8, 12)]);
        let done = splice(&[timed(&main), timed(std::slice::from_ref(low))]);
        done.pieces.iter().map(|p| p.cut).collect()
    };
    let mut low = part(2, &[(4, 10)]).remove(0);
    assert_eq!(cuts(&low), [true, true, false]);
    // A filling segment one picture longer than the hole: rounding, not a cut.
    (low.1, low.2) = (5 * S, 8 * S + 40_000);
    assert_eq!(cuts(&low), [false, false, false]);
}

#[test]
fn a_range_only_a_covered_start_reaches_is_named_as_missing() {
    // The long segment holds 4 to 6 too, but nothing of it can be shown after the main part took over at 2.
    let main = part(1, &[(2, 4), (6, 8)]);
    let low = part(2, &[(0, 10)]);
    assert_eq!(
        joined(&[main, low]),
        (vec![(2, 0, 2, 1), (1, 2, 8, 2)], vec![(4, 6), (8, 10)])
    );
}

#[test]
fn rounding_between_two_renditions_fills_nothing() {
    let main = part(1, &[(0, 4), (4, 8)]);
    let mut low = part(2, &[(4, 8)]);
    low[0].2 += 40_000;
    assert_eq!(joined(&[main, low]), (vec![(1, 0, 8, 2)], vec![]));
    assert_eq!(joined(&[]), (vec![], vec![]));
}

#[test]
fn ranges_merge_and_subtract() {
    assert_eq!(
        union(vec![(5, 6), (0, 2), (2, 3), (1, 2), (9, 9)]),
        [(0, 3), (5, 6)]
    );
    let cover = [(S, 2 * S), (3 * S, 4 * S)];
    assert_eq!(
        uncovered(&[(0, 5 * S)], &cover),
        [(0, S), (2 * S, 3 * S), (4 * S, 5 * S)]
    );
    assert_eq!(uncovered(&[(S, 2 * S)], &cover), []);
    assert_eq!(uncovered(&[(0, S)], &[]), [(0, S)]);
}

/// An init with one track whose `stsd` holds `entries`.
fn init(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut stsd = vec![0, 0, 0, 0];
    stsd.extend(u32::try_from(entries.len()).unwrap().to_be_bytes());
    stsd.extend(entries.concat());
    let stbl = mp4_box(*b"stbl", &mp4_box(*b"stsd", &stsd));
    let mdia = mp4_box(*b"mdia", &mp4_box(*b"minf", &stbl));
    mp4_box(*b"moov", &mp4_box(*b"trak", &mdia))
}

fn audio(kind: [u8; 4], channels: u8, rate: u16) -> Vec<u8> {
    let mut body = vec![0u8; 28];
    body[17] = channels;
    body[24..26].copy_from_slice(&rate.to_be_bytes());
    mp4_box(kind, &body)
}

#[test]
fn only_parts_one_decoder_can_go_through_are_joined() {
    let video = |kind| sample_entry(&init(&[mp4_box(kind, &[0; 78])]));
    let sound = |kind, channels, rate| sample_entry(&init(&[audio(kind, channels, rate)]));
    assert_eq!(
        sound(*b"mp4a", 2, 48_000),
        Some(SampleEntry {
            kind: *b"mp4a",
            channels: 2,
            rate: 48_000
        })
    );
    let join = |a: Option<SampleEntry>, b: Option<SampleEntry>| can_join(a.unwrap(), b.unwrap());
    assert!(join(video(*b"avc1"), video(*b"avc1")));
    assert!(join(video(*b"avc1"), video(*b"avc3")));
    assert!(join(video(*b"hev1"), video(*b"hvc1")));
    assert!(join(video(*b"av01"), video(*b"av01")));
    assert!(!join(video(*b"avc1"), video(*b"hvc1")));
    // A kind nobody checked may keep what changes in its sample entry only.
    assert!(!join(video(*b"dvh1"), video(*b"dvh1")));
    assert!(join(sound(*b"mp4a", 2, 48_000), sound(*b"mp4a", 2, 48_000)));
    assert!(!join(
        sound(*b"mp4a", 2, 48_000),
        sound(*b"mp4a", 6, 48_000)
    ));
    assert!(!join(
        sound(*b"mp4a", 2, 48_000),
        sound(*b"mp4a", 2, 44_100)
    ));
    // No track, or two sample entries: nothing to compare.
    assert_eq!(sample_entry(&mp4_box(*b"moov", b"")), None);
    assert_eq!(
        sample_entry(&init(&[audio(*b"mp4a", 2, 1), audio(*b"mp4a", 2, 1)])),
        None
    );
    assert_eq!(sample_entry(&init(&[mp4_box(*b"mp4a", &[0; 3])])), None);
}
