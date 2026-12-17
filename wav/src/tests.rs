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
    Converter::new(&format).convert(&bytes[start..start + format.length as usize], &mut out);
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
    // Tag 2 was this example until MS ADPCM was read (k48-adpcm-1); its
    // block here, of 0 bytes, is too short. MPEG (0x50) is still refused.
    assert_eq!(err(file(2, false, 1, 8000, 4, &[0])), "an MS ADPCM block shorter than its header");
    assert_eq!(err(file(0x50, false, 1, 8000, 4, &[0])), "only PCM, float, A-law, mu-law, IMA and MS ADPCM and GSM 6.10 can be played");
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

// ---- k48-adpcm-1: IMA ADPCM, MS ADPCM, GSM 06.10 -------------------------
//
// testdata/: 0.3 s of 8 kHz made by Python (a sweep with noise, a silent
// stretch and a clipped one; stereo adds a square wave), encoded by SoX
// (`sox -D src.wav -e ima-adpcm|ms-adpcm|gsm-full-rate`), and SoX's own
// decode of each to 16-bit PCM (`sox -D X.wav -t raw -e signed -b 16
// -L X.raw`) - SoX's decoders being the reference here (its GSM is
// libgsm). SoX decodes whole blocks and ignores `fact`; the frames
// `fact` allows must match it exactly.

const VECTORS: [(&str, Encoding, u8, u16, u16); 5] = [
    ("ima1", Encoding::ImaAdpcm, 1, 256, 505),
    ("ima2", Encoding::ImaAdpcm, 2, 512, 505),
    ("ms1", Encoding::MsAdpcm, 1, 256, 500),
    ("ms2", Encoding::MsAdpcm, 2, 512, 500),
    ("gsm1", Encoding::Gsm, 1, 65, 320),
];

fn vector(name: &str) -> (Vec<u8>, Vec<i16>) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/");
    let wav = std::fs::read(alloc::format!("{dir}{name}.wav")).unwrap();
    let raw = std::fs::read(alloc::format!("{dir}{name}.raw")).unwrap();
    (wav, i16s(&raw))
}

/// Converted in pieces cut at `cuts` (byte offsets into the data), as
/// `play` gets a file: whole units each time, the rest kept, then the
/// end.
fn convert_in_pieces(format: &Format, data: &[u8], cuts: &[usize]) -> Vec<u8> {
    let mut converter = Converter::new(format);
    let (mut out, mut partial, mut from) = (Vec::new(), Vec::new(), 0);
    for &cut in cuts.iter().chain([data.len()].iter()) {
        partial.extend_from_slice(&data[from..cut.min(data.len())]);
        from = cut.min(data.len());
        let whole = partial.len() - partial.len() % format.frame();
        converter.convert(&partial[..whole], &mut out);
        partial.drain(..whole);
    }
    converter.finish(&partial, &mut out);
    out
}

#[test]
fn adpcm_and_gsm_match_the_reference_decoder() {
    for (name, encoding, channels, block, per_block) in VECTORS {
        let (wav, reference) = vector(name);
        let (format, start) = header(&wav).unwrap().unwrap();
        assert_eq!((format.encoding, format.channels, format.block, format.per_block, format.fact), (encoding, channels, block, per_block, Some(2400)), "{name}");
        assert_eq!(format.sent_bits(), 16);
        assert_eq!(format.frames(), 2400, "{name}: fact's count");
        let data = &wav[start..start + format.length as usize];
        let out = i16s(&convert_in_pieces(&format, data, &[]));
        let samples = 2400 * usize::from(channels);
        assert_eq!(out.len(), samples, "{name}: as many frames as fact says");
        // SoX made whole blocks, more than fact's: the first are the file's.
        assert!(reference.len() >= samples);
        if let Some(at) = (0..samples).find(|&n| out[n] != reference[n]) {
            panic!("{name}: sample {at} is {}, the reference's {}", out[at], reference[at]);
        }
    }
}

#[test]
fn pieces_cut_anywhere_convert_the_same() {
    for (name, ..) in VECTORS {
        let (wav, _) = vector(name);
        let (format, start) = header(&wav).unwrap().unwrap();
        let data = &wav[start..start + format.length as usize];
        let whole = convert_in_pieces(&format, data, &[]);
        // GSM's filters go on across blocks and the pieces: the same.
        for cuts in [&[1usize][..], &[64, 65, 66], &[100, 200, 300, 301, 777], &[255, 256, 257, 513, 1000]] {
            assert_eq!(convert_in_pieces(&format, data, cuts), whole, "{name}, cut at {cuts:?}");
        }
    }
}

#[test]
fn a_cut_off_last_adpcm_block_plays_as_far_as_it_goes() {
    for (name, encoding, channels, block, _) in VECTORS {
        let (wav, reference) = vector(name);
        let (mut format, start) = header(&wav).unwrap().unwrap();
        let ch = usize::from(channels);
        // Two whole blocks and 40 bytes of the third; no fact.
        let length = 2 * usize::from(block) + 40;
        format.length = length as u64;
        format.fact = None;
        let out = i16s(&convert_in_pieces(&format, &wav[start..start + length], &[]));
        let part = match encoding {
            Encoding::ImaAdpcm => adpcm::ima_frames(40, ch),
            Encoding::MsAdpcm => adpcm::ms_frames(40, ch),
            _ => 0, // GSM: a cut-off block is not decoded
        };
        let frames = 2 * usize::from(format.per_block) + part;
        assert_eq!(out.len(), frames * ch, "{name}");
        assert_eq!(out[..], reference[..frames * ch], "{name}: the part decoded as the whole block would be");
    }
    // Shorter than a header: nothing.
    assert_eq!(adpcm::ima_frames(3, 1), 0);
    assert_eq!(adpcm::ms_frames(13, 2), 0);
}

