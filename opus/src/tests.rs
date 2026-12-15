//! The decoder against the official test vectors of RFC 6716 as RFC
//! 8251 updated them (opus_testvectors-rfc8251.tar.gz from
//! opus-codec.org; `tools/opus-vectors.sh` fetches it once). They are
//! not in the repository: set OPUS_VECTORS to the directory holding
//! testvectorNN.bit/.dec/m.dec, or these tests only say they skipped.
//!
//! As RFC 8251's procedure (libopus's tests/run_vectors.sh) does, each
//! vector is decoded to mono and to stereo, 16-bit, as `opus_demo -d
//! 48000 C` does; each packet's final range must be the one the vector
//! stores; and the output is compared with both reference outputs
//! (NN.dec and NNm.dec) by opus_compare's measure (RFC 6716 appendix A.2,
//! libopus's src/opus_compare.c, ported below): it passes if it matches
//! one of them.
//!
//! Then the Ogg layer, on Ogg files built here from packets.

use super::*;
use alloc::vec::Vec;
use std::path::PathBuf;

fn vectors() -> Option<PathBuf> {
    match std::env::var_os("OPUS_VECTORS") {
        Some(p) => Some(PathBuf::from(p)),
        None => {
            println!("OPUS_VECTORS is not set: the test vectors are skipped (tools/opus-vectors.sh fetches them)");
            None
        }
    }
}

/// The packets of a .bit file: (packet, final range).
fn bit_packets(bit: &[u8]) -> Vec<(&[u8], u32)> {
    let mut at = 0;
    let mut v = Vec::new();
    while at + 8 <= bit.len() {
        let len = u32::from_be_bytes(bit[at..at + 4].try_into().unwrap()) as usize;
        let rng = u32::from_be_bytes(bit[at + 4..at + 8].try_into().unwrap());
        at += 8;
        assert!(at + len <= bit.len(), "a truncated .bit file");
        v.push((&bit[at..at + len], rng));
        at += len;
    }
    v
}

/// Decodes as opus_demo: returns the samples and the packets whose
/// final range was wrong.
fn decode_bit(bit: &[u8], channels: usize) -> (Vec<i16>, Vec<usize>) {
    let mut dec = Decoder::new(channels);
    let mut out = Vec::new();
    let mut wrong = Vec::new();
    for (i, (p, rng)) in bit_packets(bit).into_iter().enumerate() {
        match dec.decode_i16(p, &mut out) {
            Ok(_) => {}
            Err(e) => panic!("packet {i}: {e:?}"),
        }
        if dec.final_range() != rng {
            wrong.push(i);
        }
    }
    (out, wrong)
}

// ---- opus_compare (RFC 6716 appendix A.2) ----

const NBANDS: usize = 21;
const NFREQS: usize = 240;
const BANDS: [usize; NBANDS + 1] = [0, 2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 28, 32, 40, 48, 56, 68, 80, 96, 120, 156, 200];
const TEST_WIN_SIZE: usize = 480;
const TEST_WIN_STEP: usize = 120;

fn band_energy(out: Option<&mut [f32]>, ps: &mut [f32], input: &[f32], nch: usize, nframes: usize) {
    let w = TEST_WIN_SIZE;
    let pi = std::f32::consts::PI;
    let window: Vec<f32> = (0..w).map(|j| 0.5 - 0.5 * ((2.0 * pi / (w - 1) as f32) * j as f32).cos()).collect();
    let c: Vec<f32> = (0..w).map(|j| ((2.0 * pi / w as f32) * j as f32).cos()).collect();
    let s: Vec<f32> = (0..w).map(|j| ((2.0 * pi / w as f32) * j as f32).sin()).collect();
    let mut x = vec![0f32; nch * w];
    let ps_sz = w / 2;
    let mut out = out;
    for xi in 0..nframes {
        for ci in 0..nch {
            for xk in 0..w {
                x[ci * w + xk] = window[xk] * input[(xi * TEST_WIN_STEP + xk) * nch + ci];
            }
        }
        let mut xj = 0;
        for bi in 0..NBANDS {
            let mut p = [0f32; 2];
            while xj < BANDS[bi + 1] {
                for ci in 0..nch {
                    let (mut re, mut im) = (0f32, 0f32);
                    let mut ti = 0;
                    for xk in 0..w {
                        re += c[ti] * x[ci * w + xk];
                        im -= s[ti] * x[ci * w + xk];
                        ti += xj;
                        if ti >= w {
                            ti -= w;
                        }
                    }
                    let v = re * re + im * im + 100000.0;
                    ps[(xi * ps_sz + xj) * nch + ci] = v;
                    p[ci] += v;
                }
                xj += 1;
            }
            if let Some(o) = out.as_deref_mut() {
                let width = (BANDS[bi + 1] - BANDS[bi]) as f32;
                o[(xi * NBANDS + bi) * nch] = p[0] / width;
                if nch == 2 {
                    o[(xi * NBANDS + bi) * nch + 1] = p[1] / width;
                }
            }
        }
    }
}

