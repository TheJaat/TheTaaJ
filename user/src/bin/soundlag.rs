//! `soundlag [MS]`: how far behind its arrival a sound is heard (TheTaaJ
//! K239, k239-lead-1) - the driver's LATENCY, through the audio service.
//!
//!     soundlag        the sound playing now, else the last one
//!     soundlag 3000   a quiet tone of 3000 ms (1 to 60000) played
//!                     meanwhile, LATENCY asked twice a second as it
//!                     plays, then once more after it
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

fn main() -> i64 {
    let arguments = taaj::arguments();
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
    let played = (|| {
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
    })();
    match played {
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
