//! The decoder against the reference decoder: each testdata/NAME.ogg was
//! made by libvorbisenc and NAME.f32 is what libvorbis decodes it to
//! (tools/vorbis-fixtures.py). Then streaming, truncated, corrupted,
//! re-timed and chained files, and a fuzzing loop over mutated fixtures.
//!
//! # The tolerance
//!
//! libvorbis decodes in single precision with its own FFT; this decoder
//! also in single precision, with another. Everything read from the
//! packet is integer and identical (the codebook entries, floor 1's
//! points, the residue's classes), floor 1's table is the same, so the
//! outputs differ only by rounding: the inverse MDCT's sums of up to
//! 4096 terms in another order (relative error some 1e-7 of the
//! spectrum's size) and the window, computed here in f64 where libvorbis
//! compiles in 8-digit constants. That is some 1e-6 of full scale; the
//! tests allow 1e-4 (about three steps of 16-bit output), so that a real
//! mistake - a wrong sign, an off-by-one in a line, a window misplaced -
//! which makes errors of 1e-2 or more, cannot pass. They report the
//! largest difference and the worst signal-to-error ratio seen.

use super::*;
use alloc::vec::Vec;
use std::fs;

const TOLERANCE: f32 = 1e-4;

/// (name, rate, channels, frames)
const ALL: [(&str, u32, usize, usize); 16] = [
    ("silence-mono", 44_100, 1, 8820),
    ("chord-stereo", 44_100, 2, 13230),
    ("chirp-q10", 48_000, 1, 24000),
    ("noise-q-1", 44_100, 2, 13230),
    ("clicks-stereo", 44_100, 2, 22050),
    ("nearmono-32k", 32_000, 2, 12800),
    ("three-22k", 22_050, 3, 6615),
    ("four-16k", 16_000, 4, 4800),
    ("five-44k", 44_100, 5, 6615),
    ("six-48k", 48_000, 6, 5760),
    ("eight-24k", 24_000, 8, 3600),
    ("speechlike-8k", 8_000, 1, 4000),
    ("mono-11k", 11_025, 1, 5512),
    ("mix-48k-q10", 48_000, 2, 12000),
    ("square-22k", 22_050, 2, 4410),
    ("tiny", 44_100, 1, 100),
];

fn fixture(name: &str) -> (Vec<u8>, Vec<f32>) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/");
    let ogg = fs::read(format!("{dir}{name}.ogg")).unwrap();
    let pcm = fs::read(format!("{dir}{name}.f32")).unwrap();
    (ogg, pcm.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect())
}

/// Decodes a file pushed `piece` bytes at a time, as the player does;
/// errors after the headers are skipped as the player skips them.
fn decode_in_pieces(file: &[u8], piece: usize) -> (Option<Info>, Vec<f32>, Option<Error>, Decoder) {
    let mut d = Decoder::new();
    let mut out = Vec::new();
    let mut at = 0;
    let mut error = None;
    let mut steps = 0usize;
    loop {
        steps += 1;
        assert!(steps < 10_000_000, "no progress");
        match d.next(&mut out) {
            Ok(Some(_)) => {}
            Ok(None) if d.finished() || at == file.len() => break,
            Ok(None) => {
                let end = (at + piece).min(file.len());
                at += d.push(&file[at..end]);
            }
            Err(e) => {
                error = Some(e);
                if d.finished() {
                    // A header's error stays: stop.
                    break;
                }
            }
        }
    }
    (d.info().cloned(), out, error, d)
}

#[test]
fn the_reference_encoder_s_files_decode_as_libvorbis_decodes_them() {
    let mut worst_diff = 0f32;
    let mut worst_snr = f64::INFINITY;
    for (name, rate, channels, frames) in ALL {
        let (ogg, want) = fixture(name);
        let (info, got) = decode(&ogg, 1 << 24).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!((info.rate, info.channels), (rate, channels), "{name}");
        assert_eq!(want.len(), frames * channels, "{name}: the reference's length");
        assert_eq!(got.len(), want.len(), "{name}: samples");
        let mut diff = 0f32;
        let mut at = 0;
        let (mut signal, mut noise) = (0f64, 0f64);
        for (i, (&a, &b)) in got.iter().zip(&want).enumerate() {
            let d = (a - b).abs();
            if d > diff {
                diff = d;
                at = i;
            }
            signal += f64::from(b) * f64::from(b);
            noise += f64::from(a - b) * f64::from(a - b);
        }
        let snr = if noise == 0.0 { f64::INFINITY } else { 10.0 * (signal / noise).log10() };
        println!("{name:16} max |diff| {diff:.3e} (sample {at}), SNR {snr:.1} dB");
        assert!(diff <= TOLERANCE, "{name}: sample {at} is {}, libvorbis gives {}", got[at], want[at]);
        worst_diff = worst_diff.max(diff);
        if signal > 0.0 {
            worst_snr = worst_snr.min(snr);
        }
    }
    println!("worst max |diff| {worst_diff:.3e}, worst SNR {worst_snr:.1} dB");
}

