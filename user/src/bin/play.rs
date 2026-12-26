//! `play [-b BANK.sf2] FILE`: a WAV, FLAC, Ogg Opus, Ogg Vorbis, MP3, AAC or MIDI file
//! on the sound card (TheTaaJ K48's first half; FLAC, Opus, Vorbis, MP3
//! and AAC K238; MIDI K242). MIDI (midi-1): a Standard MIDI File, known
//! by its "MThd", played by the `midi` crate's synthesizer at 48 kHz
//! stereo - the file gathered whole first, as it is small, then rendered
//! and sent - from a SoundFont 2 bank's samples if `-b` names one
//! (audio-k239-k242-1: `midi::sf2`; a note the bank has no preset for
//! plays the synthesizer's own sound). AAC (the `aac` crate, aac-2): AAC-LC in ADTS frames
//! (`.aac`), known by the ADTS sync (layer 0, where MP3's is 1-3) or an
//! ID3v2 tag before it; one to six channels and 7.1, 8-96 kHz; a
//! damaged frame plays as silence and the next sync is found. HE-AAC
//! (m8-small-1) too, in either container: SBR at twice the core's rate,
//! and PS's two channels from one; the card starts at the first frame
//! that decodes, as only it may say so. AAC in
//! MP4 (`.m4a`, m4a-1): known by `ftyp` at byte 4 of the first piece,
//! read before the rest; then, by reads at offsets (m4a-2), its
//! top-level boxes' headers are read to find its index, `moov` (before
//! or after the samples; at most `MOOV_MOST`), that is read alone, and
//! its first audio track's samples are read from where they lie, a run
//! of them at a time, and decoded one by one (`aac::mp4`) - however big
//! the file, only `moov` and `RUN_MOST` bytes of it are held. A
//! fragmented file's (k238-fmp4-1) samples after `moov`'s are found a
//! `moof` at a time, each read alone as `moov` is. The edit
//! list's encoder delay and padding (else iTunSMPB's) are trimmed. MP3 (the `mp3` crate, k238-3): MPEG-1, 2 and 2.5 Layer III,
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
fn play_midi(card: &Audio, bytes: Vec<u8>, bank: Option<midi::sf2::Bank>) -> Result<(u64, u16, usize, bool), State> {
    let song = midi::smf::read(&bytes).map_err(|why| State::Failed(why.describe()))?;
    // The events are all that is needed now (midi-2): the file freed.
    drop(bytes);
    let tracks = song.tracks;
    card.start(48000, 2).map_err(State::CardFailed)?;
    let mut player = midi::Player::with_bank(song, 48000, MIDI_SECONDS_MOST * 48000, bank);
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

/// Where each channel of an AAC frame - the channel configuration's
/// order (ISO/IEC 14496-3, table 1.19: centre first, then the front
/// pair, then the surrounds, the LFE last) - goes in the WAVE order the
/// mixer folds: for each channel sent, the AAC channel it is. The first
/// two are always front left and right, so a card that takes only two
/// gets those.
fn aac_to_wave_order(channels: usize) -> &'static [usize] {
    match channels {
        // C L R -> L R C
        3 => &[1, 2, 0],
        // C L R S -> L R C S
        4 => &[1, 2, 0, 3],
        // C L R Ls Rs -> L R C Ls Rs
        5 => &[1, 2, 0, 3, 4],
        // C L R Ls Rs LFE -> L R C LFE Ls Rs
        6 => &[1, 2, 0, 5, 3, 4],
        // C Lc Rc L R Ls Rs LFE (7.1's configuration 7) -> L R C LFE
        // Ls Rs Lc Rc: the outer front pair as the front, the inner
        // pair where WAVE's side pair goes.
        8 => &[3, 4, 0, 7, 5, 6, 1, 2],
        _ => &[0, 1],
    }
}

/// An AAC file (ADTS frames, `.aac`) being played (aac-2).
struct Aac {
    stream: aac::Stream,
    /// The file's bytes not yet decoded: a frame is at most 8191 bytes,
    /// so this stays below that plus a piece.
    pending: Vec<u8>,
    decoded: Vec<i16>,
    out: Vec<u8>,
    /// The first frame's format: the card is started for it.
    rate: u32,
    channels: usize,
    /// How many of them are sent (two, if the card takes no more).
    kept: usize,
    frames: u64,
    damaged: u64,
}

