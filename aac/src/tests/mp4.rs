//! m4a-1's host tests: MP4 files written here around the test encoder's
//! raw data blocks - chunks in several `stsc` runs, `stco` and `co64`,
//! `stsz` and `stz2`, 64-bit box sizes, `moov` before and after `mdat`,
//! an edit list - read back to the same blocks and the same samples as
//! the ADTS frames; then cut at every byte, changed, and given bad
//! counts: refused or read, never a panic.

use super::samples::{dominant_bin, tone_plans};
use super::*;
use crate::mp4;
use crate::Stream;

/// How a test file is laid out.
#[derive(Clone)]
struct Layout {
    /// Samples in each chunk, in order.
    chunks: Vec<usize>,
    co64: bool,
    /// Every box with a 64-bit size (size field 1).
    large: bool,
    moov_first: bool,
    /// `stz2` with this field size, else `stsz`.
    stz2: Option<u8>,
    /// All samples one size (`stsz`'s sample_size).
    fixed: bool,
    /// One plain edit starting here.
    edit: Option<u32>,
    /// A video track before the audio.
    video_first: bool,
    /// The descriptor sizes in four bytes, as some writers do.
    long_sizes: bool,
    /// `mdat`'s size field 0 (to the end): only where it is last.
    mdat_to_end: bool,
    /// A QuickTime sound description, version 1 (16 bytes more), its
    /// esds inside a `wave` box.
    quicktime: bool,
}

impl Default for Layout {
    fn default() -> Layout {
        Layout { chunks: std::vec![5, 5, 5, 3, 3, 1], co64: false, large: false, moov_first: false, stz2: None, fixed: false, edit: None, video_first: false, long_sizes: false, mdat_to_end: false, quicktime: false }
    }
}

fn be16(v: u16) -> [u8; 2] {
    v.to_be_bytes()
}
fn be32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

fn bx(large: bool, kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if large {
        out.extend_from_slice(&be32(1));
        out.extend_from_slice(kind);
        out.extend_from_slice(&(body.len() as u64 + 16).to_be_bytes());
    } else {
        out.extend_from_slice(&be32(body.len() as u32 + 8));
        out.extend_from_slice(kind);
    }
    out.extend_from_slice(body);
    out
}

