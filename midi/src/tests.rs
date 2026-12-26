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

// midi-2: the three notes of TheJat-WSL's review (mail 302).

/// Played whole at `rate`, for at most an hour (`play`'s limit): the
/// frames, and whether it ended at a long silence.
fn played(bytes: &[u8], rate: u32) -> (u64, bool) {
    let mut player = Player::new(smf::read(bytes).unwrap(), rate, 3600 * u64::from(rate));
    let mut buffer = [0i16; 2 * 1024];
    while player.render(&mut buffer) > 0 {}
    (player.frames(), player.ended_at_silence())
}

#[test]
fn the_reviews_40_byte_hour_of_silence_ends_at_once() {
    // Division 1, the slowest tempo (0xFFFFFF us a quarter), one note
    // at tick 216: 216 x 16.8 s, past the hour. It held `play` for the
    // whole hour, in silence; now nothing is played.
    let bytes = file(0, 1, &[track(&[(0, &[0xFF, 0x51, 3, 0xFF, 0xFF, 0xFF]), (216, &[0x90, 60, 100])])]);
    assert!(bytes.len() <= 40, "{} bytes", bytes.len());
    assert_eq!(played(&bytes, 8000), (0, true));
}

#[test]
fn two_notes_2_to_the_28_ticks_apart_end_after_the_first() {
    // The second note about 2^28 ticks (155 hours at 480 a quarter) on.
    let bytes = file(0, 480, &[track(&[(0, &[0x90, 60, 100]), (480, &[0x80, 60, 0]), (0x0FFF_FFFF, &[0x90, 62, 100])])]);
    let (frames, silence) = played(&bytes, 8000);
    assert!(silence);
    // Half a second held, the piano's 250 ms release, a block's look.
    assert!((4000..4000 + 2000 + 1024).contains(&frames), "{frames}");
}

#[test]
fn a_rest_of_59_seconds_is_kept_and_61_is_not() {
    // 960 ticks a second; a note of a second, a rest, a second note.
    let song = |rest_s: u32| file(0, 480, &[track(&[(0, &[0x90, 60, 100]), (960, &[0x80, 60, 0]), (rest_s * 960, &[0x90, 62, 100]), (960, &[0x80, 62, 0])])]);
    let (frames, silence) = played(&song(59), 1000);
    assert!(!silence);
    assert!(frames >= 61_000, "{frames}");
    let (frames, silence) = played(&song(61), 1000);
    assert!(silence);
    assert!(frames < 3000, "{frames}");
    // The gap is to the next note, not to the song's last event: a 30 s
    // rest is played, then the song ends at a 90 s one.
    let bytes = file(0, 480, &[track(&[(0, &[0x90, 60, 100]), (960, &[0x80, 60, 0]), (30 * 960, &[0x90, 62, 100]), (960, &[0x80, 62, 0]), (90 * 960, &[0x90, 64, 100])])]);
    let (frames, silence) = played(&bytes, 1000);
    assert!(silence && (32_000..35_000).contains(&frames), "{frames}");
}

#[test]
fn the_silence_is_reckoned_through_tempo_changes_and_held_notes_are_not_silence() {
    // Tempo events every 30 s in a 150 s rest: not notes - the gap to
    // the next note is still 150 s, and the song ends at it.
    let tempo: &[u8] = &[0xFF, 0x51, 3, 0x07, 0xA1, 0x20];
    let bytes = file(0, 480, &[track(&[(0, &[0x90, 60, 100]), (960, &[0x80, 60, 0]), (30 * 960, tempo), (30 * 960, tempo), (30 * 960, tempo), (30 * 960, tempo), (29 * 960, &[0x90, 62, 100])])]);
    let (frames, silence) = played(&bytes, 1000);
    assert!(silence && frames < 3000, "{frames}");
    // A tempo change in the rest making it shorter: 120 s at 120 beats a
    // minute halved to 60 s from tick 960 on by a tempo four times as
    // fast... that is, 30 s of rest at 500000 us, then 90 s of ticks at
    // a quarter of the time: 30 + 22.5 = 52.5 s - kept.
    let fast: &[u8] = &[0xFF, 0x51, 3, 0x01, 0xE8, 0x48]; // 125000 us
    let bytes = file(0, 480, &[track(&[(0, &[0x90, 60, 100]), (960, &[0x80, 60, 0]), (30 * 960, fast), (90 * 960, &[0x90, 62, 100]), (960, &[0x80, 62, 0])])]);
    let (frames, silence) = played(&bytes, 1000);
    assert!(!silence && frames > 53_000, "{frames}");
    // A note held over the gap (an organ: sustain at full) is not
    // silence: played to its note off, two minutes on.
    let bytes = file(0, 480, &[track(&[(0, &[0xC0, 16]), (0, &[0x90, 60, 100]), (120 * 960, &[0x80, 60, 0])])]);
    let (frames, silence) = played(&bytes, 1000);
    assert!(!silence && frames >= 120_000, "{frames}");
    // Nor is a key let go under the pedal.
    let bytes = file(0, 480, &[track(&[(0, &[0xB0, 64, 127]), (0, &[0x90, 60, 100]), (960, &[0x80, 60, 0]), (120 * 960, &[0xB0, 64, 0])])]);
    let (frames, silence) = played(&bytes, 1000);
    assert!(!silence && frames >= 121_000, "{frames}");
}

