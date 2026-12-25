//! m4a-1's host tests: MP4 files written here around the test encoder's
//! raw data blocks - chunks in several `stsc` runs, `stco` and `co64`,
//! `stsz` and `stz2`, 64-bit box sizes, `moov` before and after `mdat`,
//! an edit list - read back to the same blocks and the same samples as
//! the ADTS frames; then cut at every byte, changed, and given bad
//! counts: refused or read, never a panic. m4a-2: the edit's length
//! and iTunSMPB trimmed (`Audio::trim`), and `moov` found by its headers
//! and read alone (`locate_moov`, `read_moov`).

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
    /// The movie's timescale in `mvhd` (0: as m4a-1's files, none).
    movie_scale: u32,
    /// The edit's length in the movie's timescale (else the samples'
    /// length less the start, as m4a-1's files).
    edit_length: Option<u32>,
    /// An elst of version 1 (64-bit length and start).
    edit_v1: bool,
    /// An mvhd of version 1 (64-bit times: the timescale at 20).
    mvhd_v1: bool,
    /// An iTunSMPB tag with this text in moov/udta/meta/ilst (m4a-2).
    smpb: Option<&'static str>,
}

impl Default for Layout {
    fn default() -> Layout {
        Layout { chunks: std::vec![5, 5, 5, 3, 3, 1], co64: false, large: false, moov_first: false, stz2: None, fixed: false, edit: None, video_first: false, long_sizes: false, mdat_to_end: false, quicktime: false, movie_scale: 0, edit_length: None, edit_v1: false, mvhd_v1: false, smpb: None }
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
        let length = l.edit_length.unwrap_or_else(|| n * 1024 - start);
        let elst = if l.edit_v1 {
            b(b"elst", &full(1, &cat(&[&be32(1), &u64::from(length).to_be_bytes(), &u64::from(start).to_be_bytes(), &be32(0x0001_0000)])))
        } else {
            b(b"elst", &full(0, &cat(&[&be32(1), &be32(length), &be32(start), &be32(0x0001_0000)])))
        };
        parts.push(b(b"edts", &elst));
    }
    parts.push(mdia);
    b(b"trak", &parts.concat())
}

fn moov(l: &Layout, sizes: &[usize], base: u64) -> Vec<u8> {
    let mut body = if l.mvhd_v1 {
        let mut mvhd = [0u8; 108];
        mvhd[16..20].copy_from_slice(&be32(l.movie_scale));
        bx(l.large, b"mvhd", &full(1, &mvhd))
    } else {
        let mut mvhd = [0u8; 96];
        mvhd[8..12].copy_from_slice(&be32(l.movie_scale));
        bx(l.large, b"mvhd", &full(0, &mvhd))
    };
    if l.video_first {
        body.extend(trak(l, b"vide", sizes, base));
    }
    body.extend(trak(l, b"soun", sizes, base));
    if let Some(text) = l.smpb {
        body.extend(udta_smpb(l.large, text, false));
    }
    bx(l.large, b"moov", &body)
}

