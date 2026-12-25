//! The AVI reader on files made here: a good one, and every rule broken.

use super::*;
use alloc::vec::Vec;

const JPEG: &[u8] = include_bytes!("../../testdata/base444.jpg");

fn chunk(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::from(&name[..]);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn list(kind: &[u8; 4], parts: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::from(&kind[..]);
    for part in parts {
        body.extend_from_slice(part);
    }
    chunk(b"LIST", &body)
}

fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

/// A stream header: kind, handler, scale and rate, length.
fn strh(kind: &[u8; 4], handler: &[u8; 4], scale: u32, rate: u32, length: u32) -> Vec<u8> {
    let mut h = Vec::new();
    h.extend_from_slice(kind);
    h.extend_from_slice(handler);
    h.extend_from_slice(&[0; 12]); // flags, priority, language, initial frames
    h.extend_from_slice(&le32(scale));
    h.extend_from_slice(&le32(rate));
    h.extend_from_slice(&le32(0)); // start
    h.extend_from_slice(&le32(length));
    h.extend_from_slice(&[0; 20]);
    chunk(b"strh", &h)
}

fn bitmap(width: i32, height: i32, compression: &[u8; 4]) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(&le32(40));
    f.extend_from_slice(&width.to_le_bytes());
    f.extend_from_slice(&height.to_le_bytes());
    f.extend_from_slice(&[1, 0, 24, 0]);
    f.extend_from_slice(compression);
    f.extend_from_slice(&[0; 20]);
    chunk(b"strf", &f)
}

fn wave(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let align = channels * (bits / 8);
    let mut f = Vec::new();
    f.extend_from_slice(&tag.to_le_bytes());
    f.extend_from_slice(&channels.to_le_bytes());
    f.extend_from_slice(&le32(rate));
    f.extend_from_slice(&le32(rate * u32::from(align)));
    f.extend_from_slice(&align.to_le_bytes());
    f.extend_from_slice(&bits.to_le_bytes());
    chunk(b"strf", &f)
}

struct Film {
    video: Vec<u8>,
    sound: Option<Vec<u8>>,
    frames: usize,
    index: bool,
    rec: bool,
}

impl Default for Film {
    fn default() -> Self {
        Film {
            video: [strh(b"vids", b"MJPG", 1, 25, 3), bitmap(8, 8, b"MJPG")].concat(),
            sound: Some([strh(b"auds", b"\0\0\0\0", 1, 8000, 0), wave(1, 1, 8000, 16)].concat()),
            frames: 3,
            index: true,
            rec: false,
        }
    }
}

impl Film {
    fn bytes(&self) -> Vec<u8> {
        let mut streams = Vec::from([list(b"strl", &[self.video.clone()])]);
        if let Some(sound) = &self.sound {
            streams.push(list(b"strl", &[sound.clone()]));
        }
        let mut hdrl = Vec::from([chunk(b"avih", &[0; 56])]);
        hdrl.extend(streams);
        let hdrl = list(b"hdrl", &hdrl);
        let mut data = Vec::new();
        let mut entries = Vec::new();
        let mut at = 4u32; // from movi's name
        for n in 0..self.frames {
            let mut pieces = Vec::from([chunk(b"00dc", JPEG)]);
            if self.sound.is_some() {
                pieces.push(chunk(b"01wb", &[n as u8; 640]));
            }
            pieces.insert(0, chunk(b"JUNK", &[0; 3]));
            // Inside a `rec ` list, the pieces start after its 12 bytes.
            if self.rec {
                at += 12;
            }
            for piece in &pieces {
                if &piece[0..4] != b"JUNK" {
                    let mut e = Vec::from(&piece[0..4]);
                    e.extend_from_slice(&le32(0x10));
                    e.extend_from_slice(&le32(at));
                    e.extend_from_slice(&piece[4..8]);
                    entries.push(e);
                }
                at += piece.len() as u32;
            }
            if self.rec {
                data.push(list(b"rec ", &pieces));
            } else {
                data.extend(pieces);
            }
        }
        let movi = list(b"movi", &data);
        let mut parts = Vec::from([hdrl, movi]);
        if self.index {
            parts.push(chunk(b"idx1", &entries.concat()));
        }
        let mut body = Vec::from(&b"AVI "[..]);
        for p in parts {
            body.extend(p);
        }
        chunk(b"RIFF", &body)
    }
}

