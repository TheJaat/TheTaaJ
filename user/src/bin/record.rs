//! `record [-n] [-e] FILE MS [RATE [CHANNELS [BITS]]]`: the microphone
//! (or line in) to a WAV file, for MS milliseconds (TheTaaJ K48's
//! second half). With `-n` (K242, voice-1) its steady noise - a fan,
//! hum, hiss - is taken down before it is written (`hda::voice`: some
//! 17 dB of a steady noise, a voice kept), each channel on its own.
//! With `-e` (k242-voice-1) the driver takes the echo of what the card
//! is playing out of what it records (RECORD_ECHO, `hda::echo`).
//! PCM of BITS (16 if not said, or 24: sound-7 - if the card's input
//! takes 24, else 16, and said), at RATE Hz (22050 if not said; any
//! rate the card takes: `hda::format`), one channel if not said.
//!
//! The samples are taken from the `audio` driver as they come, a few
//! times a tick's worth at a time, gathered in memory, and written as
//! one file at the end - with how much the driver lost, if the taking
//! fell behind (it should not: the ring holds a third of a second).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::audio::{Audio, AudioError, TAKE_MAX};
use taaj::{eprintln, println};

taaj::program!(main);

/// The longest recording: a minute. (At 48 kHz stereo, 11 MiB.)
const LONGEST_MS: u64 = 60_000;

/// A WAV file's header for `length` bytes of PCM of `bits` (16 or 24:
/// a plain PCM "fmt " chunk, which every player reads at 24 bits too).
fn header(rate: u32, channels: u8, bits: u8, length: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    let frame = u32::from(bits / 8) * u32::from(channels);
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + length).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&u16::from(channels).to_le_bytes());
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&(rate * frame).to_le_bytes());
    h[32..34].copy_from_slice(&(frame as u16).to_le_bytes());
    h[34..36].copy_from_slice(&u16::from(bits).to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&length.to_le_bytes());
    h
}

fn number(text: &str) -> Option<u64> {
    text.parse().ok()
}

/// The PCM in `sound` (16-bit, or 24-bit in three bytes, `channels`
/// interleaved) with its steady noise taken down, each channel apart.
fn clean(sound: &mut [u8], rate: u32, channels: usize, bits: u8) {
    let width = usize::from(bits / 8);
    let frame = width * channels;
    let full = if bits == 16 { 32768.0 } else { 8_388_608.0 };
    let mut samples: Vec<f32> = Vec::with_capacity(sound.len() / frame);
    for channel in 0..channels {
        samples.clear();
        for f in sound.chunks_exact(frame) {
            let b = &f[channel * width..channel * width + width];
            let v = if bits == 16 { i32::from(i16::from_le_bytes([b[0], b[1]])) } else { i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8 };
            samples.push(v as f32 / full);
        }
        hda::voice::NoiseSuppressor::new(rate).clean(&mut samples);
        for (f, v) in sound.chunks_exact_mut(frame).zip(&samples) {
            let x = (v * full).clamp(-full, full - 1.0);
            let x = if x < 0.0 { x - 0.5 } else { x + 0.5 } as i32;
            let b = &mut f[channel * width..channel * width + width];
            if bits == 16 {
                b.copy_from_slice(&(x as i16).to_le_bytes());
            } else {
                b.copy_from_slice(&x.to_le_bytes()[..3]);
            }
        }
    }
}