/// opus_compare's quality: `reference` stereo 16-bit (averaged to mono
/// when `nch` is 1), `decoded` of `nch` channels. Q >= 0 passes.
fn opus_compare(reference: &[i16], decoded: &[i16], nch: usize) -> Result<f64, String> {
    let mut x: Vec<f32> = reference.iter().map(|&v| f32::from(v)).collect();
    let xlength = x.len() / 2;
    if nch == 1 {
        for xi in 0..xlength {
            x[xi] = 0.5 * (x[2 * xi] + x[2 * xi + 1]);
        }
        x.truncate(xlength);
    }
    let y: Vec<f32> = decoded.iter().map(|&v| f32::from(v)).collect();
    let ylength = y.len() / nch;
    if xlength != ylength {
        return Err(format!("sample counts do not match ({xlength} != {ylength})"));
    }
    if xlength < TEST_WIN_SIZE {
        return Err("insufficient sample data".into());
    }
    let nframes = (xlength - TEST_WIN_SIZE + TEST_WIN_STEP) / TEST_WIN_STEP;
    let mut xb = vec![0f32; nframes * NBANDS * nch];
    let mut xs = vec![0f32; nframes * NFREQS * nch];
    let mut ys = vec![0f32; nframes * NFREQS * nch];
    band_energy(Some(&mut xb), &mut xs, &x, nch, nframes);
    band_energy(None, &mut ys, &y, nch, nframes);
    for xi in 0..nframes {
        for bi in 1..NBANDS {
            for ci in 0..nch {
                xb[(xi * NBANDS + bi) * nch + ci] += 0.1 * xb[(xi * NBANDS + bi - 1) * nch + ci];
            }
        }
        for bi in (0..NBANDS - 1).rev() {
            for ci in 0..nch {
                xb[(xi * NBANDS + bi) * nch + ci] += 0.03 * xb[(xi * NBANDS + bi + 1) * nch + ci];
            }
        }
        if xi > 0 {
            for bi in 0..NBANDS {
                for ci in 0..nch {
                    xb[(xi * NBANDS + bi) * nch + ci] += 0.5 * xb[((xi - 1) * NBANDS + bi) * nch + ci];
                }
            }
        }
        if nch == 2 {
            for bi in 0..NBANDS {
                let l = xb[(xi * NBANDS + bi) * nch];
                let r = xb[(xi * NBANDS + bi) * nch + 1];
                xb[(xi * NBANDS + bi) * nch] += 0.01 * r;
                xb[(xi * NBANDS + bi) * nch + 1] += 0.01 * l;
            }
        }
        for bi in 0..NBANDS {
            for xj in BANDS[bi]..BANDS[bi + 1] {
                for ci in 0..nch {
                    let m = 0.1 * xb[(xi * NBANDS + bi) * nch + ci];
                    xs[(xi * NFREQS + xj) * nch + ci] += m;
                    ys[(xi * NFREQS + xj) * nch + ci] += m;
                }
            }
        }
    }
    for bi in 0..NBANDS {
        for xj in BANDS[bi]..BANDS[bi + 1] {
            for ci in 0..nch {
                let mut xtmp = xs[xj * nch + ci];
                let mut ytmp = ys[xj * nch + ci];
                for xi in 1..nframes {
                    let k = (xi * NFREQS + xj) * nch + ci;
                    let (xtmp2, ytmp2) = (xs[k], ys[k]);
                    xs[k] += xtmp;
                    ys[k] += ytmp;
                    xtmp = xtmp2;
                    ytmp = ytmp2;
                }
            }
        }
    }
    let max_compare = BANDS[NBANDS];
    let mut err = 0f64;
    for xi in 0..nframes {
        let mut ef = 0f64;
        for bi in 0..NBANDS {
            let mut eb = 0f64;
            let mut xj = BANDS[bi];
            while xj < BANDS[bi + 1] && xj < max_compare {
                for ci in 0..nch {
                    let k = (xi * NFREQS + xj) * nch + ci;
                    let re = ys[k] / xs[k];
                    let mut im = re - re.ln() - 1.0;
                    if (79..=81).contains(&xj) {
                        im *= 0.1;
                    }
                    if xj == 80 {
                        im *= 0.1;
                    }
                    eb += f64::from(im);
                }
                xj += 1;
            }
            eb /= ((BANDS[bi + 1] - BANDS[bi]) * nch) as f64;
            ef += eb * eb;
        }
        ef /= NBANDS as f64;
        ef *= ef;
        err += ef * ef;
    }
    let err = (err / nframes as f64).powf(1.0 / 16.0);
    let q = 100.0 * (1.0 - 0.5 * (1.0 + err).ln() / 1.13f64.ln());
    Ok(q)
}

