//! SBR's and PS's host tests: the books, the QMF banks against their
//! formulas and together, the frequency tables against FFmpeg's
//! algorithm's, whole HE-AAC files against reference decoders, and
//! untrusted payloads and frames that must never panic.

use super::*;
use crate::tests::Rng;
use std::f64::consts::PI;

/// A file of `testdata/he` decoded whole: (rate, channels, samples).
fn decode_file(name: &str) -> (u32, usize, Vec<i16>) {
    let data = std::fs::read(format!("{}/testdata/he/{name}.aac", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut stream = crate::Stream::new();
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        at += stream.decode(&data[at..], &mut out).unwrap_or_else(|e| panic!("{name} at {at}: {e:?}"));
    }
    (stream.rate(), stream.channels(), out)
}

/// The SNR in dB of our samples against a reference decoder's (every
/// 7th pair from our sample 4096, as tools/he-aac-signal.py keeps
/// them), per channel.
fn against_reference(name: &str, out: &[i16], channels: usize) -> [f64; 2] {
    let reference = std::fs::read(format!("{}/testdata/he/{name}.ref", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let pairs: Vec<[i16; 2]> = reference.as_chunks::<4>().0.iter().map(|c| [i16::from_le_bytes([c[0], c[1]]), i16::from_le_bytes([c[2], c[3]])]).collect();
    assert!(pairs.len() > 1000);
    let mut snr = [0.0; 2];
    for (c, s) in snr.iter_mut().enumerate().take(channels) {
        let (mut sig, mut err) = (0.0f64, 0.0f64);
        for (k, pair) in pairs.iter().enumerate() {
            let a = f64::from(pair[c]);
            let b = f64::from(out[(4096 + 7 * k) * channels + c]);
            sig += a * a;
            err += (a - b) * (a - b);
        }
        *s = 10.0 * (sig / err.max(1e-9)).log10();
    }
    snr
}

#[test]
fn he_aac_files_decode_as_the_reference_decoders_do() {
    // (file, rate, channels, the least SNR in dB): fdk-aac's decoder for
    // mono and PS, faad2's for the pairs (see tools/he-aac-vectors.sh).
    for (name, rate, channels, least) in [
        ("mono", 44100, 1, 75.0),
        ("mono32", 32000, 1, 72.0),
        ("ps", 44100, 2, 72.0),
        ("stereo", 44100, 2, 80.0),
        ("stereo48", 48000, 2, 55.0),
        ("coupled", 44100, 2, 78.0),
    ] {
        let (r, c, out) = decode_file(name);
        assert_eq!((r, c), (rate, channels), "{name}");
        let snr = against_reference(name, &out, c);
        println!("{name}: {:.1} {:.1} dB", snr[0], snr[1]);
        for s in snr.iter().take(c) {
            assert!(*s >= least, "{name}: {snr:?} below {least} dB");
        }
    }
}

#[test]
fn the_books_are_the_standards() {
    // Making them checks each is a complete prefix code
    // (huffman::Book::new refuses a gap or an overlap); then a few
    // codewords as the standard's tables print them.
    let _ = Shared::new();
    assert_eq!(tables::T_ENV_1_5.len(), 121);
    assert_eq!(tables::F_ENV_BAL_3_0.len(), 25);
    assert_eq!(tables::PS_T_IPD.len(), 8);
    assert_eq!(tables::T_ENV_1_5[60].1, 2);
    assert_eq!(tables::T_NOISE_3_0[31], (0b0, 1));
    assert_eq!(tables::PS_F_IID_DEF[14], (0b0, 1));
    assert_eq!(tables::PS_F_ICC[7], (0b0, 1));
}

#[test]
fn the_qmf_window_and_noise_table_are_the_standards() {
    assert_eq!(tables::QMF_C[0], 0.0);
    assert!((tables::QMF_C[320] - 0.853_738_56).abs() < 1e-7);
    let peak = tables::QMF_C.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert_eq!(peak, tables::QMF_C[320]);
    assert!(tables::NOISE.iter().all(|&(r, i)| r.abs() <= 1.0 && i.abs() <= 1.0));
    assert!((tables::NOISE[0].0 + 0.999_481_5).abs() < 1e-6);
}

#[test]
fn the_analysis_bank_is_the_standards_formula() {
    let k = qmf::Kernels::new();
    let mut bank = qmf::Analysis::new();
    let mut rng = Rng(3);
    let input: Vec<f32> = (0..2048).map(|_| rng.below(20001) as f32 - 10000.0).collect();
    let mut w = [[[0.0f32; 2]; 32]; 32];
    bank.run(&k, &input[..1024], &mut w);
    bank.run(&k, &input[1024..], &mut w);
    // Slot l of the second frame, from x as the standard keeps it
    // (x[0] the newest sample).
    for l in [0usize, 13, 31] {
        let newest = 1024 + 32 * l + 31;
        let x = |n: usize| if newest >= n { f64::from(input[newest - n]) } else { 0.0 };
        for band in [0usize, 7, 31] {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for n in 0..64 {
                let u: f64 = (0..5).map(|j| x(n + 64 * j) * f64::from(tables::QMF_C[2 * (n + 64 * j)])).sum();
                let a = PI * (band as f64 + 0.5) * (2.0 * n as f64 - 0.5) / 64.0;
                re += 2.0 * u * a.cos();
                im += 2.0 * u * a.sin();
            }
            let got = w[l][band];
            assert!((f64::from(got[0]) - re).abs() < 0.1 && (f64::from(got[1]) - im).abs() < 0.1, "slot {l} band {band}: {got:?} against {re} {im}");
        }
    }
}

#[test]
fn the_synthesis_bank_is_the_standards_formula() {
    let k = qmf::Kernels::new();
    let mut bank = qmf::Synthesis::new();
    let mut rng = Rng(5);
    let slots: Vec<[Cx; 64]> = (0..64).map(|_| core::array::from_fn(|_| [rng.below(2001) as f32 - 1000.0, rng.below(2001) as f32 - 1000.0])).collect();
    let mut out = vec![0.0f32; 4096];
    bank.run(&k, &slots[..32], &mut out[..2048]);
    bank.run(&k, &slots[32..], &mut out[2048..]);
    let v_of = |slot: &[Cx; 64]| -> Vec<f64> {
        (0..128)
            .map(|n| {
                (0..64)
                    .map(|band| {
                        let a = PI * (band as f64 + 0.5) * (2.0 * n as f64 - 255.0) / 128.0;
                        (f64::from(slot[band][0]) * a.cos() - f64::from(slot[band][1]) * a.sin()) / 64.0
                    })
                    .sum()
            })
            .collect()
    };
    for now in [32usize, 41, 63] {
        // V, newest slot first, as the standard keeps it.
        let mut v = vec![0.0f64; 1280];
        for (age, chunk) in v.chunks_mut(128).enumerate() {
            if now >= age {
                chunk.copy_from_slice(&v_of(&slots[now - age]));
            }
        }
        for j in [0usize, 31, 63] {
            let mut want = 0.0;
            for i in 0..5 {
                want += v[256 * i + j] * f64::from(tables::QMF_C[128 * i + j]);
                want += v[256 * i + 192 + j] * f64::from(tables::QMF_C[128 * i + 64 + j]);
            }
            let got = f64::from(out[64 * now + j]);
            assert!((got - want).abs() < 0.01, "slot {now} sample {j}: {got} against {want}");
        }
    }
}

/// A sine's amplitude and the residual's RMS, by least squares.
fn fit_sine(x: &[f32], omega: f64) -> (f64, f64) {
    let (mut cc, mut ss, mut cs, mut xc, mut xs) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (n, &v) in x.iter().enumerate() {
        let (s, c) = (omega * n as f64).sin_cos();
        cc += c * c;
        ss += s * s;
        cs += c * s;
        xc += f64::from(v) * c;
        xs += f64::from(v) * s;
    }
    let det = cc * ss - cs * cs;
    let a = (xc * ss - xs * cs) / det;
    let b = (xs * cc - xc * cs) / det;
    let residual: f64 = x
        .iter()
        .enumerate()
        .map(|(n, &v)| {
            let (s, c) = (omega * n as f64).sin_cos();
            let e = f64::from(v) - a * c - b * s;
            e * e
        })
        .sum();
    ((a * a + b * b).sqrt(), (residual / x.len() as f64).sqrt())
}

#[test]
fn the_banks_together_double_the_rate_of_what_they_are_given() {
    // The lower 32 of 64 synthesis bands from the 32 analysis bands: a
    // sine at the core's rate comes out at the same frequency at twice
    // the rate, at the same amplitude, and clean (SBR with no high band
    // is a plain upsampler).
    let k = qmf::Kernels::new();
    for cycles in [0.01f64, 0.07, 0.2, 0.4] {
        let mut a = qmf::Analysis::new();
        let mut s = qmf::Synthesis::new();
        let mut doubled = Vec::new();
        for f in 0..6 {
            let input: Vec<f32> = (0..1024).map(|n| (8000.0 * (2.0 * PI * cycles * (1024 * f + n) as f64).sin()) as f32).collect();
            let mut w = [[[0.0f32; 2]; 32]; 32];
            a.run(&k, &input, &mut w);
            let x: Vec<[Cx; 64]> = w.iter().map(|slot| core::array::from_fn(|band| if band < 32 { slot[band] } else { [0.0; 2] })).collect();
            let mut out = vec![0.0f32; 2048];
            s.run(&k, &x, &mut out);
            doubled.extend(out);
        }
        let (amplitude, residual) = fit_sine(&doubled[4096..], PI * cycles);
        assert!((amplitude - 8000.0).abs() < 40.0, "{cycles}: amplitude {amplitude}");
        assert!(residual < 8.0, "{cycles}: residual {residual}");
    }
}

#[test]
fn the_frequency_tables_are_those_of_ffmpegs_algorithm() {
    // FFmpeg's sbr_make_f_master/f_derived/sbr_hf_calc_npatches/
    // sbr_make_f_tablelim, run in Python on these headers at 44.1 kHz;
    // the first two are fdk-aac's stereo files' headers, the third its
    // mono and PS files', the fourth its 48 kb/s mono file's.
    type Case = ((u8, u8, u8, u8, u8), &'static [u16], &'static [u16], &'static [u16], &'static [u8], &'static [u8]);
    let cases: [Case; 4] = [
        ((14, 12, 1, 1, 3), &[28, 30, 32, 34, 36, 38, 40, 43, 46, 49, 52, 55, 59], &[28, 36, 46, 59], &[28, 36, 46, 59], &[18, 13], &[10, 14]),
        ((12, 9, 2, 1, 3), &[23, 24, 26, 28, 30, 32, 35, 38, 41, 44, 47], &[23, 26, 35, 47], &[23, 30, 44, 47], &[21, 3], &[1, 20]),
        ((10, 9, 2, 1, 2), &[19, 20, 21, 23, 25, 27, 29, 31, 33, 35, 38, 42, 47], &[19, 25, 33, 47], &[19, 25, 35, 47], &[16, 12], &[3, 7]),
        ((13, 12, 1, 1, 2), &[25, 26, 27, 29, 31, 33, 35, 37, 39, 41, 44, 47, 50, 54, 59], &[25, 35, 59], &[25, 31, 39, 47, 59], &[22, 12], &[3, 13]),
    ];
    for ((start, stop, scale, alter, noise), master, f_noise, lim, counts, starts) in cases {
        let sp = Spectrum { start_freq: start, stop_freq: stop, xover_band: 0, freq_scale: scale, alter_scale: alter, noise_bands: noise };
        let b = Bands::new(44100, &sp, 2).unwrap();
        assert_eq!(&b.f_master[..=b.n_master], master, "{sp:?}");
        assert_eq!(&b.f_noise[..=b.n_q], f_noise, "{sp:?}");
        assert_eq!(&b.f_lim[..=b.n_lim], lim, "{sp:?}");
        assert_eq!(&b.patch_count[..b.patches], counts, "{sp:?}");
        assert_eq!(&b.patch_start[..b.patches], starts, "{sp:?}");
        assert_eq!((b.kx, b.m), (usize::from(master[0]), usize::from(master[master.len() - 1] - master[0])));
    }
}

#[test]
fn every_header_makes_sound_tables_or_is_refused_never_a_panic() {
    let mut made = 0;
    for rate in [16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000] {
        for start in 0..16 {
            for stop in 0..16 {
                for xover in 0..8 {
                    for scale in 0..4 {
                        for alter in 0..2 {
                            for noise in 0..4 {
                                let sp = Spectrum { start_freq: start, stop_freq: stop, xover_band: xover, freq_scale: scale, alter_scale: alter, noise_bands: noise };
                                for limiter in 0..4 {
                                    let Some(b) = Bands::new(rate, &sp, limiter) else { continue };
                                    made += 1;
                                    assert!(b.kx <= 32 && b.kx + b.m <= 64 && b.m > 0 && b.m <= 48, "{rate} {sp:?}");
                                    assert!((1..=5).contains(&b.n_q) && (1..=6).contains(&b.patches) && b.n_lim >= 1, "{rate} {sp:?}");
                                    let mut k = b.kx;
                                    for p in 0..b.patches {
                                        assert!(usize::from(b.patch_start[p]) + usize::from(b.patch_count[p]) <= b.kx, "{rate} {sp:?}");
                                        k += usize::from(b.patch_count[p]);
                                    }
                                    assert!(k <= b.kx + b.m, "{rate} {sp:?}");
                                    assert!(b.f_lim[..=b.n_lim].windows(2).all(|w| w[0] <= w[1]), "{rate} {sp:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(made > 10_000, "{made}");
}

#[test]
fn made_up_sbr_payloads_are_read_or_refused_never_a_panic() {
    // Random payloads, half of them behind a plausible header, through
    // read and apply, for single elements with PS allowed and for pairs.
    let sh = Shared::new();
    let mut rng = Rng(11);
    let input = [vec![1000.0f32; 1024], vec![-500.0f32; 1024]];
    let mut out = [vec![0.0f32; 2048], vec![0.0f32; 2048]];
    for round in 0..400 {
        let pair = round % 2 == 1;
        let mut sbr = Sbr::new([44100, 48000, 32000, 22050][round % 4], pair, !pair);
        for _ in 0..6 {
            let len = 1 + rng.below(60) as usize;
            let mut data: Vec<u8> = (0..len).map(|_| rng.below(256) as u8).collect();
            if rng.below(2) == 0 {
                // Header present, amp res 1, start 10, stop 9, xover 0.
                data[0] = 0b1110_1010;
                if len > 1 {
                    data[1] = 0b01_000_000 | (data[1] & 0x3f);
                }
            }
            sbr.read(&sh, &data, rng.below(4) == 0);
            let [o0, o1] = &mut out;
            sbr.apply(&sh, [&input[0], &input[1]], [o0, o1], !pair);
            assert!(out.iter().flatten().all(|v| v.is_finite()), "round {round}");
        }
    }
}

#[test]
fn a_changed_or_cut_he_aac_frame_is_refused_or_decoded_never_a_panic() {
    for name in ["stereo", "ps", "coupled"] {
        let data = std::fs::read(format!("{}/testdata/he/{name}.aac", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mut at = 0;
        let mut frames = Vec::new();
        while at < data.len() {
            let len = crate::adts::Header::read(&data[at..]).unwrap().frame_length;
            frames.push(&data[at..at + len]);
            at += len;
        }
        // Six frames from the middle, each bit after the header changed
        // in turn, and cut there, through one stream.
        let mut stream = crate::Stream::new();
        let mut out = Vec::new();
        for frame in &frames[5..11] {
            for i in 7..frame.len() {
                for bit in 0..8 {
                    let mut f = frame.to_vec();
                    f[i] ^= 1 << bit;
                    out.clear();
                    let _ = stream.decode(&f, &mut out);
                }
                let _ = stream.decode(&frame[..i], &mut out);
            }
        }
    }
}

#[test]
fn a_config_signals_sbr_and_ps_explicitly_and_backward_compatibly() {
    use crate::config::{self, Config};
    use crate::tests::Writer;
    let explicit = |aot: u32| {
        // aot, 22.05 kHz (7), mono, the output at 44.1 kHz (4), the core
        // AAC-LC, GASpecificConfig 000.
        let mut w = Writer::new();
        w.put(aot, 5);
        w.put(7, 4);
        w.put(1, 4);
        w.put(4, 4);
        w.put(2, 5);
        w.put(0, 3);
        w.align();
        w.bytes
    };
    assert_eq!(config::read(&explicit(5)), Ok(Config { object_type: 2, rate_index: 7, channels_config: 1, sbr: true, ps: false }));
    assert_eq!(config::read(&explicit(29)), Ok(Config { object_type: 2, rate_index: 7, channels_config: 1, sbr: true, ps: true }));
    // AAC-LC 22.05 kHz stereo, then the sync extension 0x2B7, type 5,
    // the flag, 44.1 kHz, then 0x548 and PS's flag.
    let mut w = Writer::new();
    w.put(2, 5);
    w.put(7, 4);
    w.put(2, 4);
    w.put(0, 3);
    w.put(0x2B7, 11);
    w.put(5, 5);
    w.put(1, 1);
    w.put(4, 4);
    w.put(0x548, 11);
    w.put(1, 1);
    w.align();
    assert_eq!(config::read(&w.bytes), Ok(Config { object_type: 2, rate_index: 7, channels_config: 2, sbr: true, ps: true }));
    // Plain AAC-LC: nothing signalled (implicit SBR is found in the
    // frames).
    assert_eq!(config::read(&[0x12, 0x10]), Ok(Config::lc(4, 2)));
}

#[test]
fn ps_mixing_matrices_keep_the_power_and_follow_the_level_difference() {
    let b = ps::Books::new();
    // 0 dB (default book's 7) and full coherence (0): both channels
    // the mono signal.
    let h = b.ha_entry(7, 0);
    assert!((h[0] - 1.0).abs() < 1e-6 && (h[1] - 1.0).abs() < 1e-6 && h[2].abs() < 1e-6 && h[3].abs() < 1e-6, "{h:?}");
    // One side 25 dB down: one gain small, the other near sqrt 2.
    let h = b.ha_entry(0, 0);
    assert!(h[0].min(h[1]) < 0.1 && h[0].max(h[1]) > 1.3, "{h:?}");
    for iid in 0..46 {
        for icc in 0..8 {
            let h = b.ha_entry(iid, icc);
            let power = h.iter().map(|v| v * v).sum::<f32>();
            assert!((power - 2.0).abs() < 1e-4, "iid {iid} icc {icc}: {power}");
        }
    }
}

#[test]
fn the_maths_agree_with_the_standard_librarys() {
    for x in [1e-300, 0.001, 0.5, 1.0, 1.5, 2.0, 3.7, 47.0 / 23.0, 1e10] {
        assert!((maths::log2(x) - x.log2()).abs() < 1e-12, "log2 {x}");
    }
    for y in [-10.0, -0.5, 0.0, 0.3, 1.0, 5.5, 30.0] {
        assert!((maths::exp2(y) / 2f64.powf(y) - 1.0).abs() < 1e-13, "exp2 {y}");
    }
    for x in [-1e6, -3.0, -1.0, -0.2, 0.0, 0.3, 1.0, 2.5, 1e8] {
        assert!((maths::atan(x) - x.atan()).abs() < 1e-13, "atan {x}");
    }
    for (y, x) in [(1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-2.0, 0.5), (0.0, -3.0), (3.0, 0.0)] {
        assert!((maths::atan2(y, x) - f64::atan2(y, x)).abs() < 1e-13, "atan2 {y} {x}");
    }
    assert_eq!((maths::round_even(2.5), maths::round_even(3.5), maths::round_even(-2.5), maths::round_even(2.4)), (2, 4, -2, 2));
}

#[test]
fn the_smoothing_window_is_the_standards() {
    // h_smooth (4.6.18.7.6): the standard's values,
    // falling, summing to one (no gain from smoothing).
    assert!((SMOOTH.iter().sum::<f32>() - 1.0).abs() < 1e-6);
    assert!(SMOOTH.windows(2).all(|w| w[0] > w[1]));
    assert_eq!(SMOOTH, [0.333_333_33, 0.301_502_83, 0.218_169_5, 0.115_163_83, 0.031_830_5]);
}

#[test]
fn a_payload_with_a_crc_is_read_as_the_same_without() {
    // Each SBR payload of the mono file, and the same after ten bits of
    // CRC (EXT_SBR_DATA_CRC): the same samples.
    let data = std::fs::read(format!("{}/testdata/he/mono.aac", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let decoder = crate::Decoder::new();
    let sh = Shared::new();
    let (mut plain, mut checked) = (Sbr::new(44100, false, true), Sbr::new(44100, false, true));
    let input = [(0..1024).map(|n| (n % 37) as f32 * 300.0 - 5000.0).collect::<Vec<f32>>(), vec![0.0f32; 1024]];
    let (mut a, mut b) = ([vec![0.0f32; 2048], vec![0.0f32; 2048]], [vec![0.0f32; 2048], vec![0.0f32; 2048]]);
    let mut at = 0;
    let mut payloads = 0;
    while at < data.len() {
        let frame = decoder.frame(&data[at..]).unwrap();
        at += frame.header.frame_length;
        for element in frame.blocks.into_iter().flatten() {
            let crate::element::Element::Sbr { crc: false, data } = element else { continue };
            // The payload shifted right by ten bits, a CRC of 0x2A5 first.
            let mut shifted = std::vec![0u8; data.len() + 2];
            for bit in 0..data.len() * 8 + 10 {
                let v = if bit < 10 { (0x2A5u16 >> (9 - bit)) & 1 } else { u16::from(data[(bit - 10) / 8] >> (7 - (bit - 10) % 8)) & 1 };
                shifted[bit / 8] |= (v as u8) << (7 - bit % 8);
            }
            plain.read(&sh, &data, false);
            checked.read(&sh, &shifted, true);
            let ([a0, a1], [b0, b1]) = (&mut a, &mut b);
            plain.apply(&sh, [&input[0], &input[1]], [a0, a1], false);
            checked.apply(&sh, [&input[0], &input[1]], [b0, b1], false);
            assert_eq!(a[0], b[0]);
            payloads += 1;
        }
    }
    assert!(payloads > 20 && plain.active());
}

#[test]
#[ignore]
fn speed() {
    let started = std::time::Instant::now();
    let (_, c, out) = decode_file("stereo");
    let seconds = out.len() as f64 / c as f64 / 44100.0;
    println!("stereo HE-AAC: {:.0}x real time", seconds / started.elapsed().as_secs_f64());
}