/// A `udta` holding iTunes' gapless tag: `meta` a full box (MP4's) or,
/// `quicktime`, a plain one starting with its `hdlr`.
fn udta_smpb(large: bool, text: &str, quicktime: bool) -> Vec<u8> {
    let b = |k: &[u8; 4], body: &[u8]| bx(large, k, body);
    let item = b(b"----", &cat(&[&b(b"mean", &full(0, b"com.apple.iTunes")), &b(b"name", &full(0, b"iTunSMPB")), &b(b"data", &cat(&[&be32(1), &be32(0), text.as_bytes()]))]));
    // Another tag first, to be passed over.
    let title = b(b"\xA9nam", &b(b"data", &cat(&[&be32(1), &be32(0), b"Tone"])));
    let ilst = b(b"ilst", &cat(&[&title, &item]));
    let hdlr = b(b"hdlr", &full(0, &cat(&[&[0; 4], b"mdir", b"appl", &[0; 9]])));
    let meta = if quicktime { b(b"meta", &cat(&[&hdlr, &ilst])) } else { b(b"meta", &full(0, &cat(&[&hdlr, &ilst]))) };
    b(b"udta", &meta)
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
    // A moof at the top, with no mvex in moov (k238-fmp4-1: a
    // fragmented file's has one); an mvex with no trex for the track.
    let mut moof = file.clone();
    moof.extend(bx(false, b"moof", &[0; 16]));
    assert_eq!(mp4::read(&moof).unwrap_err(), Error::Malformed("a moof box before the moov, or in a file whose moov has no mvex"));
    let mvex = set(b"mvhd", -4, u32::from_be_bytes(*b"mvex"));
    assert!(mp4::read(&mvex).is_err());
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

/// m4a-2: decodes as `play` does, trimmed as `Audio::trim` says.
fn play_trimmed(file: &[u8]) -> Result<Vec<i16>, Error> {
    let trim = mp4::read(file)?.trim(44100);
    let all = play(file)?;
    let start = (trim.skip as usize).min(all.len());
    let end = trim.keep.map_or(all.len(), |keep| start.saturating_add(keep as usize).min(all.len()));
    Ok(all[start..end].to_vec())
}

#[test]
fn an_edit_trims_the_delay_and_the_padding_in_the_tracks_timescale() {
    let blocks = tone_blocks(10);
    let all = play(&m4a(&blocks, &Layout { chunks: std::vec![10], ..Layout::default() })).unwrap();
    assert_eq!(all.len(), 10 * 1024);
    // 2112 delay, 7000 kept (the 1080 after them padding): movie and
    // track timescales both 44100, then the movie's 1000 (ms) and 600
    // (QuickTime's), a 64-bit elst too.
    for (scale, length, keep, v1) in [(44100u32, 7000u32, 7000u64, false), (1000, 158, 6968, false), (600, 95, 6983, true), (44100, 7000, 7000, true)] {
        let l = Layout { chunks: std::vec![10], edit: Some(2112), movie_scale: scale, edit_length: Some(length), edit_v1: v1, ..Layout::default() };
        let file = m4a(&blocks, &l);
        let audio = mp4::read(&file).unwrap();
        assert_eq!((audio.skip, audio.edited, audio.keep, audio.movie_timescale), (2112, true, Some(keep), scale), "scale {scale}");
        // 158 ms at 44.1 kHz is 6967.8: rounded to 6968, as ffmpeg's
        // av_rescale; 95/600 s is 6982.5: halves away from 0, 6983.
        assert_eq!(audio.trim(44100), mp4::Trim { skip: 2112, keep: Some(keep) });
        let played = play_trimmed(&file).unwrap();
        assert_eq!(played.len() as u64, keep);
        assert_eq!(&played[..], &all[2112..2112 + keep as usize]);
    }
    // mvhd of version 1: its timescale is further on.
    let l = Layout { chunks: std::vec![10], edit: Some(2112), movie_scale: 1000, edit_length: Some(158), mvhd_v1: true, ..Layout::default() };
    let file = m4a(&blocks, &l);
    assert_eq!(mp4::read(&file).unwrap().trim(44100), mp4::Trim { skip: 2112, keep: Some(6968) });
    // The track at 44100, played at 22050 (made up: the rate given is
    // what the frames are counted in): halved, rounded.
    let l = Layout { chunks: std::vec![10], edit: Some(2113), movie_scale: 44100, edit_length: Some(7001), ..Layout::default() };
    let file = m4a(&blocks, &l);
    let audio = mp4::read(&file).unwrap();
    assert_eq!(audio.trim(22050), mp4::Trim { skip: 1057, keep: Some(3501) });
    // No movie timescale (m4a-1's files), or an edit of length 0: the
    // delay only, the end untrimmed.
    for (scale, length) in [(0, 7000), (44100, 0)] {
        let l = Layout { chunks: std::vec![10], edit: Some(2112), movie_scale: scale, edit_length: Some(length), ..Layout::default() };
        let file = m4a(&blocks, &l);
        let audio = mp4::read(&file).unwrap();
        assert_eq!(audio.trim(44100), mp4::Trim { skip: 2112, keep: None }, "{scale} {length}");
    }
    // A length past the samples: as many as there are play, no more.
    let l = Layout { chunks: std::vec![10], edit: Some(2112), movie_scale: 44100, edit_length: Some(u32::MAX), ..Layout::default() };
    let file = m4a(&blocks, &l);
    assert_eq!(play_trimmed(&file).unwrap(), &all[2112..]);
    // A start at or past the whole track would leave nothing: not
    // believed, everything plays. A huge timescale ratio: no overflow.
    let l = Layout { chunks: std::vec![10], edit: Some(10 * 1024), movie_scale: 44100, edit_length: Some(10), ..Layout::default() };
    assert_eq!(mp4::read(&m4a(&blocks, &l)).unwrap().trim(44100), mp4::Trim { skip: 0, keep: None });
    let l = Layout { chunks: std::vec![10], edit: Some(1), movie_scale: 1, edit_length: Some(u32::MAX), ..Layout::default() };
    let file = m4a(&blocks, &l);
    let audio = mp4::read(&file).unwrap();
    assert_eq!(audio.keep, Some(u64::from(u32::MAX) * 44100));
    // 4294967295 / 44100 is 97391.55: 97392.
    assert_eq!(audio.trim(u32::MAX).skip, 97392);
    assert_eq!(mp4::rescale(u64::MAX, u64::MAX, 1), u64::MAX);
    assert_eq!(mp4::rescale(5, 1, 2), 3);
    assert_eq!(mp4::rescale(5, 1, 0), 0);
    // A length that rounds to no frame: the end left untrimmed.
    let l = Layout { chunks: std::vec![10], edit: Some(1024), movie_scale: u32::MAX, edit_length: Some(1), ..Layout::default() };
    let file = m4a(&blocks, &l);
    let audio = mp4::read(&file).unwrap();
    assert_eq!((audio.keep, audio.trim(44100)), (Some(0), mp4::Trim { skip: 1024, keep: None }));
}

#[test]
fn itunsmpb_trims_when_there_is_no_edit_list_and_the_edit_list_comes_first() {
    let blocks = tone_blocks(10);
    let all = play(&m4a(&blocks, &Layout { chunks: std::vec![10], ..Layout::default() })).unwrap();
    let text = " 00000000 00000840 000001CA 0000000000001B58 00000000 00000000\0";
    let l = Layout { chunks: std::vec![10], smpb: Some(text), ..Layout::default() };
    let file = m4a(&blocks, &l);
    let audio = mp4::read(&file).unwrap();
    assert_eq!(audio.gapless, Some(mp4::Gapless { delay: 0x840, padding: 0x1CA, length: 7000 }));
    assert_eq!(audio.trim(44100), mp4::Trim { skip: 2112, keep: Some(7000) });
    assert_eq!(play_trimmed(&file).unwrap(), &all[2112..2112 + 7000]);
    // An edit list too: it says what plays (as ffmpeg).
    let l = Layout { chunks: std::vec![10], smpb: Some(text), edit: Some(1024), movie_scale: 44100, edit_length: Some(5000), ..Layout::default() };
    assert_eq!(mp4::read(&m4a(&blocks, &l)).unwrap().trim(44100), mp4::Trim { skip: 1024, keep: Some(5000) });
    // Odd texts: not used, and never a refusal.
    for odd in ["", " 0 840", " 0 840 1CA", " 00000000 0000G840 000001CA 0000000000001B58", " 00000000 00004000 000001CA 0000000000001B58", " 0 840 1CA 11111111111111111", "\u{FF}"] {
        let l = Layout { chunks: std::vec![10], smpb: Some(odd), ..Layout::default() };
        let file = m4a(&blocks, &l);
        let audio = mp4::read(&file).unwrap();
        assert_eq!((audio.gapless, audio.trim(44100)), (None, mp4::Trim { skip: 0, keep: None }), "{odd:?}");
    }
    assert_eq!(mp4::smpb(b"\xFF\xFE"), None);
    // A length of 0: the delay only.
    assert_eq!(mp4::smpb(b" 0 840 1CA 0").map(|g| (g.delay, g.length)), Some((0x840, 0)));
    // QuickTime's plain `meta`, in the track's udta.
    let mut file = m4a(&blocks, &Layout { chunks: std::vec![10], ..Layout::default() });
    let trak_at = body_of(&file, b"trak") - 8;
    let udta = udta_smpb(false, text, true);
    let trak_size = u32::from_be_bytes(file[trak_at..trak_at + 4].try_into().unwrap());
    let moov_at = body_of(&file, b"moov") - 8;
    let moov_size = u32::from_be_bytes(file[moov_at..moov_at + 4].try_into().unwrap());
    let trak_end = trak_at + trak_size as usize;
    file.splice(trak_end..trak_end, udta.iter().copied());
    file[trak_at..trak_at + 4].copy_from_slice(&be32(trak_size + udta.len() as u32));
    file[moov_at..moov_at + 4].copy_from_slice(&be32(moov_size + udta.len() as u32));
    assert_eq!(mp4::read(&file).unwrap().trim(44100), mp4::Trim { skip: 2112, keep: Some(7000) });
}

/// The top level walked as `play` walks a file it does not hold:
/// headers only, then `moov` alone.
fn moov_only(file: &[u8]) -> Result<(u64, u64), Error> {
    mp4::locate_moov(file.len() as u64, |at, buffer| {
        let from = file.get(at as usize..)?;
        let n = from.len().min(buffer.len());
        buffer[..n].copy_from_slice(&from[..n]);
        Some(n)
    })
}

#[test]
fn moov_read_alone_gives_the_samples_at_their_places_in_the_file() {
    let blocks = tone_blocks(22);
    let layouts = [
        Layout::default(),
        Layout { moov_first: true, ..Layout::default() },
        Layout { large: true, co64: true, ..Layout::default() },
        Layout { moov_first: true, mdat_to_end: true, stz2: Some(16), ..Layout::default() },
        Layout { edit: Some(2112), movie_scale: 44100, edit_length: Some(20000), smpb: Some(" 0 840 1CA 4E20"), ..Layout::default() },
    ];
    for (i, l) in layouts.iter().enumerate() {
        let file = m4a(&blocks, l);
        let whole = mp4::read(&file).unwrap();
        let (at, length) = moov_only(&file).unwrap();
        let moov = &file[at as usize..(at + length) as usize];
        let alone = mp4::read_moov(moov, file.len() as u64).unwrap();
        assert_eq!(alone.length(), file.len() as u64);
        let a: Vec<_> = whole.samples().collect();
        let b: Vec<_> = alone.samples().collect();
        assert_eq!(a, b, "layout {i}");
        assert_eq!(whole.trim(44100), alone.trim(44100), "layout {i}");
        // Read from the file where they are: the same blocks.
        let read: Vec<Vec<u8>> = b.iter().map(|s| { let (o, n) = s.unwrap(); assert!(alone.bytes((o, n)).is_empty()); file[o as usize..o as usize + n as usize].to_vec() }).collect();
        assert_eq!(read, blocks, "layout {i}");
    }
    // A file shorter than its samples say: the walk ends at the first
    // past the end, as with the whole file.
    let file = m4a(&blocks, &Layout { moov_first: true, ..Layout::default() });
    let (at, length) = moov_only(&file).unwrap();
    let alone = mp4::read_moov(&file[at as usize..(at + length) as usize], file.len() as u64 - 100).unwrap();
    assert!(alone.samples().last().unwrap().is_err());
    // Refusals: a moof first, no moov, moov cut, a read failing, too
    // many boxes before moov, a box smaller than its header.
    let file = m4a(&blocks, &Layout::default());
    let mut moof = bx(false, b"moof", &[0; 8]);
    moof.extend_from_slice(&file);
    assert_eq!(moov_only(&moof).unwrap_err(), Error::Malformed("a moof box before the moov, or in a file whose moov has no mvex"));
    let moov_at = body_of(&file, b"moov") - 8;
    assert_eq!(moov_only(&file[..moov_at]).unwrap_err(), Error::Malformed("no moov box: not an MP4 file, or one cut short"));
    assert_eq!(moov_only(&file[..moov_at + 20]).unwrap_err(), Error::Malformed("an MP4 box cut short"));
    assert_eq!(mp4::locate_moov(file.len() as u64, |_, _| None).unwrap_err(), mp4::UNREADABLE);
    let mut many: Vec<u8> = (0..mp4::TOP_MOST).flat_map(|_| bx(false, b"free", &[])).collect();
    many.extend_from_slice(&file);
    assert_eq!(moov_only(&many).unwrap_err(), Error::Unsupported("more boxes at an MP4 file's top level than are looked through for moov"));
    let mut small = file.clone();
    small[..4].copy_from_slice(&be32(3));
    assert_eq!(moov_only(&small).unwrap_err(), Error::Malformed("an MP4 box smaller than its header"));
    // Every cut and change: refused, or moov found inside the file.
    for l in [Layout::default(), Layout { large: true, moov_first: true, ..Layout::default() }] {
        let file = m4a(&blocks, &l);
        for cut in 0..file.len() {
            if let Ok((at, length)) = moov_only(&file[..cut]) {
                assert!(at + length <= cut as u64);
            }
        }
        for at in 0..file.len() {
            for change in [0xFFu8, 0x80, 0x01] {
                let mut bad = file.clone();
                bad[at] ^= change;
                if let Ok((start, length)) = moov_only(&bad) {
                    assert!(start + length <= bad.len() as u64);
                    if let Ok(audio) = mp4::read_moov(&bad[start as usize..(start + length) as usize], bad.len() as u64) {
                        for s in audio.samples().flatten() {
                            assert!(s.0 + u64::from(s.1) <= bad.len() as u64);
                        }
                        let _ = audio.trim(44100);
                    }
                }
            }
        }
    }
}

#[test]
fn odd_edit_and_timescale_values_never_panic() {
    let blocks = tone_blocks(2);
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let pick = |rng: &mut Rng| match rng.below(4) { 0 => 0, 1 => u32::MAX, 2 => 1, _ => rng.below(u32::MAX as u64) as u32 };
    for _ in 0..3000 {
        let l = Layout { chunks: std::vec![2], edit: Some(pick(&mut rng) & 0x7FFF_FFFF), movie_scale: pick(&mut rng), edit_length: Some(pick(&mut rng)), edit_v1: rng.below(2) == 0, ..Layout::default() };
        let file = m4a(&blocks, &l);
        if let Ok(audio) = mp4::read(&file) {
            for rate in [1, 8000, 44100, 96000, u32::MAX] {
                let t = audio.trim(rate);
                let whole = mp4::rescale(audio.stts_duration, u64::from(rate), u64::from(audio.timescale));
                assert!(whole == 0 || t.skip < whole);
                assert_ne!(t.keep, Some(0));
            }
            let _ = play_trimmed(&file);
        }
    }
}

/// `aac/testdata/tone441-gapless.m4a` (m4a-2): the same 22 blocks, moov
/// first, one plain edit (2112 skipped, 20000 kept: the 416 after them
/// padding) - for a boot's audio test to see both ends trimmed: `play`
/// says 454 ms where tone441.m4a says 511. Written if missing, else it
/// must be what is made here.
#[test]
fn the_gapless_testdata_m4a_is_made_here_and_trims_both_ends() {
    let l = Layout { moov_first: true, edit: Some(2112), movie_scale: 44100, edit_length: Some(20000), ..Layout::default() };
    let file = m4a(&tone_blocks(22), &l);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/tone441-gapless.m4a");
    match std::fs::read(path) {
        Ok(kept) => assert!(kept == file, "{path} is not what the tests make (delete it to write it again)"),
        Err(_) => std::fs::write(path, &file).unwrap(),
    }
    let all = play(&file).unwrap();
    assert_eq!(play_trimmed(&file).unwrap(), &all[2112..22112]);
    // play's line: (20000 * 1000 + 22050) / 44100 ms.
    assert_eq!((20000u64 * 1000 + 22050) / 44100, 454);
}

/// How a fragmented test file is laid out (k238-fmp4-1).
#[derive(Clone)]
struct Fragments {
    /// Samples in each fragment, in order; each fragment's in two runs
    /// if `split` (the second without a data offset: it follows on).
    groups: Vec<usize>,
    split: bool,
    /// The data counted from an absolute base_data_offset in `tfhd`,
    /// else from the moof (default-base-is-moof).
    absolute: bool,
    /// Another track's `traf` first in each fragment (its data first in
    /// the mdat, its base given), to be passed over.
    other_first: bool,
    /// Every sample's size from `tfhd`'s default, none in the runs
    /// (the samples must all be one size).
    default_size: bool,
    /// Runs with the first sample's flags, and per sample a duration
    /// and flags before and a composition offset after the size, as
    /// some writers make them.
    rich: bool,
}

impl Default for Fragments {
    fn default() -> Fragments {
        Fragments { groups: std::vec![7, 7, 8], split: false, absolute: false, other_first: false, default_size: false, rich: false }
    }
}

const TRACK: u32 = 1;

/// A fragmented `.m4a` around `samples`: ftyp, a moov whose track has
/// no samples and whose mvex has its trex, then a moof and mdat per
/// group.
fn fmp4(samples: &[Vec<u8>], f: &Fragments) -> Vec<u8> {
    assert_eq!(f.groups.iter().sum::<usize>(), samples.len());
    let l = Layout { chunks: std::vec![], ..Layout::default() };
    let ftyp = bx(false, b"ftyp", &cat(&[b"iso6", &be32(0), b"iso6dashM4A "]));
    let mut track = trak(&l, b"soun", &[], 0);
    let tkhd = body_of(&track, b"tkhd");
    track[tkhd + 12..tkhd + 16].copy_from_slice(&be32(TRACK));
    let trex = bx(false, b"trex", &full(0, &cat(&[&be32(TRACK), &be32(1), &be32(1024), &be32(0), &be32(0)])));
    let mut mvhd = [0u8; 96];
    mvhd[8..12].copy_from_slice(&be32(44100));
    let moov = bx(false, b"moov", &cat(&[&bx(false, b"mvhd", &full(0, &mvhd)), &track, &bx(false, b"mvex", &trex)]));
    let mut file = cat(&[&ftyp, &moov]);
    let mut first = 0;
    for (sequence, &n) in f.groups.iter().enumerate() {
        let group = &samples[first..first + n];
        first += n;
        let other = [0x55u8; 12];
        // The moof's length does not depend on the offsets in it.
        let make = |start: u64, moof_length: u64| {
            let data_at = moof_length + 8 + if f.other_first { other.len() as u64 } else { 0 };
            let base = if f.absolute { start } else { 0 };
            let trun = |part: &[Vec<u8>], offset: Option<u64>| {
                let mut flags = if f.default_size { 0 } else { 0x200 };
                if offset.is_some() {
                    flags |= 0x01;
                }
                if f.rich {
                    flags |= 0x04 | 0x100 | 0x400 | 0x800;
                }
                let mut body = cat(&[&be32(flags), &be32(part.len() as u32)]);
                if let Some(o) = offset {
                    body.extend_from_slice(&be32(o as u32));
                }
                if f.rich {
                    body.extend_from_slice(&be32(0x0200_0000));
                }
                for s in part {
                    if f.rich {
                        body.extend_from_slice(&be32(1024));
                    }
                    if !f.default_size {
                        body.extend_from_slice(&be32(s.len() as u32));
                    }
                    if f.rich {
                        body.extend_from_slice(&be32(0x0101_0000));
                        body.extend_from_slice(&be32(0));
                    }
                }
                bx(false, b"trun", &body)
            };
            let runs = if f.split {
                let half = group.len() / 2;
                cat(&[&trun(&group[..half], Some(data_at)), &trun(&group[half..], None)])
            } else {
                trun(group, Some(data_at))
            };
            let mut flags = if f.absolute { 0x01 } else { 0x02_0000 };
            let mut tfhd = cat(&[&be32(TRACK)]);
            if f.absolute {
                tfhd.extend_from_slice(&base.to_be_bytes());
            }
            if f.default_size {
                flags |= 0x10;
                tfhd.extend_from_slice(&be32(group[0].len() as u32));
            }
            let tfhd = bx(false, b"tfhd", &cat(&[&be32(flags), &tfhd]));
            let mut body = bx(false, b"mfhd", &full(0, &be32(sequence as u32 + 1)));
            if f.other_first {
                let their_trun = bx(false, b"trun", &cat(&[&be32(0x201), &be32(1), &be32(0), &be32(other.len() as u32)]));
                let their_tfhd = bx(false, b"tfhd", &cat(&[&be32(0x01), &be32(TRACK + 1), &(start + moof_length + 8).to_be_bytes()]));
                body.extend(bx(false, b"traf", &cat(&[&their_tfhd, &their_trun])));
            }
            body.extend(bx(false, b"traf", &cat(&[&tfhd, &runs])));
            bx(false, b"moof", &body)
        };
        let start = file.len() as u64;
        let length = make(start, 0).len() as u64;
        let moof = make(start, length);
        assert_eq!(moof.len() as u64, length);
        let data = if f.other_first { cat(&[&other, &group.concat()]) } else { group.concat() };
        file.extend(moof);
        file.extend(bx(false, b"mdat", &data));
    }
    file
}

/// A file read as `play` reads one: by headers, `moov` alone, then the
/// fragments one `moof` at a time.
fn reader(file: &[u8]) -> impl FnMut(u64, &mut [u8]) -> Option<usize> + '_ {
    move |at, buffer| {
        let from = file.get(at as usize..)?;
        let n = from.len().min(buffer.len());
        buffer[..n].copy_from_slice(&from[..n]);
        Some(n)
    }
}

