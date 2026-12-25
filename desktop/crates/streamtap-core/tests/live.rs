//! The order of the live stream and its window.

use streamtap_core::live::{Entry, Next, Order, Read, Segment, Window, WAIT_MS};
use streamtap_core::wire::IndexRow;
use streamtap_testkit::row;

const S: i64 = 1_000_000;
const PICTURE: u32 = 1;
const SOUND: u32 = 2;
const NOTHING: [&str; 0] = [];

/// A segment of part 0 from `start` to `end` in seconds.
fn seg(sb: u32, start: i64, end: i64) -> Segment {
    Segment {
        sb,
        ms: Some(1),
        part: 0,
        start: start * S,
        end: Some(end * S),
        sync: true,
        offset: 0,
        len: 1,
        tso: None,
    }
}

fn of_part(part: u32, segment: Segment) -> Segment {
    Segment { part, ..segment }
}

/// What the order says until it waits: `S[1.0 2.0]`, `G1 4-8`, `1:0-4` (`SourceBuffer`, seconds).
fn said(order: &mut Order, now: u64) -> Vec<String> {
    // More than any test has: an order that never waits fails and does not hang.
    std::iter::from_fn(|| order.next(now))
        .take(50)
        .map(|next| match next {
            Next::Section(parts) => {
                let parts: Vec<String> = parts.iter().map(|(sb, p)| format!("{sb}.{p}")).collect();
                format!("S[{}]", parts.join(" "))
            }
            Next::Gap { sb, start, end } => format!("G{sb} {}-{}", start / S, end / S),
            Next::Media(s) => {
                let end = s.end.map_or("?".to_owned(), |end| (end / S).to_string());
                format!("{}:{}-{end}", s.sb, s.start / S)
            }
        })
        .collect()
}

/// An order that knows a picture and a sound.
fn two_tracks() -> Order {
    let mut order = Order::default();
    order.init(PICTURE, Some(1), 0);
    order.init(SOUND, Some(1), 0);
    order
}

/// The same, with 0 to 4 seconds of both handed out at time 0.
fn playing() -> Order {
    let mut order = two_tracks();
    order.push(seg(PICTURE, 0, 4), 0);
    order.push(seg(SOUND, 0, 4), 0);
    assert_eq!(said(&mut order, 0), ["S[1.0 2.0]", "1:0-4", "2:0-4"]);
    order
}

#[test]
fn both_tracks_come_in_turn_however_far_ahead_one_is() {
    let mut order = two_tracks();
    for at in [0, 4, 8] {
        order.push(seg(PICTURE, at, at + 4), 0);
    }
    assert_eq!(said(&mut order, 0), NOTHING, "the sound is not there yet");
    for at in 0..5 {
        order.push(seg(SOUND, at * 2, at * 2 + 2), 10);
    }
    assert_eq!(
        said(&mut order, 10),
        [
            "S[1.0 2.0]",
            "1:0-4",
            "2:0-2",
            "2:2-4",
            "1:4-8",
            "2:4-6",
            "2:6-8",
            "1:8-12",
            "2:8-10"
        ]
    );
}

#[test]
fn a_track_that_stays_away_holds_the_other_only_for_a_moment() {
    let mut order = playing();
    order.push(seg(PICTURE, 4, 8), 1_000);
    // The sound is at 4 as well: nothing of it can come before this.
    assert_eq!(said(&mut order, 1_000), ["1:4-8"]);
    order.push(seg(PICTURE, 8, 12), 1_000);
    assert_eq!(said(&mut order, 1_000 + WAIT_MS - 1), NOTHING);
    assert_eq!(said(&mut order, 1_000 + WAIT_MS), ["1:8-12"]);
    // Late, it still comes, in its own order.
    order.push(seg(SOUND, 4, 8), 4_000);
    assert_eq!(said(&mut order, 4_000), ["2:4-8"]);
}

#[test]
fn a_jump_forward_is_a_gap_and_the_stream_goes_on() {
    let mut order = playing();
    order.push(seg(PICTURE, 60, 64), 100);
    order.push(seg(SOUND, 60, 64), 100);
    assert_eq!(
        said(&mut order, 100),
        ["G1 4-60", "1:60-64", "G2 4-60", "2:60-64"]
    );
}