#[test]
fn running_status_carries_on_across_a_meta_event() {
    // A marker and a text mid-run: the run goes on.
    let bytes = file(0, 480, &[track(&[(0, &[0x90, 60, 9]), (0, &[0xFF, 0x06, 1, b'A']), (10, &[61, 9]), (0, &[0xFF, 0x01, 2, b'h', b'i']), (10, &[61, 0])])]);
    let song = smf::read(&bytes).unwrap();
    let got: Vec<(u64, Kind)> = song.events.iter().map(|e| (e.tick, e.kind)).collect();
    assert_eq!(got, vec![(0, Kind::On(0, 60, 9)), (10, Kind::On(0, 61, 9)), (20, Kind::Off(0, 61))]);
    // A tempo (a meta event that is kept) mid-run too.
    let bytes = file(0, 480, &[track(&[(0, &[0xB0, 7, 100]), (0, &[0xFF, 0x51, 3, 0x07, 0xA1, 0x20]), (0, &[10, 0])])]);
    let kinds: Vec<Kind> = smf::read(&bytes).unwrap().events.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, vec![Kind::Control(0, 7, 100), Kind::Tempo(500_000), Kind::Control(0, 10, 0)]);
    // A meta event before any status: still no status to run on.
    let bytes = file(0, 480, &[track(&[(0, &[0xFF, 0x01, 1, b'x']), (0, &[60, 9])])]);
    assert_eq!(smf::read(&bytes), Err(Error::Corrupt("a data byte with no status before it")));
}

/// The bytes this thread has allocated and not freed, and the most at
/// once since `Counting::reset` - per thread, as the tests run side by
/// side.
mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        static NOW: Cell<usize> = const { Cell::new(0) };
        static PEAK: Cell<usize> = const { Cell::new(0) };
    }

    pub struct Counting;

    fn grew(by: usize) {
        let _ = NOW.try_with(|now| {
            now.set(now.get() + by);
            let _ = PEAK.try_with(|peak| peak.set(peak.get().max(now.get())));
        });
    }

    fn shrank(by: usize) {
        let _ = NOW.try_with(|now| now.set(now.get().saturating_sub(by)));
    }

    // SAFETY: every call is passed to the system's allocator unchanged;
    // only counted on the side (thread locals with no destructor, which
    // allocate nothing).
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            grew(layout.size());
            // SAFETY: the caller's promises for `alloc`, passed on.
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            shrank(layout.size());
            // SAFETY: `ptr` came from `System` with `layout` (every
            // allocation here is the system's).
            unsafe { System.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
            // Counted as a move: old and new both held for a moment.
            grew(new);
            // SAFETY: as `dealloc`, and the caller's promises for
            // `realloc` passed on.
            let moved = unsafe { System.realloc(ptr, layout, new) };
            shrank(layout.size());
            moved
        }
    }

    /// The most allocated at once by `run`, past what was held before.
    pub fn peak_of<T>(run: impl FnOnce() -> T) -> (T, usize) {
        let before = NOW.with(Cell::get);
        PEAK.with(|peak| peak.set(before));
        let out = run();
        (out, PEAK.with(Cell::get) - before)
    }
}

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