#[test]
fn the_files_reach_every_part_the_encoder_writes() {
    let mut blocks = [0u64; 2];
    let mut switches = [0u64; 2];
    let mut floors = [0u64; 3];
    let mut residues = [0u64; 3];
    let mut coupled = 0;
    for (name, ..) in ALL {
        let (ogg, _) = fixture(name);
        let (_, _, error, d) = decode_in_pieces(&ogg, 4096);
        assert!(error.is_none() && d.finished(), "{name}");
        let s = d.stats().unwrap();
        for i in 0..2 {
            blocks[i] += s.blocks[i];
            switches[i] += s.switches[i];
        }
        for i in 0..3 {
            floors[i] += s.floors[i];
            residues[i] += s.residues[i];
        }
        coupled += s.coupled;
    }
    println!("blocks {blocks:?} switches {switches:?} floors {floors:?} residues {residues:?} coupled {coupled}");
    assert!(blocks[0] > 0 && blocks[1] > 0, "short and long blocks");
    assert!(switches[0] > 0 && switches[1] > 0, "switches both ways");
    assert!(floors[1] > 0 && floors[2] > 0, "floor 1 used and unused");
    assert!(residues[1] > 0 && residues[2] > 0, "residues 1 and 2");
    assert!(coupled > 0, "coupling");
}

#[test]
fn pieces_of_any_size_give_the_same_samples() {
    for (name, ..) in ALL {
        let (ogg, _) = fixture(name);
        let (_, whole) = decode(&ogg, 1 << 24).unwrap();
        for piece in [1usize, 7, 4096] {
            let (info, got, error, _) = decode_in_pieces(&ogg, piece);
            assert!(info.is_some() && error.is_none(), "{name} by {piece}: {error:?}");
            assert!(got == whole, "{name} by {piece}: {} samples, not {}", got.len(), whole.len());
        }
    }
}

#[test]
fn sixteen_bits_are_the_floats_rounded_and_clipped() {
    let (ogg, _) = fixture("square-22k");
    let (_, f) = decode(&ogg, 1 << 24).unwrap();
    let (_, i) = decode_i16(&ogg, 1 << 24).unwrap();
    assert_eq!(f.len(), i.len());
    assert!(f.iter().any(|&x| x > 1.0), "the square wave overshoots");
    assert!(i.iter().any(|&x| x == 32767));
    for (&a, &b) in f.iter().zip(&i) {
        let want = (f64::from(a * 32768.0)).round_ties_even().clamp(-32768.0, 32767.0) as i16;
        assert_eq!(b, want, "{a}");
    }
    assert_eq!(ogg::to_i16(f32::NAN), 0);
    assert_eq!(ogg::to_i16(0.5 / 32768.0), 0);
    assert_eq!(ogg::to_i16(1.5 / 32768.0), 2);
    assert_eq!(ogg::to_i16(-1.5 / 32768.0), -2);
    assert_eq!(ogg::to_i16(-7.0), -32768);
    // And the streaming 16-bit call gives the same.
    let mut d = Decoder::new();
    d.push(&ogg);
    let mut s = Vec::new();
    while d.next_i16(&mut s).unwrap().is_some() {}
    assert!(d.finished() && s == i);
}

