//! `play FILE`: a WAV or FLAC file on the sound card (TheTaaJ K48's
//! first half; FLAC K238). WAV: PCM of 16, 24 or 32 bits; FLAC: 4 to
//! 32 bits. One to eight channels, at any rate to 192 kHz: the mixer
//! makes it 48 kHz stereo (K242: its resampler, 5.1 and 7.1 folded to
//! two). A FLAC file of more than 16 bits, or more than two channels,
//! is sent as 24-bit samples of all its channels; if what plays it
//! does not take that (a driver from before K242), as 16 bits of the
//! first two (front left and right, in FLAC's order), as before.
//!
//! The file is read in the pieces the file service sends. WAV: the
//! header gathered until its "data" chunk is found (the chunks before
//! it - "fmt ", and any "LIST" or others - read on the way), then the
//! samples sent on as they come, in whole frames. FLAC (known by its
//! first bytes, not its name): the metadata gathered, then each frame
//! decoded once all of it has come - no more than a frame is held.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::audio::{Audio, AudioError, SAMPLES_MAX};
use taaj::{eprintln, println};

taaj::program!(main);

/// What the header said: rate, channels, sample size, and the data's
/// length.
#[derive(Clone, Copy)]
struct Format {
    rate: u32,
    channels: u8,
    bits: u8,
    length: u64,
}

/// How far a header has been read: Some((format, where the samples
/// begin)) once the data chunk is found; None while more is needed;
/// Err for a file that is not one this can play.
fn header(bytes: &[u8]) -> Result<Option<(Format, usize)>, &'static str> {
    if bytes.len() < 12 {
        return Ok(None);
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file");
    }
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let long = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let mut format: Option<(u32, u8, u8)> = None;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let (id, size) = (&bytes[at..at + 4], long(at + 4) as usize);
        let body = at + 8;
        if id == b"data" {
            let (rate, channels, bits) = format.ok_or("no \"fmt \" chunk before the samples")?;
            return Ok(Some((Format { rate, channels, bits, length: size as u64 }, body)));
        }
        if body + size > bytes.len() {
            return Ok(None); // the chunk is not all here yet
        }
        if id == b"fmt " {
            if size < 16 {
                return Err("a \"fmt \" chunk too short");
            }
            // 1 is PCM; 0xFFFE (extensible: what 24-bit and many-
            // channel files are written as) is PCM when its sub-format
            // GUID begins with 1 (KSDATAFORMAT_SUBTYPE_PCM).
            let pcm = match word(body) {
                1 => true,
                0xFFFE => size >= 40 && word(body + 24) == 1,
                _ => false,
            };
            let bits = word(body + 14);
            if !pcm || !matches!(bits, 16 | 24 | 32) {
                return Err("only PCM of 16, 24 or 32 bits can be played");
            }
            let channels = word(body + 2);
            if !(1..=8).contains(&channels) {
                return Err("only one to eight channels can be played");
            }
            format = Some((long(body + 4), channels as u8, bits as u8));
        }
        // Chunks are padded to an even length.
        at = body + size + (size & 1);
    }
    Ok(None)
}

/// A FLAC sample of `bits` made 24 bits (the top 24 of a wider one).
fn to_i24(sample: i32, bits: u8) -> i32 {
    if bits >= 24 {
        sample >> (bits - 24)
    } else {
        sample << (24 - bits)
    }
}

/// The most of a FLAC file held while a frame is not yet whole: a
/// frame of 8 channels of 65535 32-bit samples, stored verbatim, is
/// just over 2 MiB - more is not a frame.
const FLAC_PENDING_MOST: usize = 2 * 1024 * 1024 + 65536;

/// A FLAC file being played.
struct Flac {
    info: flac::StreamInfo,
    /// The file's bytes not yet decoded.
    pending: Vec<u8>,
    /// A frame's samples, as decoded; and as sent (16 bits, the first
    /// two channels; or 24, all of them: `wide`), until a message's
    /// worth is ready.
    decoded: Vec<i32>,
    out: Vec<u8>,
    wide: bool,
    /// Samples a channel played.
    frames: u64,
}

