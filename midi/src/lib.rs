//! MIDI (K242): a Standard MIDI File played by a small synthesizer of
//! our own, for `play` - the design written up in sound-4's journal
//! (entry 725), built here.
//!
//! - `smf`: the file read - format 0 and 1, running status, the tempo,
//!   SysEx and the other meta events stepped over; SMPTE time too.
//! - `Player`: the events played to 16-bit stereo samples at any rate
//!   (`play` asks 48 kHz, the mixer's): 32 voices (the quietest
//!   releasing one, else the oldest, taken when all are busy), one
//!   sound for each of General MIDI's sixteen families (a sine, square,
//!   triangle, saw or organ wave with an ADSR envelope), velocity, the
//!   channel's volume, expression and pan, the sustain pedal, pitch
//!   bend, and channel 10 as drums - noise bursts and pitched thumps,
//!   one-shot. k242-midi-3: RPN 0 (the bend's range, two semitones
//!   until set), RPNs 1 and 2 (fine and coarse tuning), vibrato from
//!   the modulation wheel (CC1), the channel's pressure and a key's
//!   (aftertouch), and a reverb (Schroeder's: four combs, two
//!   all-passes) each channel sends to by CC91 - none until a song
//!   sets it, its tail rung out after the last note (at most 4 s).
//!
//! Integer arithmetic only, as the mixer's resampler: the same file
//! gives the same samples on every machine. No allocation the file
//! sizes past `smf::EVENTS_MOST` events; rendering stops at a limit
//! the caller gives, so a file that says it is a day long costs no
//! more than the limit, and a silence of more than
//! `SILENCE_MOST_SECONDS` before the next note ends the song (midi-2).
//! Reading allocates at most `smf::READ_BYTES_MOST`.
//!
//! - `sf2` (audio-k239-k242-1): a SoundFont 2 bank read; given one
//!   (`Player::with_bank`, `play -b BANK.sf2 SONG.mid`), a note its bank
//!   has a preset and a region for is played from the bank's samples -
//!   looped, at its pitch from the sample's root, with the region's
//!   volume envelope (delay, attack, hold, decay, sustain, release),
//!   attenuation and pan; any other note as before.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod sf2;
pub mod smf;
mod synth;

#[cfg(test)]
mod tests;

pub use synth::{Player, SILENCE_MOST_SECONDS, VOICES};

/// Why a file could not be played.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// Not a Standard MIDI File: no "MThd" at its start.
    NotMidi,
    /// It ends before what it says is in it.
    Truncated,
    /// Something in it contradicts the format.
    Corrupt(&'static str),
    /// Right, but not something this plays.
    Unsupported(&'static str),
    /// More events than `smf::EVENTS_MOST`.
    TooBig,
}

impl Error {
    pub fn describe(self) -> &'static str {
        match self {
            Error::NotMidi => "not a MIDI file",
            Error::Truncated => "it ends early",
            Error::Corrupt(why) | Error::Unsupported(why) => why,
            Error::TooBig => "more events than a song this plays holds",
        }
    }
}

/// A whole file played at `rate`, no more than `limit` frames: the
/// interleaved stereo samples (the tests', the fuzzer's).
pub fn render(bytes: &[u8], rate: u32, limit: u64) -> Result<alloc::vec::Vec<i16>, Error> {
    render_with(bytes, rate, limit, None)
}

/// `render`, with a SoundFont (audio-k239-k242-1).
pub fn render_with(bytes: &[u8], rate: u32, limit: u64, bank: Option<sf2::Bank>) -> Result<alloc::vec::Vec<i16>, Error> {
    let song = smf::read(bytes)?;
    let mut player = Player::with_bank(song, rate, limit, bank);
    let mut out = alloc::vec::Vec::new();
    let mut buffer = [0i16; 2 * 1024];
    loop {
        let frames = player.render(&mut buffer);
        if frames == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&buffer[..2 * frames]);
    }
}