fn read_i16(path: &std::path::Path) -> Vec<i16> {
    std::fs::read(path).unwrap().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
}

fn check_vector(n: u32) {
    let Some(dir) = vectors() else { return };
    let bit = std::fs::read(dir.join(format!("testvector{n:02}.bit"))).unwrap();
    let dec = read_i16(&dir.join(format!("testvector{n:02}.dec")));
    let decm = read_i16(&dir.join(format!("testvector{n:02}m.dec")));
    let packets = bit_packets(&bit).len();
    let mut failed = Vec::new();
    for channels in [2, 1] {
        let (out, wrong) = decode_bit(&bit, channels);
        let q1 = opus_compare(&dec, &out, channels);
        let q2 = opus_compare(&decm, &out, channels);
        let name = if channels == 2 { "stereo" } else { "mono" };
        println!(
            "testvector{n:02} {name}: {packets} packets, final range wrong in {}; vs .dec: {}; vs m.dec: {}",
            wrong.len(),
            q1.as_ref().map_or_else(|e| e.clone(), |q| format!("Q = {q:.1}")),
            q2.as_ref().map_or_else(|e| e.clone(), |q| format!("Q = {q:.1}")),
        );
        if !wrong.is_empty() {
            failed.push(format!("{name}: final range wrong in packets {:?}", &wrong[..wrong.len().min(10)]));
        }
        let pass = [&q1, &q2].iter().any(|q| matches!(q, Ok(q) if *q >= 0.0));
        if !pass {
            failed.push(format!("{name}: matches neither reference output"));
        }
    }
    assert!(failed.is_empty(), "testvector{n:02}: {failed:?}");
}