#[test]
fn reading_costs_no_more_than_read_bytes_most() {
    assert_eq!(std::mem::size_of::<Event>(), 16);
    assert_eq!(smf::READ_BYTES_MOST, 4 << 20);
    // The densest file: every event a program change of two bytes (a
    // delta, a data byte, by running status), as many as are kept.
    let mut body = vec![0, 0xC0, 0];
    for n in 1..smf::EVENTS_MOST {
        body.extend_from_slice(&[0, (n % 128) as u8]);
    }
    let bytes = file(0, 480, &[body]);
    let (song, peak) = counting::peak_of(|| smf::read(&bytes));
    assert_eq!(song.unwrap().events.len(), smf::EVENTS_MOST);
    assert!(peak <= smf::READ_BYTES_MOST, "{peak} bytes");
    // Two tracks of half each, merged: midi-1's stable sort took half
    // again (or as much again) for its scratch; the merge takes none.
    let half = |channel: u8| {
        let mut body = vec![0, 0xC0 | channel, 0];
        for n in 1..smf::EVENTS_MOST / 2 {
            body.extend_from_slice(&[(n % 3) as u8, (n % 128) as u8]);
        }
        body
    };
    let bytes = file(1, 480, &[half(0), half(1)]);
    let (song, peak) = counting::peak_of(|| smf::read(&bytes));
    let song = song.unwrap();
    assert_eq!(song.events.len(), smf::EVENTS_MOST);
    assert!(song.events.windows(2).all(|w| w[0].tick <= w[1].tick));
    assert!(peak <= smf::READ_BYTES_MOST, "{peak} bytes");
    // A small file reserves for its own size, not the most.
    let small = sample_song();
    let (_, peak) = counting::peak_of(|| smf::read(&small));
    assert!(peak <= small.len() / 2 * 16, "{peak} bytes");
}

#[test]
fn the_merge_keeps_the_order_a_stable_sort_gives() {
    // Many tracks of random lengths and small random deltas (so many
    // ticks are equal): the in-place merge against std's stable sort,
    // each event told apart by its channel (the track) and key (its
    // place in the track).
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    for round in 0..60 {
        let tracks = 1 + (noise(&mut state) % 40) as usize;
        let mut all = Vec::new();
        for t in 0..tracks {
            let length = (noise(&mut state) % if round % 3 == 0 { 200 } else { 12 }) as usize;
            let mut body = Vec::new();
            for k in 0..length {
                body.extend(number((noise(&mut state) % 4) as u32));
                body.extend_from_slice(&[0x90 | (t % 16) as u8, (k % 128) as u8, 1 + (t / 16) as u8]);
            }
            all.push(body);
        }
        let bytes = file(1, 480, &all);
        let merged = smf::read(&bytes).unwrap().events;
        // The same events in file order, sorted stably.
        let mut expected = Vec::new();
        for (t, body) in all.iter().enumerate() {
            let one = smf::read(&file(0, 480, std::slice::from_ref(body))).unwrap().events;
            assert!(one.iter().all(|e| matches!(e.kind, Kind::On(c, _, v) if c == (t % 16) as u8 && v == 1 + (t / 16) as u8)));
            expected.extend(one);
        }
        expected.sort_by_key(|e| e.tick);
        assert_eq!(merged, expected, "round {round}");
    }
}

// k242-midi-3: RPNs (the bend's range, tuning), vibrato from the
// modulation wheel and pressure, the reverb send.

/// A held pipe (program 72, a sine) on A4 for a second, after `setup`.
fn a4_after(setup: &[&[u8]]) -> Vec<i16> {
    let mut events: Vec<(u32, &[u8])> = std::vec![(0, &[0xC0, 72][..])];
    events.extend(setup.iter().map(|b| (0u32, *b)));
    events.push((0, &[0x90, 69, 100]));
    events.push((960, &[0x80, 69, 0]));
    render(&file(0, 480, &[track(&events)]), RATE, 2 * u64::from(RATE)).unwrap()
}

