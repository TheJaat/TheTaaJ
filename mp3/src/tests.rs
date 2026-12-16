//! The decoder against the reference (tools/mp3-fixtures.py: files
//! encoded by LAME, decoded by libmpg123 to float32), and against
//! itself under hostile input.
//!
//! Alignment: both decoders' untrimmed outputs start with the first
//! audio frame's first sample (both skip the Xing/Info frame) and hold
//! every audio frame's samples, so they are compared sample for sample.
//! The trimmed output (`decode`, gapless on) must be where libmpg123's
//! own gapless output is in its untrimmed one (the manifest says), and,
//! for files with a LAME tag, exactly as long as what LAME was given.
//!
//! Accuracy is the ISO/IEC 11172-4 compliance test's: the difference's
//! RMS below 2^-15 / sqrt(12) ("full accuracy" for 16-bit output) and no
//! sample off by more than 2^-14.

use super::*;
use std::fs;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/");

struct Fixture {
    name: String,
    rate: u32,
    channels: usize,
    input: usize,
    reference: usize,
    gapless: Option<(usize, usize)>,
    mp3: Vec<u8>,
    pcm: Vec<f32>,
}

fn fixtures() -> Vec<Fixture> {
    let manifest = fs::read_to_string(format!("{DIR}manifest.txt")).unwrap();
    let mut out = Vec::new();
    for line in manifest.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let name = f[0].to_string();
        let mp3 = fs::read(format!("{DIR}{name}.mp3")).unwrap();
        let raw = fs::read(format!("{DIR}{name}.f32")).unwrap();
        let pcm = raw.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let gapless = if f[5] == "-" { None } else { Some((f[5].parse().unwrap(), f[6].parse().unwrap())) };
        out.push(Fixture {
            name,
            rate: f[1].parse().unwrap(),
            channels: f[2].parse().unwrap(),
            input: f[3].parse().unwrap(),
            reference: f[4].parse().unwrap(),
            gapless,
            mp3,
            pcm,
        });
    }
    assert!(out.len() >= 16);
    out
}

/// (RMS, max abs) of the difference.
fn error(a: &[f32], b: &[f32]) -> (f64, f64) {
    assert_eq!(a.len(), b.len());
    let mut sum = 0.0;
    let mut max = 0.0f64;
    for (&x, &y) in a.iter().zip(b) {
        let d = f64::from(x) - f64::from(y);
        sum += d * d;
        max = max.max(d.abs());
    }
    ((sum / a.len().max(1) as f64).sqrt(), max)
}

const RMS_LIMIT: f64 = 1.0 / 32768.0 / 3.464_101_615_137_754_6;
const MAX_LIMIT: f64 = 1.0 / 16384.0;

#[test]
fn the_reference_decoder_s_samples_at_full_accuracy() {
    let mut worst = (0.0f64, 0.0f64);
    for f in fixtures() {
        let (info, got) = decode_with(&f.mp3, usize::MAX, false).unwrap_or_else(|e| panic!("{}: {e:?}", f.name));
        assert_eq!((info.sample_rate, info.channels), (f.rate, f.channels), "{}", f.name);
        assert_eq!(f.pcm.len(), f.reference * f.channels, "{}", f.name);
        assert_eq!(got.len(), f.pcm.len(), "{}: samples", f.name);
        let (rms, max) = error(&got, &f.pcm);
        println!("{:16} {:6} Hz {} ch: RMS {:.3e}, max {:.3e}", f.name, f.rate, f.channels, rms, max);
        worst = (worst.0.max(rms), worst.1.max(max));
        assert!(rms < RMS_LIMIT, "{}: RMS {rms:e}", f.name);
        assert!(max <= MAX_LIMIT, "{}: max {max:e}", f.name);
    }
    println!("worst: RMS {:.3e} (limit {:.3e}), max {:.3e} (limit {:.3e})", worst.0, RMS_LIMIT, worst.1, MAX_LIMIT);
}

