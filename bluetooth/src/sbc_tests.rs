//! SBC (k219-a2dp-1): the filter bank gives back its input, frames
//! round-trip, the lengths and the allocation are the specification's,
//! and a frame made here decodes in an independent decoder as here.

use super::*;
use std::vec::Vec;

/// A test signal: two tones and a little noise (a fixed LCG), at
/// `amplitude` of full scale.
fn signal(samples: usize, channels: usize, amplitude: f64) -> Vec<i16> {
    let mut seed = 12345u32;
    let mut out = Vec::with_capacity(samples * channels);
    for n in 0..samples {
        for ch in 0..channels {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let noise = (f64::from(seed >> 16) / 65536.0 - 0.5) * 0.05;
            let t = n as f64;
            let v = (t * 0.0654 * (1.0 + ch as f64 * 0.5)).sin() * 0.6 + (t * 0.31).sin() * 0.3 + noise;
            out.push((v * amplitude * 32767.0).round() as i16);
        }
    }
    out
}

/// The signal-to-noise ratio of `got` against `want` delayed by `delay`
/// samples per channel, in dB, skipping the first frames.
fn snr(want: &[i16], got: &[i16], channels: usize, delay: usize) -> f64 {
    let (mut signal, mut noise) = (0.0f64, 0.0f64);
    let skip = 4 * 128 * channels;
    for at in skip..got.len() {
        let Some(w) = at.checked_sub(delay * channels).map(|i| f64::from(want[i])) else { continue };
        let g = f64::from(got[at]);
        signal += w * w;
        noise += (g - w) * (g - w);
    }
    10.0 * (signal / noise.max(1e-9)).log10()
}

fn round_trip(config: Config, input: &[i16]) -> (Vec<u8>, Vec<i16>) {
    let mut encoder = Encoder::new(config).unwrap();
    let mut decoder = Decoder::new();
    let channels = config.channels();
    let per = config.samples() * channels;
    let mut frames = Vec::new();
    let mut output = Vec::new();
    for chunk in input.chunks_exact(per) {
        let mut frame = [0u8; FRAME_MAX];
        let n = encoder.encode(chunk, &mut frame);
        assert_eq!(n, config.frame_bytes());
        frames.extend_from_slice(&frame[..n]);
        let mut pcm = [0i16; 2 * SAMPLES_MAX];
        let (said, used) = decoder.decode(&frame[..n], &mut pcm).unwrap();
        assert_eq!((said, used), (config, n));
        output.extend_from_slice(&pcm[..per]);
    }
    (frames, output)
}

#[test]
fn the_filter_bank_gives_back_its_input() {
    // Analysis then synthesis, nothing quantized: the specification's
    // window reconstructs, 73 samples later for 8 bands (37 for 4).
    for (m, delay) in [(4usize, 37usize), (8, 73)] {
        let config = Config { subbands: m as u8, ..Config::high_quality(48_000) };
        let mut encoder = Encoder::new(config).unwrap();
        let mut decoder = Decoder::new();
        let input = signal(m * 400, 1, 0.5);
        let mut output = Vec::new();
        for block in input.chunks_exact(m) {
            let mut bands = [0.0f32; 8];
            encoder.analyse(0, block.iter().map(|s| f32::from(*s)), &mut bands);
            let mut pcm = [0.0f32; 8];
            decoder.synthesise(0, m, &bands, &mut pcm);
            output.extend(pcm[..m].iter().map(|s| round(*s) as i16));
        }
        let s = snr(&input, &output, 1, delay);
        assert!(s > 60.0, "{m} bands: {s:.1} dB");
        // And not at another delay: the delay is the window's.
        assert!(snr(&input, &output, 1, delay + 1) < 30.0);
    }
}

