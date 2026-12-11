//! `play FILE`: a WAV file on the sound card (TheTaaJ K48's first
//! half). PCM, 16 bits, one or two channels, at any rate the card takes
//! (`hda::format`: 8, 16, 22.05, 24, 44.1, 48 or 96 kHz).
//!
//! The file is read in the pieces the file service sends: the header
//! gathered until its "data" chunk is found (the chunks before it -
//! "fmt ", and any "LIST" or others - read on the way), then the
//! samples sent on as they come, in whole frames.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::audio::{Audio, AudioError, SAMPLES_MAX};
use taaj::{eprintln, println};

taaj::program!(main);

use taaj::wav::{header, Format};

/// Where the reading is.
enum State {
    Header(Vec<u8>),
    Samples { left: u64, frame: usize, pending: Vec<u8> },
    Done,
    Failed(&'static str),
    CardFailed(AudioError),
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let [name] = &arguments[..] else {
        eprintln!("usage: play FILE");
        return 2;
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("play: started without the file service");
        return 2;
    };
    let card = match Audio::find() {
        Ok(card) => card,
        Err(why) => {
            eprintln!("play: {}", why.describe());
            return 1;
        }
    };
    let mut state = State::Header(Vec::new());
    let mut format = None;
    let read = files.read(name, |piece| {
        let mut piece = piece;
        if let State::Header(bytes) = &mut state {
            // A header longer than 64 KiB is not one this reads. (What
            // was gathered, not the piece: a piece may be megabytes,
            // the header and the samples after it - cp-big-2.)
            if bytes.len() >= 65536 {
                state = State::Failed("the header is too long");
                return;
            }
            bytes.extend_from_slice(piece);
            match header(bytes) {
                Ok(None) => return,
                Err(why) => {
                    state = State::Failed(why);
                    return;
                }
                Ok(Some((found, start))) => {
                    if let Err(why) = card.start(found.rate, found.channels) {
                        state = State::CardFailed(why);
                        return;
                    }
                    format = Some(found);
                    let rest = bytes.split_off(start);
                    state = State::Samples { left: found.length, frame: 2 * usize::from(found.channels), pending: Vec::new() };
                    // The samples that came with the header, sent below.
                    if let State::Samples { pending, .. } = &mut state {
                        *pending = rest;
                    }
                    piece = &[];
                }
            }
        }
        if let State::Samples { left, frame, pending } = &mut state {
            pending.extend_from_slice(piece);
            // No more than the data chunk says (a file may go on after
            // it), and in whole frames, a message at a time.
            let usable = (pending.len() as u64).min(*left) as usize;
            let whole = usable - usable % *frame;
            let mut sent = 0;
            loop {
                // A full message, or the data chunk's last bytes.
                let remaining = whole - sent;
                if remaining == 0 || (remaining < SAMPLES_MAX && remaining as u64 != *left) {
                    break;
                }
                let n = remaining.min(SAMPLES_MAX);
                if let Err(why) = card.samples(&pending[sent..sent + n]) {
                    state = State::CardFailed(why);
                    return;
                }
                sent += n;
                *left -= n as u64;
            }
            pending.drain(..sent);
            if *left == 0 {
                state = State::Done;
            }
        }
    });
    if let Err(why) = read {
        eprintln!("play: {name}: {}", why.describe());
        return 1;
    }
    // What is left: the last piece, short of a whole message.
    if let State::Samples { left, frame, pending } = &state {
        let usable = (pending.len() as u64).min(*left) as usize;
        let whole = usable - usable % *frame;
        if let Err(why) = card.samples(&pending[..whole]) {
            state = State::CardFailed(why);
        } else {
            state = State::Done;
        }
    }
    match state {
        State::Done => {}
        State::Header(_) => {
            eprintln!("play: {name}: no samples in it (no \"data\" chunk)");
            return 1;
        }
        State::Failed(why) => {
            eprintln!("play: {name}: {why}");
            return 1;
        }
        State::CardFailed(why) => {
            eprintln!("play: {}", why.describe());
            return 1;
        }
        State::Samples { .. } => unreachable!(),
    }
    if let Err(why) = card.drain() {
        eprintln!("play: {}", why.describe());
        return 1;
    }
    let f = format.expect("samples were played, so a format was found");
    let frames = f.length / (2 * u64::from(f.channels));
    // Rounded: 5512 frames at 22050 Hz are 249.97 ms, which is 250.
    println!("play: {name}: {} ms at {} Hz, {} channel(s), played", (frames * 1000 + u64::from(f.rate) / 2) / u64::from(f.rate), f.rate, f.channels);
    0
}
