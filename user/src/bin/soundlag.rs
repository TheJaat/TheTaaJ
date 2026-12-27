//! `soundlag [MS]`: how far behind its arrival a sound is heard (TheTaaJ
//! K239, k239-lead-1) - the driver's LATENCY, through the audio service.
//!
//!     soundlag        the sound playing now, else the last one
//!     soundlag 3000   a quiet tone of 3000 ms (1 to 60000) played
//!                     meanwhile, LATENCY asked twice a second as it
//!                     plays, then once more after it
//!
//!     soundlag busy [MS [THREADS]]
//!                     as `soundlag MS` (3000), with THREADS threads (1
//!                     to 16; 4) spinning at the default priority all
//!                     the while - a loaded machine (small-audio-1): the
//!                     audio service and the card's driver run at a
//!                     real-time priority (init's AUDIO_PRIORITY, -8),
//!                     so the spinning should cost the sound nothing;
//!                     the last line says the spins, to show the load
//!                     was there, and the sound's underruns
//!
//!     soundlag click [N [PACE]]
//!                     N clicks (1 to 100; 10), about a third of a
//!                     second apart, in a stream of silence paced to
//!                     PACE ms (0 to 255; 5 - 0 is the service's
//!                     default queue): for each, when it was sent and
//!                     how far ahead of the card it was then (the audio
//!                     service's DELAY) - audio-k239-k242-1's measure of
//!                     K239's delay from a program's write to the DAC,
//!                     which audioextra64-test checks against when QEMU's
//!                     recording heard each click
//!
//!     soundlag position [MS]
//!                     a quiet tone of MS ms (100 to 60000; 3000) at
//!                     44.1 kHz, written as fast as the service takes
//!                     it (its 400 ms queue, as a film's player does),
//!                     the audio service's POSITION asked at each
//!                     answer: how far the frames it says the card has
//!                     played are off the clock (a straight line from
//!                     the reading 200 ms into the stream, past the
//!                     card's own start fill), the rate they came at, and
//!                     after the drain the frames played against those
//!                     written - audio-k239-k242-1's check of the clock
//!                     vplay takes (TheJat-WSL's mail 464)
//!
//! Each line: the lead the driver keeps ahead of the card now and the
//! longest it was in the sound (it grows 10 ms with each underrun, and
//! steps back after 5 s of steady sound), the underruns, and how far
//! ahead of the card the sound was as each piece of it was taken - the
//! delay a new sample waits in the card's ring, the mixer's one block
//! (5 ms) on top. A tool for a real machine's measure: MaK's boot steps
//! run it while music plays.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use taaj::audio::{Audio, Latency, SAMPLES_MAX};
use taaj::{eprintln, println};

taaj::program!(main);

const RATE: u32 = 48_000;
/// Quiet: a sixty-fourth of full scale.
const LEVEL: i16 = 512;
/// LATENCY asked this often as the tone plays, in frames: half a second.
const EVERY: u64 = RATE as u64 / 2;

/// Microseconds as milliseconds with one decimal.
struct Ms(u32);

impl core::fmt::Display for Ms {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let tenths = (self.0 + 50) / 100;
        write!(f, "{}.{} ms", tenths / 10, tenths % 10)
    }
}

fn say(l: &Latency) {
    let when = if l.playing { "now" } else { "the last sound" };
    if l.ahead_count == 0 && !l.playing && l.lead == 0 {
        println!("soundlag: nothing played yet");
        return;
    }
    let ahead = Line((l.ahead_count > 0).then_some((l.ahead_least, l.ahead_most, l.ahead_average, l.ahead_count)));
    println!("soundlag: {when}: lead {} (at most {}), {} underrun(s){ahead}", Ms(l.lead), Ms(l.lead_most), l.underruns);
}

struct Line(Option<(u32, u32, u32, u32)>);

impl core::fmt::Display for Line {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.0 {
            Some((least, most, average, count)) => {
                write!(f, "; ahead of the card {} to {}, {} on average, over {count} piece(s)", Ms(least), Ms(most), Ms(average))
            }
            None => Ok(()),
        }
    }
}