#[test]
fn frames_round_trip_in_every_mode() {
    let cases = [
        (Config::high_quality(48_000), 25.0),
        (Config::high_quality(44_100), 25.0),
        (Config { mode: Mode::Stereo, ..Config::high_quality(48_000) }, 25.0),
        (Config { mode: Mode::DualChannel, bitpool: 32, ..Config::high_quality(48_000) }, 20.0),
        (Config { mode: Mode::Mono, bitpool: 32, ..Config::high_quality(32_000) }, 20.0),
        (Config { allocation: Allocation::Snr, ..Config::high_quality(48_000) }, 25.0),
        (Config { subbands: 4, blocks: 8, bitpool: 30, ..Config::high_quality(16_000) }, 15.0),
        (Config { blocks: 4, ..Config::high_quality(48_000) }, 25.0),
        (Config { blocks: 12, ..Config::high_quality(48_000) }, 25.0),
    ];
    for (config, least) in cases {
        let channels = config.channels();
        let delay = if config.subbands == 8 { 73 } else { 37 };
        let input = signal(config.samples() * 60, channels, 0.5);
        let (_, output) = round_trip(config, &input);
        let s = snr(&input, &output, channels, delay);
        assert!(s > least, "{config:?}: {s:.1} dB");
    }
}

#[test]
fn more_bits_sound_better() {
    let input = signal(128 * 60, 2, 0.5);
    let low = snr(&input, &round_trip(Config { bitpool: 19, ..Config::high_quality(48_000) }, &input).1, 2, 73);
    let high = snr(&input, &round_trip(Config::high_quality(48_000), &input).1, 2, 73);
    assert!(high > low + 6.0, "bitpool 53 {high:.1} dB, 19 {low:.1} dB");
}

#[test]
fn silence_and_full_scale_survive() {
    let config = Config::high_quality(48_000);
    let silence = std::vec![0i16; 128 * 2 * 8];
    let (_, out) = round_trip(config, &silence);
    assert!(out.iter().all(|s| s.abs() <= 1), "silence stays silent");
    // A full-scale square wave: no wrap-around, the output clamped.
    let square: Vec<i16> = (0..128 * 8).flat_map(|n| { let v = if (n / 24) % 2 == 0 { i16::MAX } else { i16::MIN }; [v, v] }).collect();
    let (_, out) = round_trip(config, &square);
    let sign_flips = out.windows(2).filter(|w| (w[0] > 20000 && w[1] < -20000) || (w[0] < -20000 && w[1] > 20000)).count();
    assert!(sign_flips < 2 * 8 * 128 / 24 + 8, "{sign_flips}: no wrapped samples");
}

#[test]
fn frame_lengths_are_the_specifications() {
    // A2DP 1.3, 4.3.2's table of recommended settings.
    assert_eq!(Config::high_quality(48_000).frame_bytes(), 119);
    assert_eq!(Config { bitpool: 35, ..Config::high_quality(48_000) }.frame_bytes(), 83);
    assert_eq!(Config { bitpool: 51, ..Config::high_quality(44_100) }.frame_bytes(), 115);
    assert_eq!(Config { mode: Mode::Mono, bitpool: 31, ..Config::high_quality(48_000) }.frame_bytes(), 70);
    assert_eq!(Config { mode: Mode::Mono, bitpool: 18, ..Config::high_quality(48_000) }.frame_bytes(), 44);
    // Every configuration: the encoder writes exactly that much.
    for subbands in [4u8, 8] {
        for blocks in [4u8, 8, 12, 16] {
            for mode in [Mode::Mono, Mode::DualChannel, Mode::Stereo, Mode::JointStereo] {
                let probe = Config { rate: 48_000, blocks, mode, allocation: Allocation::Loudness, subbands, bitpool: 2 };
                for bitpool in [2u8, 13, probe.bitpool_max()] {
                    let config = Config { bitpool, ..probe };
                    let mut encoder = Encoder::new(config).unwrap();
                    let pcm = signal(config.samples(), config.channels(), 0.9);
                    let mut frame = [0u8; FRAME_MAX];
                    assert_eq!(encoder.encode(&pcm, &mut frame), config.frame_bytes());
                    let mut out = [0i16; 2 * SAMPLES_MAX];
                    assert_eq!(Decoder::new().decode(&frame, &mut out), Ok((config, config.frame_bytes())), "{config:?}");
                }
            }
        }
    }
}

