//! `play FILE`: a WAV, FLAC, Ogg Opus, Ogg Vorbis, MP3 or MIDI file on
//! the sound card (TheTaaJ K48's first half; FLAC, Opus, Vorbis and MP3
//! K238; MIDI K242, midi-1: a Standard MIDI File, known by its "MThd",
//! played by the `midi` crate's synthesizer at 48 kHz stereo - the file
//! gathered whole first, as it is small, then rendered and sent). MP3 (the `mp3` crate, k238-3): MPEG-1, 2 and 2.5 Layer III,
//! known by its frame sync or an ID3v2 tag before it (stepped over, as
//! a tag before FLAC is), LAME's gapless delay and padding trimmed; a
//! damaged frame plays as silence, as the decoder makes it. Vorbis
//! (the `vorbis` crate, k238-3): any rate, one to eight channels,
//! decoded a packet at a time as its pages come. Ogg's channels of
//! more than two are in Vorbis's order (L C R ...), put in the WAVE and
//! FLAC order the mixer folds (`to_wave_order`). Opus (the `opus`
//! crate): 48 kHz, one to eight channels (more than two sent all, if
//! what plays them takes them, else the first two), its pre-skip and
//! end trimmed, its output gain applied. WAV: PCM of 8 to 32 bits, 32 or 64-bit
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

/// The most of an Ogg file held while a page is not yet whole: a page
/// is at most 65307 bytes; more is not Ogg.
const OPUS_PENDING_MOST: usize = 1 << 20;

/// The most of a MIDI file read (midi-1): its events are three bytes or
/// so each, and the `midi` crate keeps at most 2^18 - a bigger file is
/// not one it would play. Held at its size, never more (midi-2): the
/// buffer is reserved exactly, so with the reader's events
/// (`midi::smf::READ_BYTES_MOST`, 4 MiB) a MIDI file costs at most
/// 8 MiB, and the file's bytes are freed before the song plays.
const MIDI_MOST: usize = 4 << 20;

/// A MIDI file's buffer grown for `more` bytes (midi-2): reserved
/// exactly - the file's size, known first, else twice what it holds -
/// never past `MIDI_MOST`, so `Vec`'s own doubling cannot make it 8 MiB.
fn midi_room(bytes: &mut Vec<u8>, more: usize) {
    if bytes.capacity() - bytes.len() >= more {
        return;
    }
    let want = (bytes.len() + more).max(bytes.capacity() * 2).min(MIDI_MOST);
    bytes.reserve_exact(want - bytes.len());
}

/// The longest a MIDI file plays: an hour. A file's times are its own
/// to say; a song that says it lasts a day stops here.
const MIDI_SECONDS_MOST: u64 = 3600;

/// A MIDI file played (midi-1): read, rendered at 48 kHz stereo (the
/// mixer's rate, so it needs no resampling) and sent - what it gave
/// (frames, tracks, voices at most, ended at a long silence), or why it
/// could not.
fn play_midi(card: &Audio, bytes: Vec<u8>) -> Result<(u64, u16, usize, bool), State> {
    let song = midi::smf::read(&bytes).map_err(|why| State::Failed(why.describe()))?;
    // The events are all that is needed now (midi-2): the file freed.
    drop(bytes);
    let tracks = song.tracks;
    card.start(48000, 2).map_err(State::CardFailed)?;
    let mut player = midi::Player::new(song, 48000, MIDI_SECONDS_MOST * 48000);
    let mut samples = alloc::vec![0i16; SAMPLES_MAX / 2];
    let mut out = Vec::with_capacity(SAMPLES_MAX);
    loop {
        let frames = player.render(&mut samples);
        if frames == 0 {
            break;
        }
        out.clear();
        for sample in &samples[..2 * frames] {
            out.extend_from_slice(&sample.to_le_bytes());
        }
        card.samples(&out).map_err(State::CardFailed)?;
    }
    Ok((player.frames(), tracks, player.voices_most(), player.ended_at_silence()))
}