#[test]
fn a_truncated_file_gives_a_prefix_or_an_error() {
    let mut cuts = 0;
    for (name, ..) in ALL {
        let (ogg, _) = fixture(name);
        let (_, whole) = decode(&ogg, 1 << 24).unwrap();
        let step = (ogg.len() / 150).max(1);
        for cut in (0..ogg.len()).step_by(step).chain([1, 26, 27, 28, 57, 58, ogg.len() - 1]) {
            cuts += 1;
            match decode(&ogg[..cut], 1 << 24) {
                Ok((_, got)) => assert!(got.len() <= whole.len() && got[..] == whole[..got.len()], "{name} cut at {cut}"),
                Err(e) => assert!(matches!(e, Error::Truncated | Error::NotVorbis), "{name} cut at {cut}: {e:?}"),
            }
            // And as the player would read it.
            let (_, got, error, _) = decode_in_pieces(&ogg[..cut], 4096);
            assert!(error.is_none() || got.is_empty(), "{name} cut at {cut}: {error:?}");
            assert!(got[..] == whole[..got.len()], "{name} cut at {cut}, in pieces");
        }
    }
    println!("{cuts} cuts");
}

/// Recomputes the CRC of every page of an Ogg file (after a change).
fn fix_crcs(file: &mut [u8]) {
    let mut at = 0;
    while at + 27 <= file.len() && &file[at..at + 4] == b"OggS" {
        let segments = usize::from(file[at + 26]);
        if at + 27 + segments > file.len() {
            break;
        }
        let body: usize = file[at + 27..at + 27 + segments].iter().map(|&b| usize::from(b)).sum();
        let end = (at + 27 + segments + body).min(file.len());
        file[at + 22..at + 26].fill(0);
        let crc = ogg::crc32(&file[at..end]);
        file[at + 22..at + 26].copy_from_slice(&crc.to_le_bytes());
        at = end;
    }
}

/// The pages' starts.
fn pages(file: &[u8]) -> Vec<usize> {
    let mut v = Vec::new();
    let mut at = 0;
    while at + 27 <= file.len() {
        v.push(at);
        let segments = usize::from(file[at + 26]);
        let body: usize = file[at + 27..at + 27 + segments].iter().map(|&b| usize::from(b)).sum();
        at += 27 + segments + body;
    }
    v
}

#[test]
fn a_stream_that_begins_late_is_trimmed_at_the_start() {
    // Every granule position 100 lower: the stream claims to begin 100
    // samples into its first block, and the excess goes from the start -
    // unless the first audio page is also the last, when it goes from the
    // end (appendix A.2; libvorbis the same).
    let mut both = [0, 0];
    for (name, ..) in ALL {
        let (ogg, _) = fixture(name);
        let (info, whole) = decode(&ogg, 1 << 24).unwrap();
        let c = info.channels;
        if whole.len() < 200 * c {
            continue;
        }
        let mut moved = ogg.clone();
        let starts = pages(&ogg);
        for &p in &starts[2..] {
            let g = i64::from_le_bytes(moved[p + 6..p + 14].try_into().unwrap());
            moved[p + 6..p + 14].copy_from_slice(&(g - 100).to_le_bytes());
        }
        fix_crcs(&mut moved);
        let (_, got) = decode(&moved, 1 << 24).unwrap();
        assert_eq!(got.len(), whole.len() - 100 * c, "{name}");
        let single = ogg[starts[2] + 5] & 4 != 0;
        if single {
            assert!(got[..] == whole[..whole.len() - 100 * c], "{name}");
        } else {
            assert!(got[..] == whole[100 * c..], "{name}");
        }
        both[single as usize] += 1;
    }
    println!("{} files trimmed at the start, {} at the end", both[0], both[1]);
    assert!(both[0] > 0 && both[1] > 0);
}

#[test]
fn a_chained_file_ends_with_its_first_stream() {
    let (a, _) = fixture("chord-stereo");
    let (mut b, _) = fixture("tiny");
    // Another serial number for the second stream.
    for p in pages(&b) {
        b[p + 14] ^= 0x55;
    }
    fix_crcs(&mut b);
    let mut both = a.clone();
    both.extend_from_slice(&b);
    let (_, first) = decode(&a, 1 << 24).unwrap();
    let (_, got) = decode(&both, 1 << 24).unwrap();
    assert!(got == first);
    let (_, got, error, d) = decode_in_pieces(&both, 999);
    assert!(got == first && error.is_none() && d.finished());
}