fn all_chunks(avi: &Avi, mut file: &[u8]) -> Result<Vec<(What, Vec<u8>)>, Error> {
    let mut chunks = Chunks::new(avi);
    let mut out = Vec::new();
    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.next(avi, &mut file)? {
        read_chunk(&mut file, &chunk, &mut bytes)?;
        out.push((chunk.what, bytes.clone()));
    }
    Ok(out)
}

#[test]
fn a_film_is_read_and_its_frames_decode() {
    let file = Film::default().bytes();
    let avi = open(&mut &file[..]).unwrap();
    assert_eq!(avi.video, Video { stream: 0, width: 8, height: 8, frame_ns: 40_000_000, frames: 3 });
    assert_eq!(avi.sound, Some(Sound { stream: 1, rate: 8000, channels: 1, bits: 16 }));
    let chunks = all_chunks(&avi, &file).unwrap();
    assert_eq!(chunks.len(), 6, "three frames and three sounds; JUNK passed over");
    for (n, pair) in chunks.chunks(2).enumerate() {
        assert_eq!(pair[0], (What::Frame, JPEG.to_vec()));
        assert_eq!(pair[1], (What::Sound, alloc::vec![n as u8; 640]));
        let picture = crate::jpeg::decode(&pair[0].1, crate::Limits::default()).unwrap();
        assert!(picture.width > 0 && picture.height > 0);
    }
}

#[test]
fn rec_lists_are_gone_into_and_the_index_finds_each_frame() {
    for rec in [false, true] {
        let file = Film { rec, ..Film::default() }.bytes();
        let avi = open(&mut &file[..]).unwrap();
        assert_eq!(all_chunks(&avi, &file).unwrap().len(), 6, "rec {rec}");
        let mut source = &file[..];
        for frame in 0..3 {
            let at = frame_at(&avi, &mut source, frame).unwrap().expect("in the index");
            assert_eq!(&file[at as usize..at as usize + 4], b"00dc", "rec {rec}");
            let mut chunks = Chunks::from(&avi, at);
            assert_eq!(chunks.next(&avi, &mut source).unwrap().map(|c| c.what), Some(What::Frame));
        }
        assert_eq!(frame_at(&avi, &mut source, 3).unwrap(), None);
    }
}

#[test]
fn silent_films_and_files_without_an_index_play() {
    let file = Film { sound: None, index: false, ..Film::default() }.bytes();
    let avi = open(&mut &file[..]).unwrap();
    assert_eq!((avi.sound, avi.index), (None, None));
    assert_eq!(all_chunks(&avi, &file).unwrap().len(), 3);
    assert_eq!(frame_at(&avi, &mut &file[..], 0).unwrap(), None);
}

#[test]
fn a_file_cut_short_plays_as_far_as_it_goes() {
    let file = Film { index: false, ..Film::default() }.bytes();
    // Cut inside the last frame: two whole frames and their sounds, and
    // the third's JUNK.
    let cut = &file[..file.len() - 700];
    let avi = open(&mut &cut[..]).unwrap();
    let chunks = all_chunks(&avi, cut).unwrap();
    assert!(chunks.len() >= 4 && chunks.len() < 6, "{}", chunks.len());
    // Cut inside the headers: no film.
    assert!(open(&mut &file[..60]).is_err());
}

