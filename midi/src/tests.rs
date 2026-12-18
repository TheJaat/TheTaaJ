//! The reader and the synthesizer, on files made here byte by byte.

use crate::smf::{self, Division, Event, Kind};
use crate::{render, Error, Player};

const RATE: u32 = 48000;

/// A variable-length number's bytes.
fn number(mut value: u32) -> Vec<u8> {
    let mut bytes = vec![(value & 0x7F) as u8];
    value >>= 7;
    while value > 0 {
        bytes.insert(0, (value & 0x7F) as u8 | 0x80);
        value >>= 7;
    }
    bytes
}

/// A file: its header, then each track's bytes in an MTrk chunk.
fn file(format: u16, division: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"MThd".to_vec();
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&format.to_be_bytes());
    out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
    out.extend_from_slice(&division.to_be_bytes());
    for track in tracks {
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(track.len() as u32).to_be_bytes());
        out.extend_from_slice(track);
    }
    out
}

/// A track's events: (delta, bytes) each, then the end of the track.
fn track(events: &[(u32, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (delta, bytes) in events {
        out.extend(number(*delta));
        out.extend_from_slice(bytes);
    }
    out.extend_from_slice(&[0, 0xFF, 0x2F, 0]);
    out
}

/// One note held for `ticks` on channel 0 with `program`, at 480 ticks a
/// quarter and 120 beats a minute (so 960 ticks are a second).
fn one_note(program: u8, key: u8, ticks: u32) -> Vec<u8> {
    file(0, 480, &[track(&[(0, &[0xC0, program]), (0, &[0x90, key, 100]), (ticks, &[0x80, key, 0])])])
}

/// Mean frequency of the left channel, by its rising zero crossings.
fn frequency(samples: &[i16], from: usize, to: usize) -> f64 {
    let left: Vec<i16> = samples.chunks(2).map(|f| f[0]).collect();
    let part = &left[from..to];
    let crossings: Vec<usize> = (1..part.len()).filter(|&n| part[n - 1] < 0 && part[n] >= 0).collect();
    let (first, last) = (crossings[0], *crossings.last().unwrap());
    (crossings.len() - 1) as f64 * f64::from(RATE) / (last - first) as f64
}

/// Root mean square of the left channel over frames `from..to`.
fn loudness(samples: &[i16], from: usize, to: usize) -> f64 {
    let left: Vec<f64> = samples.chunks(2).skip(from).take(to - from).map(|f| f64::from(f[0])).collect();
    (left.iter().map(|v| v * v).sum::<f64>() / left.len() as f64).sqrt()
}

#[test]
fn format_0_with_running_status_and_a_tempo() {
    let bytes = file(
        0,
        96,
        &[track(&[
            (0, &[0xFF, 0x51, 3, 0x07, 0xA1, 0x20]), // 500000 us a quarter
            (0, &[0x90, 60, 64]),
            (0, &[64, 70]),       // running status: another note on
            (48, &[60, 0]),       // velocity 0: off
            (0, &[0x80, 64, 10]), // a real note off
            (0, &[0xE0, 0x00, 0x60]),
            (0, &[0xB0, 64, 127]),
        ])],
    );
    let song = smf::read(&bytes).unwrap();
    assert_eq!(song.division, Division::Quarter(96));
    let kinds: Vec<(u64, Kind)> = song.events.iter().map(|e| (e.tick, e.kind)).collect();
    assert_eq!(
        kinds,
        vec![
            (0, Kind::Tempo(500_000)),
            (0, Kind::On(0, 60, 64)),
            (0, Kind::On(0, 64, 70)),
            (48, Kind::Off(0, 60)),
            (48, Kind::Off(0, 64)),
            (48, Kind::Bend(0, (0x60 << 7) - 8192)),
            (48, Kind::Control(0, 64, 127)),
        ]
    );
}

#[test]
fn format_1_tracks_are_merged_in_time_keeping_their_order_at_one_tick() {
    let a = track(&[(10, &[0x90, 60, 1]), (10, &[0x80, 60, 0])]);
    let b = track(&[(5, &[0x91, 62, 2]), (15, &[0x81, 62, 0]), (0, &[0x91, 62, 3])]);
    let song = smf::read(&file(1, 480, &[a, b])).unwrap();
    let got: Vec<(u64, Kind)> = song.events.iter().map(|e| (e.tick, e.kind)).collect();
    assert_eq!(got, vec![(5, Kind::On(1, 62, 2)), (10, Kind::On(0, 60, 1)), (20, Kind::Off(0, 60)), (20, Kind::Off(1, 62)), (20, Kind::On(1, 62, 3))]);
}

#[test]
fn sysex_and_other_meta_events_are_stepped_over_and_unknown_chunks_too() {
    let mut bytes = file(0, 480, &[track(&[(0, &[0xF0, 3, 1, 2, 0xF7]), (0, &[0xFF, 0x03, 4, b'n', b'a', b'm', b'e']), (0, &[0x90, 60, 9])])]);
    // A chunk of an unknown type before the track: skipped.
    let at = 14;
    let mut odd = b"XFIH".to_vec();
    odd.extend_from_slice(&3u32.to_be_bytes());
    odd.extend_from_slice(&[1, 2, 3]);
    bytes.splice(at..at, odd);
    let song = smf::read(&bytes).unwrap();
    assert_eq!(song.events, vec![Event { tick: 0, kind: Kind::On(0, 60, 9) }]);
}

#[test]
fn running_status_does_not_survive_a_sysex() {
    let bytes = file(0, 480, &[track(&[(0, &[0x90, 60, 9]), (0, &[0xF0, 1, 0xF7]), (0, &[61, 9])])]);
    assert_eq!(smf::read(&bytes), Err(Error::Corrupt("a data byte with no status before it")));
}

#[test]
fn what_is_refused() {
    assert_eq!(smf::read(b"RIFF....").unwrap_err(), Error::NotMidi);
    assert!(matches!(smf::read(&file(2, 480, &[track(&[])])), Err(Error::Unsupported(_))));
    assert!(matches!(smf::read(&file(0, 480, &[track(&[]), track(&[])])), Err(Error::Corrupt(_))));
    assert!(matches!(smf::read(&file(1, 0, &[track(&[])])), Err(Error::Corrupt(_))));
    // An SMPTE division of -23 frames a second, and one of -128.
    assert!(matches!(smf::read(&file(1, 0xE9_28, &[track(&[])])), Err(Error::Corrupt(_))));
    assert!(matches!(smf::read(&file(1, 0x80_28, &[track(&[])])), Err(Error::Corrupt(_))));
    // A variable-length number of five bytes.
    let mut long = file(0, 480, &[track(&[])]);
    long.truncate(long.len() - 4);
    let n = long.len();
    long[n - 4..].copy_from_slice(&8u32.to_be_bytes());
    long.extend_from_slice(&[0x81, 0x81, 0x81, 0x81, 0x01, 0x90, 60, 1]);
    assert!(matches!(smf::read(&long), Err(Error::Corrupt(_))));
    // A tempo of zero, or of two bytes.
    assert!(matches!(smf::read(&file(0, 480, &[track(&[(0, &[0xFF, 0x51, 3, 0, 0, 0])])])), Err(Error::Corrupt(_))));
    assert!(matches!(smf::read(&file(0, 480, &[track(&[(0, &[0xFF, 0x51, 2, 1, 1])])])), Err(Error::Corrupt(_))));
    // A system real-time byte in a track.
    assert!(matches!(smf::read(&file(0, 480, &[track(&[(0, &[0xF8])])])), Err(Error::Corrupt(_))));
    // A status byte where a data byte belongs.
    assert!(matches!(smf::read(&file(0, 480, &[track(&[(0, &[0x90, 0x90, 1])])])), Err(Error::Corrupt(_))));
}

#[test]
fn more_events_than_kept_is_refused_not_grown() {
    let mut body = vec![0, 0x90, 60, 1];
    for _ in 0..smf::EVENTS_MOST {
        body.extend_from_slice(&[0, 60, 1]); // running status
    }
    let bytes = file(0, 480, &[body]);
    assert_eq!(smf::read(&bytes), Err(Error::TooBig));
}

#[test]
fn smpte_time_runs_at_its_frame_rate() {
    // 25 frames a second, 40 ticks a frame: 1000 ticks a second. A note
    // on at tick 500 starts half a second in.
    let division = 0xE7_28; // -25, 40
    let bytes = file(0, division, &[track(&[(0, &[0xC0, 72]), (500, &[0x90, 69, 100]), (500, &[0x80, 69, 0])])]);
    assert_eq!(smf::read(&bytes).unwrap().division, Division::Smpte { fps: 25, ticks: 40 });
    let samples = render(&bytes, RATE, 10 * u64::from(RATE)).unwrap();
    let first = samples.chunks(2).position(|f| f[0] != 0).unwrap();
    assert!((24_000..24_010).contains(&first), "the note started at frame {first}");
}

#[test]
fn a4_is_440_hz_and_a_full_bend_up_two_semitones() {
    // Program 72 (a pipe: a held sine).
    let samples = render(&one_note(72, 69, 960), RATE, u64::from(RATE)).unwrap();
    let f = frequency(&samples, 4800, 40000);
    assert!((f - 440.0).abs() < 1.0, "A4 at {f} Hz");
    let c = frequency(&render(&one_note(72, 60, 960), RATE, u64::from(RATE)).unwrap(), 4800, 40000);
    assert!((c - 261.63).abs() < 1.0, "C4 at {c} Hz");
    let bent = file(0, 480, &[track(&[(0, &[0xC0, 72]), (0, &[0xE0, 0x7F, 0x7F]), (0, &[0x90, 69, 100]), (960, &[0x80, 69, 0])])]);
    let b = frequency(&render(&bent, RATE, u64::from(RATE)).unwrap(), 4800, 40000);
    // 440 * 2^(2/12) = 493.88; the bend's top is 8191/8192 of two semitones.
    assert!((b - 493.88).abs() < 2.0, "bent to {b} Hz");
}

#[test]
fn a_second_at_120_beats_a_minute_and_the_tempo_followed() {
    // An organ (no decay; a 60 ms release): 960 ticks at 480 a quarter
    // and 500000 us a quarter is one second, then the release.
    let samples = render(&one_note(16, 69, 960), RATE, 10 * u64::from(RATE)).unwrap();
    let frames = samples.len() / 2;
    assert!((48_000..48_000 + 4000).contains(&frames), "{frames} frames");
    // Twice as fast: half a second.
    let fast = file(0, 480, &[track(&[(0, &[0xFF, 0x51, 3, 0x03, 0xD0, 0x90]), (0, &[0xC0, 16]), (0, &[0x90, 69, 100]), (960, &[0x80, 69, 0])])]);
    let frames = render(&fast, RATE, 10 * u64::from(RATE)).unwrap().len() / 2;
    assert!((24_000..24_000 + 4000).contains(&frames), "{frames} frames");
}

#[test]
fn voices_are_bounded_and_the_oldest_taken() {
    // A hundred keys at once, held a second.
    let mut on = Vec::new();
    for key in 20..120u8 {
        on.push((0u32, vec![0x90, key, 100]));
    }
    let events: Vec<(u32, &[u8])> = on.iter().map(|(d, b)| (*d, b.as_slice())).chain([(960u32, &[0xB0u8, 123, 0][..])]).collect();
    let song = smf::read(&file(0, 480, &[track(&events)])).unwrap();
    let mut player = Player::new(song, RATE, 5 * u64::from(RATE));
    let mut buffer = vec![0i16; 4096];
    while player.render(&mut buffer) > 0 {}
    assert_eq!(player.voices_most(), crate::VOICES);
}

#[test]
fn the_pedal_holds_a_released_key_until_it_comes_up() {
    // Organ: full level while held. Key down, pedal down, key up at
    // 0.5 s, pedal up at 1 s.
    let bytes = file(0, 480, &[track(&[(0, &[0xC0, 16]), (0, &[0x90, 69, 100]), (0, &[0xB0, 64, 127]), (480, &[0x80, 69, 0]), (480, &[0xB0, 64, 0])])]);
    let samples = render(&bytes, RATE, 10 * u64::from(RATE)).unwrap();
    let held = loudness(&samples, 30_000, 46_000);
    assert!(held > 1000.0, "held by the pedal: {held}");
    // Released when the pedal came up: over 60 ms, then silence.
    let frames = samples.len() / 2;
    assert!(frames < 48_000 + 4000, "{frames} frames");
    // And without the pedal, gone at 0.5 s.
    let plain = file(0, 480, &[track(&[(0, &[0xC0, 16]), (0, &[0x90, 69, 100]), (480, &[0x80, 69, 0]), (480, &[0xB0, 7, 100])])]);
    let samples = render(&plain, RATE, 10 * u64::from(RATE)).unwrap();
    assert!(loudness(&samples, 30_000, 46_000) < 1.0);
}

#[test]
fn drums_sound_and_end_by_themselves() {
    // A snare on channel 10 with no note off, then nothing for 2 s.
    let bytes = file(0, 480, &[track(&[(0, &[0x99, 38, 120]), (1920, &[0xB9, 7, 100])])]);
    let samples = render(&bytes, RATE, 10 * u64::from(RATE)).unwrap();
    assert!(loudness(&samples, 0, 4000) > 500.0);
    assert!(loudness(&samples, 20_000, 40_000) < 1.0, "the snare has died away");
    // A kick: a pitched thump, low.
    let kick = file(0, 480, &[track(&[(0, &[0x99, 36, 120])])]);
    let samples = render(&kick, RATE, u64::from(RATE)).unwrap();
    assert!(loudness(&samples, 0, 4000) > 500.0);
}

#[test]
fn the_same_file_gives_the_same_samples() {
    let bytes = file(0, 480, &[track(&[(0, &[0x99, 42, 100]), (0, &[0x90, 60, 90]), (240, &[0x99, 38, 100]), (240, &[0x80, 60, 0])])]);
    assert_eq!(render(&bytes, RATE, u64::from(RATE)).unwrap(), render(&bytes, RATE, u64::from(RATE)).unwrap());
}

#[test]
fn a_song_longer_than_the_limit_stops_at_it() {
    // A note held for 2^27 ticks (over 38 hours at 480 a quarter).
    let bytes = file(0, 480, &[track(&[(0, &[0x90, 60, 90]), (1 << 27, &[0x80, 60, 0])])]);
    assert_eq!(render(&bytes, RATE, 1000).unwrap().len(), 2000);
}

#[test]
fn an_empty_song_plays_nothing() {
    assert!(render(&file(0, 480, &[track(&[])]), RATE, 1000).unwrap().is_empty());
}

/// xorshift64, for the tests' garbage: the same every run.
fn noise(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn sample_song() -> Vec<u8> {
    let a = track(&[
        (0, &[0xFF, 0x51, 3, 0x07, 0xA1, 0x20]),
        (0, &[0xC0, 0]),
        (0, &[0x90, 60, 100]),
        (0, &[64, 90]),
        (120, &[0xE0, 0x00, 0x50]),
        (120, &[0xB0, 64, 127]),
        (0, &[0xF0, 2, 1, 0xF7]),
        (240, &[0x80, 60, 0]),
        (0, &[0x80, 64, 0]),
        (0, &[0xB0, 64, 0]),
    ]);
    let b = track(&[(0, &[0x99, 36, 100]), (240, &[0x99, 42, 80]), (240, &[0x99, 38, 90]), (0, &[0xFF, 0x01, 2, b'h', b'i'])]);
    file(1, 480, &[a, b])
}

#[test]
fn every_cut_of_a_file_is_refused_or_played_never_a_panic() {
    let whole = sample_song();
    assert!(!render(&whole, RATE, u64::from(RATE)).unwrap().is_empty());
    for cut in 0..whole.len() {
        let _ = render(&whole[..cut], RATE, 4800);
    }
}

#[test]
fn every_byte_changed_is_refused_or_played_never_a_panic() {
    let whole = sample_song();
    let limit = 4800u64;
    for at in 0..whole.len() {
        for value in [0x00, 0x01, 0x7F, 0x80, 0xF0, 0xFF, whole[at] ^ 0x40] {
            let mut changed = whole.clone();
            changed[at] = value;
            if let Ok(samples) = render(&changed, RATE, limit) {
                assert!(samples.len() as u64 <= 2 * limit);
            }
        }
    }
}

#[test]
fn garbage_after_a_header_is_refused_or_played_never_a_panic() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    for round in 0..3000 {
        let length = (noise(&mut state) % 300) as usize;
        let mut body: Vec<u8> = (0..length).map(|_| noise(&mut state) as u8).collect();
        // Half the rounds: plausible bytes - statuses and data mixed.
        if round % 2 == 0 {
            for byte in body.iter_mut() {
                if *byte >= 0x80 && *byte & 0x0F != 0 {
                    *byte &= 0x7F;
                }
            }
        }
        let tracks = 1 + (round % 3) as usize;
        let bytes = file(if tracks == 1 { 0 } else { 1 }, 1 + (noise(&mut state) % 960) as u16, &vec![body; tracks]);
        if let Ok(samples) = render(&bytes, RATE, 2400) {
            assert!(samples.len() <= 4800);
        }
    }
}