#[test]
fn rpn_0_sets_the_bends_range_and_rpns_1_and_2_tune() {
    // A full bend up with the range at 12 semitones: an octave.
    let octave = a4_after(&[&[0xB0, 101, 0], &[0xB0, 100, 0], &[0xB0, 6, 12], &[0xE0, 0x7F, 0x7F]]);
    let f = frequency(&octave, 4800, 40000);
    assert!((f - 880.0).abs() < 3.0, "a 12-semitone bend at {f} Hz");
    // The range in cents too (LSB): 1 semitone and 50 cents, bent down.
    let down = a4_after(&[&[0xB0, 101, 0], &[0xB0, 100, 0], &[0xB0, 6, 1], &[0xB0, 38, 50], &[0xE0, 0, 0]]);
    let f = frequency(&down, 4800, 40000);
    assert!((f - 440.0 / 2f64.powf(1.5 / 12.0)).abs() < 1.5, "150 cents down at {f} Hz");
    // Coarse tuning (RPN 2) up a fifth; fine tuning (RPN 1) up 50 cents
    // (14 bits: 8192 + 4096 is 0x60 0x00).
    let fifth = a4_after(&[&[0xB0, 101, 0], &[0xB0, 100, 2], &[0xB0, 6, 64 + 7]]);
    let f = frequency(&fifth, 4800, 40000);
    assert!((f - 659.26).abs() < 2.0, "a fifth up at {f} Hz");
    let fine = a4_after(&[&[0xB0, 101, 0], &[0xB0, 100, 1], &[0xB0, 6, 0x60], &[0xB0, 38, 0]]);
    let f = frequency(&fine, 4800, 40000);
    assert!((f - 452.89).abs() < 1.0, "50 cents up at {f} Hz");
    // The cents first, then the semitones: 150 cents still.
    let later = a4_after(&[&[0xB0, 101, 0], &[0xB0, 100, 0], &[0xB0, 38, 50], &[0xB0, 6, 1], &[0xE0, 0, 0]]);
    let f = frequency(&later, 4800, 40000);
    assert!((f - 440.0 / 2f64.powf(1.5 / 12.0)).abs() < 1.5, "150 cents down at {f} Hz");
    // Data entry with no RPN chosen, after the null RPN, to an NRPN
    // chosen after RPN 0, or to an RPN not kept (1/0, whose low 7 bits
    // are RPN 0's): nothing changes - the bend still two semitones.
    for setup in [
        &[&[0xB0u8, 6, 12][..], &[0xE0, 0x7F, 0x7F]][..],
        &[&[0xB0, 101, 0], &[0xB0, 100, 0], &[0xB0, 101, 127], &[0xB0, 100, 127], &[0xB0, 6, 12], &[0xE0, 0x7F, 0x7F]],
        &[&[0xB0, 101, 0], &[0xB0, 100, 0], &[0xB0, 99, 0], &[0xB0, 98, 0], &[0xB0, 6, 12], &[0xE0, 0x7F, 0x7F]],
        &[&[0xB0, 101, 1], &[0xB0, 100, 0], &[0xB0, 6, 12], &[0xE0, 0x7F, 0x7F]],
    ] {
        let f = frequency(&a4_after(setup), 4800, 40000);
        assert!((f - 493.88).abs() < 2.0, "two semitones, at {f} Hz");
    }
    // Reset all controllers leaves the range set (and the bend at 0),
    // and forgets the RPN chosen.
    let kept = a4_after(&[&[0xB0, 101, 0], &[0xB0, 100, 0], &[0xB0, 6, 12], &[0xB0, 121, 0], &[0xB0, 6, 2], &[0xE0, 0x7F, 0x7F]]);
    let f = frequency(&kept, 4800, 40000);
    assert!((f - 880.0).abs() < 3.0, "still a 12-semitone range at {f} Hz");
    // Set while the note sounds: it moves at once.
    let bytes = file(0, 480, &[track(&[(0, &[0xC0, 72]), (0, &[0xE0, 0x7F, 0x7F]), (0, &[0x90, 69, 100]), (480, &[0xB0, 101, 0]), (0, &[0xB0, 100, 0]), (0, &[0xB0, 6, 12]), (480, &[0x80, 69, 0])])]);
    let samples = render(&bytes, RATE, 2 * u64::from(RATE)).unwrap();
    assert!((frequency(&samples, 2400, 22000) - 493.88).abs() < 2.0);
    assert!((frequency(&samples, 26400, 46000) - 880.0).abs() < 3.0);
}

/// The shortest and longest periods (frames between rising zero
/// crossings) of the left channel over `from..to`.
fn periods(samples: &[i16], from: usize, to: usize) -> (usize, usize) {
    let left: Vec<i16> = samples.chunks(2).map(|f| f[0]).collect();
    let crossings: Vec<usize> = (from + 1..to).filter(|&n| left[n - 1] < 0 && left[n] >= 0).collect();
    let gaps: Vec<usize> = crossings.windows(2).map(|w| w[1] - w[0]).collect();
    (*gaps.iter().min().unwrap(), *gaps.iter().max().unwrap())
}