#[test]
fn gapless_trimming_gives_back_what_the_encoder_was_given() {
    for f in fixtures() {
        let (_, raw) = decode_with(&f.mp3, usize::MAX, false).unwrap();
        let (_, trimmed) = decode(&f.mp3, usize::MAX).unwrap();
        let mut d = Decoder::new();
        d.push(&f.mp3);
        d.finish();
        let mut sink = Vec::new();
        while let Ok(Some(_)) = d.next_f32(&mut sink) {}
        let tag = d.gapless();
        match f.gapless {
            Some((off, len)) => {
                let tag = tag.unwrap_or_else(|| panic!("{}: no LAME tag found", f.name));
                assert!(tag.lame, "{}", f.name);
                assert_eq!(off, (tag.delay + DECODER_DELAY) as usize, "{}: offset", f.name);
                assert_eq!(len, f.input, "{}: libmpg123's trimmed length", f.name);
                assert_eq!(trimmed.len(), len * f.channels, "{}: trimmed length", f.name);
                assert!(trimmed[..] == raw[off * f.channels..(off + len) * f.channels], "{}", f.name);
            }
            None => {
                assert!(tag.map_or(true, |t| !t.lame), "{}", f.name);
                assert!(trimmed == raw, "{}", f.name);
            }
        }
    }
}

#[test]
fn the_fixtures_reach_every_kind_of_stream() {
    // What the files hold, by their frame headers: the three versions,
    // all nine rates, mono, stereo and joint stereo with intensity on.
    let mut rates = std::collections::BTreeSet::new();
    let mut modes = std::collections::BTreeSet::new();
    let mut crc = false;
    for f in fixtures() {
        let mut at = 0;
        while at + 4 <= f.mp3.len() {
            if let header::Parsed::Frame(h) = header::Header::parse(&f.mp3[at..]) {
                if at + h.frame_len() <= f.mp3.len() && h.layer == 3 {
                    rates.insert(h.sample_rate());
                    modes.insert((h.mode as u8, h.mode_extension));
                    crc |= h.crc;
                    at += h.frame_len();
                    continue;
                }
            }
            at += 1;
        }
    }
    assert_eq!(rates.len(), 9, "{rates:?}");
    assert!(crc);
    for want in [(0, 0), (1, 2), (1, 3), (1, 1), (3, 0)] {
        assert!(modes.contains(&want), "mode {want:?} missing from {modes:?}");
    }
}

fn stream(mp3: &[u8], piece: usize, gapless: bool) -> Vec<f32> {
    let mut d = Decoder::new();
    d.set_gapless(gapless);
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let end = (at + piece).min(mp3.len());
        at += d.push(&mp3[at..end]);
        if at == mp3.len() {
            d.finish();
        }
        match d.next_f32(&mut out) {
            Ok(Some(_)) => {}
            Ok(None) if at == mp3.len() => break,
            Ok(None) => {}
            Err(_) => {}
        }
    }
    out
}

#[test]
fn streaming_in_pieces_gives_the_same_samples() {
    for f in fixtures() {
        let (_, whole) = decode(&f.mp3, usize::MAX).unwrap();
        for piece in [1, 7, 4096] {
            assert!(stream(&f.mp3, piece, true) == whole, "{}: pieces of {piece}", f.name);
        }
    }
}

#[test]
fn sixteen_bits_are_the_floats_rounded() {
    let f = &fixtures()[0];
    let (_, floats) = decode(&f.mp3, usize::MAX).unwrap();
    let mut d = Decoder::new();
    d.push(&f.mp3);
    d.finish();
    let mut ints = Vec::new();
    while let Ok(Some(_)) = d.next_i16(&mut ints) {}
    assert_eq!(ints.len(), floats.len());
    assert!(ints.iter().zip(&floats).all(|(&i, &x)| i == to_i16(x)));
    assert_eq!(to_i16(2.0), 32767);
    assert_eq!(to_i16(-2.0), -32768);
    assert_eq!(to_i16(0.5), 16384);
}

/// Splits a file into its frames (after a leading ID3v2 tag).
fn split(mp3: &[u8]) -> (usize, Vec<(usize, usize)>) {
    let start = header::id3v2_len(mp3).unwrap_or(0);
    let mut at = start;
    let mut frames = Vec::new();
    while let header::Parsed::Frame(h) = header::Header::parse(&mp3[at.min(mp3.len())..]) {
        frames.push((at, h.frame_len()));
        at += h.frame_len();
    }
    assert_eq!(at, mp3.len());
    (start, frames)
}

