//! `beep [HZ [MS]]`: a tone on the sound card (TheTaaJ K47) - 440 Hz
//! for 500 ms unless told otherwise - through the `audio` driver
//! (`taaj::audio`). 44.1 kHz, two channels, a square wave at a quarter
//! of full volume: no floating point, and a sound a test can find in a
//! recording by counting its sign changes.

#![no_std]
#![no_main]

use taaj::audio::{Audio, SAMPLES_MAX};
use taaj::{eprintln, println};

taaj::program!(main);

const RATE: u32 = 44_100;
const LEVEL: i16 = 8192;

fn main() -> i64 {
    let arguments = taaj::arguments();
    let number = |n: usize, default: u32| arguments.get(n).map_or(Some(default), |a| a.parse().ok());
    let (Some(hz), Some(ms)) = (number(0, 440), number(1, 500)) else {
        eprintln!("usage: beep [HZ [MS]]");
        return 2;
    };
    if !(20..=20_000).contains(&hz) || !(1..=10_000).contains(&ms) {
        eprintln!("beep: 20 to 20000 Hz, for 1 to 10000 ms");
        return 2;
    }
    let played = Audio::find().and_then(|card| {
        card.start(RATE, 2)?;
        // Half a period, in frames: the wave's sign changes that often.
        let half = u64::from((RATE / (2 * hz)).max(1));
        let frames = u64::from(RATE) * u64::from(ms) / 1000;
        let mut piece = [0u8; SAMPLES_MAX];
        let mut frame = 0u64;
        while frame < frames {
            let count = (SAMPLES_MAX / 4).min((frames - frame) as usize);
            for k in 0..count {
                let value = if ((frame + k as u64) / half) % 2 == 0 { LEVEL } else { -LEVEL };
                let [a, b] = value.to_le_bytes();
                piece[4 * k..4 * k + 4].copy_from_slice(&[a, b, a, b]);
            }
            card.samples(&piece[..4 * count])?;
            frame += count as u64;
        }
        card.drain()
    });
    match played {
        Ok(()) => {
            println!("beep: {hz} Hz for {ms} ms, played");
            0
        }
        Err(why) => {
            eprintln!("beep: {}", why.describe());
            1
        }
    }
}
