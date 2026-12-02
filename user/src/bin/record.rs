//! `record FILE MS [RATE [CHANNELS]]`: the microphone (or line in) to a
//! WAV file, for MS milliseconds (TheTaaJ K48's second half). 16-bit
//! PCM, at RATE Hz (22050 if not said; any rate the card takes:
//! `hda::format`), one channel if not said.
//!
//! The samples are taken from the `audio` driver as they come, a few
//! times a tick's worth at a time, gathered in memory, and written as
//! one file at the end - with how much the driver lost, if the taking
//! fell behind (it should not: the ring holds a third of a second).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::audio::{Audio, TAKE_MAX};
use taaj::{eprintln, println};

taaj::program!(main);

/// The longest recording: a minute. (At 48 kHz stereo, 11 MiB.)
const LONGEST_MS: u64 = 60_000;

/// A WAV file's header for `length` bytes of 16-bit PCM.
fn header(rate: u32, channels: u8, length: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    let frame = 2 * u32::from(channels);
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + length).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&u16::from(channels).to_le_bytes());
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&(rate * frame).to_le_bytes());
    h[32..34].copy_from_slice(&(frame as u16).to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&length.to_le_bytes());
    h
}

fn number(text: &str) -> Option<u64> {
    text.parse().ok()
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (name, ms, rate, channels) = match &arguments[..] {
        [name, ms] => (name, number(ms), Some(22_050), Some(1)),
        [name, ms, rate] => (name, number(ms), number(rate), Some(1)),
        [name, ms, rate, channels] => (name, number(ms), number(rate), number(channels)),
        _ => {
            eprintln!("usage: record FILE MS [RATE [CHANNELS]]");
            return 2;
        }
    };
    let (Some(ms), Some(rate), Some(channels)) = (ms, rate, channels) else {
        eprintln!("record: MS, RATE and CHANNELS are numbers");
        return 2;
    };
    if !(1..=LONGEST_MS).contains(&ms) || !(1..=2).contains(&channels) || rate > 192_000 {
        eprintln!("record: 1 to {LONGEST_MS} ms, one or two channels");
        return 2;
    }
    let (rate, channels) = (rate as u32, channels as u8);
    let Some(files) = taaj::file_service() else {
        eprintln!("record: started without the file service");
        return 2;
    };
    let card = match Audio::find() {
        Ok(card) => card,
        Err(why) => {
            eprintln!("record: {}", why.describe());
            return 1;
        }
    };
    // The bytes wanted, in whole frames.
    let frame = 2 * u64::from(channels);
    let wanted = (u64::from(rate) * ms / 1000 * frame) as usize;
    let mut sound: Vec<u8> = Vec::new();
    if sound.try_reserve_exact(wanted).is_err() {
        eprintln!("record: not enough memory for {ms} ms");
        return 1;
    }
    if let Err(why) = card.record(rate, channels) {
        eprintln!("record: {}", why.describe());
        return 1;
    }
    let mut buffer = alloc::vec![0u8; TAKE_MAX];
    // Nothing new for this long means the card is not recording.
    let mut idle = 0;
    while sound.len() < wanted {
        match card.take(&mut buffer) {
            Ok(0) => {
                idle += 1;
                if idle > 100 {
                    break;
                }
                taaj::sleep(2);
            }
            Ok(n) => {
                idle = 0;
                let n = n.min(wanted - sound.len());
                sound.extend_from_slice(&buffer[..n]);
            }
            Err(why) => {
                let _ = card.record_stop();
                eprintln!("record: {}", why.describe());
                return 1;
            }
        }
    }
    let (_, lost) = card.record_stop().unwrap_or((0, 0));
    if sound.len() < wanted {
        eprintln!("record: the card stopped giving sound after {} of {wanted} bytes", sound.len());
        return 1;
    }
    let mut file = Vec::with_capacity(44 + sound.len());
    file.extend_from_slice(&header(rate, channels, sound.len() as u32));
    file.extend_from_slice(&sound);
    if let Err(why) = files.write(name, &file) {
        eprintln!("record: {name}: {}", why.describe());
        return 1;
    }
    println!("record: {name}: {ms} ms at {rate} Hz, {channels} channel(s), {} bytes, {lost} lost", sound.len());
    0
}