#[test]
fn what_is_not_vorbis_says_so() {
    assert_eq!(decode(&[], 100).unwrap_err(), Error::NotVorbis);
    assert_eq!(decode(b"RIFF....WAVEfmt ", 100).unwrap_err(), Error::NotVorbis);
    // An Ogg stream of another codec.
    let (mut ogg, _) = fixture("tiny");
    ogg[28..35].copy_from_slice(b"\x01vorbiz");
    fix_crcs(&mut ogg);
    assert_eq!(decode(&ogg, 100).unwrap_err(), Error::NotVorbis);
}

#[test]
fn comments_are_read() {
    let (ogg, _) = fixture("tiny");
    let (_, _, _, d) = decode_in_pieces(&ogg, 4096);
    let c = d.comments().unwrap();
    assert!(c.vendor.starts_with("Xiph.Org libVorbis"), "{}", c.vendor);
    assert_eq!(c.tags, ["TITLE=vorbis-fixtures.py"]);
}

/// A small generator of pseudo-random numbers (xorshift64*), seeded, so
/// that every run tries the same inputs.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Changes `file` in one of several ways, mostly within the headers and
/// first pages where most of the decoder's decisions are, and then
/// (usually) gives its pages right CRCs so that the change gets past the
/// Ogg layer.
fn mutate(rng: &mut Rng, file: &mut Vec<u8>) {
    // Half the time only the audio pages (after the headers' two pages),
    // so that the setup survives and the packets' decoding is reached.
    let audio = pages(file).get(2).copied().filter(|_| rng.below(2) == 0);
    for _ in 0..1 + rng.below(4) {
        if file.is_empty() {
            return;
        }
        let len = file.len();
        let at = match audio {
            Some(from) if from < len => from + rng.below(len - from),
            _ if rng.below(3) == 0 => rng.below(len),
            _ => rng.below(len.min(6000)),
        };
        match rng.below(6) {
            0 => file[at] ^= 1 << rng.below(8),
            1 => file[at] = rng.next() as u8,
            2 => {
                // A run of bytes set to one value (0, 255 or random).
                let v = [0u8, 255, rng.next() as u8][rng.below(3)];
                let n = rng.below(16).min(len - at);
                file[at..at + n].fill(v);
            }
            3 => {
                let n = rng.below(8).min(len - at);
                file.drain(at..at + n);
            }
            4 => {
                for _ in 0..rng.below(8) {
                    file.insert(at, rng.next() as u8);
                }
            }
            _ => file[at] = file[at].wrapping_add(1 + rng.below(3) as u8),
        }
    }
    if rng.below(8) != 0 {
        // Lacing values may now be wrong for the bytes after them; the
        // CRCs are computed for whatever the lacing says.
        fix_crcs(file);
    }
}

#[test]
fn corrupted_files_never_panic() {
    // Flipped bits with the CRCs left wrong: pages are refused, the rest
    // decodes.
    let mut rng = Rng(0x5eed_0238);
    for (name, ..) in ALL {
        let (ogg, _) = fixture(name);
        for _ in 0..20 {
            let mut bad = ogg.clone();
            for _ in 0..1 + rng.below(10) {
                let at = rng.below(bad.len());
                bad[at] ^= 1 << rng.below(8);
            }
            let _ = decode(&bad, 1 << 20);
            let _ = decode_in_pieces(&bad, 1 + rng.below(5000));
        }
    }
}

/// The fuzzing loop: VORBIS_FUZZ inputs (2000 by default) made by
/// mutating the fixtures, each decoded whole and in pieces. A panic is
/// caught, its input written to target/vorbis-crash-N.ogg, and the test
/// fails.
#[test]
fn mutated_fixtures_never_panic() {
    let iterations: usize = std::env::var("VORBIS_FUZZ").ok().and_then(|v| v.parse().ok()).unwrap_or(2000);
    let files: Vec<Vec<u8>> = ALL.iter().map(|(name, ..)| fixture(name).0).collect();
    let mut rng = Rng(0x0238_f022);
    let mut crashes = 0;
    let mut decoded = 0usize;
    let mut refused = 0usize;
    for i in 0..iterations {
        let base = &files[rng.below(files.len())];
        // Mostly the first 16 KiB: headers and the first audio pages.
        let keep = if rng.below(4) == 0 { base.len() } else { base.len().min(16384) };
        let mut input = base[..keep].to_vec();
        mutate(&mut rng, &mut input);
        let piece = 1 + rng.below(3000);
        let r = std::panic::catch_unwind(|| {
            let a = decode(&input, 1 << 16);
            let _ = decode_in_pieces(&input, piece);
            a.is_ok()
        });
        match r {
            Ok(true) => decoded += 1,
            Ok(false) => refused += 1,
            Err(_) => {
                let path = format!("{}/target/vorbis-crash-{crashes}.ogg", env!("CARGO_MANIFEST_DIR"));
                fs::write(&path, &input).unwrap();
                println!("input {i} panicked: written to {path}");
                crashes += 1;
            }
        }
    }
    println!("{iterations} inputs: {decoded} decoded, {refused} refused, {crashes} panics");
    assert_eq!(crashes, 0);
}