impl Flac {
    /// Decodes every whole frame in `pending`, and sends what it gave a
    /// message at a time (all of it if `last`).
    fn pump(&mut self, card: &Audio, last: bool) -> Result<(), State> {
        let channels = usize::from(self.info.channels);
        let kept = if self.wide { channels } else { channels.min(2) };
        let mut used = 0;
        loop {
            self.decoded.clear();
            match flac::frame(&self.pending[used..], &self.info, &mut self.decoded) {
                Ok(Some((n, block))) => {
                    used += n;
                    self.frames += block as u64;
                    for frame in self.decoded.chunks(channels) {
                        for &sample in &frame[..kept] {
                            if self.wide {
                                self.out.extend_from_slice(&to_i24(sample, self.info.bits).to_le_bytes()[..3]);
                            } else {
                                self.out.extend_from_slice(&flac::to_i16(sample, self.info.bits).to_le_bytes());
                            }
                        }
                    }
                    let whole = self.out.len() - self.out.len() % SAMPLES_MAX;
                    if whole > 0 {
                        card.samples(&self.out[..whole]).map_err(State::CardFailed)?;
                        self.out.drain(..whole);
                    }
                }
                Ok(None) => break,
                Err(why) => return Err(State::Failed(why.describe())),
            }
        }
        self.pending.drain(..used);
        if self.pending.len() > FLAC_PENDING_MOST {
            return Err(State::Failed("a FLAC frame larger than any can be"));
        }
        if last {
            card.samples(&self.out).map_err(State::CardFailed)?;
            self.out.clear();
            // What is left is not a whole frame: a file cut short - or
            // a tag after the frames (ID3v1, 128 bytes, "TAG").
            if !self.pending.is_empty() && !(self.pending.len() == 128 && self.pending.starts_with(b"TAG")) {
                return Err(State::Failed("it ends in the middle of a frame"));
            }
        }
        Ok(())
    }
}

/// Where the reading is.
enum State {
    Header(Vec<u8>),
    Samples { left: u64, frame: usize, pending: Vec<u8> },
    FlacHeader(Vec<u8>),
    Flac(alloc::boxed::Box<Flac>),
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
        // A FLAC file, by its first bytes ("ID3": a tag some programs
        // put before "fLaC"); a WAV file starts "RIFF".
        if let State::Header(bytes) = &mut state {
            if bytes.is_empty() && (piece.starts_with(b"fLaC") || piece.starts_with(b"ID3")) {
                state = State::FlacHeader(Vec::new());
            }
        }
        if let State::FlacHeader(bytes) = &mut state {
            if bytes.len() + piece.len() > 1 << 20 {
                // Its tags and pictures: a megabyte at most, here.
                state = State::Failed("its metadata is too long");
                return;
            }
            bytes.extend_from_slice(piece);
            match flac::header(bytes) {
                Ok(None) => return,
                Err(why) => {
                    state = State::Failed(why.describe());
                    return;
                }
                Ok(Some((info, start))) => {
                    // More than CD's 16 bits or two channels: all of it,
                    // if what plays it takes 24 bits (K242).
                    let mut wide = info.bits > 16 || info.channels > 2;
                    if wide && card.start_bits(info.rate, info.channels, 24).is_err() {
                        wide = false;
                    }
                    if !wide {
                        if let Err(why) = card.start(info.rate, info.channels.min(2)) {
                            state = State::CardFailed(why);
                            return;
                        }
                    }
                    let pending = bytes.split_off(start);
                    state = State::Flac(alloc::boxed::Box::new(Flac { info, pending, decoded: Vec::new(), out: Vec::new(), wide, frames: 0 }));
                    piece = &[];
                }
            }
        }
        if let State::Flac(f) = &mut state {
            f.pending.extend_from_slice(piece);
            if let Err(failed) = f.pump(&card, false) {
                state = failed;
            }
            return;
        }
        if let State::Header(bytes) = &mut state {
            // A header longer than 64 KiB is not one this reads.
            if bytes.len() + piece.len() > 65536 {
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
                    if let Err(why) = card.start_bits(found.rate, found.channels, found.bits) {
                        state = State::CardFailed(why);
                        return;
                    }
                    format = Some(found);
                    let rest = bytes.split_off(start);
                    state = State::Samples { left: found.length, frame: usize::from(found.bits / 8) * usize::from(found.channels), pending: Vec::new() };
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
    // A FLAC file: its last frame, and what it gave.
    let mut flac_played = None;
    if let State::Flac(f) = &mut state {
        match f.pump(&card, true) {
            Ok(()) => {
                flac_played = Some((f.frames, f.info.rate, f.info.channels, f.info.bits));
                state = State::Done;
            }
            Err(failed) => state = failed,
        }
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
        State::FlacHeader(_) => {
            eprintln!("play: {name}: it ends in its FLAC metadata");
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
        State::Samples { .. } | State::Flac(_) => unreachable!(),
    }
    if let Err(why) = card.drain() {
        eprintln!("play: {}", why.describe());
        return 1;
    }
    if let Some((frames, rate, channels, bits)) = flac_played {
        let rate = u64::from(rate);
        println!("play: {name}: {} ms at {rate} Hz, {channels} channel(s), {bits}-bit FLAC, played", (frames * 1000 + rate / 2) / rate);
        return 0;
    }
    let f = format.expect("samples were played, so a format was found");
    let frames = f.length / (u64::from(f.bits / 8) * u64::from(f.channels));
    let bits = if f.bits == 16 { alloc::string::String::new() } else { alloc::format!(", {}-bit", f.bits) };
    // Rounded: 5512 frames at 22050 Hz are 249.97 ms, which is 250.
    println!("play: {name}: {} ms at {} Hz, {} channel(s){bits}, played", (frames * 1000 + u64::from(f.rate) / 2) / u64::from(f.rate), f.rate, f.channels);
    0
}
