//! The decoder against the reference encoder (libFLAC, through
//! libsndfile: tools/flac-fixtures.py): each testdata/NAME.flac must
//! give NAME.pcm's samples exactly.

use super::*;
use std::fs;

fn fixture(name: &str) -> (Vec<u8>, Vec<i32>) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/");
    let flac = fs::read(format!("{dir}{name}.flac")).unwrap();
    let pcm = fs::read(format!("{dir}{name}.pcm")).unwrap();
    (flac, pcm.chunks(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect())
}

const ALL: [(&str, u32, u8, u8); 7] = [
    ("tone24", 44_100, 2, 24),
    ("stereo16", 44_100, 2, 16),
    ("stereo16-fast", 44_100, 2, 16),
    ("stereo16-best", 44_100, 2, 16),
    ("stereo24", 48_000, 2, 24),
    ("mono8", 8_000, 1, 8),
    ("short16", 22_050, 1, 16),
];

#[test]
fn the_reference_encoder_s_files_decode_sample_for_sample() {
    for (name, rate, channels, bits) in ALL {
        let (flac, want) = fixture(name);
        let (info, got) = decode(&flac, 1 << 24).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!((info.rate, info.channels, info.bits), (rate, channels, bits), "{name}");
        assert_eq!(info.total as usize * usize::from(channels), want.len(), "{name}: STREAMINFO's length");
        assert_eq!(got.len(), want.len(), "{name}");
        if let Some(n) = got.iter().zip(&want).position(|(a, b)| a != b) {
            panic!("{name}: sample {n} is {}, not {}", got[n], want[n]);
        }
    }
}

#[test]
fn every_kind_of_subframe_is_in_the_files() {
    // The fixtures are only a test of what they hold: count the
    // subframe types the decoder met (by decoding again, by hand).
    let mut kinds = std::collections::BTreeSet::new();
    let mut stereo = std::collections::BTreeSet::new();
    for (name, ..) in ALL {
        let (flac, _) = fixture(name);
        let (info, mut at) = header(&flac).unwrap().unwrap();
        while at < flac.len() {
            stereo.insert(flac[at + 3] >> 4);
            // The first subframe's type: after the header's CRC-8.
            let mut b = Bits::new(&flac[at..]);
            b.read(32).unwrap();
            let first = b.read(8).unwrap() as u8;
            for _ in 0..first.leading_ones().saturating_sub(1) {
                b.read(8).unwrap();
            }
            match flac[at + 2] >> 4 {
                6 => drop(b.read(8)),
                7 => drop(b.read(16)),
                _ => {}
            }
            b.read(8).unwrap();
            b.read(1).unwrap();
            let kind = b.read(6).unwrap();
            kinds.insert(match kind {
                0 => "constant",
                1 => "verbatim",
                8..=12 => "fixed",
                _ => "lpc",
            });
            at += decode_frame(&flac[at..], &info, &mut Vec::new()).unwrap().0;
        }
    }
    assert_eq!(kinds.into_iter().collect::<Vec<_>>(), ["constant", "fixed", "lpc", "verbatim"]);
    // Independent (mono 0, stereo 1) and at least one way of
    // decorrelating stereo (8 to 10).
    assert!(stereo.iter().any(|&c| (8..=10).contains(&c)), "assignments {stereo:?}");
}

#[test]
fn a_file_fed_a_piece_at_a_time_gives_the_same() {
    // As `play` reads: the bytes come in pieces; a frame not yet whole
    // is "more needed", never an error.
    let (flac, want) = fixture("stereo16");
    for piece in [1, 7, 100, 4096] {
        let mut pending = Vec::new();
        let mut info = None;
        let mut out = Vec::new();
        for chunk in flac.chunks(piece) {
            pending.extend_from_slice(chunk);
            if info.is_none() {
                match header(&pending).unwrap() {
                    None => continue,
                    Some((found, at)) => {
                        info = Some(found);
                        pending.drain(..at);
                    }
                }
            }
            while let Some((used, _)) = frame(&pending, info.as_ref().unwrap(), &mut out).unwrap() {
                pending.drain(..used);
            }
        }
        assert!(pending.is_empty(), "{piece}: {} bytes left", pending.len());
        assert_eq!(out, want, "fed {piece} bytes at a time");
    }
}

#[test]
fn damage_is_an_error_not_a_panic_nor_wrong_samples() {
    let (flac, want) = fixture("stereo16");
    let (_, start) = header(&flac).unwrap().unwrap();
    // Every bit of the first frames flipped, one at a time: a CRC
    // catches each, so no flip may give samples other than the file's.
    for at in start..start + 600 {
        for bit in 0..8 {
            let mut damaged = flac.clone();
            damaged[at] ^= 1 << bit;
            if let Ok((_, got)) = decode(&damaged, 1 << 24) {
                assert_eq!(got, want, "byte {at} bit {bit}: different samples, no error");
            }
        }
    }
    // Cut short anywhere: an error (or, at a frame's end, fewer samples).
    for length in 0..flac.len() {
        if let Ok((_, got)) = decode(&flac[..length], 1 << 24) {
            assert!(got.len() < want.len() && want.starts_with(&got));
        }
    }
}

#[test]
fn headers() {
    assert_eq!(header(b"fL"), Ok(None), "not yet known");
    assert_eq!(header(b"RIFF....WAVE"), Err(Error::NotFlac));
    assert_eq!(header(b"fLaX"), Err(Error::NotFlac));
    let (flac, _) = fixture("short16");
    // An ID3v2 tag before it, as some programs write.
    let mut tagged = b"ID3\x04\x00\x00\x00\x00\x00\x05hello".to_vec();
    tagged.extend_from_slice(&flac);
    assert_eq!(header(&tagged).unwrap().unwrap().1, header(&flac).unwrap().unwrap().1 + 15);
    assert_eq!(decode(&tagged, 100).unwrap(), decode(&flac, 100).unwrap());
    // The sample limit.
    assert_eq!(decode(&flac, 3), Err(Error::Corrupt("more samples than allowed")));
}

#[test]
fn crcs_match_the_specification_s_check_values() {
    // "123456789": CRC-8 (poly 0x07) is 0xF4, CRC-16/UMTS (poly 0x8005,
    // no reflection, start 0) 0xFEE8.
    assert_eq!(crc8(b"123456789"), 0xf4);
    assert_eq!(crc16(b"123456789"), 0xfee8);
}

#[test]
fn samples_made_16_bits() {
    assert_eq!(to_i16(0x7f_ffff, 24), 0x7fff);
    assert_eq!(to_i16(-0x80_0000, 24), -0x8000);
    assert_eq!(to_i16(127, 8), 127 << 8);
    assert_eq!(to_i16(-1234, 16), -1234);
}