/// The clicks (audio-k239-k242-1): `count` of them, each 2 ms of a 2
/// kHz square wave at half scale - a sharp edge to find in a recording
/// - about 300 ms apart (and up to 37 ms more, pseudo-random, so that
/// they fall at every place in the service's blocks and the card's
/// segments), in silence written a millisecond at a time with the
/// stream paced to `pace` ms. Before each, DELAY: how far ahead of the
/// card the click's first sample is as it is sent - its delay to the
/// DAC, but for the card's codec.
fn clicks(card: &Audio, count: u32, pace: u8) -> Result<(), taaj::audio::AudioError> {
    const PIECE: usize = (RATE / 1000) as usize;
    const CLICK: usize = 2 * PIECE;
    card.start(RATE, 2)?;
    if pace > 0 {
        card.pace(pace)?;
    }
    let silence = [0u8; 4 * PIECE];
    let mut click = [0u8; 4 * CLICK];
    for k in 0..CLICK {
        let value: i16 = if (k / 12) % 2 == 0 { 16384 } else { -16384 };
        let [a, b] = value.to_le_bytes();
        click[4 * k..4 * k + 4].copy_from_slice(&[a, b, a, b]);
    }
    let mut seed: u32 = 0x2545_F491;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let start = taaj::monotonic_ns();
    let (mut least, mut most, mut sum) = (u32::MAX, 0u32, 0u64);
    let mut at_ms = 0u64;
    for n in 1..=count {
        // Silence to the click's time.
        let due = start + (u64::from(n) * 300 + u64::from(next() % 38)) * 1_000_000;
        while taaj::monotonic_ns() < due {
            card.samples(&silence)?;
        }
        let ahead = card.delay()?;
        let sent = taaj::monotonic_ns();
        card.samples(&click)?;
        let us = (u64::from(ahead) * 1_000_000 / u64::from(RATE)) as u32;
        (least, most, sum) = (least.min(us), most.max(us), sum + u64::from(us));
        at_ms = (sent - start) / 1_000_000;
        println!("soundlag: click {n} at {}.{:03} ms: {} ahead of the card", (sent - start) / 1_000_000, (sent - start) / 1_000 % 1_000, Ms(us));
    }
    // A last stretch of silence, so the last click is heard before the
    // drain's end.
    while taaj::monotonic_ns() < start + (at_ms + 200) * 1_000_000 {
        card.samples(&silence)?;
    }
    card.drain()?;
    let paced = if pace > 0 { alloc::format!("paced to {pace} ms") } else { alloc::string::String::from("not paced") };
    println!("soundlag: {count} click(s), {paced}: {} to {} ahead of the card, {} on average", Ms(least), Ms(most), Ms((sum / u64::from(count)) as u32));
    Ok(())
}

