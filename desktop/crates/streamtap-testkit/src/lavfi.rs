//! A real fragmented MP4, made by ffmpeg from its own test sources (`lavfi`), and cut the way a player appends it.
//!
//! The crate starts no program: a test runs ffmpeg with [`args`] and hands what it printed to [`Fragmented::new`].

use streamtap_core::fmp4::{be_uint, box_starts, boxes_in};

/// The arguments of ffmpeg for `seconds` of test picture (H.264, 25 pictures a second) and tone (AAC) on its standard
/// output, a fragment and a key frame a second.
pub fn args(seconds: u32) -> Vec<String> {
    let seconds = seconds.to_string();
    [
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x180:rate=25",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000",
        "-t",
        &seconds,
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-g",
        "25",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-movflags",
        "frag_keyframe+empty_moov+default_base_moof",
        "-f",
        "mp4",
        "pipe:1",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// A fragmented MP4 in the pieces a player appends.
#[derive(Debug)]
pub struct Fragmented {
    /// `ftyp` and `moov`.
    pub init: Vec<u8>,
    pub media: Vec<Fragment>,
}

/// One `moof` with its `mdat`.
#[derive(Debug)]
pub struct Fragment {
    pub bytes: Vec<u8>,
    /// The start of its first track, in that track's timescale.
    pub tfdt: u64,
}

impl Fragmented {
    /// Cut `file` before every `moof`; the index at its end (`mfra`) belongs to no piece.
    pub fn new(file: &[u8]) -> Self {
        let boxes = box_starts(file);
        let starts = |kind: &'static [u8; 4]| {
            boxes
                .iter()
                .filter(move |(k, _)| k == kind)
                .map(|(_, at)| *at)
        };
        let moofs: Vec<usize> = starts(b"moof").collect();
        assert!(!moofs.is_empty(), "no fragment in {} bytes", file.len());
        let end = starts(b"mfra").next().unwrap_or(file.len());
        let ends = moofs.iter().skip(1).copied().chain([end]);
        let media = moofs.iter().zip(ends).map(|(from, to)| {
            let bytes = file[*from..to].to_vec();
            Fragment {
                tfdt: first_tfdt(&bytes).expect("a tfdt"),
                bytes,
            }
        });
        Self {
            init: file[..moofs[0]].to_vec(),
            media: media.collect(),
        }
    }
}

fn first_tfdt(segment: &[u8]) -> Option<u64> {
    let mut within = (0, segment.len());
    for kind in [b"moof", b"traf", b"tfdt"] {
        let (_, start, end) = boxes_in(segment, within.0, within.1)
            .into_iter()
            .find(|(k, _, _)| k == kind)?;
        within = (start, end);
    }
    // Version 1 counts in 64 bits.
    let long = *segment.get(within.0)? == 1;
    be_uint(segment, within.0 + 4, if long { 8 } else { 4 })
}