#[test]
fn the_modulation_wheel_and_pressure_bring_vibrato() {
    // Plain: every period of 440 Hz at 48 kHz is 109 or 110 frames.
    let (short, long) = periods(&a4_after(&[]), 4800, 40000);
    assert!(long - short <= 1, "steady: {short}..{long}");
    // The wheel at 127: 50 cents either way, about 3% - 106 to 113.
    for setup in [&[0xB0u8, 1, 127][..], &[0xD0, 127], &[0xA0, 69, 127]] {
        // (A key's pressure is sent after its note on, to find its voice.)
        let samples = if setup[0] == 0xA0 {
            render(&file(0, 480, &[track(&[(0, &[0xC0, 72]), (0, &[0x90, 69, 100]), (0, setup), (960, &[0x80, 69, 0])])]), RATE, 2 * u64::from(RATE)).unwrap()
        } else {
            a4_after(&[setup])
        };
        let (short, long) = periods(&samples, 4800, 40000);
        assert!(short <= 107 && long >= 112, "vibrato from {setup:?}: {short}..{long}");
        // About A4 still, on average.
        let f = frequency(&samples, 4800, 40000);
        assert!((f - 440.0).abs() < 2.0, "{f} Hz");
    }
    // A pressure on another key: no vibrato on this one.
    let other = render(&file(0, 480, &[track(&[(0, &[0xC0, 72]), (0, &[0x90, 69, 100]), (0, &[0xA0, 70, 127]), (960, &[0x80, 69, 0])])]), RATE, 2 * u64::from(RATE)).unwrap();
    let (short, long) = periods(&other, 4800, 40000);
    assert!(long - short <= 1);
    // Reset all controllers ends it - a key's pressure too.
    let reset = a4_after(&[&[0xB0, 1, 127], &[0xD0, 127], &[0xB0, 121, 0]]);
    let (short, long) = periods(&reset, 4800, 40000);
    assert!(long - short <= 1);
    let reset = render(&file(0, 480, &[track(&[(0, &[0xC0, 72]), (0, &[0x90, 69, 100]), (0, &[0xA0, 69, 127]), (0, &[0xB0, 121, 0]), (960, &[0x80, 69, 0])])]), RATE, 2 * u64::from(RATE)).unwrap();
    let (short, long) = periods(&reset, 4800, 40000);
    assert!(long - short <= 1, "a key's pressure kept after the reset: {short}..{long}");
    // Drums are not wobbled: the kick the same with the wheel.
    let kick = |wheel: u8| render(&file(0, 480, &[track(&[(0, &[0xB9, 1, wheel]), (0, &[0x99, 36, 120])])]), RATE, u64::from(RATE)).unwrap();
    assert_eq!(kick(0), kick(127));
}

#[test]
fn the_reverb_send_rings_after_the_note_and_then_ends() {
    // A short organ note (a 60 ms release), dry and with the send.
    let note = |send: Option<u8>| {
        let mut events: Vec<(u32, Vec<u8>)> = std::vec![(0, std::vec![0xC0, 16])];
        if let Some(send) = send {
            events.push((0, std::vec![0xB0, 91, send]));
        }
        events.push((0, std::vec![0x90, 69, 100]));
        events.push((240, std::vec![0x80, 69, 0]));
        let events: Vec<(u32, &[u8])> = events.iter().map(|(d, b)| (*d, b.as_slice())).collect();
        render(&file(0, 480, &[track(&events)]), RATE, 10 * u64::from(RATE)).unwrap()
    };
    let dry = note(None);
    // A send of 0 is dry: the same samples (no reverb made).
    assert_eq!(note(Some(0)), dry);
    let wet = note(Some(127));
    let (dry_frames, wet_frames) = (dry.len() / 2, wet.len() / 2);
    // The note is a quarter second, its release 60 ms: dry, it ends by
    // then (the render runs on to its buffer's end, at most 4096 more).
    assert!(dry_frames < 12_000 + 3000 + 4096, "{dry_frames}");
    // Wet, it rings on past the dry end, then stops - within the tail's
    // bound, not at the limit.
    assert!(wet_frames > dry_frames + 4800, "the tail: {wet_frames} frames, dry {dry_frames}");
    // It dies away by itself, well before the 4 s bound (some 1.6 s:
    // a feedback loop rounding toward minus infinity rang to the bound).
    assert!(wet_frames < 15_000 + 3 * 48_000, "{wet_frames}");
    // A smaller send, a quieter tail.
    let low = note(Some(30));
    assert!(loudness(&low, 15_000, 20_000) * 2.0 < loudness(&wet, 15_000, 20_000));
    assert!(loudness(&wet, 15_000, 20_000) > 20.0, "heard after the note: {}", loudness(&wet, 15_000, 20_000));
    // While the note sounds, the wet one is louder (the echoes added),
    // and the two sides differ.
    let left: Vec<i16> = wet.chunks(2).map(|f| f[0]).collect();
    let right: Vec<i16> = wet.chunks(2).map(|f| f[1]).collect();
    assert_ne!(left[15_000..20_000], right[15_000..20_000]);
    // The same file, the same samples.
    assert_eq!(note(Some(127)), wet);
}