impl Aac {
    fn new(pending: Vec<u8>) -> Aac {
        Aac { stream: aac::Stream::new(), pending, decoded: Vec::new(), out: Vec::new(), rate: 0, channels: 0, kept: 0, frames: 0, damaged: 0 }
    }

    /// Decodes every whole frame in `pending` and sends what they gave a
    /// message at a time (all of it if `last`, the file over). A frame
    /// that does not decode plays as silence of its length, if the
    /// format is known, and the decoder looks for the next frame's sync:
    /// a damaged stretch is a gap, not the end.
    fn pump(&mut self, card: &Audio, last: bool) -> Result<(), State> {
        let mut used = 0;
        while used < self.pending.len() {
            let rest = &self.pending[used..];
            // A frame not all here yet: wait for the next piece.
            let whole = match aac::adts::Header::read(rest) {
                Ok(h) => rest.len() >= h.frame_length,
                Err(aac::Error::Truncated) => false,
                Err(_) => true,
            };
            if !whole && !last {
                break;
            }
            self.decoded.clear();
            match self.stream.decode(rest, &mut self.decoded) {
                Ok(length) => {
                    used += length;
                    let (rate, channels) = (self.stream.rate(), self.stream.channels());
                    if self.channels == 0 {
                        // All the channels if the card takes them, else
                        // the first two: Ogg's rule, the same here.
                        self.kept = start_ogg(card, rate, channels).map_err(State::CardFailed)?;
                        self.rate = rate;
                        self.channels = channels;
                    } else if (rate, channels) != (self.rate, self.channels) {
                        // One stream to the mixer, one format.
                        return Err(State::Failed("its frames change their rate or channels"));
                    }
                    let order = aac_to_wave_order(channels);
                    for frame in self.decoded.chunks(channels) {
                        for &from in &order[..self.kept] {
                            self.out.extend_from_slice(&frame[from].to_le_bytes());
                        }
                    }
                    self.frames += (self.decoded.len() / channels) as u64;
                }
                Err(aac::Error::Unsupported(what)) if self.channels == 0 => return Err(State::Failed(what)),
                Err(aac::Error::NotAdts) if self.channels == 0 && used == 0 => return Err(State::Failed("not a WAV, FLAC, Ogg, MP3 or AAC file")),
                Err(_) => {
                    // Silence for the frame (1024 samples a raw data
                    // block, 2048 with SBR; one block is the usual),
                    // then the next sync.
                    if self.channels > 0 {
                        let length = if self.stream.sbr() { 2048 } else { 1024 };
                        self.damaged += 1;
                        self.out.resize(self.out.len() + length * self.kept * 2, 0);
                        self.frames += length as u64;
                    }
                    match aac::adts::sync(&rest[1..]) {
                        Some(at) => used += 1 + at,
                        None if last => used = self.pending.len(),
                        // Keep the last byte: it may start a sync word.
                        None => used += rest.len() - 1,
                    }
                }
            }
            let whole = self.out.len() - self.out.len() % SAMPLES_MAX;
            if whole > 0 {
                card.samples(&self.out[..whole]).map_err(State::CardFailed)?;
                self.out.drain(..whole);
            }
        }
        self.pending.drain(..used);
        if last {
            card.samples(&self.out).map_err(State::CardFailed)?;
            self.out.clear();
            if self.channels == 0 {
                return Err(State::Failed("no AAC frame in it that decodes"));
            }
        }
        Ok(())
    }
}

/// Whether `bytes` start with an ADTS header's sync: twelve ones, then
/// layer 0 (an MPEG audio frame has a layer of 1-3, so the two are
/// told apart here; the decoder checks the rest).
fn adts_sync(bytes: &[u8]) -> bool {
    matches!(bytes, [0xFF, b, ..] if b & 0xF6 == 0xF0)
}

/// The biggest `moov` (an MP4 file's index) read (m4a-2): its sample
/// tables are about 12 bytes a sample at most - stsz, stts and stco
/// with a sample a chunk - so 8 MiB is some 700000 samples of 1024
/// frames, over four hours at 44.1 kHz. (m4a-1 read the whole file, at
/// most 32 MiB.)
const MOOV_MOST: u64 = 8 << 20;

/// The most of the file read at once for its samples (m4a-2): from the
/// sample wanted on, so the samples after it in the chunk (and the
/// chunks after, which writers put one after another) come with it.
const RUN_MOST: usize = 256 << 10;

/// The biggest sample read: an AAC raw data block is at most 6144 bits
/// a channel (ISO/IEC 14496-3, 4.5.3.1), 6 KiB for 8 channels. A
/// bigger one is damaged, played as silence, and not read.
const SAMPLE_MOST: u32 = 64 << 10;

