//! Several `SourceBuffer`s as one fMP4: a common init, and every segment with the track numbers of that init.
//!
//! The samples stay as they are; only numbers in the boxes around them change, and a segment keeps its length, so the
//! offsets into its data stay right.

use std::fmt;

use crate::fmp4::{be_uint, boxes_in, looks_encrypted, shift_tfdt_by, trak_timescales};
use crate::timeline::shift_ticks;

/// Why something cannot be part of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    /// Protected media is never handed out.
    Encrypted,
    /// The init is not one of a fragmented MP4 (no `moov`, or a track without its `trex`).
    Init,
    /// The segment is cut, is of a track its init does not name, or counts its data from the start of a file.
    Segment,
    /// The segment would begin before zero, or later than its boxes can say.
    Time,
}

impl fmt::Display for Unfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Encrypted => "the media is protected",
            Self::Init => "the init is not one of a fragmented MP4",
            Self::Segment => "the segment is cut or does not fit its init",
            Self::Time => "the segment lies outside the time its boxes can hold",
        })
    }
}

/// One track of the common init.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct JoinedTrack {
    sb: u32,
    /// Its number in the init it came from, and in the common one.
    from: u32,
    to: u32,
    timescale: u32,
}

/// The common init of a section, and what its segments need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joined {
    /// `ftyp` and `moov`.
    pub init: Vec<u8>,
    tracks: Vec<JoinedTrack>,
}

fn new_box(kind: [u8; 4], body: &[u8]) -> Result<Vec<u8>, Unfit> {
    let size = u32::try_from(body.len() + 8).map_err(|_| Unfit::Init)?;
    let mut out = size.to_be_bytes().to_vec();
    out.extend(kind);
    out.extend(body);
    Ok(out)
}

fn put(bytes: &mut [u8], at: usize, value: u32) -> Option<()> {
    bytes
        .get_mut(at..at + 4)?
        .copy_from_slice(&value.to_be_bytes());
    Some(())
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    be_uint(bytes, at, 4).and_then(|v| u32::try_from(v).ok())
}

/// Where the number of a track stands in the body of its `tkhd`.
fn tkhd_id(body: &[u8]) -> usize {
    if body.first() == Some(&1) {
        20
    } else {
        12
    }
}

/// One init of the tracks of `inits`, each with its `SourceBuffer`.
///
/// # Errors
/// When one of them is protected or not the init of a fragmented MP4.
pub fn join(inits: &[(u32, &[u8])]) -> Result<Joined, Unfit> {
    let mut ftyp = None;
    let mut mvhd = None;
    let mut boxes = Vec::new();
    let mut fallbacks = Vec::new();
    let mut tracks = Vec::new();
    let mut to = 0;
    for &(sb, init) in inits {
        if looks_encrypted(init) {
            return Err(Unfit::Encrypted);
        }
        let top = boxes_in(init, 0, init.len());
        let of = |kind: &[u8; 4]| top.iter().find(|(k, _, _)| k == kind);
        if let (None, Some((_, s, e))) = (&ftyp, of(b"ftyp")) {
            ftyp = Some(new_box(*b"ftyp", &init[*s..*e])?);
        }
        let &(_, s, e) = of(b"moov").ok_or(Unfit::Init)?;
        let moov = boxes_in(init, s, e);
        let scales = trak_timescales(init);
        let defaults = trex_boxes(init, &moov);
        for &(kind, s, e) in &moov {
            if &kind == b"mvhd" && mvhd.is_none() {
                mvhd = Some(init[s..e].to_vec());
            }
            if &kind != b"trak" {
                continue;
            }
            to += 1;
            let mut trak = init[s..e].to_vec();
            let (_, at, end) = boxes_in(&trak, 0, trak.len())
                .into_iter()
                .find(|(k, _, _)| k == b"tkhd")
                .ok_or(Unfit::Init)?;
            let id = at + tkhd_id(&trak[at..end]);
            let from = be32(&trak[..end], id).ok_or(Unfit::Init)?;
            put(&mut trak, id, to).ok_or(Unfit::Init)?;
            boxes.extend(new_box(*b"trak", &trak)?);
            let trex = defaults.iter().find(|t| be32(t, 4) == Some(from));
            let mut trex = trex.ok_or(Unfit::Init)?.to_vec();
            put(&mut trex, 4, to).ok_or(Unfit::Init)?;
            fallbacks.extend(new_box(*b"trex", &trex)?);
            let timescale = *scales.get(&from).ok_or(Unfit::Init)?;
            tracks.push(JoinedTrack {
                sb,
                from,
                to,
                timescale,
            });
        }
    }
    let mut mvhd = mvhd.filter(|_| to > 0).ok_or(Unfit::Init)?;
    // The last field: the number the next track would get.
    let next = mvhd.len().checked_sub(4).ok_or(Unfit::Init)?;
    put(&mut mvhd, next, to + 1).ok_or(Unfit::Init)?;
    let mut moov = new_box(*b"mvhd", &mvhd)?;
    moov.extend(boxes);
    moov.extend(new_box(*b"mvex", &fallbacks)?);
    let mut init = match ftyp {
        Some(ftyp) => ftyp,
        None => new_box(*b"ftyp", b"iso6\0\0\0\0iso6")?,
    };
    init.extend(new_box(*b"moov", &moov)?);
    Ok(Joined { init, tracks })
}