/// Where each channel of an Ogg file - Vorbis's order, which Opus's
/// mapping family 1 uses too (Vorbis I 4.3.9) - goes in the WAVE and
/// FLAC order the mixer folds (hda::mix): for each channel sent, the
/// Ogg channel it is. So the first two are always front left and right.
fn to_wave_order(channels: usize) -> &'static [usize] {
    match channels {
        // L C R -> L R C
        3 => &[0, 2, 1],
        // FL C FR RL RR -> FL FR C RL RR
        5 => &[0, 2, 1, 3, 4],
        // FL C FR RL RR LFE -> FL FR C LFE RL RR
        6 => &[0, 2, 1, 5, 3, 4],
        // FL C FR SL SR RC LFE -> FL FR C LFE RC SL SR
        7 => &[0, 2, 1, 6, 5, 3, 4],
        // FL C FR SL SR RL RR LFE -> FL FR C LFE RL RR SL SR
        8 => &[0, 2, 1, 7, 5, 6, 3, 4],
        // 1, 2 and 4 (FL FR RL RR) are the same in both.
        _ => &[0, 1, 2, 3],
    }
}

/// `frame`'s first `kept` channels in the WAVE order, as little-endian
/// 16-bit samples.
fn put_frame(frame: &[i16], kept: usize, out: &mut Vec<u8>) {
    let order = to_wave_order(frame.len());
    for &from in &order[..kept] {
        out.extend_from_slice(&frame[from].to_le_bytes());
    }
}

/// Starts the card for an Ogg file of `channels` at `rate`: all of them
/// if what plays them takes them (K242's mixer folds 5.1 and 7.1), else
/// the first two. How many are sent.
fn start_ogg(card: &Audio, rate: u32, channels: usize) -> Result<usize, AudioError> {
    let mut kept = channels;
    if channels > 2 && card.start_bits(rate, channels as u8, 16).is_err() {
        kept = 2;
    }
    if kept <= 2 {
        card.start(rate, kept as u8)?;
    }
    Ok(kept)
}

/// An MP3 file being played (k238-3).
struct Mp3 {
    decoder: mp3::Decoder,
    /// The file's bytes not yet given to the decoder.
    pending: Vec<u8>,
    decoded: Vec<i16>,
    out: Vec<u8>,
    /// The first frame's format: the card is started for it.
    rate: u32,
    channels: usize,
    frames: u64,
    damaged: u64,
}

impl Mp3 {
    /// Gives the decoder what it takes of `pending`, decodes every frame
    /// it can, and sends what they gave a message at a time (all of it,
    /// the decoder told the file is over, if `last`).
    fn pump(&mut self, card: &Audio, last: bool) -> Result<(), State> {
        let mut used = 0;
        loop {
            if last && used == self.pending.len() {
                self.decoder.finish();
            }
            self.decoded.clear();
            match self.decoder.next_i16(&mut self.decoded) {
                Ok(Some(frame)) => {
                    if self.channels == 0 {
                        self.rate = frame.sample_rate;
                        self.channels = frame.channels;
                        card.start(frame.sample_rate, frame.channels as u8).map_err(State::CardFailed)?;
                    } else if (frame.sample_rate, frame.channels) != (self.rate, self.channels) {
                        // One stream to the mixer, one format: a file
                        // that changes it (two files joined) stops there.
                        return Err(State::Failed("its frames change their rate or channels"));
                    }
                    self.frames += frame.samples as u64;
                    self.damaged += u64::from(frame.damaged);
                    for &sample in &self.decoded {
                        self.out.extend_from_slice(&sample.to_le_bytes());
                    }
                    let whole = self.out.len() - self.out.len() % SAMPLES_MAX;
                    if whole > 0 {
                        card.samples(&self.out[..whole]).map_err(State::CardFailed)?;
                        self.out.drain(..whole);
                    }
                }
                Ok(None) if self.decoder.finished() => break,
                Ok(None) => {
                    let taken = self.decoder.push(&self.pending[used..]);
                    used += taken;
                    if taken == 0 && !(last && used == self.pending.len()) {
                        break;
                    }
                }
                Err(mp3::Error::NotMp3) => return Err(State::Failed("not a WAV, FLAC, Ogg or MP3 file")),
                Err(mp3::Error::Unsupported(what)) => return Err(State::Failed(what)),
            }
        }
        self.pending.drain(..used);
        if last {
            card.samples(&self.out).map_err(State::CardFailed)?;
            self.out.clear();
            if self.channels == 0 {
                return Err(State::Failed("no MP3 frame in it"));
            }
        }
        Ok(())
    }
}