/// Every sample's place, the moov's tables' first, then each fragment's.
fn fragment_samples(file: &[u8]) -> Result<Vec<(u64, u32)>, Error> {
    let (at, length) = mp4::locate_moov(file.len() as u64, reader(file))?;
    let audio = mp4::read_moov(&file[at as usize..(at + length) as usize], file.len() as u64)?;
    let mut all: Vec<(u64, u32)> = audio.samples().collect::<Result<_, _>>()?;
    let mut from = at + length;
    while let Some((start, body, size)) = mp4::locate_moof(file.len() as u64, from, reader(file))? {
        assert!(start < body && body + size <= file.len() as u64);
        for sample in audio.fragment(&file[body as usize..(body + size) as usize], start)? {
            all.push(sample?);
        }
        from = body + size;
    }
    Ok(all)
}

#[test]
fn a_fragmented_file_gives_its_fragments_samples_in_order() {
    let blocks = tone_blocks(22);
    let plain = play(&m4a(&blocks, &Layout::default())).unwrap();
    let layouts = [
        Fragments::default(),
        Fragments { split: true, ..Fragments::default() },
        Fragments { absolute: true, ..Fragments::default() },
        Fragments { other_first: true, split: true, ..Fragments::default() },
        Fragments { groups: std::vec![22], absolute: true, other_first: true, ..Fragments::default() },
        Fragments { groups: std::vec![1; 22], ..Fragments::default() },
        Fragments { rich: true, split: true, ..Fragments::default() },
    ];
    for (i, f) in layouts.iter().enumerate() {
        let file = fmp4(&blocks, f);
        let whole = mp4::read(&file).unwrap_or_else(|e| panic!("layout {i}: {e:?}"));
        assert_eq!(whole.fragmented, Some(mp4::Track { id: TRACK, description: 1, duration: 1024, size: 0 }), "layout {i}");
        assert_eq!(whole.samples().count(), 0, "layout {i}: none in moov's tables");
        let places = fragment_samples(&file).unwrap_or_else(|e| panic!("layout {i}: {e:?}"));
        let read: Vec<Vec<u8>> = places.iter().map(|&(o, n)| file[o as usize..o as usize + n as usize].to_vec()).collect();
        assert_eq!(read, blocks, "layout {i}");
        // Decoded: what the same blocks unfragmented decode to.
        let c = config::read(whole.specific).unwrap();
        let mut stream = Stream::new();
        let mut out = Vec::new();
        for (o, n) in places {
            stream.decode_raw(&c, &file[o as usize..o as usize + n as usize], &mut out).unwrap();
        }
        assert!(out == plain, "layout {i}");
    }
    // Every sample one size, from tfhd's default.
    let same: Vec<Vec<u8>> = (0..12u8).map(|i| std::vec![i; 40]).collect();
    for rich in [false, true] {
        let file = fmp4(&same, &Fragments { groups: std::vec![5, 7], default_size: true, split: true, rich, ..Fragments::default() });
        let read: Vec<Vec<u8>> = fragment_samples(&file).unwrap().iter().map(|&(o, n)| file[o as usize..o as usize + n as usize].to_vec()).collect();
        assert_eq!(read, same);
    }
}

