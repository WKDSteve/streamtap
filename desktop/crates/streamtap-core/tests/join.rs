//! Several tracks as one fMP4: the numbers in the boxes. That a player takes the result is tested with real media in
//! the sink's tests.

use streamtap_core::fmp4::{boxes_in, trak_timescales};
use streamtap_core::join::{join, starts_with_key, Unfit};
use streamtap_testkit::mp4_box;

const NOT_SYNC: u32 = 0x0001_0000;

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// An init with one track of number `id` and `scale` ticks a second, whose samples have `flags` by default.
fn init(id: u32, scale: u32, flags: u32) -> Vec<u8> {
    let tkhd = mp4_box(*b"tkhd", &words(&[0, 0, 0, id, 0]));
    let mdhd = mp4_box(*b"mdhd", &words(&[0, 0, 0, scale, 0]));
    let trak = mp4_box(*b"trak", &[tkhd, mp4_box(*b"mdia", &mdhd)].concat());
    let trex = mp4_box(*b"trex", &words(&[0, id, 1, 0, 0, flags]));
    let head = mp4_box(*b"mvhd", &words(&[0, 0, 0, 1_000, 0, id + 1]));
    let moov = [head, trak, mp4_box(*b"mvex", &trex)].concat();
    [mp4_box(*b"ftyp", b"iso6"), mp4_box(*b"moov", &moov)].concat()
}

/// `styp`, `moof` and `mdat` of track `id` at `tfdt`, with `trun` as given.
fn segment(id: u32, tfdt: u32, trun: &[u32]) -> Vec<u8> {
    let traf = [
        mp4_box(*b"tfhd", &words(&[0x0002_0000, id])),
        mp4_box(*b"tfdt", &words(&[0, tfdt])),
        mp4_box(*b"trun", &words(trun)),
    ]
    .concat();
    let moof = [
        mp4_box(*b"mfhd", &words(&[0, 77])),
        mp4_box(*b"traf", &traf),
    ]
    .concat();
    [
        mp4_box(*b"styp", b"msdh"),
        mp4_box(*b"moof", &moof),
        mp4_box(*b"mdat", b"data"),
    ]
    .concat()
}

const PLAIN: [u32; 2] = [0, 1];

/// The body of the first box at `path`.
fn at<'a>(bytes: &'a [u8], path: &[&[u8; 4]]) -> &'a [u8] {
    let (mut s, mut e) = (0, bytes.len());
    for step in path {
        let found = boxes_in(bytes, s, e)
            .into_iter()
            .find(|(k, _, _)| k == *step);
        (_, s, e) = found.expect("the box");
    }
    &bytes[s..e]
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

#[test]
fn both_tracks_get_a_number_of_their_own() {
    let (picture, sound) = (init(1, 90_000, 5), init(1, 48_000, 6));
    let joined = join(&[(3, &picture), (4, &sound)]).expect("joins");
    let scales = trak_timescales(&joined.init);
    assert_eq!(scales.len(), 2);
    assert_eq!((scales[&1], scales[&2]), (90_000, 48_000));
    let kinds: Vec<[u8; 4]> = boxes_in(&joined.init, 0, joined.init.len())
        .iter()
        .map(|b| b.0)
        .collect();
    assert_eq!(kinds, [*b"ftyp", *b"moov"]);
    let mvhd = at(&joined.init, &[b"moov", b"mvhd"]);
    assert_eq!(word(mvhd, mvhd.len() - 4), 3, "the next free number");
    let mvex = at(&joined.init, &[b"moov", b"mvex"]);
    let trex: Vec<(u32, u32)> = boxes_in(mvex, 0, mvex.len())
        .iter()
        .map(|(_, s, _)| (word(mvex, s + 4), word(mvex, s + 20)))
        .collect();
    assert_eq!(trex, [(1, 5), (2, 6)]);

    let mut number = 9;
    let bytes = segment(1, 480, &PLAIN);
    let got = joined.segment(4, &bytes, None, &mut number).expect("fits");
    assert_eq!(number, 10);
    assert_eq!(word(at(&got, &[b"moof", b"traf", b"tfhd"]), 4), 2);
    assert_eq!(word(at(&got, &[b"moof", b"mfhd"]), 4), 9);
    assert_eq!(word(at(&got, &[b"moof", b"traf", b"tfdt"]), 4), 480);
    assert_eq!(at(&got, &[b"mdat"]), b"data");
    assert_eq!(&got[4..8], b"moof", "no styp in front");
}

#[test]
fn the_time_moves_in_the_ticks_of_the_track() {
    let sound = init(7, 48_000, 0);
    let joined = join(&[(1, &sound)]).expect("joins");
    let time = |tfdt, tso| {
        let got = joined.segment(1, &segment(7, tfdt, &PLAIN), Some(tso), &mut 1);
        got.map(|got| word(at(&got, &[b"moof", b"traf", b"tfdt"]), 4))
    };
    assert_eq!(time(480, 2.0), Ok(96_480));
    assert_eq!(time(96_480, -2.0), Ok(480));
    assert_eq!(time(480, -2.0), Err(Unfit::Time));
}

#[test]
fn what_does_not_fit_is_refused() {
    let picture = init(1, 1_000, 0);
    let joined = join(&[(1, &picture)]).expect("joins");
    let refused = |sb, bytes: &[u8]| {
        let mut number = 5;
        assert_eq!(
            joined.segment(sb, bytes, None, &mut number),
            Err(Unfit::Segment)
        );
        assert_eq!(number, 5);
    };
    let good = segment(1, 0, &PLAIN);
    refused(2, &good);
    refused(1, &segment(2, 0, &PLAIN));
    refused(1, &good[..good.len() - 1]);
    refused(1, &good[..good.len() - 12]);
    refused(1, &mp4_box(*b"styp", b"msdh"));
    // A whole fragment, and the beginning of the next.
    refused(1, &[&good[..], &good[..20]].concat());
    // The data counts from the start of a file.
    let mut based = good.clone();
    let flags = based.windows(4).position(|w| w == b"tfhd").expect("tfhd") + 7;
    based[flags] |= 1;
    refused(1, &based);
    // The last box goes on to the end of the file.
    let mut endless = good.clone();
    let mdat = endless.len() - 12;
    endless[mdat..mdat + 4].fill(0);
    refused(1, &endless);

    let mut locked = picture.clone();
    locked.extend(mp4_box(*b"pssh", b""));
    assert_eq!(join(&[(1, &locked)]), Err(Unfit::Encrypted));
    assert_eq!(join(&[(1, &good)]), Err(Unfit::Init));
    assert_eq!(join(&[]), Err(Unfit::Init));
}

#[test]
fn the_first_sample_says_whether_a_decoder_can_start() {
    let key =
        |default, trun: &[u32]| starts_with_key(&init(1, 1_000, default), &segment(1, 0, trun));
    // The track says it.
    assert!(key(0, &PLAIN));
    assert!(!key(NOT_SYNC, &PLAIN));
    // The run says it of its first sample, behind the offset of its data.
    assert!(key(NOT_SYNC, &[0x5, 2, 99, 0]));
    assert!(!key(0, &[0x5, 2, 99, NOT_SYNC]));
    // Each sample says it, behind its length and size.
    assert!(key(NOT_SYNC, &[0x701, 1, 99, 10, 10, 0]));
    assert!(!key(0, &[0x701, 1, 99, 10, 10, NOT_SYNC]));
    assert!(!starts_with_key(&init(1, 1_000, 0), b"no segment"));
}
