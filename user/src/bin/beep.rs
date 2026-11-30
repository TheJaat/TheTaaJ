//! `beep [HZ [MS]]`: a tone on the sound card (TheTaaJ K47) - 440 Hz
//! for 500 ms unless told otherwise - through the `audio` driver,
//! found by its name. 44.1 kHz, two channels, a square wave at a
//! quarter of full volume: no floating point, and a sound a test can
//! find in a recording by counting its sign changes.

#![no_std]
#![no_main]

use abi::audio;
use taaj::{eprintln, println, Handle};

taaj::program!(main);

const RATE: u32 = 44_100;
const LEVEL: i16 = 8192;

/// One request, and its answer: the status byte.
fn ask(driver: Handle, request: &[u8]) -> Result<u8, &'static str> {
    let (answer, theirs) = taaj::channel_create().map_err(|_| "no channel for the answer")?;
    if taaj::send(driver, request, &[theirs]).is_err() {
        let _ = (taaj::close(theirs), taaj::close(answer));
        return Err("the driver cannot be reached");
    }
    let mut reply = [0u8; 160];
    // Samples are answered when they are in the ring: well within a
    // second. A drain waits for the ring to be played.
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 1000);
    let _ = taaj::close(answer);
    match got {
        Ok((n, _)) if n >= 1 => Ok(reply[0]),
        _ => Err("the driver did not answer"),
    }
}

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
    let Some(driver) = taaj::services().and_then(|s| s.lookup("audio").ok()) else {
        eprintln!("beep: there is no sound card");
        return 1;
    };
    let mut start = [audio::START, 0, 0, 0, 0, 2];
    start[1..5].copy_from_slice(&RATE.to_le_bytes());
    match ask(driver, &start) {
        Ok(audio::OK) => {}
        Ok(status) => {
            eprintln!("beep: the driver said no ({status})");
            return 1;
        }
        Err(why) => {
            eprintln!("beep: {why}");
            return 1;
        }
    }
    // Half a period, in frames: the wave's sign changes that often.
    let half = (RATE / (2 * hz)).max(1);
    let frames = RATE as u64 * u64::from(ms) / 1000;
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    message[0] = audio::SAMPLES;
    let per_message = (message.len() - 1) / 4;
    let mut frame = 0u64;
    while frame < frames {
        let count = per_message.min((frames - frame) as usize);
        for k in 0..count {
            let n = frame + k as u64;
            let value = if (n / u64::from(half)) % 2 == 0 { LEVEL } else { -LEVEL };
            let bytes = value.to_le_bytes();
            message[1 + 4 * k..1 + 4 * k + 4].copy_from_slice(&[bytes[0], bytes[1], bytes[0], bytes[1]]);
        }
        if let Err(why) = ask(driver, &message[..1 + 4 * count]).and_then(|s| if s == audio::OK { Ok(()) } else { Err("the driver would not take the samples") }) {
            eprintln!("beep: {why}");
            return 1;
        }
        frame += count as u64;
    }
    match ask(driver, &[audio::DRAIN]) {
        Ok(audio::OK) => {
            println!("beep: {hz} Hz for {ms} ms, played");
            0
        }
        Ok(_) => {
            eprintln!("beep: the sound did not all play");
            1
        }
        Err(why) => {
            eprintln!("beep: {why}");
            1
        }
    }
}