#[test]
fn pressure_events_are_read() {
    // The channel's pressure, a key's, and a key's again by running status.
    let bytes = file(0, 480, &[track(&[(0, &[0xD3, 90]), (10, &[0xA3, 60, 70]), (0, &[45, 5])])]);
    let kinds: Vec<Kind> = smf::read(&bytes).unwrap().events.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, std::vec![Kind::Pressure(3, 90), Kind::KeyPressure(3, 60, 70), Kind::KeyPressure(3, 45, 5)]);
}

// SoundFonts (audio-k239-k242-1).

use crate::sf2::{self, TestBank};

fn bank(t: TestBank) -> sf2::Bank {
    sf2::read(&t.bytes()).expect("the test bank reads")
}

/// The test bank read: its name, both presets, one region each - the
/// drum preset's tuning the instrument's and its own added - the loop
/// over the last period, the envelope as written.
#[test]
fn a_soundfont_is_read_into_presets_and_regions() {
    let b = bank(TestBank::DEFAULT);
    assert_eq!(b.name, "TheTaaJ test bank");
    assert_eq!(b.samples.len(), 4000 + 46);
    let names: Vec<(&str, u16, u16)> = b.presets.iter().map(|p| (p.name.as_str(), p.bank, p.program)).collect();
    assert_eq!(names, [("Test sine", 0, 0), ("Test drum", 128, 0)]);
    let melodic = b.preset(0, 0).unwrap();
    let r = b.regions_for(melodic, 69, 100).copied().collect::<Vec<_>>();
    assert_eq!(r.len(), 1);
    let r = r[0];
    assert_eq!((r.start, r.end, r.loop_start, r.loop_end, r.mode), (0, 4000, 3900, 4000, 1));
    assert_eq!((r.rate, r.root, r.scale, r.tune), (44_000, 69, 100, 1200));
    assert_eq!((r.attack, r.release, r.sustain, r.decay, r.delay, r.hold), (-12_000, -3986, 0, -12_000, -12_000, -12_000));
    let drums = b.preset(128, 0).unwrap();
    assert_eq!(b.regions_for(drums, 40, 1).next().unwrap().tune, 2400, "the preset's 12 semitones added to the instrument's");
    // Fallbacks: drums of another kit to kit 0; a melodic bank to bank
    // 0's program; a program the bank lacks to none.
    assert_eq!(b.preset(128, 25).unwrap().name, "Test drum");
    assert_eq!(b.preset(8, 0).unwrap().name, "Test sine");
    assert!(b.preset(0, 40).is_none());
}

/// Played from the bank: A4 an octave up (the instrument's tuning) at
/// 880 Hz, E5 at 1318.5, a whole-step bend on top, a drum two octaves
/// up (the kit's tuning added to the instrument's); a program the bank lacks plays the synthesizer's own sound, at
/// A4's own 440.
#[test]
fn notes_are_played_from_the_soundfonts_samples_at_their_pitch() {
    let near = |got: f64, want: f64| (got - want).abs() < want * 0.004;
    for (key, want) in [(69u8, 880.0), (76, 1318.51), (57, 440.0)] {
        let out = crate::render_with(&one_note(0, key, 480), RATE, RATE as u64, Some(bank(TestBank::DEFAULT))).unwrap();
        let f = frequency(&out, 1000, 20_000);
        assert!(near(f, want), "key {key}: {f} Hz");
    }
    // A full bend up (two semitones, RPN 0's default): B5's 987.8.
    let bent = file(0, 480, &[track(&[(0, &[0xE0, 0x7F, 0x7F]), (0, &[0x90, 69, 100]), (480, &[0x80, 69, 0])])]);
    let out = crate::render_with(&bent, RATE, RATE as u64, Some(bank(TestBank::DEFAULT))).unwrap();
    assert!(near(frequency(&out, 1000, 20_000), 987.77), "{}", frequency(&out, 1000, 20_000));
    // Channel 10, key 57 (A3, 220 Hz): the drum kit's two octaves up,
    // 880 Hz - where the melodic preset gives 440.
    let drum = file(0, 480, &[track(&[(0, &[0x99, 57, 100]), (480, &[0x89, 57, 0])])]);
    let out = crate::render_with(&drum, RATE, RATE as u64, Some(bank(TestBank::DEFAULT))).unwrap();
    assert!(near(frequency(&out, 1000, 20_000), 880.0), "{}", frequency(&out, 1000, 20_000));
    // Program 40, which the bank does not have: the synthesizer's own.
    let out = crate::render_with(&one_note(40, 69, 480), RATE, RATE as u64, Some(bank(TestBank::DEFAULT))).unwrap();
    assert!(near(frequency(&out, 5000, 20_000), 440.0));
}