/// An MP4 file read where its bytes are (m4a-2): `buffer` holds the
/// file's bytes from `start`, read through `window` (READ_INTO_AT for
/// more than a message).
struct At<'f> {
    file: &'f taaj::files::File,
    window: taaj::files::ReadWindow,
    buffer: Vec<u8>,
    start: u64,
}

impl At<'_> {
    /// Up to `out.len()` bytes from `offset`: fewer only at the end of
    /// the file.
    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<usize, taaj::files::FileError> {
        let mut got = 0;
        while got < out.len() {
            let n = self.file.read_at_with(offset + got as u64, &mut out[got..], &mut self.window)?;
            if n == 0 {
                break;
            }
            got += n;
        }
        Ok(got)
    }

    /// The `size` bytes from `offset` (`Samples` has checked they are
    /// inside the file): from the buffer, else read into it from
    /// `offset`, `RUN_MOST` bytes (or to `length`, the file's end).
    /// None: the file ended sooner after all.
    fn sample(&mut self, offset: u64, size: u32, length: u64) -> Result<Option<&[u8]>, taaj::files::FileError> {
        let size = size as usize;
        let have = offset >= self.start && offset - self.start + size as u64 <= self.buffer.len() as u64;
        if !have {
            let want = (RUN_MOST.max(size) as u64).min(length.saturating_sub(offset)) as usize;
            let mut buffer = core::mem::take(&mut self.buffer);
            buffer.resize(want, 0);
            let got = self.read(offset, &mut buffer);
            buffer.truncate(*got.as_ref().unwrap_or(&0));
            (self.buffer, self.start) = (buffer, offset);
            got?;
        }
        let from = (offset - self.start) as usize;
        Ok(self.buffer.get(from..from + size))
    }
}

/// How an MP4 file played: frames, rate, channels, damaged samples, and
/// whether the file ended before its samples did.
struct Mp4Played {
    frames: u64,
    rate: u32,
    channels: usize,
    damaged: u64,
    cut: bool,
    kind: &'static str,
}

/// What an AAC stream is, as play says it (m8-small-1): AAC-LC, or
/// with SBR HE-AAC, and with PS too HE-AAC v2.
fn aac_kind(stream: &aac::Stream) -> &'static str {
    if stream.ps() {
        "HE-AAC v2"
    } else if stream.sbr() {
        "HE-AAC"
    } else {
        "AAC-LC"
    }
}

