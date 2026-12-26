//! Headers built here for each encoding, and the conversions against
//! G.711's decoder tables (values from ITU-T G.711's tables, as every
//! decoder gives them: mu-law 0x00 is -32124, A-law 0x00 is -5504).

use super::*;

/// A WAV file: "fmt " of `tag` (wrapped in an extensible chunk when
/// `extensible`), a LIST chunk of odd length before the data (padded,
/// as RIFF says), then `data`.
fn file(tag: u16, extensible: bool, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
    let mut fmt = Vec::new();
    let block = channels * bits / 8;
    fmt.extend_from_slice(&(if extensible { 0xFFFEu16 } else { tag }).to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
    fmt.extend_from_slice(&block.to_le_bytes());
    fmt.extend_from_slice(&bits.to_le_bytes());
    if extensible {
        fmt.extend_from_slice(&22u16.to_le_bytes()); // the extension's size
        fmt.extend_from_slice(&bits.to_le_bytes()); // valid bits
        fmt.extend_from_slice(&3u32.to_le_bytes()); // channel mask
        fmt.extend_from_slice(&tag.to_le_bytes()); // the GUID: tag, then
        fmt.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF\0\0\0\0WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    out.extend_from_slice(&fmt);
    out.extend_from_slice(b"LIST\x03\0\0\0abc\0");
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    let riff = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff.to_le_bytes());
    out
}

fn read(bytes: &[u8]) -> (Format, Vec<u8>) {
    let (format, start) = header(bytes).unwrap().unwrap();
    let mut out = Vec::new();
    convert(&format, &bytes[start..start + format.length as usize], &mut out);
    (format, out)
}

fn i16s(bytes: &[u8]) -> Vec<i16> {
    bytes.chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
}

fn i32s(bytes: &[u8]) -> Vec<i32> {
    bytes.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

#[test]
fn pcm_16_24_32_pass_through() {
    for bits in [16u16, 24, 32] {
        for extensible in [false, true] {
            let data: Vec<u8> = (0..(bits / 8 * 2 * 3) as u8).collect();
            let (f, out) = read(&file(1, extensible, 2, 44_100, bits, &data));
            assert_eq!((f.encoding, f.rate, f.channels, f.bits), (Encoding::Pcm, 44_100, 2, bits as u8));
            assert_eq!((f.sent_bits(), f.frame(), f.frames()), (bits as u8, usize::from(bits / 4), 3));
            assert_eq!(out, data);
        }
    }
    assert_eq!(read(&file(1, false, 1, 8000, 16, &[0, 0])).0.describe(), None);
    assert_eq!(read(&file(1, false, 1, 8000, 24, &[0, 0, 0])).0.describe().as_deref(), Some("24-bit"));
}

#[test]
fn unsigned_8_bit() {
    let (f, out) = read(&file(1, false, 1, 11_025, 8, &[0, 128, 255, 129]));
    assert_eq!((f.encoding, f.sent_bits(), f.frame()), (Encoding::Unsigned8, 16, 1));
    assert_eq!(i16s(&out), [-32768, 0, 32512, 256]);
    assert_eq!(f.describe().as_deref(), Some("8-bit"));
    // The same in an extensible chunk.
    assert_eq!(read(&file(1, true, 1, 11_025, 8, &[0, 128])).1, out[..4]);
}

#[test]
fn float_32_and_64() {
    let values = [0.0f64, 0.5, -0.5, 1.0, -1.0, 2.0, -3.0, f64::NAN];
    let want = [0, 1 << 30, -(1 << 30), i32::MAX, i32::MIN, i32::MAX, i32::MIN, 0];
    let mut data32 = Vec::new();
    let mut data64 = Vec::new();
    for v in values {
        data32.extend_from_slice(&(v as f32).to_le_bytes());
        data64.extend_from_slice(&v.to_le_bytes());
    }
    for extensible in [false, true] {
        let (f, out) = read(&file(3, extensible, 2, 48_000, 32, &data32));
        assert_eq!((f.encoding, f.sent_bits(), f.frame(), f.frames()), (Encoding::Float, 32, 8, 4));
        assert_eq!(i32s(&out), want);
        assert_eq!(f.describe().as_deref(), Some("32-bit float"));
        let (f, out) = read(&file(3, extensible, 2, 48_000, 64, &data64));
        assert_eq!((f.encoding, f.sent_bits(), f.frame(), f.frames()), (Encoding::Float, 32, 16, 4));
        assert_eq!(i32s(&out), want);
        assert_eq!(f.describe().as_deref(), Some("64-bit float"));
    }
}

#[test]
fn g711_tables() {
    // mu-law: silence at 0xFF and 0x7F, the ends at 0x00 and 0x80.
    assert_eq!([mulaw(0xFF), mulaw(0x7F), mulaw(0x00), mulaw(0x80), mulaw(0x01), mulaw(0xFE)], [0, 0, -32124, 32124, -31100, 8]);
    // A-law: the smallest steps at 0xD5 and 0x55, the ends at 0xAA and 0x2A.
    assert_eq!([alaw(0xD5), alaw(0x55), alaw(0xAA), alaw(0x2A), alaw(0x00), alaw(0x80)], [8, -8, 32256, -32256, -5504, 5504]);
    // Both are symmetric (the sign bit flips only the sign) and grow
    // with the code, each segment's steps twice the last's.
    for b in 0..=0x7Fu8 {
        assert_eq!(mulaw(b), -mulaw(b | 0x80));
        assert_eq!(alaw(b), -alaw(b | 0x80));
    }
    let up: Vec<i16> = (0..=0x7Fu8).rev().map(|b| mulaw(b | 0x80)).collect();
    assert!(up.windows(2).all(|w| w[0] < w[1]));
    let up: Vec<i16> = (0..=0x7Fu8).map(|b| alaw((b | 0x80) ^ 0x55)).collect();
    assert!(up.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn g711_files() {
    let (f, out) = read(&file(7, false, 1, 8000, 8, &[0xFF, 0x80, 0x00]));
    assert_eq!((f.encoding, f.sent_bits(), f.describe().as_deref()), (Encoding::MuLaw, 16, Some("mu-law")));
    assert_eq!(i16s(&out), [0, 32124, -32124]);
    let (f, out) = read(&file(6, true, 1, 8000, 8, &[0xD5, 0xAA]));
    assert_eq!((f.encoding, f.sent_bits(), f.describe().as_deref()), (Encoding::ALaw, 16, Some("A-law")));
    assert_eq!(i16s(&out), [8, 32256]);
}

#[test]
fn refused() {
    let err = |bytes: Vec<u8>| header(&bytes).unwrap_err();
    assert_eq!(err(file(1, false, 1, 8000, 12, &[0, 0])), "only PCM of 8, 16, 24 or 32 bits can be played");
    assert_eq!(err(file(3, false, 1, 8000, 16, &[0, 0])), "only floats of 32 or 64 bits can be played");
    assert_eq!(err(file(7, false, 1, 8000, 16, &[0, 0])), "A-law and mu-law are 8 bits");
    assert_eq!(err(file(2, false, 1, 8000, 4, &[0])), "only PCM, float, A-law and mu-law can be played"); // ADPCM
    assert_eq!(err(file(1, false, 9, 8000, 16, &[0; 18])), "only one to eight channels can be played");
    assert_eq!(err(file(1, false, 1, 0, 16, &[0, 0])), "a rate of 0 Hz");
    let mut short = file(1, true, 1, 8000, 16, &[0, 0]);
    short[16..20].copy_from_slice(&18u32.to_le_bytes()); // fmt says 18 bytes: no GUID
    assert!(header(&short).is_err());
    assert_eq!(err(b"RIFX\0\0\0\0WAVE".to_vec()), "not a WAV file");
}

#[test]
fn read_in_pieces() {
    // Every prefix of the header says "more", never wrong, until the
    // data chunk's own header is all here.
    let whole = file(3, true, 2, 96_000, 64, &[0; 32]);
    let (_, start) = header(&whole).unwrap().unwrap();
    for n in 0..start {
        assert_eq!(header(&whole[..n]), Ok(None), "{n} bytes");
    }
    // A chunk whose length runs past any file is "more", never a panic.
    let mut huge = whole.clone();
    huge[12 + 4..12 + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(header(&huge), Ok(None));
}

/// What `float_to_i32` must give: `as`'s saturating conversion.
fn by_float(x: f64) -> i32 {
    (x * 2_147_483_648.0) as i32
}

fn of_f64(x: f64) -> i32 {
    let b = x.to_bits();
    float_to_i32(b >> 63, ((b >> 52) & 0x7FF) as i32, b & 0xF_FFFF_FFFF_FFFF, 52, 1023)
}

fn of_f32(x: f32) -> i32 {
    let b = x.to_bits();
    float_to_i32(u64::from(b >> 31), i32::from((b >> 23) as u8), u64::from(b & 0x7F_FFFF), 23, 127)
}

#[test]
fn floats_in_integers_are_what_float_arithmetic_gives() {
    let mut special = vec![0.0, -0.0, 1.0, -1.0, 0.999_999_999, -0.999_999_999, 1e-10, -1e-10, 1e-300, 5e-324, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 1e300, -1e300, 0.5, -0.25, 4.656_612_873e-10, -4.656_612_873e-10];
    // And many between -1.5 and 1.5, by a simple generator (no crate).
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for _ in 0..200_000 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        special.push((seed >> 11) as f64 / (1u64 << 53) as f64 * 3.0 - 1.5);
    }
    for x in special {
        assert_eq!(of_f64(x), by_float(x), "f64 {x:e}");
        let y = x as f32;
        assert_eq!(of_f32(y), by_float(f64::from(y)), "f32 {y:e}");
    }
    for b in [0x0000_0001u32, 0x007F_FFFF, 0x0080_0000, 0x3F80_0000, 0x3F7F_FFFF, 0x7F80_0001, 0xFF80_0000] {
        let y = f32::from_bits(b);
        assert_eq!(of_f32(y), by_float(f64::from(y)), "f32 bits {b:#x}");
    }
}

/// audio-k239-k242-1: an extensible chunk's channel mask is kept when it
/// is one for the channels (one bit each, known positions), else 0.
#[test]
fn an_extensible_files_speakers_are_read() {
    let with = |channels: u16, mask: u32| {
        let mut bytes = file(1, true, channels, 48_000, 16, &[0u8; 24]);
        // The mask is 20 bytes into "fmt "'s body: 12 + 8 + 20.
        bytes[40..44].copy_from_slice(&mask.to_le_bytes());
        header(&bytes).unwrap().unwrap().0.mask
    };
    assert_eq!(with(2, 3), 3);
    assert_eq!(with(2, 0x600), 0x600, "the side pair");
    assert_eq!(with(6, 0x3F), 0x3F);
    assert_eq!(with(6, 0x60F), 0x60F, "5.1 with side surrounds");
    assert_eq!(with(1, 3), 0, "two speakers for one channel: the default");
    assert_eq!(with(2, 0x801), 0, "a top speaker: not known");
    assert_eq!(header(&file(1, false, 2, 48_000, 16, &[0u8; 8])).unwrap().unwrap().0.mask, 0, "not extensible");
}