/// Writes bits as Vorbis packs them: low bit first.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    bit: usize,
}

impl BitWriter {
    fn put(&mut self, value: u64, n: u32) {
        for i in 0..n {
            if self.bit % 8 == 0 {
                self.bytes.push(0);
            }
            if value >> i & 1 != 0 {
                *self.bytes.last_mut().unwrap() |= 1 << (self.bit % 8);
            }
            self.bit += 1;
        }
    }
}

/// Codeword lengths of a complete code of `n` leaves (at most 32 deep),
/// in a random order: split random leaves of a tree.
fn random_lengths(rng: &mut Rng, n: usize) -> Vec<u8> {
    let mut leaves = vec![0u8];
    while leaves.len() < n {
        let i = rng.below(leaves.len());
        if leaves[i] >= 32 {
            continue;
        }
        leaves[i] += 1;
        leaves.push(leaves[i]);
    }
    for i in (1..leaves.len()).rev() {
        leaves.swap(i, rng.below(i + 1));
    }
    leaves
}

/// A random setup header that is mostly valid - every kind of codebook,
/// floor, residue and mapping - for a stream of `channels`. Returns the
/// packet and how many books have vectors.
fn random_setup(rng: &mut Rng, channels: usize) -> Vec<u8> {
    let mut w = BitWriter::default();
    for &b in b"\x05vorbis" {
        w.put(u64::from(b), 8);
    }
    let books = 1 + rng.below(6);
    w.put(books as u64 - 1, 8);
    // (dimensions, entries, has vectors) of each book.
    let mut info = Vec::new();
    for i in 0..books {
        let dims = 1 + rng.below(4);
        let entries = if rng.below(10) == 0 { 1 } else { 2 + rng.below(80) };
        w.put(0x56_43_42, 24);
        w.put(dims as u64, 16);
        w.put(entries as u64, 24);
        let ordered = rng.below(4) == 0;
        let sparse = !ordered && rng.below(3) == 0;
        let used: Vec<bool> = (0..entries).map(|_| !sparse || rng.below(4) != 0).collect();
        let count = used.iter().filter(|&&u| u).count();
        let mut lengths = if count == 1 { vec![1 + rng.below(3) as u8] } else { random_lengths(rng, count) };
        if count == 0 {
            lengths.clear();
        }
        w.put(ordered as u64, 1);
        if ordered {
            let mut l = if count == 1 { lengths.clone() } else { random_lengths(rng, entries) };
            l.sort();
            if entries == 1 {
                l = vec![1];
            }
            w.put(u64::from(l[0]) - 1, 5);
            let mut at = 0;
            let mut len = l[0];
            while at < entries {
                let run = l[at..].iter().take_while(|&&x| x == len).count();
                w.put(run as u64, crate::bits::ilog((entries - at) as u32));
                at += run;
                len += 1;
            }
        } else {
            w.put(sparse as u64, 1);
            let mut next = lengths.iter();
            for &u in &used {
                if sparse {
                    w.put(u as u64, 1);
                }
                if u {
                    w.put(u64::from(*next.next().unwrap_or(&1)) - 1, 5);
                }
            }
        }
        let lookup = if i == 0 { 1 + rng.below(2) } else { rng.below(3) };
        w.put(lookup as u64, 4);
        if lookup > 0 {
            // Small floats: mantissa below 2^10, exponent near 788 - 10.
            for _ in 0..2 {
                let sign = rng.below(2) as u64;
                w.put(rng.below(1024) as u64 | (775 + rng.below(10) as u64) << 21 | sign << 31, 32);
            }
            let bits = 1 + rng.below(8);
            w.put(bits as u64 - 1, 4);
            w.put(rng.below(2) as u64, 1);
            let values = if lookup == 1 { crate::codebook::lookup1_values(entries, dims) } else { entries * dims };
            for _ in 0..values {
                w.put(rng.below(1 << bits) as u64, bits as u32);
            }
        }
        info.push((dims, entries, lookup > 0));
    }
    let vector_books: Vec<usize> = (0..books).filter(|&i| info[i].2).collect();
    let pick_vector = |rng: &mut Rng| vector_books[rng.below(vector_books.len())] as u64;
    // Time placeholders.
    w.put(0, 6);
    w.put(0, 16);
    let floors = 1 + rng.below(3);
    w.put(floors as u64 - 1, 6);
    for _ in 0..floors {
        if rng.below(2) == 0 {
            w.put(0, 16);
            w.put(1 + rng.below(30) as u64, 8); // order
            w.put(4000 + rng.below(44000) as u64, 16); // rate
            w.put(16 + rng.below(300) as u64, 16); // bark map size
            w.put(1 + rng.below(20) as u64, 6); // amplitude bits
            w.put(rng.below(256) as u64, 8); // amplitude offset
            let n = 1 + rng.below(3);
            w.put(n as u64 - 1, 4);
            for _ in 0..n {
                w.put(pick_vector(rng), 8);
            }
        } else {
            w.put(1, 16);
            let partitions = rng.below(6);
            w.put(partitions as u64, 5);
            let classes = 1 + rng.below(3);
            let class_of: Vec<usize> = (0..partitions).map(|_| rng.below(classes)).collect();
            for &c in &class_of {
                w.put(c as u64, 4);
            }
            let max_class = class_of.iter().copied().max().map_or(0, |c| c + 1);
            let mut dims = Vec::new();
            for _ in 0..max_class {
                let d = 1 + rng.below(4);
                dims.push(d);
                w.put(d as u64 - 1, 3);
                let sub = rng.below(3);
                w.put(sub as u64, 2);
                if sub > 0 {
                    w.put(rng.below(books) as u64, 8);
                }
                for _ in 0..1 << sub {
                    w.put(rng.below(books + 1) as u64, 8);
                }
            }
            w.put(rng.below(4) as u64, 2); // multiplier - 1
            // Room for every point at a place of its own.
            let rangebits = 6 + rng.below(7);
            w.put(rangebits as u64, 4);
            let mut seen = std::collections::BTreeSet::from([0u64, 1 << rangebits]);
            for &c in &class_of {
                for _ in 0..dims[c] {
                    let mut x = rng.below(1 << rangebits) as u64;
                    while !seen.insert(x) {
                        x = rng.below(1 << rangebits) as u64;
                    }
                    w.put(x, rangebits as u32);
                }
            }
        }
    }
    let residues = 1 + rng.below(3);
    w.put(residues as u64 - 1, 6);
    for _ in 0..residues {
        w.put(rng.below(3) as u64, 16);
        let begin = rng.below(64);
        w.put(begin as u64, 24);
        w.put((begin + rng.below(3000)) as u64, 24);
        w.put(rng.below(40) as u64, 24); // partition size - 1
        // A class book whose entries hold classes^dimensions.
        let cb = rng.below(books);
        let (d, e, _) = info[cb];
        let mut classes = 1 + rng.below(4);
        while classes > 1 && classes.pow(d as u32) > e {
            classes -= 1;
        }
        w.put(classes as u64 - 1, 6);
        w.put(cb as u64, 8);
        let cascades: Vec<u64> = (0..classes).map(|_| rng.below(256) as u64).collect();
        for &c in &cascades {
            w.put(c & 7, 3);
            w.put((c >> 3 != 0) as u64, 1);
            if c >> 3 != 0 {
                w.put(c >> 3, 5);
            }
        }
        for &c in &cascades {
            for j in 0..8 {
                if c >> j & 1 != 0 {
                    w.put(pick_vector(rng), 8);
                }
            }
        }
    }
    let mappings = 1 + rng.below(2);
    w.put(mappings as u64 - 1, 6);
    for _ in 0..mappings {
        w.put(0, 16);
        let submaps = 1 + rng.below(2);
        w.put((submaps > 1) as u64, 1);
        if submaps > 1 {
            w.put(submaps as u64 - 1, 4);
        }
        let bits = crate::bits::ilog(channels as u32 - 1);
        if channels > 1 && rng.below(2) == 0 {
            w.put(1, 1);
            let steps = 1 + rng.below(3);
            w.put(steps as u64 - 1, 8);
            for _ in 0..steps {
                let m = rng.below(channels);
                let a = (m + 1 + rng.below(channels - 1)) % channels;
                w.put(m as u64, bits);
                w.put(a as u64, bits);
            }
        } else {
            w.put(0, 1);
        }
        w.put(0, 2);
        if submaps > 1 {
            for _ in 0..channels {
                w.put(rng.below(submaps) as u64, 4);
            }
        }
        for _ in 0..submaps {
            w.put(0, 8);
            w.put(rng.below(floors) as u64, 8);
            w.put(rng.below(residues) as u64, 8);
        }
    }
    let modes = 1 + rng.below(3);
    w.put(modes as u64 - 1, 6);
    for _ in 0..modes {
        w.put(rng.below(2) as u64, 1);
        w.put(0, 16);
        w.put(0, 16);
        w.put(rng.below(mappings) as u64, 8);
    }
    w.put(1, 1);
    w.bytes
}