#[test]
fn small_differences_between_segments_are_no_gap() {
    let mut order = playing();
    let late = Segment {
        start: 4 * S + 40_000,
        ..seg(PICTURE, 4, 8)
    };
    let early = Segment {
        start: 4 * S - 40_000,
        ..seg(SOUND, 4, 8)
    };
    order.push(late, 0);
    order.push(early, 0);
    assert_eq!(said(&mut order, 0), ["2:3-8", "1:4-8"]);
}

#[test]
fn what_the_stream_had_does_not_come_again() {
    let mut order = playing();
    // The player fetches 0 to 4 in another quality and goes on with it.
    order.init(PICTURE, Some(1), 1);
    order.push(of_part(1, seg(PICTURE, 0, 4)), 100);
    order.push(of_part(1, seg(PICTURE, 4, 8)), 200);
    order.push(seg(SOUND, 4, 8), 200);
    assert_eq!(said(&mut order, 200), ["S[1.1 2.0]", "1:4-8", "2:4-8"]);
    // And 0 to 4 is forgotten, not played when the media ends.
    assert_eq!(said(&mut order, 60_000), NOTHING);
}

#[test]
fn a_change_of_quality_begins_a_section_where_it_happens() {
    let mut order = playing();
    order.push(seg(PICTURE, 4, 8), 0);
    order.init(PICTURE, Some(1), 1);
    order.push(of_part(1, seg(PICTURE, 8, 12)), 0);
    for at in [4, 6, 8, 10] {
        order.push(seg(SOUND, at, at + 2), 0);
    }
    assert_eq!(
        said(&mut order, 0),
        [
            "1:4-8",
            "2:4-6",
            "2:6-8",
            "S[1.1 2.0]",
            "1:8-12",
            "2:8-10",
            "2:10-12"
        ]
    );
}

#[test]
fn a_change_of_both_tracks_at_once_is_one_section() {
    let mut order = playing();
    order.push(of_part(1, seg(PICTURE, 4, 8)), 0);
    order.push(of_part(1, seg(SOUND, 4, 8)), 0);
    assert_eq!(said(&mut order, 0), ["S[1.1 2.1]", "1:4-8", "2:4-8"]);
}

#[test]
fn a_section_begins_where_a_decoder_can_start() {
    let mut order = two_tracks();
    let rest = |start, end| Segment {
        sync: false,
        ..seg(PICTURE, start, end)
    };
    order.push(rest(0, 1), 0);
    order.push(seg(PICTURE, 1, 2), 0);
    order.push(rest(2, 3), 0);
    order.push(seg(SOUND, 0, 4), 0);
    assert_eq!(
        said(&mut order, WAIT_MS),
        ["S[1.0 2.0]", "2:0-4", "1:1-2", "1:2-3"]
    );
    assert_eq!(order.skipped, 1);
    // After a gap as well.
    order.push(rest(10, 11), 3_000);
    order.push(seg(PICTURE, 11, 12), 3_000);
    assert_eq!(said(&mut order, 6_000), ["G1 3-11", "1:11-12"]);
}

#[test]
fn the_stream_follows_the_viewer_back_after_a_moment() {
    let mut order = two_tracks();
    order.push(seg(PICTURE, 60, 64), 0);
    order.push(seg(SOUND, 60, 64), 0);
    assert_eq!(said(&mut order, 0).len(), 3);
    order.push(seg(PICTURE, 10, 14), 5_000);
    order.push(seg(SOUND, 10, 14), 5_000);
    order.push(seg(PICTURE, 14, 18), 6_000);
    assert_eq!(said(&mut order, 5_000 + WAIT_MS - 1), NOTHING);
    // All of it, not only what comes from now on.
    assert_eq!(
        said(&mut order, 5_000 + WAIT_MS),
        ["S[1.0 2.0]", "1:10-14", "2:10-14", "1:14-18"]
    );
}