macro_rules! vector_tests {
    ($($name:ident $n:literal),*) => { $(#[test] fn $name() { check_vector($n); })* };
}
vector_tests!(vector01 1, vector02 2, vector03 3, vector04 4, vector05 5, vector06 6, vector07 7, vector08 8, vector09 9, vector10 10, vector11 11, vector12 12);

#[test]
fn opus_compare_passes_a_signal_against_itself_and_fails_noise() {
    let sig: Vec<i16> = (0..9600).map(|i| ((i as f32 * 0.05).sin() * 8000.0) as i16).collect();
    let q = opus_compare(&sig, &sig, 2).unwrap();
    assert!(q > 99.0, "{q}");
    let noise: Vec<i16> = sig.iter().enumerate().map(|(i, &s)| s.wrapping_add(((i * 7919) % 4001) as i16 - 2000)).collect();
    assert!(opus_compare(&sig, &noise, 2).unwrap() < 0.0);
}

// ---- Packets that are not right ----

#[test]
fn lost_packets_are_silence() {
    for channels in [1, 2] {
        let mut d = Decoder::new(channels);
        let mut out = Vec::new();
        assert_eq!(d.decode_i16(&[], &mut out).unwrap(), 960);
        assert_eq!(out.len(), 960 * channels);
        assert!(out.iter().all(|&s| s == 0));
        let mut f = Vec::new();
        assert_eq!(d.decode_lost(2880, &mut f), 2880);
        assert!(f.iter().all(|&s| s == 0.0));
    }
}

#[test]
fn broken_packets_are_errors_not_panics() {
    let mut d = Decoder::new(2);
    let mut out = Vec::new();
    // Code 3 with no count byte; a frame length past the end.
    assert!(d.decode_i16(&[0x03], &mut out).is_err());
    assert!(d.decode_i16(&[0x01, 1, 2, 3], &mut out).is_err());
    assert!(d.decode_i16(&[0x02, 200, 1], &mut out).is_err());
    // Random packets of every mode: whatever they say, no panic, and at
    // most a packet's samples.
    let mut seed = 0x1234_5678u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 8
    };
    for round in 0..3000 {
        let len = (rand() % 300) as usize;
        let mut p: Vec<u8> = (0..len).map(|_| rand() as u8).collect();
        if let Some(t) = p.first_mut() {
            *t = (round % 256) as u8;
        }
        let mut d = Decoder::new(1 + round % 2);
        for _ in 0..3 {
            out.clear();
            if let Ok(n) = d.decode_i16(&p, &mut out) {
                assert!(n <= 5760 && out.len() == n * (1 + round % 2));
            }
        }
    }
}

// ---- The Ogg layer ----

/// An Ogg page of `packets`; the last one goes on to the next page if
/// `continues_after`.
fn ogg_page(serial: u32, seq: u32, flags: u8, granule: i64, packets: &[&[u8]], continues_after: bool) -> Vec<u8> {
    let mut lacing = Vec::new();
    let mut body = Vec::new();
    for (i, p) in packets.iter().enumerate() {
        let mut n = p.len();
        while n >= 255 {
            lacing.push(255);
            n -= 255;
        }
        if !(continues_after && i + 1 == packets.len()) {
            lacing.push(n as u8);
        }
        body.extend_from_slice(p);
    }
    let mut page = Vec::new();
    page.extend_from_slice(b"OggS");
    page.push(0);
    page.push(flags);
    page.extend_from_slice(&granule.to_le_bytes());
    page.extend_from_slice(&serial.to_le_bytes());
    page.extend_from_slice(&seq.to_le_bytes());
    page.extend_from_slice(&[0; 4]);
    page.push(lacing.len() as u8);
    page.extend_from_slice(&lacing);
    page.extend_from_slice(&body);
    let crc = ogg::crc32(&page);
    page[22..26].copy_from_slice(&crc.to_le_bytes());
    page
}

fn opus_head(channels: u8, pre_skip: u16) -> Vec<u8> {
    let mut h = b"OpusHead".to_vec();
    h.push(1);
    h.push(channels);
    h.extend_from_slice(&pre_skip.to_le_bytes());
    h.extend_from_slice(&48000u32.to_le_bytes());
    h.extend_from_slice(&0i16.to_le_bytes());
    h.push(0);
    h
}

/// An Ogg Opus file of `packets` (each `samples` long), two packets a
/// page, the last page's granule cut `cut` samples short.
fn ogg_file(channels: u8, pre_skip: u16, packets: &[&[u8]], samples: &[usize], cut: usize) -> Vec<u8> {
    let serial = 0x0abc_def0;
    let mut f = ogg_page(serial, 0, 2, 0, &[&opus_head(channels, pre_skip)], false);
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&4u32.to_le_bytes());
    tags.extend_from_slice(b"test");
    tags.extend_from_slice(&0u32.to_le_bytes());
    f.extend(ogg_page(serial, 1, 0, 0, &[&tags], false));
    let mut granule = 0i64;
    let mut seq = 2;
    let chunks: Vec<_> = packets.chunks(2).zip(samples.chunks(2)).collect();
    for (i, (ps, ns)) in chunks.iter().enumerate() {
        granule += ns.iter().sum::<usize>() as i64;
        let last = i + 1 == chunks.len();
        let g = if last { granule - cut as i64 } else { granule };
        f.extend(ogg_page(serial, seq, if last { 4 } else { 0 }, g, ps, false));
        seq += 1;
    }
    f
}

/// A silent CELT packet (20 ms, fullband, mono): the TOC and a frame
/// the range decoder reads as silence.
const SILENT: [u8; 3] = [0xf8, 0xff, 0xff];