#[test]
fn junk_between_frames_and_tags_around_them_change_nothing() {
    let mut rnd = Rng(99);
    for f in fixtures() {
        let (_, want) = decode(&f.mp3, usize::MAX).unwrap();
        let (start, frames) = split(&f.mp3);
        let mut bad = Vec::new();
        bad.extend_from_slice(&f.mp3[..start]);
        // Another ID3v2 tag, some junk with false syncs, then the frames
        // with junk between some of them.
        bad.extend_from_slice(b"ID3\x04\x00\x00\x00\x00\x00\x05hello");
        bad.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00, 0x12, 0xFF, 0xE3, 0x00]);
        for (i, &(at, len)) in frames.iter().enumerate() {
            bad.extend_from_slice(&f.mp3[at..at + len]);
            // Not before the third frame: the first lock needs three in
            // a row. Then junk after every other frame.
            if i >= 2 && i % 2 == 0 {
                for _ in 0..(rnd.next() % 40) {
                    bad.push(if rnd.next() % 4 == 0 { 0xFF } else { rnd.next() as u8 });
                }
            }
        }
        // APE and ID3v1 tags at the end.
        bad.extend_from_slice(b"APETAGEX");
        bad.extend_from_slice(&[0xFF; 24]);
        let mut id3v1 = vec![0u8; 128];
        id3v1[..3].copy_from_slice(b"TAG");
        id3v1[3..10].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x64, 0xFF, 0xFB, 0x90]);
        bad.extend_from_slice(&id3v1);
        let (_, got) = decode(&bad, usize::MAX).unwrap();
        assert!(got == want, "{}: {} samples, not {}", f.name, got.len(), want.len());
        for piece in [1, 7, 4096] {
            let s = stream(&bad, piece, true);
            let first = s.iter().zip(&want).position(|(a, b)| a != b);
            assert!(s == want, "{}: pieces of {piece}: {} vs {} samples, first difference {first:?}", f.name, s.len(), want.len());
        }
    }
}

/// xorshift64*: seeded, so that a failure can be repeated.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

#[test]
fn a_file_cut_anywhere_decodes_its_whole_frames() {
    for f in fixtures() {
        let (_, full) = decode_with(&f.mp3, usize::MAX, false).unwrap();
        let step = (f.mp3.len() / 97).max(1);
        for cut in (0..f.mp3.len()).step_by(step).chain([1, 2, 3, 4, 5, 10, 11, f.mp3.len() - 1]) {
            if let Ok((_, got)) = decode_with(&f.mp3[..cut], usize::MAX, false) {
                assert!(got.len() <= full.len(), "{} cut at {cut}", f.name);
                assert!(got[..] == full[..got.len()], "{} cut at {cut}", f.name);
            }
        }
    }
}

#[test]
fn corrupted_files_never_panic() {
    let mut rnd = Rng(0x238_238);
    let files = fixtures();
    for round in 0..600 {
        let f = &files[round % files.len()];
        let mut bad = f.mp3.clone();
        let flips = 1 + rnd.next() as usize % 40;
        for _ in 0..flips {
            let i = rnd.next() as usize % bad.len();
            bad[i] = match rnd.next() % 3 {
                0 => rnd.next() as u8,
                1 => bad[i] ^ (1 << (rnd.next() % 8)),
                _ => 0xFF,
            };
        }
        if let Ok((info, got)) = decode(&bad, 1 << 22) {
            assert!(info.channels == 1 || info.channels == 2);
            // At most a frame's samples for every 24 bytes (the shortest
            // Layer III frame): bounded by the input.
            assert!(got.len() <= (bad.len() / 24 + 1) * 1152 * 2);
            assert!(got.iter().all(|x| x.is_finite()), "round {round}");
        }
        let _ = stream(&bad, 1 + round % 300, true);
    }
}

#[test]
fn random_bytes_are_not_audio() {
    let mut rnd = Rng(7);
    for len in [0, 1, 3, 4, 100, 5000, 200_000] {
        let junk: Vec<u8> = (0..len).map(|_| rnd.next() as u8).collect();
        match decode(&junk, usize::MAX) {
            Err(Error::NotMp3) => {}
            other => panic!("{len} random bytes: {:?}", other.map(|(i, s)| (i, s.len()))),
        }
    }
    // Sync patterns everywhere: whatever comes out, no panic.
    let junk: Vec<u8> = (0..100_000).map(|i| if i % 2 == 0 { 0xFF } else { rnd.next() as u8 | 0xE0 }).collect();
    if let Ok((_, s)) = decode(&junk, usize::MAX) {
        assert!(s.iter().all(|x| x.is_finite()));
    }
}