#[test]
fn another_media_source_plays_once_the_first_is_over() {
    let of_two = |segment| Segment {
        ms: Some(2),
        ..segment
    };
    let mut order = playing();
    // The page prepares the next video while the first still loads.
    order.init(3, Some(2), 0);
    order.push(of_two(seg(3, 0, 4)), 1_000);
    order.push(seg(PICTURE, 4, 8), 2_000);
    order.push(seg(SOUND, 4, 8), 2_000);
    assert_eq!(said(&mut order, 2_000), ["1:4-8", "2:4-8"]);
    order.push(of_two(seg(4, 0, 4)), 2_500);
    assert_eq!(said(&mut order, 2_000 + WAIT_MS - 1), NOTHING);
    assert_eq!(
        said(&mut order, 2_000 + WAIT_MS),
        ["S[3.0 4.0]", "3:0-4", "4:0-4"]
    );
}

#[test]
fn a_segment_without_a_length_is_followed_without_a_gap() {
    let mut order = Order::default();
    let open = |start| Segment {
        end: None,
        ..seg(PICTURE, start, start)
    };
    order.push(open(0), 0);
    order.push(open(30), 1);
    order.push(open(20), 1);
    assert_eq!(said(&mut order, WAIT_MS), ["S[1.0]", "1:0-?", "1:30-?"]);
}

/// The sink writes the init of a track with its first media, so the other track is not known when the first begins.
#[test]
fn a_track_that_is_alone_at_the_beginning_waits_for_a_second_one() {
    let mut order = Order::default();
    order.init(PICTURE, Some(1), 0);
    order.push(seg(PICTURE, 0, 4), 0);
    assert_eq!(said(&mut order, WAIT_MS - 1), NOTHING);
    order.init(SOUND, Some(1), 0);
    order.push(seg(SOUND, 0, 4), WAIT_MS - 1);
    let both = ["S[1.0 2.0]", "1:0-4", "2:0-4"];
    assert_eq!(said(&mut order, WAIT_MS - 1), both, "one section with both");

    let mut order = Order::default();
    order.push(seg(PICTURE, 0, 4), 0);
    assert_eq!(said(&mut order, WAIT_MS), ["S[1.0]", "1:0-4"]);
    order.push(seg(PICTURE, 4, 8), WAIT_MS);
    assert_eq!(
        said(&mut order, WAIT_MS),
        ["1:4-8"],
        "only at the beginning"
    );
}

#[test]
fn a_row_of_the_index_becomes_a_place_in_the_video() {
    let whole = || IndexRow {
        dur: Some(2_000),
        ..row(500, 90, false, Some(4_000), Some(1.5))
    };
    let got = Segment::of_row(&whole(), true).expect("a segment");
    assert_eq!((got.start, got.end), (5_500_000, Some(7_500_000)));
    assert_eq!((got.sb, got.ms, got.part), (1, Some(1), 0));
    assert_eq!((got.offset, got.len, got.sync), (500, 90, true));

    let none = |row: IndexRow| assert_eq!(Segment::of_row(&row, true), None);
    none(IndexRow {
        kind: "webm".into(),
        ..whole()
    });
    none(IndexRow {
        seq_mode: true,
        ..whole()
    });
    none(IndexRow {
        tfdt: None,
        ..whole()
    });
    none(IndexRow {
        is_init: true,
        ..whole()
    });
    none(IndexRow {
        mark: true,
        ..whole()
    });
}

fn window(length: i64, nexts: &[Next]) -> Window {
    let mut window = Window::new(length * S);
    for next in nexts {
        window.add(next);
    }
    window
}

fn section(part: u32) -> Next {
    Next::Section(vec![(PICTURE, part)])
}

/// The start of the segment a reader finds at `at`, in seconds.
fn start_at(window: &Window, at: u64) -> Option<i64> {
    match window.read(at) {
        Read::Entry(entry) => Some(entry.segment.start / S),
        Read::Wait | Read::Behind => None,
    }
}

#[test]
fn a_reader_starts_at_the_key_frame_it_asks_for() {
    let mut nexts = vec![section(0)];
    for at in 0..20 {
        // A sound can start anywhere, which helps no reader.
        nexts.push(Next::Media(seg(SOUND, at, at + 1)));
        nexts.push(Next::Media(Segment {
            sync: at % 5 == 0,
            ..seg(PICTURE, at, at + 1)
        }));
    }
    let window = window(600, &nexts);
    let from = |back: i64| start_at(&window, window.start(back * S).expect("media"));
    assert_eq!(from(0), Some(15), "the newest");
    assert_eq!(from(5), Some(10));
    assert_eq!(from(500), Some(0), "as far as it goes");
    assert_eq!(Window::new(S).start(0), None);
}

