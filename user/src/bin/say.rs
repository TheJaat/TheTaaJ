//! `say TEXT...`: the text spoken on the sound card (K127): the screen
//! reader's voice - TheTaaJ's own small synthesizer, the `speech` crate
//! - for any program or script. English, by rules: numbers written out,
//! short words in capitals spelled, punctuation a pause.
//!
//!     say Hello, world.
//!     say The build is done?        (a question: the pitch rises)

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use taaj::audio::{Audio, SAMPLES_MAX};
use taaj::speaker::RATE;
use taaj::{eprintln, println};

taaj::program!(main);

/// The most text said at once: a long text is minutes of sound, and as
/// many bytes of memory (44 KB a second) before the first is heard.
const TEXT_MAX: usize = 2000;

fn main() -> i64 {
    let arguments = taaj::arguments();
    let mut text = String::new();
    for (n, argument) in arguments.iter().enumerate() {
        if n > 0 {
            text.push(' ');
        }
        text.push_str(argument);
    }
    if text.trim().is_empty() {
        eprintln!("usage: say TEXT...");
        return 2;
    }
    if text.len() > TEXT_MAX {
        eprintln!("say: at most {TEXT_MAX} bytes at once");
        return 2;
    }
    // The voice's settings (voice-1), as the screen reader has them:
    // clamped, a refused one said; none without the settings service.
    let mut voice = speech::Voice::default();
    if let Some(settings) = taaj::services().and_then(|services| services.lookup("settings").ok()) {
        for line in taaj::speaker::voice_settings(settings) {
            taaj::speaker::take(&mut voice, &line);
        }
    }
    let samples = speech::speak(&text, &voice, RATE);
    let ms = samples.len() as u64 * 1000 / u64::from(RATE);
    let played = Audio::find().and_then(|card| {
        card.start(RATE, 1)?;
        let mut bytes: Vec<u8> = Vec::with_capacity(SAMPLES_MAX);
        for piece in samples.chunks(SAMPLES_MAX / 2) {
            bytes.clear();
            for &sample in piece {
                bytes.extend_from_slice(&sample.to_le_bytes());
            }
            card.samples(&bytes)?;
        }
        card.drain()
    });
    match played {
        Ok(()) => {
            println!("say: {ms} ms at {RATE} Hz, played");
            0
        }
        Err(why) => {
            eprintln!("say: {}", why.describe());
            1
        }
    }
}
