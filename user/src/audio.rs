//! The sound card, from a program's side (TheTaaJ K47): the `audio`
//! driver, found by the name "audio", and its requests (abi::audio).
//!
//!     let card = Audio::find()?;
//!     card.start(44_100, 2)?;
//!     card.samples(&bytes)?;   // 16-bit, little-endian, interleaved
//!     card.drain()?;           // returns once it has all been heard

use abi::audio;

use crate::{Error, Handle};

pub struct Audio {
    driver: Handle,
}

/// Why a request failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioError {
    /// No sound card, or no driver for it.
    NoCard,
    /// The driver could not be reached, or did not answer in time.
    Unreachable(Error),
    /// The driver answered with this status (abi::audio's errors).
    Refused(u8),
}

impl AudioError {
    pub fn describe(self) -> &'static str {
        match self {
            AudioError::NoCard => "there is no sound card",
            AudioError::Unreachable(_) => "the sound card's driver is not answering",
            AudioError::Refused(audio::UNSUPPORTED) => "the sound card cannot play that rate or that many channels",
            AudioError::Refused(audio::NOT_STARTED) => "nothing was started",
            AudioError::Refused(audio::DEVICE) => "the sound card did not do what it was told",
            AudioError::Refused(_) => "the driver refused the request",
        }
    }
}

/// The most sample bytes one SAMPLES request carries: a message less
/// its first byte, in whole stereo frames.
pub const SAMPLES_MAX: usize = (abi::MESSAGE_MAX as usize - 1) / 4 * 4;

/// How long an answer may take, in ticks: samples are answered once
/// they are in the ring (a third of a second ahead at most), a drain
/// once the ring has been played.
const PATIENCE: u64 = 1000;

impl Audio {
    /// The sound card's driver, if this program was given it.
    pub fn find() -> Result<Audio, AudioError> {
        let driver = crate::services().ok_or(AudioError::NoCard)?.lookup("audio").map_err(|_| AudioError::NoCard)?;
        Ok(Audio { driver })
    }

    /// One request, its answer's status, and the answer's payload in
    /// `reply` (its length).
    fn ask(&self, request: &[u8], reply: &mut [u8; 160]) -> Result<usize, AudioError> {
        let (answer, theirs) = crate::channel_create().map_err(AudioError::Unreachable)?;
        if let Err(error) = crate::send(self.driver, request, &[theirs]) {
            let _ = (crate::close(theirs), crate::close(answer));
            // A closed channel: init closed it, there being no card.
            return Err(if error == Error::PeerClosed { AudioError::NoCard } else { AudioError::Unreachable(error) });
        }
        let got = crate::receive_until(answer, reply, &mut [], crate::ticks() + PATIENCE);
        let _ = crate::close(answer);
        match got {
            Ok((n, _)) if n >= 1 && reply[0] == audio::OK => Ok(n - 1),
            Ok((n, _)) if n >= 1 => Err(AudioError::Refused(reply[0])),
            Ok(_) => Err(AudioError::Unreachable(Error::InvalidArgument)),
            Err(error) => Err(AudioError::Unreachable(error)),
        }
    }

    /// Ready to play `rate` Hz, `channels` channels (1 or 2), 16 bits.
    pub fn start(&self, rate: u32, channels: u8) -> Result<(), AudioError> {
        let mut request = [audio::START, 0, 0, 0, 0, channels];
        request[1..5].copy_from_slice(&rate.to_le_bytes());
        self.ask(&request, &mut [0; 160]).map(|_| ())
    }

    /// Samples, in as many requests as they need; returns when they
    /// are all in the card's ring.
    pub fn samples(&self, bytes: &[u8]) -> Result<(), AudioError> {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        message[0] = audio::SAMPLES;
        for piece in bytes.chunks(SAMPLES_MAX) {
            message[1..=piece.len()].copy_from_slice(piece);
            self.ask(&message[..=piece.len()], &mut [0; 160])?;
        }
        Ok(())
    }

    /// Returns once everything sent has been played; the sound then
    /// stops.
    pub fn drain(&self) -> Result<(), AudioError> {
        self.ask(&[audio::DRAIN], &mut [0; 160]).map(|_| ())
    }

    pub fn stop(&self) -> Result<(), AudioError> {
        self.ask(&[audio::STOP], &mut [0; 160]).map(|_| ())
    }

    /// The card, described by its driver.
    pub fn info(&self, text: &mut [u8; 160]) -> Result<usize, AudioError> {
        let n = self.ask(&[audio::INFO], text)?;
        text.copy_within(1..=n, 0);
        Ok(n)
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        let _ = crate::close(self.driver);
    }
}