#[test]
fn the_allocation_spends_the_bitpool() {
    // Whatever the scale factors, no band gets more than 16 bits, and the
    // bits given never pass the bitpool (per channel in mono and dual).
    let mut seed = 7u32;
    for _ in 0..4000 {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        let mode = [Mode::Mono, Mode::DualChannel, Mode::Stereo, Mode::JointStereo][(seed >> 8) as usize % 4];
        let subbands = if seed & 1 == 0 { 4 } else { 8 };
        let allocation = if seed & 2 == 0 { Allocation::Loudness } else { Allocation::Snr };
        let probe = Config { rate: RATES[(seed >> 4) as usize % 4], blocks: 16, mode, allocation, subbands, bitpool: 2 };
        let bitpool = 2 + (seed >> 12) as u8 % (probe.bitpool_max() - 1);
        let config = Config { bitpool, ..probe };
        let mut scale = [[0u8; 8]; 2];
        for (n, s) in scale.iter_mut().flatten().enumerate() {
            *s = ((seed >> (n % 28)) & 15) as u8;
        }
        let bits = allocate(&config, &scale);
        let sub = usize::from(subbands);
        let spent: [u32; 2] = [0, 1].map(|ch| bits[ch][..sub].iter().map(|b| u32::from(*b)).sum());
        assert!(bits.iter().flatten().all(|b| *b <= 16), "{config:?} {bits:?}");
        match mode {
            Mode::Mono => assert!(spent[0] <= u32::from(bitpool)),
            Mode::DualChannel => assert!(spent[0] <= u32::from(bitpool) && spent[1] <= u32::from(bitpool)),
            _ => assert!(spent[0] + spent[1] <= u32::from(bitpool)),
        }
    }
}

#[test]
fn known_allocations() {
    // Each as FFmpeg's ff_sbc_calculate_bits gives it (the reference,
    // built on the host, k219-a2dp-1).
    let config = Config { rate: 48_000, blocks: 16, mode: Mode::Mono, allocation: Allocation::Snr, subbands: 4, bitpool: 10 };
    let bits = allocate(&config, &[[6, 4, 2, 0, 0, 0, 0, 0], [0; 8]]);
    assert_eq!(&bits[0][..4], &[6, 4, 0, 0]);
    let config = Config::high_quality(48_000);
    let bits = allocate(&config, &[[9, 8, 7, 6, 5, 4, 3, 0], [2, 3, 4, 5, 6, 7, 8, 9]]);
    assert_eq!(bits, [[7, 5, 4, 4, 3, 3, 0, 0], [4, 2, 3, 3, 4, 4, 4, 3]]);
    let config = Config { rate: 44_100, blocks: 16, mode: Mode::DualChannel, allocation: Allocation::Loudness, subbands: 4, bitpool: 12 };
    let bits = allocate(&config, &[[1, 0, 5, 15, 0, 0, 0, 0], [0; 8]]);
    assert_eq!((&bits[0][..4], &bits[1][..4]), (&[2, 0, 3, 7][..], &[3, 3, 3, 3][..]));
}

#[test]
fn bad_frames_are_refused() {
    let config = Config::high_quality(48_000);
    let input = signal(128 * 2, 2, 0.5);
    let (frames, _) = round_trip(config, &input);
    let frame = &frames[..119];
    let mut out = [0i16; 2 * SAMPLES_MAX];
    let mut decoder = Decoder::new();
    assert_eq!(decoder.decode(&frame[..118], &mut out), Err(Bad::Short));
    assert_eq!(decoder.decode(&frame[..3], &mut out), Err(Bad::Short));
    let mut bad = frame.to_vec();
    bad[0] = 0x9D;
    assert_eq!(decoder.decode(&bad, &mut out), Err(Bad::Sync));
    // A scale factor changed: the CRC says so.
    let mut bad = frame.to_vec();
    bad[6] ^= 0x10;
    assert_eq!(decoder.decode(&bad, &mut out), Err(Bad::Crc));
    // The CRC byte itself.
    let mut bad = frame.to_vec();
    bad[3] ^= 1;
    assert_eq!(decoder.decode(&bad, &mut out), Err(Bad::Crc));
    // Bitpools past the limits, or under 2.
    for (byte1, bitpool) in [(frame[1], 251u8), (frame[1], 1), (frame[1] & !0x0C, 129), (frame[1] & !0x01, 129)] {
        let mut bad = frame.to_vec();
        bad[1] = byte1;
        bad[2] = bitpool;
        assert_eq!(decoder.decode(&bad, &mut out), Err(Bad::Bitpool), "{byte1:#x} {bitpool}");
    }
    // Any bytes at all: refused or read, never a panic, never past them.
    let mut seed = 99u32;
    for n in 0..20000 {
        let mut bytes = [0u8; 160];
        for b in bytes.iter_mut() {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            *b = (seed >> 16) as u8;
        }
        bytes[0] = SYNC;
        let length = n % 160;
        if let Ok((c, used)) = decoder.decode(&bytes[..length], &mut out) {
            assert!(used <= length && used == c.frame_bytes());
        }
    }
}

