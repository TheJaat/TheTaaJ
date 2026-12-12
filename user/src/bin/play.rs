//! `play FILE`: a WAV or FLAC file on the sound card (TheTaaJ K48's
//! first half; FLAC K238). WAV: PCM of 8 to 32 bits, 32 or 64-bit
//! float, A-law and mu-law (the `wav` crate, which makes them 16 or
//! 32-bit PCM for the mixer); FLAC: 4 to 32 bits. One to eight channels, at any rate to 192 kHz: the mixer
//! makes it 48 kHz stereo (K242: its resampler, 5.1 and 7.1 folded to
//! two). A FLAC file of more than 16 bits, or more than two channels,
//! is sent as 24-bit samples of all its channels; if what plays it
//! does not take that (a driver from before K242), as 16 bits of the
//! first two (front left and right, in FLAC's order), as before.
//!
//! The file is read in the pieces the file service sends. WAV: the
//! header gathered until its "data" chunk is found (the chunks before
//! it - "fmt ", and any "LIST" or others - read on the way), then the
//! samples converted and sent on as they come, in whole frames. FLAC
//! (known by its first bytes, not its name): the metadata gathered,
//! then each frame decoded once all of it has come - no more than a
//! frame is held.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::audio::{Audio, AudioError, SAMPLES_MAX};
use taaj::{eprintln, println};

taaj::program!(main);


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
    /// A WAV file's samples: `left` bytes of the data chunk still to
    /// come, `partial` the start of a frame not all here yet, and
    /// `pending` what was converted from whole frames, still to send.
    Samples { left: u64, format: wav::Format, partial: Vec<u8>, pending: Vec<u8> },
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
            // A header longer than 64 KiB is not one this reads. (What
            // was gathered, not the piece: a piece may be megabytes,
            // the header and the samples after it - cp-big-2.)
            if bytes.len() >= 65536 {
                state = State::Failed("the header is too long");
                return;
            }
            bytes.extend_from_slice(piece);
            match wav::header(bytes) {
                Ok(None) => return,
                Err(why) => {
                    state = State::Failed(why);
                    return;
                }
                Ok(Some((found, start))) => {
                    // 8-bit, float, A-law and mu-law are sent as the
                    // PCM `sent_bits` says, converted below.
                    if let Err(why) = card.start_bits(found.rate, found.channels, found.sent_bits()) {
                        state = State::CardFailed(why);
                        return;
                    }
                    format = Some(found);
                    // The samples that came with the header, taken below.
                    let partial = bytes.split_off(start);
                    state = State::Samples { left: found.length, format: found, partial, pending: Vec::new() };
                    piece = &[];
                }
            }
        }
        if let State::Samples { left, format, partial, pending } = &mut state {
            // No more than the data chunk says (a file may go on after
            // it), converted in whole frames.
            partial.extend_from_slice(&piece[..(piece.len() as u64).min(*left) as usize]);
            let whole = partial.len() - partial.len() % format.frame();
            wav::convert(format, &partial[..whole], pending);
            partial.drain(..whole);
            *left -= whole as u64;
            // Sent a full message at a time; the last, short one once
            // the data chunk has all come.
            let full = pending.len() - pending.len() % SAMPLES_MAX;
            for message in pending[..full].chunks(SAMPLES_MAX) {
                if let Err(why) = card.samples(message) {
                    state = State::CardFailed(why);
                    return;
                }
            }
            pending.drain(..full);
            if *left < format.frame() as u64 {
                // The data chunk is all here (but a cut-off last frame,
                // which is not played).
                if let Err(why) = card.samples(pending) {
                    state = State::CardFailed(why);
                    return;
                }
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
    // A file that ends before its data chunk does (cut short): what
    // came, in whole frames, played.
    if let State::Samples { pending, .. } = &state {
        if let Err(why) = card.samples(pending) {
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
    let f: wav::Format = format.expect("samples were played, so a format was found");
    let encoding = f.describe().map(|e| alloc::format!(", {e}")).unwrap_or_default();
    // Rounded: 5512 frames at 22050 Hz are 249.97 ms, which is 250.
    println!("play: {name}: {} ms at {} Hz, {} channel(s){encoding}, played", (f.frames() * 1000 + u64::from(f.rate) / 2) / u64::from(f.rate), f.rate, f.channels);
    0
}