#[test]
fn ogg_crc_is_the_specified_one() {
    // CRC-32 with polynomial 0x04c11db7, unreflected, from 0, no final
    // inversion (CRC-32/MPEG-2 but from 0) of "123456789".
    assert_eq!(ogg::crc32(b"123456789"), 0x89a1_897f);
}

#[test]
fn ogg_header_waits_for_its_page_and_checks_it() {
    let f = ogg_file(1, 312, &[&SILENT, &SILENT], &[960, 960], 0);
    let first = 27 + 1 + 19;
    for n in 0..first {
        assert_eq!(ogg::header(&f[..n]), Ok(None), "{n} bytes");
    }
    let (head, used) = ogg::header(&f).unwrap().unwrap();
    assert_eq!(used, first);
    assert_eq!((head.channels, head.pre_skip, head.family), (1, 312, 0));
    // A wrong CRC; not Ogg; family 255.
    let mut bad = f.clone();
    bad[30] ^= 1;
    assert_eq!(ogg::header(&bad), Err(Error::Corrupt("an Ogg page whose CRC is wrong")));
    assert_eq!(ogg::header(b"RIFF\0\0\0\0WAVEfmt nothing like Ogg at all"), Err(Error::NotOpus));
    let mut h = opus_head(3, 0);
    h[18] = 255;
    h.extend_from_slice(&[1, 0, 0, 0, 0]);
    let p = ogg_page(1, 0, 2, 0, &[&h], false);
    assert!(matches!(ogg::header(&p), Err(Error::Unsupported(_))));
    // Family 1 with its mapping table.
    let mut h = opus_head(3, 0);
    h[18] = 1;
    h.extend_from_slice(&[2, 1, 0, 2, 1]);
    let p = ogg_page(1, 0, 2, 0, &[&h], false);
    let (head, _) = ogg::header(&p).unwrap().unwrap();
    assert_eq!((head.layout.streams, head.layout.coupled, &head.layout.mapping[..3]), (2, 1, &[0u8, 2, 1][..]));
}

#[test]
fn ogg_pre_skip_and_end_trimming() {
    let packets = [&SILENT[..]; 5];
    let samples = [960; 5];
    let f = ogg_file(1, 312, &packets, &samples, 500);
    let (head, out) = ogg::decode(&f, usize::MAX).unwrap();
    assert_eq!(head.pre_skip, 312);
    assert_eq!(out.len(), 5 * 960 - 312 - 500);
    // A page with a bad CRC in the middle is an error.
    let mut bad = f.clone();
    let at = bad.len() - 5;
    bad[at] ^= 0x40;
    assert!(ogg::decode(&bad, usize::MAX).is_err());
}

#[test]
fn ogg_packets_across_pages_and_reads() {
    // One packet spread over three pages (two of them full).
    let mut big = vec![0xf8u8];
    big.extend(std::iter::repeat(0xffu8).take(700));
    let serial = 7;
    let mut f = ogg_page(serial, 0, 2, 0, &[&opus_head(2, 0)], false);
    f.extend(ogg_page(serial, 1, 0, 0, &[b"OpusTags\0\0\0\0\0\0\0\0"], false));
    f.extend(ogg_page(serial, 2, 0, -1, &[&big[..255]], true));
    f.extend(ogg_page(serial, 3, 1, -1, &[&big[255..510]], true));
    f.extend(ogg_page(serial, 4, 1 | 4, 960, &[&big[510..]], false));
    let (_, whole) = ogg::decode(&f, usize::MAX).unwrap();
    assert_eq!(whole.len(), 960 * 2);
    // The same fed a few bytes at a time, as play would.
    let (head, used) = ogg::header(&f).unwrap().unwrap();
    let mut stream = ogg::Stream::new(head).unwrap();
    let mut pending: Vec<u8> = Vec::new();
    let mut out = Vec::new();
    let mut fed = used;
    while !stream.finished() {
        match stream.next(&pending, &mut out).unwrap() {
            Some((used, _)) => {
                pending.drain(..used);
            }
            None => {
                assert!(fed < f.len(), "ran out of bytes");
                let n = 37.min(f.len() - fed);
                pending.extend_from_slice(&f[fed..fed + n]);
                fed += n;
            }
        }
    }
    assert_eq!(out, whole);
}