#[test]
fn times_a_page_makes_up_do_no_harm() {
    let mut order = Order::default();
    let mut window = Window::new(10 * S);
    let ends = [(i64::MIN, i64::MIN), (0, 1), (i64::MAX, i64::MAX)];
    for (start, end) in ends.into_iter().chain([(i64::MIN, i64::MAX)]) {
        order.push(
            Segment {
                start,
                end: Some(end),
                ..seg(PICTURE, 0, 1)
            },
            0,
        );
    }
    for now in [0, WAIT_MS] {
        while let Some(next) = order.next(now) {
            window.add(&next);
        }
    }
    assert!(window.start(i64::MAX).is_some());
}

#[test]
fn media_that_is_gone_takes_what_came_before_with_it() {
    let mut nexts = vec![section(0)];
    nexts.extend((0..4).map(|at| Next::Media(seg(PICTURE, at, at + 1))));
    nexts.push(section(1));
    nexts.extend((4..8).map(|at| Next::Media(of_part(1, seg(PICTURE, at, at + 1)))));
    let mut window = window(600, &nexts);
    assert_eq!((window.held(), window.segments().count()), (7 * S, 8));
    window.cut(|_| false);
    assert_eq!(window.segments().count(), 8);
    // The one in the middle is lost: a reader that came past it would stop there.
    window.cut(|s| s.start == 2 * S);
    assert_eq!((window.held(), window.segments().count()), (4 * S, 5));
    assert_eq!(window.read(2), Read::Behind);
    assert_eq!(start_at(&window, 3), Some(3));
    assert!(window.section(1).is_some());
    window.cut(|s| s.start == 4 * S);
    assert!(window.section(1).is_none(), "nobody can read it any more");
    window.cut(|_| true);
    assert_eq!((window.held(), window.segments().count()), (0, 0));
    assert_eq!(window.start(0), None);
    assert_eq!(window.read(8), Read::Wait);
}

#[test]
fn the_order_says_what_it_holds_back() {
    let mut order = playing();
    order.push(seg(PICTURE, 4, 8), 0);
    order.push(seg(PICTURE, 8, 12), 0);
    let held: Vec<i64> = order.waiting().map(|s| s.start / S).collect();
    assert_eq!(held, [4, 8]);
    order.push(seg(SOUND, 4, 12), 0);
    while order.next(0).is_some() {}
    assert_eq!(order.waiting().count(), 0);
}

#[test]
fn a_reader_stays_in_the_newest_section() {
    let old = of_part(0, seg(PICTURE, 100, 104));
    let new = of_part(1, seg(PICTURE, 10, 14));
    let window = window(
        600,
        &[section(0), Next::Media(old), section(1), Next::Media(new)],
    );
    let at = window.start(500 * S).expect("media");
    let Read::Entry(Entry {
        section, segment, ..
    }) = window.read(at)
    else {
        panic!("an entry")
    };
    assert_eq!(segment, new);
    assert_eq!(window.section(section), Some([(PICTURE, 1)].as_slice()));
}

#[test]
fn the_window_forgets_what_is_too_old_and_says_so() {
    let mut nexts = vec![section(0)];
    nexts.extend((0..10).map(|at| Next::Media(seg(PICTURE, at * 4, at * 4 + 4))));
    // A jump in time between sections is no time of the stream.
    nexts.push(section(1));
    nexts.extend((0..3).map(|at| Next::Media(of_part(1, seg(PICTURE, at * 4, at * 4 + 4)))));
    let mut window = window(12, &nexts);
    assert_eq!(window.read(0), Read::Behind);
    assert_eq!(window.read(8), Read::Behind);
    // 36 of the first section, 0, 4 and 8 of the second.
    assert_eq!(start_at(&window, 9), Some(36));
    assert_eq!(start_at(&window, 12), Some(8));
    assert_eq!(window.read(13), Read::Wait);
    assert!(window.section(1).is_some());
    for at in 3..6 {
        window.add(&Next::Media(of_part(1, seg(PICTURE, at * 4, at * 4 + 4))));
    }
    assert!(window.section(1).is_none(), "nobody can read it any more");
    assert!(window.section(2).is_some());
}