/// The bodies of the `trex` boxes of a `moov`.
fn trex_boxes<'a>(init: &'a [u8], moov: &[([u8; 4], usize, usize)]) -> Vec<&'a [u8]> {
    moov.iter()
        .filter(|(kind, _, _)| kind == b"mvex")
        .flat_map(|(_, s, e)| boxes_in(init, *s, *e))
        .filter(|(kind, _, _)| kind == b"trex")
        .map(|(_, s, e)| &init[s..e])
        .collect()
}

impl Joined {
    /// `bytes`, a complete segment of `sb`, for this init: its tracks renumbered, its time moved by `tso` (seconds,
    /// the `timestampOffset` it was appended with) and its fragments numbered from `number` on, which goes up by as
    /// many as there are. The boxes in front of a fragment (`sidx`, `styp`) are left out: they speak of the segment as
    /// a file of its own.
    ///
    /// # Errors
    /// When the segment does not fit the init; `number` is unchanged then.
    pub fn segment(
        &self,
        sb: u32,
        bytes: &[u8],
        tso: Option<f64>,
        number: &mut u32,
    ) -> Result<Vec<u8>, Unfit> {
        let mut out = fragments(bytes)?;
        let of = |from: u32| self.tracks.iter().find(|t| t.sb == sb && t.from == from);
        let mut writes = Vec::new();
        let mut next = *number;
        let mut moves = false;
        for (kind, s, e) in boxes_in(&out, 0, out.len()) {
            if &kind != b"moof" {
                continue;
            }
            for (kind, s, e) in boxes_in(&out, s, e) {
                if &kind == b"mfhd" {
                    writes.push((s + 4, next));
                    next = next.wrapping_add(1);
                }
                if &kind != b"traf" {
                    continue;
                }
                let header = boxes_in(&out, s, e)
                    .into_iter()
                    .find(|(k, s, e)| k == b"tfhd" && *e >= s + 8);
                let (_, s, _) = header.ok_or(Unfit::Segment)?;
                // Bit 0: its data counts from the start of a file that does not exist here.
                if be_uint(&out, s + 1, 3).is_none_or(|flags| flags & 1 != 0) {
                    return Err(Unfit::Segment);
                }
                let track = be32(&out, s + 4).and_then(of).ok_or(Unfit::Segment)?;
                moves |= shift_ticks(tso, Some(track.timescale)) != 0;
                writes.push((s + 4, track.to));
            }
        }
        // By the old numbers, so before the new ones are written.
        let shift = |id: Option<u32>| {
            let track = id.and_then(of);
            track.map_or(0, |t| shift_ticks(tso, Some(t.timescale)))
        };
        if moves && !shift_tfdt_by(&mut out, &shift) {
            return Err(Unfit::Time);
        }
        for (at, value) in writes {
            put(&mut out, at, value).ok_or(Unfit::Segment)?;
        }
        *number = next;
        Ok(out)
    }
}