/// Known samples: a bank at the output's rate, played at its root, is
/// its samples one for one - each times one gain, in order, then the
/// loop over and over; let go, it fades out over its release (0.1 s)
/// and ends.
#[test]
fn a_sample_at_its_root_and_rate_is_played_sample_for_sample() {
    let t = TestBank { rate: RATE, root: 60, coarse: 0, ..TestBank::DEFAULT };
    let b = bank(t);
    let samples = b.samples.clone();
    let out = crate::render_with(&one_note(0, 60, 960), RATE, RATE as u64 * 2, Some(b)).unwrap();
    let left: Vec<i64> = out.chunks(2).map(|f| i64::from(f[0])).collect();
    // The attack is instant (-12000 timecents: a millisecond): from
    // frame 100 the level is full and steady.
    let at = 100;
    let gain = left[at + 25] as f64 / f64::from(samples[at + 25]);
    assert!(gain > 0.2, "{gain}");
    for n in at..4000 {
        let want = f64::from(samples[n]) * gain;
        assert!((left[n] as f64 - want).abs() <= 1.5, "frame {n}: {} for {want}", left[n]);
    }
    // Looped: the last period (3900..4000) again and again.
    for n in 4000..40_000 {
        assert_eq!(left[n], left[3900 + (n - 4000) % 100], "frame {n}");
    }
    // Let go at a second: quiet within its release, and ended.
    let after = &left[RATE as usize + RATE as usize / 10 + 100..];
    assert!(after.iter().all(|&x| x.abs() <= 1), "silent after its release");
    assert!(out.len() / 2 < RATE as usize + RATE as usize / 5, "and ended: {} frames", out.len() / 2);
}

/// A bank of untrusted bytes: every cut, every byte changed - refused or
/// read, never a panic, and what is read plays.
#[test]
fn every_damaged_soundfont_is_refused_or_read_never_a_panic() {
    let good = TestBank::DEFAULT.bytes();
    for cut in 0..good.len() {
        if let Ok(b) = sf2::read(&good[..cut]) {
            let _ = crate::render_with(&one_note(0, 69, 96), RATE, 4800, Some(b));
        }
    }
    let mut state = 7u64;
    for _ in 0..20_000 {
        let mut bytes = good.clone();
        for _ in 0..1 + noise(&mut state) % 4 {
            let at = (noise(&mut state) % bytes.len() as u64) as usize;
            bytes[at] = noise(&mut state) as u8;
        }
        if let Ok(b) = sf2::read(&bytes) {
            for r in &b.regions {
                assert!(r.start < r.end && r.end as usize <= b.samples.len());
                assert!(r.mode == 0 || (r.start <= r.loop_start && r.loop_start < r.loop_end && r.loop_end <= r.end));
            }
            let _ = crate::render_with(&one_note(0, 69, 96), RATE, 4800, Some(b));
        }
    }
    assert_eq!(sf2::read(b"RIFF\x04\0\0\0sfbk").err(), Some(sf2::Error::Corrupt("a SoundFont without its sample data or its presets")));
    assert_eq!(sf2::read(b"RIFF\0\0\0\0WAVE").err(), Some(sf2::Error::NotSf2));
    assert_eq!(sf2::read(b"RIFF\xff\0\0\0sfbk").err(), Some(sf2::Error::Truncated));
}