#[test]
fn layers_one_and_two_and_free_format_are_refused() {
    // MPEG-1 Layer II, 128 kbit/s, 44.1 kHz: frames of 417 bytes.
    let mut l2 = Vec::new();
    for _ in 0..10 {
        let mut frame = vec![0u8; 417];
        frame[..4].copy_from_slice(&[0xFF, 0xFD, 0x80, 0xC0]);
        l2.extend_from_slice(&frame);
    }
    assert!(matches!(decode(&l2, usize::MAX), Err(Error::Unsupported(_))));
    // Free format: bit-rate index 0, frames of whatever length.
    let mut free = Vec::new();
    for _ in 0..20 {
        let mut frame = vec![0u8; 300];
        frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x00, 0xC0]);
        free.extend_from_slice(&frame);
    }
    assert_eq!(decode(&free, usize::MAX).map(|_| ()), Err(Error::Unsupported("free-format bit rate")));
}

#[test]
fn a_one_frame_file_is_found() {
    // The first audio frame of a file without an Info tag, alone.
    let f = fixtures().into_iter().find(|f| f.name == "j44-noxing").unwrap();
    let (_, frames) = split(&f.mp3);
    let (at, len) = frames[0];
    let (info, got) = decode_with(&f.mp3[at..at + len], usize::MAX, false).unwrap();
    assert_eq!((info.sample_rate, got.len()), (44100, 1152 * 2));
    assert!(got[..] == decode_with(&f.mp3, usize::MAX, false).unwrap().1[..got.len()]);
}

#[test]
fn the_fixtures_reach_every_table_and_block_type() {
    use crate::layer3::seen;
    use core::sync::atomic::Ordering::Relaxed;
    for f in fixtures() {
        decode(&f.mp3, usize::MAX).unwrap();
    }
    let n = |c: &core::sync::atomic::AtomicU32| c.load(Relaxed);
    let tables: Vec<u32> = seen::TABLE.iter().map(n).collect();
    println!("table_select counts: {tables:?}");
    println!(
        "blocks {:?} mixed {} escapes {} count1 {:?} scfsi {} preflag {} ms {} intensity {:?}",
        seen::BLOCK.iter().map(n).collect::<Vec<_>>(),
        n(&seen::MIXED),
        n(&seen::ESCAPE),
        seen::COUNT1.iter().map(n).collect::<Vec<_>>(),
        n(&seen::SCFSI),
        n(&seen::PREFLAG),
        n(&seen::MS),
        seen::INTENSITY.iter().map(n).collect::<Vec<_>>(),
    );
    // Every table of the standard (all but 0, 4, 14) is used.
    for (sel, &count) in tables.iter().enumerate() {
        if ![0, 4, 14].contains(&sel) {
            assert!(count > 0, "table {sel} never used");
        }
    }
    for c in seen::BLOCK.iter().chain(&seen::COUNT1).chain(&seen::INTENSITY) {
        assert!(n(c) > 0);
    }
    for c in [&seen::MIXED, &seen::ESCAPE, &seen::SCFSI, &seen::PREFLAG, &seen::MS] {
        assert!(n(c) > 0);
    }
}