#[test]
fn every_limit_is_kept() {
    let refused = |film: Film| open(&mut &film.bytes()[..]);
    let video = |scale, rate, w, h, c: &[u8; 4]| [strh(b"vids", c, scale, rate, 1), bitmap(w, h, c)].concat();
    // 4K is taken; a pixel more a side is not.
    assert!(refused(Film { video: video(1, 25, 3840, 2160, b"MJPG"), ..Film::default() }).is_ok());
    assert!(refused(Film { video: video(1, 25, -3840, -2160, b"MJPG"), ..Film::default() }).is_ok(), "top-down");
    assert_eq!(refused(Film { video: video(1, 25, 3841, 2160, b"MJPG"), ..Film::default() }), Err(Error::TooBig));
    assert_eq!(refused(Film { video: video(1, 25, 8193, 1, b"MJPG"), ..Film::default() }), Err(Error::TooBig));
    assert!(matches!(refused(Film { video: video(1, 25, 0, 8, b"MJPG"), ..Film::default() }), Err(Error::Corrupt(_))));
    // Frame rates: 120 and 1 a second, not 121, not a scale or rate of 0.
    assert!(refused(Film { video: video(1, 120, 8, 8, b"MJPG"), ..Film::default() }).is_ok());
    assert!(refused(Film { video: video(1, 1, 8, 8, b"MJPG"), ..Film::default() }).is_ok());
    assert!(matches!(refused(Film { video: video(1, 121, 8, 8, b"MJPG"), ..Film::default() }), Err(Error::Unsupported(_))));
    assert!(matches!(refused(Film { video: video(0, 25, 8, 8, b"MJPG"), ..Film::default() }), Err(Error::Corrupt(_))));
    assert!(matches!(refused(Film { video: video(u32::MAX, 1, 8, 8, b"MJPG"), ..Film::default() }), Err(Error::Unsupported(_))));
    // Not Motion JPEG.
    assert!(matches!(refused(Film { video: video(1, 25, 8, 8, b"H264"), ..Film::default() }), Err(Error::Unsupported(_))));
    // Sound: not PCM, three channels, 24 bits, 4 kHz.
    let sound = |w: Vec<u8>| Some([strh(b"auds", b"\0\0\0\0", 1, 8000, 0), w].concat());
    for bad in [wave(2, 1, 8000, 16), wave(1, 3, 8000, 16), wave(1, 1, 8000, 24), wave(1, 1, 4000, 16)] {
        assert!(matches!(refused(Film { sound: sound(bad), ..Film::default() }), Err(Error::Unsupported(_))));
    }
    // Nine streams.
    let many: Vec<Vec<u8>> = (0..9).map(|_| list(b"strl", &[strh(b"txts", b"\0\0\0\0", 1, 1, 0), chunk(b"strf", &[])])).collect();
    let hdrl = list(b"hdrl", &[[chunk(b"avih", &[0; 56])].concat(), many.concat()]);
    let mut body = Vec::from(&b"AVI "[..]);
    body.extend(hdrl);
    body.extend(list(b"movi", &[]));
    assert!(matches!(open(&mut &chunk(b"RIFF", &body)[..]), Err(Error::Unsupported(_))));
}