/// The length of an ID3v2 tag that starts `bytes` (its ten bytes of
/// header, the size they give - syncsafe, seven bits a byte - and a
/// footer if it says it has one), if it is one.
fn id3_length(bytes: &[u8]) -> Option<u64> {
    let h = bytes.get(..10)?;
    if &h[..3] != b"ID3" || h[6..10].iter().any(|&b| b & 0x80 != 0) {
        return None;
    }
    let size = h[6..10].iter().fold(0u64, |n, &b| n << 7 | u64::from(b));
    Some(10 + size + if h[5] & 0x10 != 0 { 10 } else { 0 })
}

/// Whether `bytes` start with an MPEG audio frame's sync and a header
/// that could be Layer III's (the decoder checks the rest).
fn mp3_sync(bytes: &[u8]) -> bool {
    matches!(bytes, [0xFF, b, ..] if b & 0xE0 == 0xE0 && (b >> 1) & 3 == 1 && (b >> 3) & 3 != 1)
}

/// An Ogg Vorbis file being played (k238-3).
struct Vorbis {
    decoder: vorbis::Decoder,
    /// The file's bytes not yet given to the decoder.
    pending: Vec<u8>,
    decoded: Vec<i16>,
    out: Vec<u8>,
    /// Known once the headers are read: the card is started then.
    rate: u32,
    channels: usize,
    kept: usize,
    frames: u64,
}

impl Vorbis {
    /// Gives the decoder what it takes of `pending`, decodes every packet
    /// it can, and sends what they gave a message at a time (all of it
    /// if `last`).
    fn pump(&mut self, card: &Audio, last: bool) -> Result<(), State> {
        let mut used = 0;
        loop {
            self.decoded.clear();
            match self.decoder.next_i16(&mut self.decoded) {
                Ok(Some(n)) => {
                    if self.channels == 0 {
                        if let Some(info) = self.decoder.info() {
                            self.rate = info.rate;
                            self.channels = info.channels;
                            self.kept = start_ogg(card, info.rate, info.channels).map_err(State::CardFailed)?;
                        }
                    }
                    if n == 0 {
                        continue;
                    }
                    self.frames += n as u64;
                    for frame in self.decoded.chunks(self.channels) {
                        put_frame(frame, self.kept, &mut self.out);
                    }
                    let whole = self.out.len() - self.out.len() % SAMPLES_MAX;
                    if whole > 0 {
                        card.samples(&self.out[..whole]).map_err(State::CardFailed)?;
                        self.out.drain(..whole);
                    }
                }
                Ok(None) if self.decoder.finished() => break,
                Ok(None) => {
                    let taken = self.decoder.push(&self.pending[used..]);
                    if taken == 0 {
                        break;
                    }
                    used += taken;
                }
                // As for Opus: a page or a packet that is not right ends
                // the playing, with the decoder's words for it.
                Err(vorbis::Error::NotVorbis) => return Err(State::Failed("an Ogg file, but neither Opus nor Vorbis")),
                Err(why) => return Err(State::Failed(why.describe())),
            }
        }
        self.pending.drain(..used);
        if self.pending.len() > OPUS_PENDING_MOST {
            return Err(State::Failed("an Ogg page larger than any can be"));
        }
        if last {
            card.samples(&self.out).map_err(State::CardFailed)?;
            self.out.clear();
            if !self.decoder.finished() {
                return Err(State::Failed(if self.channels == 0 { "it ends in its Vorbis headers" } else { "it ends before its last Ogg page" }));
            }
        }
        Ok(())
    }
}