fn main() -> i64 {
    let mut arguments = taaj::arguments();
    let (mut quiet, mut echo) = (false, false);
    while let Some(option) = arguments.first() {
        match option.as_str() {
            "-n" => quiet = true,
            "-e" => echo = true,
            _ => break,
        }
        arguments.remove(0);
    }
    let (name, ms, rate, channels, bits) = match &arguments[..] {
        [name, ms] => (name, number(ms), Some(22_050), Some(1), Some(16)),
        [name, ms, rate] => (name, number(ms), number(rate), Some(1), Some(16)),
        [name, ms, rate, channels] => (name, number(ms), number(rate), number(channels), Some(16)),
        [name, ms, rate, channels, bits] => (name, number(ms), number(rate), number(channels), number(bits)),
        _ => {
            eprintln!("usage: record [-n] [-e] FILE MS [RATE [CHANNELS [BITS]]]");
            return 2;
        }
    };
    let (Some(ms), Some(rate), Some(channels), Some(bits)) = (ms, rate, channels, bits) else {
        eprintln!("record: MS, RATE, CHANNELS and BITS are numbers");
        return 2;
    };
    if !(1..=LONGEST_MS).contains(&ms) || !(1..=2).contains(&channels) || rate > 192_000 || !matches!(bits, 16 | 24) {
        eprintln!("record: 1 to {LONGEST_MS} ms, one or two channels, 16 or 24 bits");
        return 2;
    }
    let (rate, channels, mut bits) = (rate as u32, channels as u8, bits as u8);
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
    // 24 bits if asked and the card's input takes them; else 16, said.
    let flags = if echo { abi::audio::RECORD_ECHO } else { 0 };
    let started = match card.record_flags(rate, channels, bits, flags) {
        Err(AudioError::Refused(abi::audio::UNSUPPORTED)) if bits == 24 => {
            println!("record: the card records 16 bits at most - recording 16");
            bits = 16;
            card.record_flags(rate, channels, 16, flags)
        }
        other => other,
    };
    if let (true, Err(AudioError::Refused(abi::audio::BAD_REQUEST))) = (echo, &started) {
        let _ = card.record_stop();
        eprintln!("record: this card's driver does not take the echo out (-e)");
        return 1;
    }
    if let Err(why) = started {
        eprintln!("record: {}", why.describe());
        return 1;
    }
    // The bytes wanted, in whole frames: as taken (24 bits come in four
    // bytes, the sample at their top) and as kept (three, as WAV keeps
    // 24 bits).
    let (taken_sample, kept_sample) = if bits == 16 { (2, 2) } else { (4, 3) };
    let frames = u64::from(rate) * ms / 1000;
    let wanted = (frames * taken_sample * u64::from(channels)) as usize;
    let kept = (frames * kept_sample * u64::from(channels)) as usize;
    let mut sound: Vec<u8> = Vec::new();
    if sound.try_reserve_exact(kept).is_err() {
        let _ = card.record_stop();
        eprintln!("record: not enough memory for {ms} ms");
        return 1;
    }
    let mut got = 0;
    let mut buffer = alloc::vec![0u8; TAKE_MAX];
    // Nothing new for this long means the card is not recording.
    let mut idle = 0;
    while got < wanted {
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
                // Takes are whole frames (the driver's are multiples of
                // 8 bytes), and so is what is wanted.
                let n = n.min(wanted - got);
                got += n;
                if bits == 16 {
                    sound.extend_from_slice(&buffer[..n]);
                } else {
                    for sample in buffer[..n].chunks_exact(4) {
                        sound.extend_from_slice(&sample[1..]);
                    }
                }
            }
            Err(why) => {
                let _ = card.record_stop();
                eprintln!("record: {}", why.describe());
                return 1;
            }
        }
    }
    let (_, lost) = card.record_stop().unwrap_or((0, 0));
    if got < wanted {
        eprintln!("record: the card stopped giving sound after {got} of {wanted} bytes");
        return 1;
    }
    if quiet {
        clean(&mut sound, rate, usize::from(channels), bits);
    }
    let mut file = Vec::with_capacity(44 + sound.len());
    file.extend_from_slice(&header(rate, channels, bits, sound.len() as u32));
    file.extend_from_slice(&sound);
    if let Err(why) = files.write(name, &file) {
        eprintln!("record: {name}: {}", why.describe());
        return 1;
    }
    // 16 bits as before; 24 said.
    let size = if bits == 16 { "" } else { ", 24-bit" };
    let cleaned = if quiet { ", noise taken down" } else { "" };
    let cancelled = if echo { ", echo taken out" } else { "" };
    println!("record: {name}: {ms} ms at {rate} Hz, {channels} channel(s){size}{cleaned}{cancelled}, {} bytes, {lost} lost", sound.len());
    0
}