#[test]
fn damaged_blocks_decode_to_something_and_never_panic() {
    // Bytes of a small generator, every length up to a block and past
    // it: any step index, any coefficient index, any step, saturation.
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as u8
    };
    let mut decoder = gsm::Decoder::new();
    for round in 0..400 {
        let length = round % 300;
        let block: Vec<u8> = (0..length).map(|_| next()).collect();
        for ch in 1..=8 {
            let mut out = Vec::new();
            let made = adpcm::ima_block(&block, ch, 10_000, &mut out);
            assert_eq!(made, adpcm::ima_frames(length, ch));
            assert_eq!(out.len(), made * ch * 2);
            let mut out = Vec::new();
            let made = adpcm::ms_block(&block, ch, &adpcm::MS_COEFFICIENTS, 10_000, &mut out);
            assert_eq!(made, adpcm::ms_frames(length, ch));
            assert_eq!(out.len(), made * ch * 2);
        }
        // Coefficients the file chose, extreme ones; and none at all.
        let mut out = Vec::new();
        adpcm::ms_block(&block, 1, &[[i16::MIN, i16::MAX], [i16::MAX, i16::MIN]], 10_000, &mut out);
        adpcm::ms_block(&block, 2, &[], 10_000, &mut out);
        let mut gsm_block = [0u8; 65];
        gsm_block.iter_mut().for_each(|b| *b = next());
        let _ = decoder.block(&gsm_block);
    }
    // All ones and all zeros, the extremes of every field.
    let _ = decoder.block(&[0xFF; 65]);
    let _ = decoder.block(&[0; 65]);
}

/// A "fmt " chunk for the encodings in blocks: tag, channels, block
/// align, bits, then `extra` (cbSize and what follows).
fn block_file(tag: u16, channels: u16, align: u16, bits: u16, extra: &[u8], data: &[u8]) -> Vec<u8> {
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&tag.to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&8000u32.to_le_bytes());
    fmt.extend_from_slice(&4000u32.to_le_bytes());
    fmt.extend_from_slice(&align.to_le_bytes());
    fmt.extend_from_slice(&bits.to_le_bytes());
    fmt.extend_from_slice(extra);
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF\0\0\0\0WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    out.extend_from_slice(&fmt);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

#[test]
fn block_headers_are_checked() {
    let refused = |bytes: Vec<u8>| header(&bytes).unwrap_err();
    // GSM: mono, 65-byte blocks.
    assert_eq!(refused(block_file(0x31, 2, 65, 0, &[2, 0, 0x40, 1], &[])), "GSM 6.10 is one channel");
    assert_eq!(refused(block_file(0x31, 1, 64, 0, &[2, 0, 0x40, 1], &[])), "a GSM 6.10 block is 65 bytes");
    // IMA: whole groups of 4 bytes a channel, 4 bits.
    assert!(refused(block_file(0x11, 2, 250, 4, &[2, 0, 1, 0], &[])).contains("whole groups"));
    assert_eq!(refused(block_file(0x11, 1, 256, 3, &[2, 0, 1, 0], &[])), "IMA and MS ADPCM are 4 bits");
    // More frames than the block holds, or none.
    assert!(refused(block_file(0x11, 1, 256, 4, &[2, 0, 0xFA, 1], &[])).contains("more frames"));
    assert!(refused(block_file(0x11, 1, 256, 4, &[2, 0, 0, 0], &[])).contains("no frames"));
    // Without cbSize: the frames the block holds.
    let (f, _) = header(&block_file(0x11, 1, 256, 4, &[], &[])).unwrap().unwrap();
    assert_eq!((f.block, f.per_block), (256, 505));
    // MS: the coefficients must fit; without them the standard 7.
    assert!(refused(block_file(2, 1, 256, 4, &[8, 0, 0xF4, 1, 7, 0, 0, 1], &[])).contains("coefficients"));
    assert!(refused(block_file(2, 1, 256, 4, &[6, 0, 0xF4, 1, 33, 0, 0, 0], &[])).contains("coefficients"));
    assert!(refused(block_file(2, 1, 6, 4, &[], &[])).contains("shorter than its header"));
    let (f, _) = header(&block_file(2, 1, 256, 4, &[], &[])).unwrap().unwrap();
    assert_eq!((f.per_block, f.coefficients.list()), (500, &adpcm::MS_COEFFICIENTS[..]));
    let mut one = vec![8, 0, 0xF4, 1, 1, 0];
    one.extend_from_slice(&100i16.to_le_bytes());
    one.extend_from_slice(&(-50i16).to_le_bytes());
    let (f, _) = header(&block_file(2, 1, 256, 4, &one, &[])).unwrap().unwrap();
    assert_eq!(f.coefficients.list(), &[[100, -50]]);
    // A fact chunk is read for blocks only, and frames() is at most it.
    assert_eq!(f.fact, None);
    let (f, _) = header(&vector("ms1").0).unwrap().unwrap();
    assert_eq!(f.describe().as_deref(), Some("MS ADPCM"));
    let (f, _) = header(&vector("gsm1").0).unwrap().unwrap();
    assert_eq!(f.describe().as_deref(), Some("GSM 6.10"));
}