/// An Ogg Opus file being played.
struct Opus {
    stream: opus::ogg::Stream,
    /// The file's bytes not yet taken.
    pending: Vec<u8>,
    decoded: Vec<i16>,
    out: Vec<u8>,
    channels: usize,
    /// Channels sent: all, or the first two.
    kept: usize,
    /// Samples a channel played.
    frames: u64,
}

impl Opus {
    /// Decodes every packet of every whole page in `pending`, and sends
    /// what it gave a message at a time (all of it if `last`).
    fn pump(&mut self, card: &Audio, last: bool) -> Result<(), State> {
        let mut used = 0;
        while !self.stream.finished() {
            self.decoded.clear();
            match self.stream.next(&self.pending[used..], &mut self.decoded) {
                Ok(Some((n, samples))) => {
                    used += n;
                    self.frames += samples as u64;
                    // In the WAVE order (k238-3: before, more than two
                    // channels went to the mixer in Vorbis's order).
                    for frame in self.decoded.chunks(self.channels) {
                        put_frame(frame, self.kept, &mut self.out);
                    }
                    let whole = self.out.len() - self.out.len() % SAMPLES_MAX;
                    if whole > 0 {
                        card.samples(&self.out[..whole]).map_err(State::CardFailed)?;
                        self.out.drain(..whole);
                    }
                }
                Ok(None) => break,
                // A page or a packet that is not right: the stream says
                // which only in words, so either ends the playing.
                Err(why) => return Err(State::Failed(why.describe())),
            }
        }
        self.pending.drain(..used);
        if self.pending.len() > OPUS_PENDING_MOST {
            return Err(State::Failed("an Ogg page larger than any can be"));
        }
        if last {
            card.samples(&self.out).map_err(State::CardFailed)?;
            self.out.clear();
            // A file cut short at a page's end plays what came; one cut
            // in the middle of a page says so.
            if !self.stream.finished() && !self.pending.is_empty() {
                return Err(State::Failed("it ends in the middle of an Ogg page"));
            }
        }
        Ok(())
    }
}