#[test]
fn a_fragmented_files_bad_structures_are_refused_saying_why() {
    let blocks = tone_blocks(6);
    let f = Fragments { groups: std::vec![3, 3], ..Fragments::default() };
    let file = fmp4(&blocks, &f);
    let moof_at = file.windows(4).position(|w| w == b"moof").unwrap() - 4;
    let moov_at = body_of(&file, b"moov") - 8;
    // A moof before the moov.
    let mut early = file[..moov_at].to_vec();
    early.extend_from_slice(&file[moof_at..]);
    early.extend_from_slice(&file[moov_at..moof_at]);
    let stray = Error::Malformed("a moof box before the moov, or in a file whose moov has no mvex");
    assert_eq!(mp4::read(&early).unwrap_err(), stray);
    assert_eq!(moov_only(&early).unwrap_err(), stray);
    // A moof in a file whose moov has no mvex.
    let mut plain = m4a(&blocks, &Layout { chunks: std::vec![6], ..Layout::default() });
    plain.extend(bx(false, b"moof", &[0; 16]));
    assert_eq!(mp4::read(&plain).unwrap_err(), stray);
    // No trex for the track; a track id of 0.
    let first = |bad: &[u8]| {
        let (at, length) = moov_only(bad)?;
        let audio = mp4::read_moov(&bad[at as usize..(at + length) as usize], bad.len() as u64)?;
        let (start, body, size) = mp4::locate_moof(bad.len() as u64, at + length, reader(bad))?.unwrap();
        audio.fragment(&bad[body as usize..(body + size) as usize], start)?.collect::<Result<Vec<_>, _>>()
    };
    let set = |kind: &[u8; 4], offset: usize, value: u32| {
        let mut bad = file.clone();
        let at = file.windows(4).position(|w| w == kind).unwrap() + 4 + offset;
        bad[at..at + 4].copy_from_slice(&be32(value));
        bad
    };
    assert_eq!(mp4::read(&set(b"trex", 4, TRACK + 1)).unwrap_err(), Error::Malformed("a fragmented MP4 track with no trex"));
    assert_eq!(mp4::read(&set(b"tkhd", 12, 0)).unwrap_err(), Error::Malformed("an MP4 track whose id is 0"));
    // A fragment of another track only: no samples.
    assert_eq!(first(&set(b"tfhd", 4, TRACK + 1)).unwrap(), std::vec![]);
    // A second sample description.
    assert_eq!(first(&set(b"trex", 8, 2)).unwrap_err(), Error::Unsupported("an MP4 track with more than one sample description"));
    // A run's count more than its table; a data offset before the file.
    assert_eq!(first(&set(b"trun", 4, 4)).unwrap_err(), Error::Malformed("an MP4 table's count is more than its box holds"));
    let before = set(b"trun", 8, (-(moof_at as i32) - 1) as u32);
    assert_eq!(first(&before).unwrap_err(), Error::Malformed("a track run's data offset before the file's start"));
    // Past the file's end.
    let past = set(b"trun", 8, file.len() as u32);
    let cut = Error::Malformed("an MP4 sample lies past the end of the file (cut short?)");
    assert_eq!(first(&past).unwrap_err(), cut);
    // The error given once, then the walk ends.
    let (at, length) = moov_only(&past).unwrap();
    let audio = mp4::read_moov(&past[at as usize..(at + length) as usize], past.len() as u64).unwrap();
    let (start, body, size) = mp4::locate_moof(past.len() as u64, at + length, reader(&past)).unwrap().unwrap();
    let walked: Vec<_> = audio.fragment(&past[body as usize..(body + size) as usize], start).unwrap().collect();
    assert_eq!(walked, std::vec![Err(cut)]);
    // A run with no sizes and no default size; or a count too big for
    // the file at the default size.
    let no_size = set(b"trun", 0, 0x01);
    assert_eq!(first(&no_size).unwrap_err(), Error::Malformed("a track run whose samples have no size"));
    let mut huge = fmp4(&[std::vec![1; 10], std::vec![2; 10]], &Fragments { groups: std::vec![2], default_size: true, ..Fragments::default() });
    let at = huge.windows(4).position(|w| w == b"trun").unwrap() + 8;
    huge[at..at + 4].copy_from_slice(&be32(u32::MAX));
    assert_eq!(first(&huge).unwrap_err(), Error::Malformed("an MP4 track says more sample data than the file holds"));
    // duration-is-empty: no samples.
    assert_eq!(first(&set(b"tfhd", 0, 0x03_0000)).unwrap(), std::vec![]);
    // The second traf of a fragment, with no base of its own: refused.
    let two = fmp4(&blocks, &Fragments { groups: std::vec![6], other_first: true, ..Fragments::default() });
    let mut ours = two.clone();
    let at = two.windows(4).rposition(|w| w == b"tfhd").unwrap() + 4;
    ours[at..at + 4].copy_from_slice(&be32(0));
    assert_eq!(first(&ours).unwrap_err(), Error::Unsupported("a track fragment whose data follows another track's"));
}