/// An MP4 (`.m4a`) file, read where its bytes are (m4a-2): `moov` found
/// and read alone, its first audio track's AAC samples read from the
/// file as they are decoded through `Stream::decode_raw`, the channels
/// put in the WAVE order as for ADTS. A sample that does not decode
/// plays as silence; the sample tables running out, or past the file,
/// end the playing. What plays is trimmed as `Audio::trim` says.
fn play_mp4(card: &Audio, files: &taaj::files::Files, name: &str) -> Result<Mp4Played, State> {
    let failed = |why: taaj::files::FileError| State::Failed(why.describe());
    let file = files.open(name, taaj::files::open::READ).map_err(failed)?;
    let length = file.stat().map_err(failed)?.1;
    let mut at = At { file: &file, window: taaj::files::ReadWindow::new(), buffer: Vec::new(), start: 0 };
    // The top level, a header at a time; a failed read's own reason is
    // kept to say.
    let mut read_failed = None;
    let place = aac::mp4::locate_moov(length, |offset, out| match at.read(offset, out) {
        Ok(n) => Some(n),
        Err(why) => {
            read_failed = Some(why);
            None
        }
    });
    let (offset, size) = match (place, read_failed) {
        (_, Some(why)) => return Err(failed(why)),
        (Err(why), None) => return Err(State::Failed(why.describe())),
        (Ok(place), None) => place,
    };
    if size > MOOV_MOST {
        return Err(State::Failed("an MP4 file whose index (moov) is bigger than 8 MiB"));
    }
    let mut moov = Vec::new();
    moov.try_reserve_exact(size as usize).map_err(|_| State::Failed("not enough memory to hold the MP4 file's index (moov)"))?;
    moov.resize(size as usize, 0);
    if at.read(offset, &mut moov).map_err(failed)? < moov.len() {
        return Err(State::Failed("an MP4 box cut short"));
    }
    let track = aac::mp4::read_moov(&moov, length).map_err(|why| State::Failed(why.describe()))?;
    match track.object_type {
        // MPEG-4 audio, and MPEG-2 AAC (Main, LC, SSR: the config says
        // which, and only LC is decoded).
        0x40 | 0x66..=0x68 => {}
        0x69 | 0x6B => return Err(State::Failed("MP3 in an MP4 file (only AAC is played from one)")),
        _ => return Err(State::Failed("an MP4 audio track that is not AAC")),
    }
    let config = aac::config::read(track.specific).map_err(|why| State::Failed(why.describe()))?;
    let rate = aac::tables::RATES.get(usize::from(config.rate_index)).copied().ok_or(State::Failed("a reserved sampling rate index"))?;
    if track.samples == 0 && track.fragmented.is_none() {
        return Err(State::Failed("an MP4 audio track with no samples"));
    }
    // The card starts at the first sample that decodes: SBR (HE-AAC)
    // doubles the rate and PS makes mono two channels, and either may
    // be found only in the samples (m8-small-1). The encoder's delay
    // and padding, as frames at the decoded rate: `skip` first, then
    // at most `keep` (m4a-2).
    let mut out = Mp4Out {
        card,
        config,
        stream: aac::Stream::new(),
        order: &[],
        kept: 0,
        trims: [track.trim(rate), track.trim(2 * rate)],
        skip: 0,
        keep: u64::MAX,
        decoded: Vec::new(),
        bytes: Vec::new(),
        played: Mp4Played { frames: 0, rate, channels: 0, damaged: 0, cut: false, kind: "AAC-LC" },
        any: false,
    };
    let mut going = true;
    for sample in track.samples() {
        if !out.sample(&mut at, length, sample)? {
            going = false;
            break;
        }
    }
    // A fragmented file's further samples: a moof at a time after moov,
    // each read alone (at most MOOV_MOST), its samples played. A moof
    // that cannot be read or makes no sense ends the playing - refused
    // if nothing played yet, else said as the file cut short.
    if track.fragmented.is_some() {
        let mut from = offset + size;
        let mut index = Vec::new();
        while going {
            let mut read_failed = None;
            let place = aac::mp4::locate_moof(length, from, |offset, buffer| match at.read(offset, buffer) {
                Ok(n) => Some(n),
                Err(why) => {
                    read_failed = Some(why);
                    None
                }
            });
            if let Some(why) = read_failed {
                return Err(failed(why));
            }
            let (start, body, size) = match place {
                Ok(Some(place)) => place,
                Ok(None) => break,
                Err(why) if !out.any => return Err(State::Failed(why.describe())),
                Err(_) => {
                    out.played.cut = true;
                    break;
                }
            };
            if size > MOOV_MOST {
                return Err(State::Failed("an MP4 fragment whose index (moof) is bigger than 8 MiB"));
            }
            index.clear();
            index.try_reserve_exact(size as usize).map_err(|_| State::Failed("not enough memory to hold an MP4 fragment's index (moof)"))?;
            index.resize(size as usize, 0);
            if at.read(body, &mut index).map_err(failed)? < index.len() {
                out.played.cut = true;
                break;
            }
            let fragment = match track.fragment(&index, start) {
                Ok(fragment) => fragment,
                Err(why) if !out.any => return Err(State::Failed(why.describe())),
                Err(_) => {
                    out.played.cut = true;
                    break;
                }
            };
            for sample in fragment {
                if !out.sample(&mut at, length, sample)? {
                    going = false;
                    break;
                }
            }
            from = body + size;
        }
    }
    if !out.any {
        return Err(State::Failed("no AAC sample in it that decodes"));
    }
    out.card.samples(&out.bytes).map_err(State::CardFailed)?;
    Ok(out.played)
}

/// An MP4 file's samples being decoded and sent: the decoder, the trim
/// left to do, and what has played.
struct Mp4Out<'c> {
    card: &'c Audio,
    config: aac::config::Config,
    stream: aac::Stream,
    order: &'static [usize],
    /// The channels sent; 0 until the card is started.
    kept: usize,
    /// The trim at the core's rate and at twice it.
    trims: [aac::mp4::Trim; 2],
    skip: u64,
    keep: u64,
    decoded: Vec<i16>,
    /// What is decoded and not yet sent.
    bytes: Vec<u8>,
    played: Mp4Played,
    any: bool,
}