/// POSITION against the clock (audio-k239-k242-1): `ms` of a quiet
/// tone at 44.1 kHz (not the service's rate, so its scaling is in the
/// check), POSITION asked after each piece; the frames played against
/// the time since the first played frame, and at the end against those
/// written.
fn position(card: &Audio, ms: u32) -> Result<(), taaj::audio::AudioError> {
    const HZ: u32 = 44_100;
    const PIECE: usize = (HZ / 100) as usize;
    card.start(HZ, 2)?;
    let mut piece = [0u8; 4 * PIECE];
    let total = u64::from(ms) * u64::from(HZ) / 1000;
    let mut written = 0u64;
    // The first frame played: when, and the count then.
    let mut first: Option<(u64, u64)> = None;
    let (mut low, mut high) = (i64::MAX, i64::MIN);
    let (mut readings, mut back) = (0u32, 0u32);
    let mut last = (0u64, 0u64);
    let mut said = 0u64;
    while written < total {
        let n = (total - written).min(PIECE as u64) as usize;
        for k in 0..n {
            // 441 Hz: a hundredth of the rate, ten cycles a piece.
            let value: i16 = if ((written as usize + k) / 50) % 2 == 0 { LEVEL } else { -LEVEL };
            let [a, b] = value.to_le_bytes();
            piece[4 * k..4 * k + 4].copy_from_slice(&[a, b, a, b]);
        }
        card.samples(&piece[..4 * n])?;
        written += n as u64;
        let p = card.position()?;
        let now = taaj::monotonic_ns();
        readings += 1;
        if p.played < said {
            back += 1;
        }
        said = p.played;
        // The line starts 200 ms into the stream: at a stream's start
        // the card's device fills a buffer of its own at once (QEMU's
        // codec: 8 KiB, 21 ms of the service's 32-bit stereo), read but
        // not yet heard - a step of the count once, then a constant
        // offset, not the clock's rate (audio-k239-k242-1).
        if p.played < u64::from(HZ) / 5 {
            continue;
        }
        let (t0, p0) = *first.get_or_insert((now, p.played));
        // Microseconds of sound played past the first, less those of
        // the clock: positive, the count ran ahead of the clock.
        let off = ((p.played - p0) * 1_000_000 / u64::from(HZ)) as i64 - ((now - t0) / 1000) as i64;
        (low, high) = (low.min(off), high.max(off));
        last = (now, p.played);
    }
    card.drain()?;
    let end = card.position()?;
    let Some((t0, p0)) = first else {
        println!("soundlag: position: nothing played");
        return Ok(());
    };
    let hz = (last.1 - p0) * 1_000_000_000 / (last.0 - t0).max(1);
    let signed = |us: i64| alloc::format!("{}{}", if us < 0 { "-" } else { "+" }, Ms(us.unsigned_abs() as u32));
    println!(
        "soundlag: position: {readings} reading(s) over {} ms: {hz} Hz against the clock (written at {HZ}), off the clock by {} to {}, back {back} time(s); at the end {} of {written} frame(s) played; {} gap(s), {} card underrun(s)",
        (last.0 - t0) / 1_000_000,
        signed(low),
        signed(high),
        end.played,
        end.gaps,
        end.card_underruns
    );
    Ok(())
}

/// `ms` of the quiet tone, LATENCY said twice a second as it plays:
/// the last sound's LATENCY after its drain.
fn tone(card: &Audio, ms: u32) -> Result<Latency, taaj::audio::AudioError> {
    card.start(RATE, 2)?;
    let frames = u64::from(RATE) * u64::from(ms) / 1000;
    // A square wave of 250 Hz: a sound, quiet.
    let half = u64::from(RATE / 500);
    let mut piece = [0u8; SAMPLES_MAX];
    let mut frame = 0u64;
    let mut next = EVERY;
    while frame < frames {
        let count = (SAMPLES_MAX / 4).min((frames - frame) as usize);
        for k in 0..count {
            let value = if ((frame + k as u64) / half) % 2 == 0 { LEVEL } else { -LEVEL };
            let [a, b] = value.to_le_bytes();
            piece[4 * k..4 * k + 4].copy_from_slice(&[a, b, a, b]);
        }
        card.samples(&piece[..4 * count])?;
        frame += count as u64;
        if frame >= next {
            next += EVERY;
            say(&card.latency()?);
        }
    }
    card.drain()?;
    card.latency()
}

/// The most spinning threads `soundlag busy` makes.
const BUSY_MAX: u32 = 16;