#[test]
fn a_fragmented_file_cut_or_changed_anywhere_never_panics() {
    let blocks = tone_blocks(4);
    for f in [Fragments { groups: std::vec![2, 2], split: true, ..Fragments::default() }, Fragments { groups: std::vec![4], absolute: true, other_first: true, ..Fragments::default() }] {
        let file = fmp4(&blocks, &f);
        for cut in 0..file.len() {
            if let Ok(all) = fragment_samples(&file[..cut]) {
                assert!(all.iter().all(|&(o, n)| o + u64::from(n) <= cut as u64));
            }
        }
        for at in 0..file.len() {
            for change in [0xFFu8, 0x80, 0x01] {
                let mut bad = file.clone();
                bad[at] ^= change;
                if let Ok(all) = fragment_samples(&bad) {
                    assert!(all.iter().all(|&(o, n)| o + u64::from(n) <= bad.len() as u64));
                }
                if let Ok(audio) = mp4::read(&bad) {
                    let _ = audio.trim(44100);
                }
            }
        }
    }
}

/// `aac/testdata/tone441-fragmented.m4a` (k238-fmp4-1): tone441.m4a's
/// 22 blocks as a fragmented file - three fragments, the second's two
/// runs - for a boot's audio test: `play` says 511 ms, as tone441.m4a.
/// Written if missing, else it must be what is made here.
#[test]
fn the_fragmented_testdata_m4a_is_made_here() {
    let file = fmp4(&tone_blocks(22), &Fragments { split: true, ..Fragments::default() });
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/tone441-fragmented.m4a");
    match std::fs::read(path) {
        Ok(kept) => assert!(kept == file, "{path} is not what the tests make (delete it to write it again)"),
        Err(_) => std::fs::write(path, &file).unwrap(),
    }
    assert_eq!(fragment_samples(&file).unwrap().len(), 22);
}