#[test]
fn ogg_file_of_a_test_vector_decodes_as_its_packets() {
    let Some(dir) = vectors() else { return };
    // Vector 12 has SILK and hybrid packets of several sizes.
    let bit = std::fs::read(dir.join("testvector12.bit")).unwrap();
    let packets: Vec<&[u8]> = bit_packets(&bit).into_iter().map(|(p, _)| p).take(400).collect();
    let samples: Vec<usize> = packets.iter().map(|p| packet::parse(p, false).unwrap().samples()).collect();
    let mut direct = Vec::new();
    let mut d = Decoder::new(2);
    for p in &packets {
        d.decode_i16(p, &mut direct).unwrap();
    }
    let (pre_skip, cut) = (312, 700);
    let f = ogg_file(2, pre_skip as u16, &packets, &samples, cut);
    let (_, got) = ogg::decode(&f, usize::MAX).unwrap();
    let total: usize = samples.iter().sum();
    assert_eq!(got.len(), (total - pre_skip - cut) * 2);
    assert!(got == direct[pre_skip * 2..(total - cut) * 2], "the samples differ from the packets'");
}

#[test]
fn multistream_maps_streams_to_channels() {
    // Two mono streams, silent, mapped crosswise to 3 channels (one muted).
    let mut mapping = [255u8; 255];
    mapping[..3].copy_from_slice(&[1, 255, 0]);
    let mut d = MultiDecoder::new(Layout { channels: 3, streams: 2, coupled: 0, mapping }).unwrap();
    // The first stream self-delimited: TOC, its frame's length, frame.
    let packet = [0xf8, 2, 0xff, 0xff, 0xf8, 0xff, 0xff];
    let mut out = Vec::new();
    assert_eq!(d.decode_i16(&packet, &mut out).unwrap(), 960);
    assert_eq!(out.len(), 3 * 960);
    // Streams of different lengths are refused.
    assert!(d.decode_i16(&[0xf8, 2, 0xff, 0xff, 0xf0, 0xff, 0xff], &mut out).is_err());
}


#[test]
fn lost_and_damaged_packets_in_the_vectors_do_not_panic() {
    let Some(dir) = vectors() else { return };
    let mut seed = 0x9e37_79b9u32;
    let mut rand = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 8
    };
    for n in 1..=12 {
        let bit = std::fs::read(dir.join(format!("testvector{n:02}.bit"))).unwrap();
        for channels in [1, 2] {
            let mut d = Decoder::new(channels);
            let mut out = Vec::new();
            for (i, (p, _)) in bit_packets(&bit).into_iter().enumerate().take(600) {
                out.clear();
                let mut p = p.to_vec();
                match i % 7 {
                    // Lost: silence of the last packet's length.
                    0 => p.clear(),
                    // Bits flipped (the TOC kept, so the mode switches
                    // come as in the vector).
                    1 | 2 => {
                        for _ in 0..1 + rand() % 8 {
                            let k = 1 + rand() as usize % p.len().max(2);
                            if let Some(b) = p.get_mut(k) {
                                *b ^= 1 << (rand() % 8);
                            }
                        }
                    }
                    // Cut short.
                    3 => p.truncate(rand() as usize % (p.len() + 1)),
                    _ => {}
                }
                if let Ok(k) = d.decode_i16(&p, &mut out) {
                    assert_eq!(out.len(), k * channels);
                    assert!(k <= 5760);
                }
            }
        }
    }
}

/// audio-test.sh's fixture (k238-2, tools/opus-tone.py: the reference
/// encoder's): decoded here, exactly one second - the pre-skip and the
/// end trimmed - of 880 Hz, about as loud as it was made (a quarter of
/// full scale).
#[test]
fn the_audio_tests_tone_is_one_second_of_880_hz() {
    let file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/tone.opus")).unwrap();
    let (head, out) = ogg::decode(&file, usize::MAX).unwrap();
    assert_eq!((head.channels, head.pre_skip), (1, 312));
    assert_eq!(out.len(), 48000);
    // Upward zero crossings in the middle half second: 440, within 1%.
    let middle = &out[12000..36000];
    let crossings = middle.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    assert!((436..=444).contains(&crossings), "{crossings} crossings in 500 ms");
    let peak = middle.iter().map(|s| s.unsigned_abs()).max().unwrap();
    assert!((7400..=9000).contains(&peak), "peak {peak}");
}