fn full(version: u8, body: &[u8]) -> Vec<u8> {
    let mut out = std::vec![version, 0, 0, 0];
    out.extend_from_slice(body);
    out
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn descriptor(long: bool, tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = std::vec![tag];
    let n = body.len();
    if long {
        out.extend_from_slice(&[0x80 | (n >> 21) as u8 & 0x7F, 0x80 | (n >> 14) as u8 & 0x7F, 0x80 | (n >> 7) as u8 & 0x7F, n as u8 & 0x7F]);
    } else {
        assert!(n < 128);
        out.push(n as u8);
    }
    out.extend_from_slice(body);
    out
}

/// AudioSpecificConfig: AAC-LC, 44.1 kHz, mono.
const ASC: [u8; 2] = [0x12, 0x08];

fn mp4a_entry(l: &Layout) -> Vec<u8> {
    let b = |k: &[u8; 4], body: &[u8]| bx(l.large, k, body);
    let dsi = descriptor(l.long_sizes, 5, &ASC);
    let decoder = descriptor(l.long_sizes, 4, &cat(&[&[0x40, 0x15, 0, 0, 0], &[0; 8], &dsi]));
    let es = descriptor(l.long_sizes, 3, &cat(&[&[0, 1, 0], &decoder, &descriptor(l.long_sizes, 6, &[2])]));
    let esds = b(b"esds", &full(0, &es));
    if l.quicktime {
        let wave = b(b"wave", &cat(&[&b(b"frma", b"mp4a"), &esds, &b(&[0; 4], &[])]));
        let entry = cat(&[&[0; 6], &be16(1), &be16(1), &[0; 6], &be16(1), &be16(16), &[0xFF, 0xFE, 0, 0], &be32(44100 << 16), &[0; 16], &wave]);
        return b(b"mp4a", &entry);
    }
    let entry = cat(&[&[0; 6], &be16(1), &[0; 8], &be16(1), &be16(16), &[0; 4], &be32(44100 << 16), &esds]);
    b(b"mp4a", &entry)
}

/// A `trak` with handler `handler`, its sample tables pointing at
/// `base` (where the samples start in the file).
fn trak(l: &Layout, handler: &[u8; 4], sizes: &[usize], base: u64) -> Vec<u8> {
    let b = |k: &[u8; 4], body: &[u8]| bx(l.large, k, body);
    let n = sizes.len() as u32;
    let stsd = b(b"stsd", &full(0, &cat(&[&be32(1), &mp4a_entry(l)])));
    let stts = b(b"stts", &full(0, &cat(&[&be32(1), &be32(n), &be32(1024)])));
    // The chunks' runs: a new one where samples a chunk change.
    let mut runs = Vec::new();
    let mut count = 0u32;
    for (i, &c) in l.chunks.iter().enumerate() {
        if i == 0 || c != l.chunks[i - 1] {
            runs.extend_from_slice(&be32(i as u32 + 1));
            runs.extend_from_slice(&be32(c as u32));
            runs.extend_from_slice(&be32(1));
            count += 1;
        }
    }
    let stsc = b(b"stsc", &full(0, &cat(&[&be32(count), &runs])));
    let size_box = match l.stz2 {
        Some(bits) => {
            let mut packed = Vec::new();
            match bits {
                4 => sizes.chunks(2).for_each(|p| packed.push(((p[0] as u8) << 4) | p.get(1).map_or(0, |&s| s as u8))),
                8 => packed.extend(sizes.iter().map(|&s| s as u8)),
                _ => sizes.iter().for_each(|&s| packed.extend_from_slice(&be16(s as u16))),
            }
            b(b"stz2", &full(0, &cat(&[&[0, 0, 0, bits], &be32(n), &packed])))
        }
        None if l.fixed => b(b"stsz", &full(0, &cat(&[&be32(sizes[0] as u32), &be32(n)]))),
        None => b(b"stsz", &full(0, &cat(&[&be32(0), &be32(n), &sizes.iter().flat_map(|&s| be32(s as u32)).collect::<Vec<u8>>()]))),
    };
    let mut offsets = Vec::new();
    let mut at = base;
    let mut sample = 0;
    for &c in &l.chunks {
        if l.co64 {
            offsets.extend_from_slice(&at.to_be_bytes());
        } else {
            offsets.extend_from_slice(&be32(at as u32));
        }
        at += sizes[sample..sample + c].iter().sum::<usize>() as u64;
        sample += c;
    }
    let chunk_box = b(if l.co64 { b"co64" } else { b"stco" }, &full(0, &cat(&[&be32(l.chunks.len() as u32), &offsets])));
    let stbl = b(b"stbl", &cat(&[&stsd, &stts, &stsc, &size_box, &chunk_box]));
    let minf = b(b"minf", &cat(&[&b(b"smhd", &full(0, &[0; 4])), &stbl]));
    let mdhd = b(b"mdhd", &full(0, &cat(&[&[0; 8], &be32(44100), &be32(n * 1024), &[0x55, 0xC4, 0, 0]])));
    let hdlr = b(b"hdlr", &full(0, &cat(&[&[0; 4], handler, &[0; 12], b"Sound\0"])));
    let mdia = b(b"mdia", &cat(&[&mdhd, &hdlr, &minf]));
    let mut parts: Vec<Vec<u8>> = std::vec![b(b"tkhd", &full(0, &[0; 80]))];
    if let Some(start) = l.edit {
        let elst = b(b"elst", &full(0, &cat(&[&be32(1), &be32(n * 1024 - start), &be32(start), &be32(0x0001_0000)])));
        parts.push(b(b"edts", &elst));
    }
    parts.push(mdia);
    b(b"trak", &parts.concat())
}

fn moov(l: &Layout, sizes: &[usize], base: u64) -> Vec<u8> {
    let mut body = bx(l.large, b"mvhd", &full(0, &[0; 96]));
    if l.video_first {
        body.extend(trak(l, b"vide", sizes, base));
    }
    body.extend(trak(l, b"soun", sizes, base));
    bx(l.large, b"moov", &body)
}

/// A whole `.m4a` around `samples`, laid out as `l` says.
fn m4a(samples: &[Vec<u8>], l: &Layout) -> Vec<u8> {
    assert_eq!(l.chunks.iter().sum::<usize>(), samples.len());
    let sizes: Vec<usize> = samples.iter().map(|s| s.len()).collect();
    let ftyp = bx(l.large, b"ftyp", &cat(&[b"M4A ", &be32(0), b"M4A mp42isom"]));
    let data = samples.concat();
    let mdat_header = if l.large { 16 } else { 8 };
    let mdat = |data: &[u8]| {
        let mut m = bx(l.large, b"mdat", data);
        if l.mdat_to_end {
            m[..4].copy_from_slice(&be32(0));
            assert!(!l.large);
        }
        m
    };
    if l.moov_first {
        // moov's length does not depend on the offsets in it.
        let length = moov(l, &sizes, 0).len();
        let base = (ftyp.len() + length + mdat_header) as u64;
        cat(&[&ftyp, &moov(l, &sizes, base), &mdat(&data)])
    } else {
        let base = (ftyp.len() + mdat_header) as u64;
        cat(&[&ftyp, &mdat(&data), &moov(l, &sizes, base)])
    }
}

/// The tone's raw data blocks: the ADTS frames without their 7-byte
/// headers (no CRC).
fn tone_blocks(frames: usize) -> Vec<Vec<u8>> {
    let (_, plans) = tone_plans(41, 8000.0, frames);
    plans.iter().map(|p| single(4, p)[7..].to_vec()).collect()
}

fn blocks_of(file: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let audio = mp4::read(file)?;
    audio.samples().map(|s| s.map(|s| audio.bytes(s).to_vec())).collect()
}

/// Decodes a file as `play` does: the config from the track, each
/// sample through `decode_raw`, errors as silence.
fn play(file: &[u8]) -> Result<Vec<i16>, Error> {
    play_with(&mut Stream::new(), file)
}

/// The same through a stream already made (its tables take 0.3 ms).
fn play_with(stream: &mut Stream, file: &[u8]) -> Result<Vec<i16>, Error> {
    let audio = mp4::read(file)?;
    let c = config::read(audio.specific)?;
    let mut out = Vec::new();
    for s in audio.samples() {
        let s = s?;
        let first = out.len();
        if stream.decode_raw(&c, audio.bytes(s), &mut out).is_err() {
            out.truncate(first);
            out.resize(first + 1024, 0);
        }
    }
    Ok(out)
}

#[test]
fn every_layout_reads_back_the_blocks_and_plays_as_the_adts_frames_do() {
    let blocks = tone_blocks(22);
    let (_, plans) = tone_plans(41, 8000.0, 22);
    let mut adts = Vec::new();
    let mut stream = Stream::new();
    for p in &plans {
        stream.decode(&single(4, p), &mut adts).unwrap();
    }
    let layouts = [
        Layout::default(),
        Layout { moov_first: true, ..Layout::default() },
        Layout { co64: true, ..Layout::default() },
        Layout { large: true, ..Layout::default() },
        Layout { large: true, moov_first: true, co64: true, ..Layout::default() },
        Layout { stz2: Some(16), ..Layout::default() },
        Layout { chunks: std::vec![1; 22], ..Layout::default() },
        Layout { chunks: std::vec![22], ..Layout::default() },
        Layout { chunks: std::vec![2, 7, 7, 1, 1, 4], video_first: true, long_sizes: true, ..Layout::default() },
        Layout { moov_first: true, mdat_to_end: true, ..Layout::default() },
        Layout { quicktime: true, ..Layout::default() },
    ];
    for (i, l) in layouts.iter().enumerate() {
        let file = m4a(&blocks, l);
        let audio = mp4::read(&file).unwrap_or_else(|e| panic!("layout {i}: {e:?}"));
        assert_eq!((audio.timescale, audio.duration, audio.samples, audio.stts_duration), (44100, 22 * 1024, 22, 22 * 1024), "layout {i}");
        assert_eq!((audio.channels, audio.rate, audio.object_type, audio.specific, audio.skip), (1, 44100, 0x40, &ASC[..], 0), "layout {i}");
        assert_eq!(blocks_of(&file).unwrap(), blocks, "layout {i}");
        assert_eq!(play(&file).unwrap(), adts, "layout {i}");
    }
    let got: Vec<f64> = adts[1024..1024 + 4096].iter().map(|&v| f64::from(v)).collect();
    assert_eq!(dominant_bin(&got), 41);
}

#[test]
fn small_size_tables_and_one_size_for_all_are_walked() {
    // Made-up samples, only walked: sizes 0-15 in a 4-bit stz2 (an odd
    // count, so the last byte is half used), 8-bit, and one fixed size.
    let samples: Vec<Vec<u8>> = (0..13).map(|i| std::vec![i as u8; i % 16]).collect();
    for bits in [4u8, 8, 16] {
        let l = Layout { chunks: std::vec![3, 3, 4, 2, 1], stz2: Some(bits), ..Layout::default() };
        assert_eq!(blocks_of(&m4a(&samples, &l)).unwrap(), samples, "{bits} bits");
    }
    let same: Vec<Vec<u8>> = (0..10).map(|i| std::vec![i as u8; 9]).collect();
    let l = Layout { chunks: std::vec![4, 4, 2], fixed: true, ..Layout::default() };
    assert_eq!(blocks_of(&m4a(&same, &l)).unwrap(), same);
}

#[test]
fn a_plain_edit_says_the_delay_and_other_edit_lists_are_refused() {
    let blocks = tone_blocks(3);
    let l = Layout { chunks: std::vec![3], edit: Some(2112), ..Layout::default() };
    let file = m4a(&blocks, &l);
    assert_eq!(mp4::read(&file).unwrap().skip, 2112);
    // The elst's entry count (first) and media_time (second) changed.
    let at = file.windows(4).position(|w| w == b"elst").unwrap() + 8;
    for (offset, value, what) in [(0usize, 2u32, "two edits"), (8, 0xFFFF_FFFF, "an empty edit"), (12, 0x0002_0000, "rate 2")] {
        let mut bad = file.clone();
        bad[at + offset..at + offset + 4].copy_from_slice(&be32(value));
        assert_eq!(mp4::read(&bad).unwrap_err(), Error::Unsupported("an MP4 edit list other than one plain edit"), "{what}");
    }
}

/// The audio track's box `kind`, found in the file: where its body
/// starts (after a 32-bit size and the type).
fn body_of(file: &[u8], kind: &[u8; 4]) -> usize {
    file.windows(4).rposition(|w| w == kind).unwrap() + 4
}

#[test]
fn bad_counts_and_structures_are_refused_saying_why() {
    let blocks = tone_blocks(4);
    let l = Layout { chunks: std::vec![2, 1, 1], ..Layout::default() };
    let file = m4a(&blocks, &l);
    assert!(mp4::read(&file).is_ok());
    let set = |kind: &[u8; 4], offset: isize, value: u32| {
        let mut bad = file.clone();
        let at = body_of(&bad, kind).checked_add_signed(offset).unwrap();
        bad[at..at + 4].copy_from_slice(&be32(value));
        bad
    };
    let count = Error::Malformed("an MP4 table's count is more than its box holds");
    // Counts past their boxes: stsz, stco, stsc, stts.
    assert_eq!(mp4::read(&set(b"stsz", 8, 0xFFFF_FFFF)).unwrap_err(), count);
    assert_eq!(mp4::read(&set(b"stsz", 8, 5)).unwrap_err(), count);
    assert_eq!(mp4::read(&set(b"stco", 4, 0x4000_0000)).unwrap_err(), count);
    assert_eq!(mp4::read(&set(b"stsc", 4, 0xFFFF_FFFF)).unwrap_err(), count);
    assert_eq!(mp4::read(&set(b"stts", 4, 1 << 29)).unwrap_err(), count);
    // One size for all, a billion of them: more than the file holds.
    let mut huge = set(b"stsz", 4, 300);
    let at = body_of(&huge, b"stsz") + 8;
    huge[at..at + 4].copy_from_slice(&be32(1_000_000_000));
    assert_eq!(mp4::read(&huge).unwrap_err(), Error::Malformed("an MP4 track says more sample data than the file holds"));
    // stsc's runs: not from chunk 1, no samples, another description.
    assert_eq!(mp4::read(&set(b"stsc", 8, 2)).unwrap_err(), Error::Malformed("an stsc whose chunk runs do not start at 1 and rise"));
    assert_eq!(mp4::read(&set(b"stsc", 12, 0)).unwrap_err(), Error::Malformed("an stsc run of chunks with no samples"));
    assert_eq!(mp4::read(&set(b"stsc", 16, 2)).unwrap_err(), Error::Unsupported("an MP4 track with more than one sample description"));
    // Fewer chunks than the samples need: found at the walk, which ends.
    let short = set(b"stco", 4, 2);
    let audio = mp4::read(&short).unwrap();
    let walked: Vec<_> = audio.samples().collect();
    assert_eq!(walked.len(), 4);
    assert_eq!(walked[3], Err(Error::Malformed("an MP4 track has more samples than its chunks hold")));
    // A chunk past the file's end.
    let past = set(b"stco", 8, file.len() as u32 - 10);
    let walked: Vec<_> = mp4::read(&past).unwrap().samples().collect();
    assert_eq!(walked, std::vec![Err(Error::Malformed("an MP4 sample lies past the end of the file (cut short?)"))]);
    // A timescale of 0.
    assert_eq!(mp4::read(&set(b"mdhd", 12, 0)).unwrap_err(), Error::Malformed("an MP4 track's timescale is 0"));
    // A box smaller than its header; one past its parent.
    assert_eq!(mp4::read(&set(b"stts", -8, 4)).unwrap_err(), Error::Malformed("an MP4 box smaller than its header"));
    assert_eq!(mp4::read(&set(b"stts", -8, 0x1000)).unwrap_err(), Error::Malformed("an MP4 box cut short"));
    // Not audio: the handler changed. Not AAC: the entry's type.
    assert_eq!(mp4::read(&set(b"hdlr", 8, u32::from_be_bytes(*b"vide"))).unwrap_err(), Error::Unsupported("an MP4 file with no audio track"));
    assert_eq!(mp4::read(&set(b"mp4a", -4, u32::from_be_bytes(*b"enca"))).unwrap_err(), Error::Unsupported("an encrypted MP4 audio track"));
    // Fragmented: a moof at the top, or mvex in moov.
    let mut moof = file.clone();
    moof.extend(bx(false, b"moof", &[0; 16]));
    assert_eq!(mp4::read(&moof).unwrap_err(), Error::Unsupported("fragmented MP4 not supported"));
    let mvex = set(b"mvhd", -4, u32::from_be_bytes(*b"mvex"));
    assert_eq!(mp4::read(&mvex).unwrap_err(), Error::Unsupported("fragmented MP4 not supported"));
    // A descriptor size of five bytes.
    let long = m4a(&blocks, &Layout { long_sizes: true, ..l.clone() });
    let mut bad = long.clone();
    let at = body_of(&bad, b"esds") + 4 + 1;
    bad[at + 3] |= 0x80;
    assert_eq!(mp4::read(&bad).unwrap_err(), Error::Malformed("a descriptor size longer than four bytes"));
    // No moov at all.
    assert_eq!(mp4::read(&file[..body_of(&file, b"moov") - 8]).unwrap_err(), Error::Malformed("no moov box: not an MP4 file, or one cut short"));
}

#[test]
fn every_cut_and_change_is_refused_or_read_never_a_panic() {
    let blocks = tone_blocks(4);
    let mut stream = Stream::new();
    for l in [
        Layout { chunks: std::vec![2, 1, 1], ..Layout::default() },
        Layout { chunks: std::vec![1, 3], moov_first: true, large: true, co64: true, edit: Some(1024), ..Layout::default() },
        Layout { chunks: std::vec![4], moov_first: true, stz2: Some(16), long_sizes: true, video_first: true, ..Layout::default() },
    ] {
        let file = m4a(&blocks, &l);
        let whole = play(&file).unwrap();
        for cut in 0..file.len() {
            // A file cut inside its samples (moov first) still reads:
            // the walk stops at the first sample past the end.
            if let Ok(out) = play_with(&mut stream, &file[..cut]) {
                assert!(out.len() <= whole.len() && out.len() % 1024 == 0);
            }
        }
        for at in 0..file.len() {
            for change in [0x00u8, 0xFF, 0x80, 0x01, 0x7F] {
                let mut bad = file.clone();
                bad[at] = if change == 0 { 0 } else { bad[at] ^ change };
                if let Ok(audio) = mp4::read(&bad) {
                    for s in audio.samples().flatten() {
                        assert!(s.0 + u64::from(s.1) <= bad.len() as u64);
                    }
                    let _ = play_with(&mut stream, &bad);
                }
            }
        }
    }
}

#[test]
fn made_up_files_are_refused_or_read_never_a_panic() {
    // Random boxes of the types read, nested at random, with random
    // counts: refused, or walked within the file.
    let kinds: [&[u8; 4]; 16] = [b"moov", b"trak", b"mdia", b"hdlr", b"mdhd", b"minf", b"stbl", b"stsd", b"mp4a", b"esds", b"stts", b"stsc", b"stsz", b"stz2", b"stco", b"co64"];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    // Half the time, the box the reader looks for at that depth; an
    // hdlr says `soun` half the time.
    const PATH: [&[u8; 4]; 6] = [b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsd"];
    fn tree(rng: &mut Rng, kinds: &[&[u8; 4]; 16], depth: u32) -> Vec<u8> {
        let mut body = Vec::new();
        for _ in 0..1 + rng.below(4) {
            let kind = if depth < 6 && rng.below(2) == 0 { PATH[depth as usize] } else { kinds[rng.below(16) as usize] };
            let inner = if kind == b"hdlr" && rng.below(2) == 0 {
                [&[0u8; 8][..], b"soun", &[0; 12]].concat()
            } else if depth < 7 && rng.below(2) == 0 {
                tree(rng, kinds, depth + 1)
            } else {
                (0..rng.below(40)).map(|_| if rng.below(3) == 0 { rng.below(256) as u8 } else { rng.below(4) as u8 }).collect()
            };
            body.extend(bx(rng.below(8) == 0, kind, &inner));
        }
        body
    }
    let mut deep = 0;
    for _ in 0..20000 {
        let file = tree(&mut rng, &kinds, 0);
        let read = mp4::read(&file);
        // How many got past the top: a refusal from inside a track.
        deep += usize::from(!matches!(read, Err(Error::Malformed("no moov box: not an MP4 file, or one cut short")) | Err(Error::Unsupported("an MP4 file with no audio track"))));
        if let Ok(audio) = read {
            for s in audio.samples().flatten() {
                assert!(s.0 + u64::from(s.1) <= file.len() as u64);
            }
        }
    }
    assert!(deep > 5000, "only {deep} made-up files reached a track");
}

/// `aac/testdata/tone441.m4a`: tone441.aac's 22 blocks in an MP4 file
/// (moov after mdat, chunks of 5, 5, 5, 3, 3 and 1), for `play` in a
/// boot's audio test. Written if missing; else it must be what is made
/// here now, and must decode to the same samples as tone441.aac.
#[test]
fn the_testdata_m4a_is_made_here_and_plays_as_the_aac_file() {
    let file = m4a(&tone_blocks(22), &Layout::default());
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/tone441.m4a");
    match std::fs::read(path) {
        Ok(kept) => assert!(kept == file, "{path} is not what the tests make (delete it to write it again)"),
        Err(_) => std::fs::write(path, &file).unwrap(),
    }
    assert_eq!(&file[4..8], b"ftyp");
    let adts = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/tone441.aac")).unwrap();
    let mut stream = Stream::new();
    let mut out = Vec::new();
    let mut at = 0;
    while at < adts.len() {
        at += stream.decode(&adts[at..], &mut out).unwrap();
    }
    assert_eq!(play(&file).unwrap(), out);
}