/// A region whose sample is past the samples, and one whose loop is
/// outside its sample: the first left out, the second played unlooped.
#[test]
fn a_region_outside_its_samples_is_left_out_and_a_bad_loop_unlooped() {
    let good = TestBank::DEFAULT.bytes();
    let shdr = good.windows(4).position(|w| w == b"shdr").unwrap() + 8;
    let mut far = good.clone();
    far[shdr + 24..shdr + 28].copy_from_slice(&100_000u32.to_le_bytes());
    let b = sf2::read(&far).unwrap();
    assert!(b.regions.is_empty(), "its end past the samples");
    let mut bad_loop = good.clone();
    bad_loop[shdr + 32..shdr + 36].copy_from_slice(&5000u32.to_le_bytes());
    let b = sf2::read(&bad_loop).unwrap();
    assert_eq!(b.regions[0].mode, 0, "a loop past the sample's end: none");
    // Unlooped, a held note ends with its sample (4000 frames at 44 kHz,
    // an octave up: about 2200 at 48 kHz), not at its note off.
    let out = crate::render_with(&one_note(0, 69, 960), RATE, RATE as u64 * 2, Some(b)).unwrap();
    let left: Vec<i16> = out.chunks(2).map(|f| f[0]).collect();
    assert!(left[..2000].iter().any(|&x| x.abs() > 1000), "it sounded");
    assert!(left[2300..].iter().all(|&x| x == 0), "and ended with its sample");
}

/// The boot test's bank (audioextra64-test) is the test bank's bytes,
/// committed so the boot needs no tool to make it; written again with
/// `WRITE_TEST_BANK=1 cargo test`.
#[test]
fn the_boot_tests_bank_is_the_test_banks_bytes() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/test.sf2");
    if std::env::var_os("WRITE_TEST_BANK").is_some() {
        std::fs::create_dir_all(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata")).unwrap();
        std::fs::write(path, TestBank::DEFAULT.bytes()).unwrap();
    }
    assert!(std::fs::read(path).unwrap() == TestBank::DEFAULT.bytes(), "testdata/test.sf2 is not the test bank: WRITE_TEST_BANK=1 cargo test");
}

/// The instrument zone's attenuation: 60 centibels is half the
/// amplitude (10^(-60/200) = 0.501), against the same note without.
#[test]
fn a_regions_attenuation_is_in_centibels() {
    let play = |t: TestBank| crate::render_with(&one_note(0, 69, 480), RATE, RATE as u64, Some(bank(t))).unwrap();
    let full = loudness(&play(TestBank::DEFAULT), 2000, 20_000);
    let less = loudness(&play(TestBank { attenuation: 60, ..TestBank::DEFAULT }), 2000, 20_000);
    assert!((less / full - 0.501).abs() < 0.01, "{full} then {less}: {}", less / full);
    let quiet = loudness(&play(TestBank { attenuation: 200, ..TestBank::DEFAULT }), 2000, 20_000);
    assert!((quiet / full - 0.1).abs() < 0.005, "20 dB: {}", quiet / full);
}

/// Scale tuning: 50 cents a key, so an octave of keys above the root is
/// a tritone up - A5 from this bank (an octave up) at 880 x 2^(1/2).
#[test]
fn scale_tuning_is_cents_a_key() {
    let t = TestBank { scale: 50, ..TestBank::DEFAULT };
    let out = crate::render_with(&one_note(0, 81, 480), RATE, RATE as u64, Some(bank(t))).unwrap();
    let f = frequency(&out, 1000, 20_000);
    assert!((f - 1244.5).abs() < 5.0, "{f} Hz");
}

/// Sample mode 3: looped while the key is down, then played through to
/// its end - the note ends with its sample, not after its release (1 s
/// here); mode 1 goes on looping through the release.
#[test]
fn mode_3_plays_on_to_the_samples_end_when_let_go() {
    let held = |mode| {
        let t = TestBank { mode, release: 0, ..TestBank::DEFAULT };
        let out = crate::render_with(&one_note(0, 69, 470), RATE, RATE as u64 * 3, Some(bank(t))).unwrap();
        out.chunks(2).rposition(|f| f[0] != 0).unwrap_or(0)
    };
    // Let go at 470 ticks (23500 frames; not 480: at 24000 frames, 44000
    // samples, the sample is just at its end, a whole number of loops
    // in): the loop's 100 samples at 44 kHz an octave up are 55 frames
    // more at most.
    let three = held(3);
    assert!((23_500..23_560).contains(&three), "mode 3 sounded to frame {three}");
    assert!(held(1) > 30_000, "mode 1 sounded on through its release");
}