/// The fragments of a segment (`moof` up to its `mdat`), without what stands in front of them.
fn fragments(bytes: &[u8]) -> Result<Vec<u8>, Unfit> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    let mut open = false;
    let mut whole = 0;
    for (kind, _, end) in boxes_in(bytes, 0, bytes.len()) {
        // A size of 0 means up to the end of the file, and this one goes on.
        if be32(bytes, at) == Some(0) || (open && &kind == b"moof") {
            return Err(Unfit::Segment);
        }
        open |= &kind == b"moof";
        // What stands between a `moof` and its data stays: the offsets count over it.
        if open {
            out.extend_from_slice(&bytes[at..end]);
        }
        if open && &kind == b"mdat" {
            open = false;
            whole += 1;
        }
        at = end;
    }
    if at != bytes.len() || open || whole == 0 {
        return Err(Unfit::Segment);
    }
    Ok(out)
}

/// Whether a decoder can start with `segment`: the first sample of each of its tracks depends on no other. `init` says
/// what holds for samples that say nothing themselves.
pub fn starts_with_key(init: &[u8], segment: &[u8]) -> bool {
    /// `sample_is_non_sync_sample`.
    const NOT_SYNC: u32 = 0x0001_0000;
    let Some((_, s, e)) = boxes_in(segment, 0, segment.len())
        .into_iter()
        .find(|(kind, _, _)| kind == b"moof")
    else {
        return false;
    };
    let trafs = boxes_in(segment, s, e);
    let mut trafs = trafs
        .iter()
        .filter(|(kind, _, _)| kind == b"traf")
        .peekable();
    trafs.peek().is_some()
        && trafs.all(|&(_, s, e)| {
            first_flags(init, segment, s, e).is_some_and(|flags| flags & NOT_SYNC == 0)
        })
}

/// The flags of the first sample of the `traf` in `segment[start..end]`: its own, else those of the run, the fragment
/// or the track.
fn first_flags(init: &[u8], segment: &[u8], start: usize, end: usize) -> Option<u32> {
    let boxes = boxes_in(segment, start, end);
    let body = |kind: &[u8; 4]| {
        let found = boxes.iter().find(|(k, _, _)| k == kind);
        found.map(|(_, s, e)| &segment[*s..*e])
    };
    let after = |from: usize, flags: u64, fields: &[(u64, usize)]| -> usize {
        let before = fields.iter().filter(|(bit, _)| flags & bit != 0);
        from + before.map(|(_, len)| len).sum::<usize>()
    };
    let trun = body(b"trun")?;
    let flags = be_uint(trun, 1, 3)?;
    if flags & 0x4 != 0 {
        return be32(trun, after(8, flags, &[(0x1, 4)]));
    }
    if flags & 0x400 != 0 {
        let before = [(0x1, 4), (0x100, 4), (0x200, 4)];
        return be32(trun, after(8, flags, &before));
    }
    let tfhd = body(b"tfhd")?;
    let flags = be_uint(tfhd, 1, 3)?;
    if flags & 0x20 != 0 {
        let before = [(0x1, 8), (0x2, 4), (0x8, 4), (0x10, 4)];
        return be32(tfhd, after(8, flags, &before));
    }
    let id = be32(tfhd, 4)?;
    let (_, s, e) = boxes_in(init, 0, init.len())
        .into_iter()
        .find(|(kind, _, _)| kind == b"moov")?;
    let trexs = trex_boxes(init, &boxes_in(init, s, e));
    let trex = trexs.into_iter().find(|t| be32(t, 4) == Some(id))?;
    be32(trex, 20)
}