/// Where the reading is.
enum State {
    Header(Vec<u8>),
    /// A MIDI file being gathered (midi-1): played once all of it is here.
    Midi(Vec<u8>),
    /// A WAV file's samples: `left` bytes of the data chunk still to
    /// come, `partial` the start of a frame not all here yet, and
    /// `pending` what was converted from whole frames, still to send.
    Samples { left: u64, format: wav::Format, partial: Vec<u8>, pending: Vec<u8> },
    FlacHeader(Vec<u8>),
    Flac(alloc::boxed::Box<Flac>),
    OpusHeader(Vec<u8>),
    Opus(alloc::boxed::Box<Opus>),
    Vorbis(alloc::boxed::Box<Vorbis>),
    /// An ID3v2 tag being stepped over: `skip` bytes of it still to
    /// come, then what follows gathered in `next` until it says FLAC
    /// or MP3 (k238-3).
    Tag { skip: u64, next: Vec<u8> },
    Mp3(alloc::boxed::Box<Mp3>),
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
    // The file's size, for a MIDI file's buffer (midi-2): asked before
    // the read, not during it. Unknown is fine: the buffer then grows.
    let midi_size = files.size(name).ok().and_then(|size| usize::try_from(size).ok());
    let read = files.read(name, |piece| {
        let mut piece = piece;
        // A FLAC file, by its first bytes; an MP3 file by its frame sync
        // (k238-3); either may have an ID3v2 tag first, stepped over
        // here; a WAV file starts "RIFF".
        if let State::Header(bytes) = &mut state {
            if bytes.is_empty() && piece.starts_with(b"fLaC") {
                state = State::FlacHeader(Vec::new());
            } else if bytes.is_empty() && midi::smf::is_midi(piece) {
                // Its size known, its buffer reserved at once (midi-2).
                let mut buffer = Vec::new();
                if let Some(size) = midi_size.filter(|&size| size <= MIDI_MOST) {
                    buffer.reserve_exact(size);
                }
                state = State::Midi(buffer);
            } else if bytes.is_empty() && piece.starts_with(b"ID3") {
                match id3_length(piece) {
                    Some(skip) => state = State::Tag { skip, next: Vec::new() },
                    None => {
                        state = State::Failed("an ID3 tag that is not right, or a first piece too short to tell");
                        return;
                    }
                }
            } else if bytes.is_empty() && mp3_sync(piece) {
                state = State::Mp3(alloc::boxed::Box::new(Mp3 { decoder: mp3::Decoder::new(), pending: Vec::new(), decoded: Vec::new(), out: Vec::new(), rate: 0, channels: 0, frames: 0, damaged: 0 }));
            } else if bytes.is_empty() && piece.starts_with(b"OggS") {
                // An Ogg file: Opus, if its first page says OpusHead;
                // else Vorbis (k238-3).
                state = State::OpusHeader(Vec::new());
            }
        }
        if let State::Tag { skip, next } = &mut state {
            let stepped = (*skip).min(piece.len() as u64) as usize;
            *skip -= stepped as u64;
            piece = &piece[stepped..];
            // The four bytes after the tag (`next` is shorter until then).
            let taken = (4 - next.len()).min(piece.len());
            next.extend_from_slice(&piece[..taken]);
            piece = &piece[taken..];
            if next.len() < 4 {
                return;
            }
            let start = core::mem::take(next);
            if start.starts_with(b"fLaC") {
                state = State::FlacHeader(start);
            } else if mp3_sync(&start) {
                state = State::Mp3(alloc::boxed::Box::new(Mp3 { decoder: mp3::Decoder::new(), pending: start, decoded: Vec::new(), out: Vec::new(), rate: 0, channels: 0, frames: 0, damaged: 0 }));
            } else {
                state = State::Failed("an ID3 tag, then neither FLAC nor MP3");
                return;
            }
        }
        if let State::Midi(bytes) = &mut state {
            if bytes.len() + piece.len() > MIDI_MOST {
                state = State::Failed("too long for a MIDI file");
                return;
            }
            midi_room(bytes, piece.len());
            bytes.extend_from_slice(piece);
            return;
        }
        if let State::Mp3(m) = &mut state {
            m.pending.extend_from_slice(piece);
            if let Err(failed) = m.pump(&card, false) {
                state = failed;
            }
            return;
        }
        if let State::OpusHeader(bytes) = &mut state {
            if bytes.len() + piece.len() > OPUS_PENDING_MOST {
                state = State::Failed("its first Ogg page is too long");
                return;
            }
            bytes.extend_from_slice(piece);
            match opus::ogg::header(bytes) {
                Ok(None) => return,
                Err(opus::Error::NotOpus) => {
                    // The decoder knows its own first page: it is given
                    // what came, and starts the card once its headers
                    // are read.
                    let pending = core::mem::take(bytes);
                    state = State::Vorbis(alloc::boxed::Box::new(Vorbis { decoder: vorbis::Decoder::new(), pending, decoded: Vec::new(), out: Vec::new(), rate: 0, channels: 0, kept: 0, frames: 0 }));
                    piece = &[];
                }
                Err(why) => {
                    state = State::Failed(why.describe());
                    return;
                }
                Ok(Some((head, start))) => {
                    let channels = head.channels;
                    let kept = match start_ogg(&card, 48000, channels) {
                        Ok(kept) => kept,
                        Err(why) => {
                            state = State::CardFailed(why);
                            return;
                        }
                    };
                    let stream = match opus::ogg::Stream::new(head) {
                        Ok(stream) => stream,
                        Err(why) => {
                            state = State::Failed(why.describe());
                            return;
                        }
                    };
                    let pending = bytes.split_off(start);
                    state = State::Opus(alloc::boxed::Box::new(Opus { stream, pending, decoded: Vec::new(), out: Vec::new(), channels, kept, frames: 0 }));
                    piece = &[];
                }
            }
        }
        if let State::Opus(o) = &mut state {
            o.pending.extend_from_slice(piece);
            if let Err(failed) = o.pump(&card, false) {
                state = failed;
            }
            return;
        }
        if let State::Vorbis(v) = &mut state {
            v.pending.extend_from_slice(piece);
            if let Err(failed) = v.pump(&card, false) {
                state = failed;
            }
            return;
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
    // A MIDI file: all here now, played.
    let mut midi_played = None;
    if matches!(state, State::Midi(_)) {
        let State::Midi(bytes) = core::mem::replace(&mut state, State::Done) else { unreachable!() };
        match play_midi(&card, bytes) {
            Ok(played) => {
                midi_played = Some(played);
                state = State::Done;
            }
            Err(failed) => state = failed,
        }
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
    // An MP3 file: what is left of it.
    let mut mp3_played = None;
    if let State::Mp3(m) = &mut state {
        match m.pump(&card, true) {
            Ok(()) => {
                mp3_played = Some((m.frames, m.rate, m.channels, m.damaged));
                state = State::Done;
            }
            Err(failed) => state = failed,
        }
    }
    // A Vorbis file: what is left of it.
    let mut vorbis_played = None;
    if let State::Vorbis(v) = &mut state {
        match v.pump(&card, true) {
            Ok(()) => {
                vorbis_played = Some((v.frames, v.rate, v.channels));
                state = State::Done;
            }
            Err(failed) => state = failed,
        }
    }
    // An Opus file: what is left of it.
    let mut opus_played = None;
    if let State::Opus(o) = &mut state {
        match o.pump(&card, true) {
            Ok(()) => {
                opus_played = Some((o.frames, o.channels));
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
        State::Tag { .. } => {
            eprintln!("play: {name}: it ends in its ID3 tag");
            return 1;
        }
        State::OpusHeader(_) => {
            eprintln!("play: {name}: it ends in its first Ogg page");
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
        State::Samples { .. } | State::Midi(_) | State::Flac(_) | State::Opus(_) | State::Vorbis(_) | State::Mp3(_) => unreachable!(),
    }
    if let Err(why) = card.drain() {
        eprintln!("play: {}", why.describe());
        return 1;
    }
    if let Some((frames, tracks, voices, silence)) = midi_played {
        // A song that ended at a long silence before its next note
        // (midi-2) says so, as MP3's damaged frames do.
        let silence = if silence { alloc::format!(", ended at a {} s silence", midi::SILENCE_MOST_SECONDS) } else { alloc::string::String::new() };
        println!("play: {name}: {} ms at 48000 Hz, 2 channel(s), MIDI ({tracks} track(s), {voices} voice(s) at most){silence}, played", (frames + 24) / 48);
        return 0;
    }
    if let Some((frames, rate, channels, damaged)) = mp3_played {
        let rate = u64::from(rate);
        let damaged = if damaged > 0 { alloc::format!(", {damaged} damaged frame(s) played as silence") } else { alloc::string::String::new() };
        println!("play: {name}: {} ms at {rate} Hz, {channels} channel(s), MP3{damaged}, played", (frames * 1000 + rate / 2) / rate);
        return 0;
    }
    if let Some((frames, rate, channels)) = vorbis_played {
        let rate = u64::from(rate);
        println!("play: {name}: {} ms at {rate} Hz, {channels} channel(s), Vorbis, played", (frames * 1000 + rate / 2) / rate);
        return 0;
    }
    if let Some((frames, channels)) = opus_played {
        println!("play: {name}: {} ms at 48000 Hz, {channels} channel(s), Opus, played", (frames + 24) / 48);
        return 0;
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