/// `soundlag busy`: the tone with `threads` threads spinning meanwhile
/// (small-audio-1, K239's loaded machine). The threads are this
/// program's, at its priority (the default: a program the shell
/// started); each counts its rounds of spinning until told to stop.
fn busy(card: &Audio, ms: u32, threads: u32) -> Result<(), taaj::audio::AudioError> {
    let stop = Arc::new(AtomicBool::new(false));
    let rounds = Arc::new(AtomicU64::new(0));
    let mut spinning = alloc::vec::Vec::new();
    for _ in 0..threads {
        let (stop, rounds) = (stop.clone(), rounds.clone());
        let work = move || {
            while !stop.load(Ordering::Relaxed) {
                for _ in 0..10_000 {
                    core::hint::spin_loop();
                }
                rounds.fetch_add(1, Ordering::Relaxed);
            }
        };
        match taaj::thread::spawn(work) {
            Ok(thread) => spinning.push(thread),
            Err(why) => eprintln!("soundlag: a spinning thread could not be made: {why:?}"),
        }
    }
    let started = spinning.len();
    let played = tone(card, ms);
    stop.store(true, Ordering::Relaxed);
    for thread in spinning {
        thread.join();
    }
    let last = played?;
    say(&last);
    println!(
        "soundlag: busy: {started} thread(s) spun {} round(s) at the default priority over {ms} ms; the sound's lead at most {}, {} underrun(s)",
        rounds.load(Ordering::Relaxed),
        Ms(last.lead_most),
        last.underruns
    );
    Ok(())
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    if arguments.first().map(|a| a.as_str()) == Some("busy") {
        let ms = arguments.get(1).map_or(Some(3000), |a| a.parse::<u32>().ok().filter(|n| (1..=60_000).contains(n)));
        let threads = arguments.get(2).map_or(Some(4), |a| a.parse::<u32>().ok().filter(|n| (1..=BUSY_MAX).contains(n)));
        let (Some(ms), Some(threads), None) = (ms, threads, arguments.get(3)) else {
            eprintln!("usage: soundlag busy [MS [THREADS]] (MS 1 to 60000, THREADS 1 to {BUSY_MAX})");
            return 2;
        };
        let card = match Audio::find() {
            Ok(card) => card,
            Err(why) => {
                eprintln!("soundlag: {}", why.describe());
                return 1;
            }
        };
        return match busy(&card, ms, threads) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("soundlag: {}", why.describe());
                1
            }
        };
    }
    if arguments.first().map(|a| a.as_str()) == Some("position") {
        let ms = arguments.get(1).map_or(Some(3000), |a| a.parse::<u32>().ok().filter(|n| (100..=60_000).contains(n)));
        let (Some(ms), None) = (ms, arguments.get(2)) else {
            eprintln!("usage: soundlag position [MS] (100 to 60000)");
            return 2;
        };
        let card = match Audio::find() {
            Ok(card) => card,
            Err(why) => {
                eprintln!("soundlag: {}", why.describe());
                return 1;
            }
        };
        return match position(&card, ms) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("soundlag: {}", why.describe());
                1
            }
        };
    }
    if arguments.first().map(|a| a.as_str()) == Some("click") {
        let count = arguments.get(1).map_or(Some(10), |a| a.parse::<u32>().ok().filter(|n| (1..=100).contains(n)));
        let pace = arguments.get(2).map_or(Some(5), |a| a.parse::<u8>().ok());
        let (Some(count), Some(pace), None) = (count, pace, arguments.get(3)) else {
            eprintln!("usage: soundlag click [N [PACE]] (N 1 to 100, PACE 0 to 255 ms)");
            return 2;
        };
        let card = match Audio::find() {
            Ok(card) => card,
            Err(why) => {
                eprintln!("soundlag: {}", why.describe());
                return 1;
            }
        };
        return match clicks(&card, count, pace) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("soundlag: {}", why.describe());
                1
            }
        };
    }
    let ms = match arguments.first().map(|a| a.parse::<u32>()) {
        None => None,
        Some(Ok(ms)) if (1..=60_000).contains(&ms) => Some(ms),
        Some(_) => {
            eprintln!("usage: soundlag [MS] (1 to 60000)");
            return 2;
        }
    };
    let card = match Audio::find() {
        Ok(card) => card,
        Err(why) => {
            eprintln!("soundlag: {}", why.describe());
            return 1;
        }
    };
    let Some(ms) = ms else {
        return match card.latency() {
            Ok(l) => {
                say(&l);
                0
            }
            Err(why) => {
                eprintln!("soundlag: {}", why.describe());
                1
            }
        };
    };
    match tone(&card, ms) {
        Ok(last) => {
            say(&last);
            0
        }
        Err(why) => {
            eprintln!("soundlag: {}", why.describe());
            1
        }
    }
}