#[test]
fn sizes_that_reach_past_their_lists_and_index_entries_outside_movi_are_refused() {
    let file = Film::default().bytes();
    let avi = open(&mut &file[..]).unwrap();
    // A frame chunk whose size says more than movi holds.
    let mut big = file.clone();
    let at = avi.movi_start as usize + 12; // past the first JUNK (3 bytes, padded)
    assert_eq!(&big[at..at + 4], b"00dc");
    big[at + 4..at + 8].copy_from_slice(&le32(u32::MAX));
    let avi_big = open(&mut &big[..]).unwrap();
    let mut chunks = Chunks::new(&avi_big);
    // Past movi's end: the list ends there (a file cut short is read so).
    assert_eq!(chunks.next(&avi_big, &mut &big[..]).unwrap(), None);
    // A frame of more than FRAME_MAX inside a big enough movi: refused.
    let mut film = Film { sound: None, index: false, frames: 0, ..Film::default() }.bytes();
    let movi_at = film.len() - 12;
    assert_eq!(&film[movi_at + 8..movi_at + 12], b"movi");
    let size = FRAME_MAX + 2;
    film.extend_from_slice(b"00dc");
    film.extend_from_slice(&le32(size));
    film.resize(film.len() + size as usize, 0);
    let movi_size = (film.len() - movi_at - 8) as u32;
    film[movi_at + 4..movi_at + 8].copy_from_slice(&le32(movi_size));
    let riff_size = (film.len() - 8) as u32;
    film[4..8].copy_from_slice(&le32(riff_size));
    let avi_huge = open(&mut &film[..]).unwrap();
    assert_eq!(Chunks::new(&avi_huge).next(&avi_huge, &mut &film[..]), Err(Error::TooBig));
    // An index entry pointing past movi.
    let (index_at, _) = avi.index.unwrap();
    let mut bad = file.clone();
    let e = index_at as usize + 16; // the second entry (the first finds the base)
    bad[e + 8..e + 12].copy_from_slice(&le32(0x7FFF_0000));
    let avi_bad = open(&mut &bad[..]).unwrap();
    let mut index = Index::new(&avi_bad).unwrap();
    assert!(index.next(&avi_bad, &mut &bad[..]).unwrap().is_some());
    assert_eq!(index.next(&avi_bad, &mut &bad[..]), Err(Error::Bounds));
    // An index whose size reaches far past the file.
    let mut lying = file.clone();
    let idx = index_at as usize - 8;
    assert_eq!(&lying[idx..idx + 4], b"idx1");
    lying.truncate(idx);
    lying.extend_from_slice(b"idx1");
    lying.extend_from_slice(&le32(u32::MAX - 15));
    let riff_size = u32::MAX - 8;
    lying[4..8].copy_from_slice(&le32(riff_size));
    // The RIFF says more than the file: cut to the file, and the idx1
    // reaches past it.
    assert_eq!(open(&mut &lying[..]), Err(Error::Bounds));
}

#[test]
fn not_avi_and_nonsense_are_errors_never_panics() {
    assert_eq!(open(&mut &b""[..]), Err(Error::NotAvi));
    assert_eq!(open(&mut &b"RIFF\x04\0\0\0WAVE"[..]), Err(Error::NotAvi));
    let file = Film::default().bytes();
    // Every prefix, and every byte changed in the headers: no panic.
    for n in 0..file.len().min(600) {
        let _ = open(&mut &file[..n]);
        let mut changed = file.clone();
        changed[n] ^= 0xA5;
        if let Ok(avi) = open(&mut &changed[..]) {
            let _ = all_chunks(&avi, &changed);
            let _ = frame_at(&avi, &mut &changed[..], 2);
        }
    }
}

#[test]
fn films_that_are_not_avi_are_known_by_their_first_bytes() {
    // An MP4 (ftyp first, any brand) and a Matroska or WebM file (EBML).
    assert_eq!(film_kind(b"\0\0\0\x20ftypisom\0\0\x02\0"), Some("MP4"));
    assert_eq!(film_kind(b"\0\0\0\x1cftyp"), Some("MP4"));
    assert_eq!(film_kind(&[0x1a, 0x45, 0xdf, 0xa3, 0x9f, 0x42, 0x86]), Some("Matroska or WebM"));
    assert_eq!(film_kind(&[0x1a, 0x45, 0xdf, 0xa3]), Some("Matroska or WebM"));
    // Too short, or something else: an AVI, a JPEG, ftyp in the wrong place.
    assert_eq!(film_kind(b"\0\0\0\x20fty"), None);
    assert_eq!(film_kind(&[0x1a, 0x45, 0xdf]), None);
    assert_eq!(film_kind(b"RIFF\0\0\0\0AVI "), None);
    assert_eq!(film_kind(JPEG), None);
    assert_eq!(film_kind(b"ftyp\0\0\0\0"), None);
    assert_eq!(film_kind(&[0x1a, 0x45, 0xdf, 0xa4]), None);
    assert_eq!(film_kind(b""), None);
}