/// Random setups of every kind - floor 0 and residue 0 included, which
/// no fixture has - with random audio packets: nothing may panic, and
/// the parts no fixture reaches must be reached.
#[test]
fn random_setups_and_packets_never_panic() {
    let streams: usize = std::env::var("VORBIS_SETUPS").ok().and_then(|v| v.parse().ok()).unwrap_or(3000);
    let mut rng = Rng(0x0238_5e7u64);
    let mut accepted = 0;
    let mut floors = [0u64; 3];
    let mut residues = [0u64; 3];
    for _ in 0..streams {
        let channels = 1 + rng.below(4);
        let b0 = 6 + rng.below(4);
        let b1 = b0 + rng.below(3);
        let info = Info { channels, rate: 44100, bitrate_maximum: 0, bitrate_nominal: 0, bitrate_minimum: 0, blocksize: [1 << b0, 1 << b1] };
        let mut packet = random_setup(&mut rng, channels);
        if rng.below(4) == 0 {
            // And now and then a broken one.
            let at = 7 + rng.below(packet.len() - 7);
            packet[at] ^= 1 << rng.below(8);
        }
        let Ok(setup) = setup::read_setup(&packet, &info) else { continue };
        accepted += 1;
        let mut s = decoder::Synthesis::new(info, setup);
        let mut out = Vec::new();
        for _ in 0..12 {
            let mut p: Vec<u8> = (0..rng.below(400)).map(|_| rng.next() as u8).collect();
            if let Some(first) = p.first_mut() {
                *first &= !1;
            }
            let _ = s.decode(&p, &mut out);
            assert!(out.iter().all(|x| x.is_finite()));
            out.clear();
        }
        for i in 0..3 {
            floors[i] += s.stats.floors[i];
            residues[i] += s.stats.residues[i];
        }
    }
    println!("{streams} setups, {accepted} accepted; floors used 0/1/unused {floors:?}; residues {residues:?}");
    assert!(accepted > streams / 3);
    assert!(floors[0] > 0 && floors[1] > 0 && residues.iter().all(|&r| r > 0));
}

/// audio-test.sh's fixture (k238-3, tools/vorbis-tone.py: libvorbisenc's):
/// decoded here, exactly half a second at 48 kHz - the end trimmed by
/// the last granule - of 660 Hz, about as loud as it was made.
#[test]
fn the_audio_tests_tone_is_half_a_second_of_660_hz() {
    let file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/tone660.ogg")).unwrap();
    let (info, out) = decode_i16(&file, usize::MAX).unwrap();
    assert_eq!((info.rate, info.channels), (48000, 1));
    assert_eq!(out.len(), 24000);
    // Upward zero crossings in the middle 250 ms: 165, within 1%.
    let middle = &out[6000..18000];
    let crossings = middle.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    assert!((163..=167).contains(&crossings), "{crossings} crossings in 250 ms");
    let peak = middle.iter().map(|s| s.unsigned_abs()).max().unwrap();
    assert!((7400..=9000).contains(&peak), "peak {peak}");
}