/// The fuzz loop run by hand (`cargo test --release -- --ignored
/// fuzz_loop`, MP3_FUZZ_ROUNDS=n): mutated pieces of the fixtures -
/// bytes replaced, flipped, inserted, deleted, runs copied, pieces of
/// two files spliced - through the whole-file and the streaming paths.
/// A panic is caught, its input written to target/, and counted; so is
/// streaming output (in pieces of a random size) that differs from the
/// whole-file output.
#[test]
#[ignore]
fn fuzz_loop() {
    let rounds: usize = std::env::var("MP3_FUZZ_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(20_000);
    let files = fixtures();
    let mut rnd = Rng(0x5eed_0238);
    let mut panics = 0;
    let mut mismatches = 0;
    let mut audio = 0usize;
    std::panic::set_hook(Box::new(|_| {}));
    for round in 0..rounds {
        let a = &files[rnd.next() as usize % files.len()].mp3;
        let start = rnd.next() as usize % a.len();
        let len = 1 + rnd.next() as usize % 6000;
        let mut data: Vec<u8> = if rnd.next() % 4 == 0 { a[..len.min(a.len())].to_vec() } else { a[start..(start + len).min(a.len())].to_vec() };
        if rnd.next() % 5 == 0 {
            let b = &files[rnd.next() as usize % files.len()].mp3;
            let from = rnd.next() as usize % b.len();
            data.extend_from_slice(&b[from..(from + 1 + rnd.next() as usize % 3000).min(b.len())]);
        }
        let edits = rnd.next() as usize % 24;
        for _ in 0..edits {
            if data.is_empty() {
                break;
            }
            let i = rnd.next() as usize % data.len();
            match rnd.next() % 7 {
                0 => data[i] = rnd.next() as u8,
                1 => data[i] ^= 1 << (rnd.next() % 8),
                2 => data[i] = [0x00, 0xFF, 0x7F, 0x80, 0xFE][rnd.next() as usize % 5],
                3 => data.insert(i, rnd.next() as u8),
                4 => {
                    data.remove(i);
                }
                5 => {
                    let n = (rnd.next() as usize % 64).min(data.len() - i);
                    let j = rnd.next() as usize % data.len();
                    let run: Vec<u8> = data[i..i + n].to_vec();
                    for (k, &v) in run.iter().enumerate() {
                        if let Some(x) = data.get_mut(j + k) {
                            *x = v;
                        }
                    }
                }
                _ => {
                    let n = rnd.next() as usize % 300;
                    data.truncate(data.len().saturating_sub(n));
                }
            }
        }
        let piece = 1 + rnd.next() as usize % 1500;
        let gapless = round % 2 == 0;
        let r = std::panic::catch_unwind(|| {
            let whole = decode_with(&data, usize::MAX, gapless).map(|(_, s)| s).unwrap_or_default();
            let s = stream(&data, piece, gapless);
            let mut d = Decoder::new();
            d.push(&data);
            d.finish();
            let mut out = Vec::new();
            while let Ok(Some(_)) = d.next_i16(&mut out) {}
            (whole.len(), whole == s)
        });
        match r {
            Ok((n, same)) => {
                audio += n;
                if !same {
                    mismatches += 1;
                    let path = format!("{}/target/fuzz-mismatch-{round}.mp3", env!("CARGO_MANIFEST_DIR"));
                    std::fs::write(&path, &data).unwrap();
                    eprintln!("round {round}: pieces of {piece} differ from the whole, input in {path}");
                }
            }
            Err(_) => {
                panics += 1;
                let path = format!("{}/target/fuzz-panic-{round}.mp3", env!("CARGO_MANIFEST_DIR"));
                std::fs::write(&path, &data).unwrap();
                eprintln!("round {round}: panic, input in {path}");
            }
        }
    }
    let _ = std::panic::take_hook();
    println!("fuzz_loop: {rounds} inputs, {panics} panics, {mismatches} streaming mismatches, {audio} samples decoded");
    assert_eq!((panics, mismatches), (0, 0));
}

/// audio-test.sh's fixture (k238-3, tools/mp3-tone.py: LAME's, an ID3v2
/// tag before it): decoded here, gapless, exactly half a second at 48
/// kHz of 523 Hz, about as loud as it was made.
#[test]
fn the_audio_tests_tone_is_half_a_second_of_523_hz() {
    let file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/tone523.mp3")).unwrap();
    let (info, out) = decode(&file, usize::MAX).unwrap();
    assert_eq!((info.sample_rate, info.channels), (48000, 1));
    assert_eq!(out.len(), 24000);
    // Upward zero crossings in the middle 250 ms: 130.75, within 2%.
    let middle = &out[6000..18000];
    let crossings = middle.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    assert!((128..=133).contains(&crossings), "{crossings} crossings in 250 ms");
    let peak = middle.iter().fold(0f32, |m, s| m.max(s.abs()));
    assert!((0.22..=0.28).contains(&peak), "peak {peak}");
}