impl Mp4Out<'_> {
    /// A frame's samples, all channels: 1024 a channel, 2048 with SBR.
    fn samples_a_frame(&self) -> usize {
        (if self.stream.sbr() { 2048 } else { 1024 }) * self.played.channels
    }

    /// Plays one sample, read from the file where the tables say; false
    /// when the playing ends there (the trim's end, or the file's).
    fn sample(&mut self, at: &mut At, length: u64, sample: Result<(u64, u32), aac::Error>) -> Result<bool, State> {
        let failed = |why: taaj::files::FileError| State::Failed(why.describe());
        if self.played.frames >= self.keep {
            return Ok(false);
        }
        let Ok((offset, size)) = sample else {
            self.played.cut = true;
            return Ok(false);
        };
        self.decoded.clear();
        let decoded = if size > SAMPLE_MOST {
            Err(aac::Error::Malformed("an MP4 sample bigger than an AAC block can be"))
        } else {
            match at.sample(offset, size, length).map_err(failed)? {
                Some(bytes) => self.stream.decode_raw(&self.config, bytes, &mut self.decoded),
                None => {
                    self.played.cut = true;
                    return Ok(false);
                }
            }
        };
        match decoded {
            Ok(()) => {
                if !self.any {
                    let (rate, channels) = (self.stream.rate(), self.stream.channels());
                    self.kept = start_ogg(self.card, rate, channels).map_err(State::CardFailed)?;
                    self.order = aac_to_wave_order(channels);
                    let trim = self.trims[usize::from(self.stream.sbr())];
                    (self.skip, self.keep) = (trim.skip, trim.keep.unwrap_or(u64::MAX));
                    self.played.rate = rate;
                    self.played.channels = channels;
                    self.played.kind = aac_kind(&self.stream);
                }
                self.any = true;
            }
            Err(aac::Error::Unsupported(what)) if !self.any => return Err(State::Failed(what)),
            // Before the first sample that decodes nothing is played:
            // the rate is not yet known.
            Err(_) if !self.any => {
                self.played.damaged += 1;
                return Ok(true);
            }
            Err(_) => {
                self.played.damaged += 1;
                self.decoded.clear();
                self.decoded.resize(self.samples_a_frame(), 0);
            }
        }
        let channels = self.played.channels;
        for frame in self.decoded.chunks(channels) {
            if self.skip > 0 {
                self.skip -= 1;
                continue;
            }
            if self.played.frames >= self.keep {
                break;
            }
            for &from in &self.order[..self.kept] {
                self.bytes.extend_from_slice(&frame[from].to_le_bytes());
            }
            self.played.frames += 1;
        }
        let whole = self.bytes.len() - self.bytes.len() % SAMPLES_MAX;
        if whole > 0 {
            self.card.samples(&self.bytes[..whole]).map_err(State::CardFailed)?;
            self.bytes.drain(..whole);
        }
        Ok(true)
    }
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
    Aac(alloc::boxed::Box<Aac>),
    /// An MP4 file, known by its first piece: read by offsets, not as
    /// it comes (m4a-2).
    Mp4,
    Done,
    Failed(&'static str),
    CardFailed(AudioError),
}

/// The largest SoundFont `-b` reads (audio-k239-k242-1): held whole
/// while the song plays - its samples are what is played.
const BANK_MOST: u64 = 32 << 20;