/// Frames this encoder made from `signal(128 * 4, 2, 0.5)` (joint
/// stereo, 48 kHz, bitpool 53), decoded by FFmpeg's SBC decoder (its
/// fixed-point synthesis, built on the host as a reference, k219-a2dp-1):
/// every 11th sample from the second frame on, left then right.
const REFERENCE_DECODED: &[(i16, i16)] = &[
    (-8970, -12798), (-4288, 6767), (-13705, 4931), (-839, 11302), (-938, -5844), (9976, -7714), (9154, -7426),
    (6246, 2832), (2171, 11084), (-8607, 3036), (-5989, -618), (-12780, -14308), (1511, 172), (-1064, 579),
    (13114, 14325), (5587, -276), (8321, -3118), (-3097, -11653), (-6850, -2462), (-9239, 7441), (-9537, 7513),
    (1479, 5716), (1137, -11396), (13999, -4298), (3801, -5854), (8858, 12870), (-7305, 4170), (-4701, 4103),
    (-12760, -11363), (-4948, -6498), (423, 918), (5782, 8065), (12216, 10104), (4099, -5270), (6563, -5261),
];

#[test]
fn an_independent_decoder_hears_the_same() {
    let config = Config::high_quality(48_000);
    let input = signal(128 * 4, 2, 0.5);
    let (frames, output) = round_trip(config, &input);
    if let Ok(path) = std::env::var("SBC_DUMP") {
        std::fs::write(path, &frames).unwrap();
    }
    let ours: Vec<(i16, i16)> = (128..512).step_by(11).map(|i| (output[2 * i], output[2 * i + 1])).collect();
    assert_eq!(ours.len(), REFERENCE_DECODED.len());
    for (o, r) in ours.iter().zip(REFERENCE_DECODED) {
        assert!((i32::from(o.0) - i32::from(r.0)).abs() <= 4 && (i32::from(o.1) - i32::from(r.1)).abs() <= 4, "ours {ours:?}, the reference's {REFERENCE_DECODED:?}");
    }
}

/// The CRC as FFmpeg's decoder computes it (its table over whole bytes,
/// then bit by bit; written again from libavcodec/sbc.c and run on the
/// host): over whole bytes, over a part of a byte, over a header.
#[test]
fn the_crc_is_ffmpegs() {
    assert_eq!(crc8(b"123456789", 72), 0x1E);
    assert_eq!(crc8(b"123456789", 68), 0xF5);
    assert_eq!(crc8(&[0xBD, 0x35], 16), 0xB3);
}

/// Joint stereo joins any band but the last (A2DP 1.3, 12.5.3: its join
/// bit is always 0): a sound the same on both sides joins every other.
#[test]
fn joint_stereo_never_joins_the_last_band() {
    for subbands in [4u8, 8] {
        let config = Config { subbands, bitpool: 30, ..Config::high_quality(44_100) };
        let one = signal(config.samples() * 4, 1, 0.4);
        let both: Vec<i16> = one.iter().flat_map(|s| [*s, *s]).collect();
        let (frames, _) = round_trip(config, &both);
        for frame in frames.chunks(config.frame_bytes()).skip(1) {
            let join = frame[4] >> (8 - subbands);
            assert_eq!(u16::from(join), (1u16 << subbands) - 2, "{subbands} subbands: join bits {join:#b}");
        }
    }
}