/// A SoundFont read whole and parsed (`play -b`), or why not.
fn read_bank(files: &taaj::files::Files, name: &str) -> Result<midi::sf2::Bank, alloc::string::String> {
    let size = files.size(name).map_err(|why| alloc::format!("{name}: {}", why.describe()))?;
    if size > BANK_MOST {
        return Err(alloc::format!("{name}: a SoundFont of more than {} MiB", BANK_MOST >> 20));
    }
    let mut bytes = Vec::new();
    bytes.reserve_exact(size as usize);
    files
        .read(name, |piece| {
            let room = (BANK_MOST as usize).saturating_sub(bytes.len());
            bytes.extend_from_slice(&piece[..piece.len().min(room)]);
        })
        .map_err(|why| alloc::format!("{name}: {}", why.describe()))?;
    midi::sf2::read(&bytes).map_err(|why| alloc::format!("{name}: {}", why.describe()))
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (bank_name, name) = match &arguments[..] {
        [name] => (None, name),
        [flag, bank, name] if flag == "-b" => (Some(bank), name),
        _ => {
            eprintln!("usage: play [-b BANK.sf2] FILE");
            return 2;
        }
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("play: started without the file service");
        return 2;
    };
    // The SoundFont, read before the card is asked for (a bad one is said
    // at once, nothing played).
    let mut bank = match bank_name.map(|b| read_bank(&files, b)) {
        None => None,
        Some(Ok(bank)) => {
            println!("play: SoundFont {}: \"{}\", {} preset(s), {} region(s), {} sample(s)", bank_name.map_or("", |b| b.as_str()), bank.name, bank.presets.len(), bank.regions.len(), bank.samples.len());
            Some(bank)
        }
        Some(Err(why)) => {
            eprintln!("play: {why}");
            return 1;
        }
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
    // An MP4 file (m4a-1): its first box is `ftyp` (M4A, mp42, isom, ...
    // - what is in it decides). Known by the first piece, read alone:
    // it is then read by offsets, not all of it as it comes (m4a-2).
    let mut mp4 = false;
    if let Err(why) = files.read_from(name, 0, |piece| mp4 = piece.get(4..8) == Some(b"ftyp")) {
        eprintln!("play: {name}: {}", why.describe());
        return 1;
    }
    if mp4 {
        state = State::Mp4;
    }
    let read = if mp4 {
        Ok(0)
    } else {
        files.read(name, |piece| {
            let mut piece = piece;
            // A FLAC file, by its first bytes; an MP3 file by its frame sync
            // (k238-3), an AAC file by ADTS's (aac-2); any may have an ID3v2
            // tag first, stepped over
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
                } else if bytes.is_empty() && adts_sync(piece) {
                    state = State::Aac(alloc::boxed::Box::new(Aac::new(Vec::new())));
                } else if bytes.is_empty() && piece.get(4..8) == Some(b"ftyp") {
                    // The first piece, looked at before, said otherwise.
                    state = State::Failed("the file changed while it was read");
                    return;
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
                } else if adts_sync(&start) {
                    state = State::Aac(alloc::boxed::Box::new(Aac::new(start)));
                } else {
                    state = State::Failed("an ID3 tag, then neither FLAC, MP3 nor AAC");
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
            if let State::Aac(a) = &mut state {
                a.pending.extend_from_slice(piece);
                if let Err(failed) = a.pump(&card, false) {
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
                        // Its speakers too (audio-k239-k242-1): an
                        // extensible file's channel mask, folded by the
                        // mixer to the card's.
                        if let Err(why) = card.start_layout(found.rate, found.channels, found.sent_bits(), found.mask) {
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
        })
    };
    if let Err(why) = read {
        eprintln!("play: {name}: {}", why.describe());
        return 1;
    }
    // A MIDI file: all here now, played.
    let mut midi_played = None;
    if matches!(state, State::Midi(_)) {
        let State::Midi(bytes) = core::mem::replace(&mut state, State::Done) else { unreachable!() };
        match play_midi(&card, bytes, bank.take()) {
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
    // An AAC file: what is left of it.
    let mut aac_played = None;
    if let State::Aac(a) = &mut state {
        match a.pump(&card, true) {
            Ok(()) => {
                aac_played = Some((a.frames, a.rate, a.channels, a.damaged, aac_kind(&a.stream)));
                state = State::Done;
            }
            Err(failed) => state = failed,
        }
    }
    // An MP4 file: all of it here, played now.
    let mut mp4_played = None;
    if let State::Mp4 = state {
        match play_mp4(&card, &files, name) {
            Ok(played) => {
                mp4_played = Some(played);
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
        State::Samples { .. } | State::Midi(_) | State::Flac(_) | State::Opus(_) | State::Vorbis(_) | State::Mp3(_) | State::Aac(_) | State::Mp4 => unreachable!(),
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
    if let Some((frames, rate, channels, damaged, kind)) = aac_played {
        let rate = u64::from(rate);
        let damaged = if damaged > 0 { alloc::format!(", {damaged} damaged frame(s) played as silence") } else { alloc::string::String::new() };
        println!("play: {name}: {} ms at {rate} Hz, {channels} channel(s), {kind}{damaged}, played", (frames * 1000 + rate / 2) / rate);
        return 0;
    }
    if let Some(Mp4Played { frames, rate, channels, damaged, cut, kind }) = mp4_played {
        let rate = u64::from(rate);
        let damaged = if damaged > 0 { alloc::format!(", {damaged} damaged frame(s) played as silence") } else { alloc::string::String::new() };
        let cut = if cut { ", cut short" } else { "" };
        println!("play: {name}: {} ms at {rate} Hz, {channels} channel(s), {kind} (MP4){damaged}{cut}, played", (frames * 1000 + rate / 2) / rate);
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
