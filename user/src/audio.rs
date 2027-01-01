//! The sound card, from a program's side (TheTaaJ K47): the `audio`
//! driver, found by the name "audio", and its requests (abi::audio).
//!
//!     let card = Audio::find()?;
//!     card.start(44_100, 2)?;
//!     card.samples(&bytes)?;   // 16-bit, little-endian, interleaved
//!     card.drain()?;           // returns once it has all been heard
//!
//!     card.record(22_050, 1)?; // the microphone (K48)
//!     let n = card.take(&mut buffer)?; // what came since the last take
//!     let (recorded, lost) = card.record_stop()?;

use abi::audio;
/// The kept volume's setting and its text (K237, volume-kept-1); the
/// kept output's (K240, k240-switch-1).
pub use abi::audio::{kept_output, kept_volume, parse_kept_output, parse_kept_volume, Latency, KEPT_OUTPUT, KEPT_VOLUME};
pub use abi::audio::{CARD_IS_REMOVABLE, CARD_PLAYING, CARD_PRESENT};

/// The audio service's cards (K240, k240-switch-1; CARDS): the choice,
/// and each card's flags (abi::audio::CARD_PRESENT, CARD_PLAYING,
/// CARD_IS_REMOVABLE) and name, in the service's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardList {
    /// None: automatic.
    pub chosen: Option<alloc::string::String>,
    pub follow: bool,
    pub cards: alloc::vec::Vec<(u8, alloc::string::String)>,
}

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
            AudioError::Refused(audio::NO_INPUT) => "the sound card has no microphone or line in",
            AudioError::Refused(audio::BUSY) => "too many programs are playing sound",
            AudioError::Refused(_) => "the driver refused the request",
        }
    }
}

/// The most sample bytes one SAMPLES request carries: a message less
/// its first byte, in whole stereo frames.
pub const SAMPLES_MAX: usize = (abi::MESSAGE_MAX as usize - 1) / 4 * 4;

/// The most one TAKE gives: the same.
pub const TAKE_MAX: usize = SAMPLES_MAX;

/// How long an answer may take, in ticks: samples are answered once
/// they are in the ring (a third of a second ahead at most), a drain
/// once the ring has been played.
const PATIENCE: u64 = 1000;

impl Audio {
    /// The sound card, if this program was given it: a stream of its
    /// own from the audio service (`mixer`, K47), mixed with whatever
    /// else plays - or, if what "audio" names is the driver itself
    /// (which does not take OPEN), the driver.
    pub fn find() -> Result<Audio, AudioError> {
        Audio::find_in(&crate::services().ok_or(AudioError::NoCard)?)
    }

    /// The same, in `services`: for a service, whose names are a channel
    /// granted to it, not the startup's (the display's screen reader,
    /// K127).
    pub fn find_in(services: &crate::services::Services) -> Result<Audio, AudioError> {
        let service = services.lookup("audio").map_err(|_| AudioError::NoCard)?;
        let shared = Audio { driver: service };
        let Ok((ours, theirs)) = crate::channel_create() else { return Ok(shared) };
        let (answer, answer_theirs) = match crate::channel_create() {
            Ok(pair) => pair,
            Err(_) => {
                let _ = (crate::close(ours), crate::close(theirs));
                return Ok(shared);
            }
        };
        if let Err(error) = crate::send(service, &[audio::OPEN], &[answer_theirs, theirs]) {
            let _ = (crate::close(ours), crate::close(theirs), crate::close(answer), crate::close(answer_theirs));
            return if error == Error::PeerClosed { Err(AudioError::NoCard) } else { Ok(shared) };
        }
        let mut reply = [0u8; 8];
        let got = crate::receive_until(answer, &mut reply, &mut [], crate::ticks() + PATIENCE);
        let _ = crate::close(answer);
        match got {
            Ok((n, _)) if n >= 1 && reply[0] == audio::OK => {
                // The stream is ours; the service's channel is not needed.
                drop(shared);
                Ok(Audio { driver: ours })
            }
            Ok((n, _)) if n >= 1 && reply[0] == audio::BUSY => {
                let _ = crate::close(ours);
                Err(AudioError::Refused(audio::BUSY))
            }
            _ => {
                let _ = crate::close(ours);
                Ok(shared)
            }
        }
    }

    /// A sound card by its own name, a driver's channel itself (no
    /// stream of the audio service's): the Bluetooth headsets' card,
    /// "bluetooth.audio" (k219-a2dp-1), for `bt play`.
    pub fn named(name: &str) -> Result<Audio, AudioError> {
        let service = crate::services().ok_or(AudioError::NoCard)?.lookup(name).map_err(|_| AudioError::NoCard)?;
        Ok(Audio { driver: service })
    }

    /// The channel to the audio service, to wait on (volume-kept-2): it
    /// is ready when the service went (a closed peer), since answers
    /// come on channels of their own and nothing else is sent on it.
    pub fn channel(&self) -> Handle {
        self.driver
    }

    /// One request, its answer's status, and the answer's payload in
    /// `reply` (its length).
    fn ask(&self, request: &[u8], reply: &mut [u8]) -> Result<usize, AudioError> {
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
        self.start_bits(rate, channels, 16)
    }

    /// Ready to play `rate` Hz, `channels` channels (the mixer takes 1
    /// to 8 - 5.1 and 7.1 folded to two), samples of `bits`: 16, 24
    /// (three bytes) or 32 (four), little-endian (K242). 16 is asked
    /// for in START's old five bytes, so an older driver takes it too.
    pub fn start_bits(&self, rate: u32, channels: u8, bits: u8) -> Result<(), AudioError> {
        let mut request = [audio::START, 0, 0, 0, 0, channels, bits];
        request[1..5].copy_from_slice(&rate.to_le_bytes());
        let length = if bits == 16 { 6 } else { 7 };
        self.ask(&request[..length], &mut [0; 160]).map(|_| ())
    }

    /// As `start_bits`, the channels' speakers `mask` (audio-k239-k242-1,
    /// K242's surround: abi::audio's `SPEAKER_*` bits, one a channel in
    /// their order; 0 is the WAVE order's default for the count). The
    /// audio service folds them to the card's (ITU-R BS.775). A layout
    /// that is the default is asked in START's old bytes.
    pub fn start_layout(&self, rate: u32, channels: u8, bits: u8, mask: u32) -> Result<(), AudioError> {
        if mask == 0 || audio::default_layout(channels) == Some(mask) {
            return self.start_bits(rate, channels, bits);
        }
        let mut request = [audio::START, 0, 0, 0, 0, channels, bits, 0, 0, 0, 0];
        request[1..5].copy_from_slice(&rate.to_le_bytes());
        request[7..11].copy_from_slice(&mask.to_le_bytes());
        self.ask(&request, &mut [0; 160]).map(|_| ())
    }

    /// This stream's queue in the audio service held to `ms` (1 to 255;
    /// 0 the service's default, 400 ms) - K239, audio-k239-k242-1. Each
    /// `samples` then returns once the service has taken the sound out
    /// to mix it: the program's cue to make the next, a few
    /// milliseconds before it is needed, so what it makes is heard that
    /// soon. The driver alone refuses it (BAD_REQUEST).
    pub fn pace(&self, ms: u8) -> Result<(), AudioError> {
        self.ask(&[audio::PACE, ms], &mut [0; 160]).map(|_| ())
    }

    /// How many of the audio service's frames (48 kHz) are ahead of the
    /// next sample this stream sends: it is heard about that long after
    /// it is sent (audio-k239-k242-1, DELAY; the card's codec after it).
    pub fn delay(&self) -> Result<u32, AudioError> {
        let mut reply = [0u8; 160];
        if self.ask(&[audio::DELAY], &mut reply)? < 4 {
            return Err(AudioError::Unreachable(Error::InvalidArgument));
        }
        Ok(u32::from_le_bytes([reply[1], reply[2], reply[3], reply[4]]))
    }

    /// How much of this stream the card has played since its START, in
    /// its own frames, its gaps and the card's underruns
    /// (audio-k239-k242-1, POSITION: a player's clock - vplay's).
    pub fn position(&self) -> Result<audio::Position, AudioError> {
        let mut reply = [0u8; 160];
        let n = self.ask(&[audio::POSITION], &mut reply)?;
        audio::Position::decode(&reply[1..=n]).ok_or(AudioError::Unreachable(Error::InvalidArgument))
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

    /// Recording `rate` Hz, `channels` channels, 16 bits, from now.
    pub fn record(&self, rate: u32, channels: u8) -> Result<(), AudioError> {
        self.record_bits(rate, channels, 16)
    }

    /// As `record`, with samples of `bits` (sound-7): 16, or 24 or 32 -
    /// each taken as four bytes, the sample at their top. A card whose
    /// input does not take them refuses (`AudioError::Refused` with
    /// UNSUPPORTED): ask for 16. 16 is asked as before, in five bytes.
    pub fn record_bits(&self, rate: u32, channels: u8, bits: u8) -> Result<(), AudioError> {
        self.record_flags(rate, channels, bits, 0)
    }

    /// As `record_bits`, with RECORD's flags (K242: `audio::RECORD_ECHO`,
    /// what the card plays taken out of what it records). No flags are
    /// asked as before, in five or six bytes; with flags, seven - which
    /// a driver from before them refuses (`AudioError::Refused` with
    /// BAD_REQUEST).
    pub fn record_flags(&self, rate: u32, channels: u8, bits: u8, flags: u8) -> Result<(), AudioError> {
        let mut request = [audio::RECORD, 0, 0, 0, 0, channels, bits, flags];
        request[1..5].copy_from_slice(&rate.to_le_bytes());
        let length = if flags != 0 { 8 } else if bits == 16 { 6 } else { 7 };
        self.ask(&request[..length], &mut [0; 160]).map(|_| ())
    }

    /// What has been recorded since the last take, into `buffer` (a
    /// message's worth at most, `TAKE_MAX`); how many bytes.
    pub fn take(&self, buffer: &mut [u8]) -> Result<usize, AudioError> {
        let mut reply = [0u8; abi::MESSAGE_MAX as usize];
        let (answer, theirs) = crate::channel_create().map_err(AudioError::Unreachable)?;
        if let Err(error) = crate::send(self.driver, &[audio::TAKE], &[theirs]) {
            let _ = (crate::close(theirs), crate::close(answer));
            return Err(if error == Error::PeerClosed { AudioError::NoCard } else { AudioError::Unreachable(error) });
        }
        let got = crate::receive_until(answer, &mut reply, &mut [], crate::ticks() + PATIENCE);
        let _ = crate::close(answer);
        match got {
            Ok((n, _)) if n >= 1 && reply[0] == audio::OK => {
                let n = (n - 1).min(buffer.len());
                buffer[..n].copy_from_slice(&reply[1..=n]);
                Ok(n)
            }
            Ok((n, _)) if n >= 1 => Err(AudioError::Refused(reply[0])),
            Ok(_) => Err(AudioError::Unreachable(Error::InvalidArgument)),
            Err(error) => Err(AudioError::Unreachable(error)),
        }
    }

    /// Recording stopped: the bytes recorded, and those lost (taken too
    /// late).
    pub fn record_stop(&self) -> Result<(u64, u64), AudioError> {
        let mut reply = [0u8; 160];
        let n = self.ask(&[audio::RECORD_STOP], &mut reply)?;
        if n < 16 {
            return Err(AudioError::Unreachable(Error::InvalidArgument));
        }
        let word = |at: usize| u64::from_le_bytes(reply[at..at + 8].try_into().expect("8 bytes"));
        Ok((word(1), word(9)))
    }

    pub fn stop(&self) -> Result<(), AudioError> {
        self.ask(&[audio::STOP], &mut [0; 160]).map(|_| ())
    }

    /// The volume (K237): the whole sound's (`all`), or this stream's
    /// own, 0 to 100, and muted. The audio service's: the driver alone
    /// refuses it.
    pub fn set_volume(&self, all: bool, level: u8, muted: bool) -> Result<(), AudioError> {
        let which = if all { audio::VOLUME_ALL } else { audio::VOLUME_STREAM };
        self.ask(&[audio::VOLUME, which, level, u8::from(muted)], &mut [0; 160]).map(|_| ())
    }

    /// The volume: `((level, muted) of the whole sound, (level, muted)
    /// of this stream)`.
    pub fn volume(&self) -> Result<((u8, bool), (u8, bool)), AudioError> {
        let mut reply = [0u8; 160];
        if self.ask(&[audio::VOLUME_GET], &mut reply)? < 4 {
            return Err(AudioError::Unreachable(Error::InvalidArgument));
        }
        Ok(((reply[1], reply[2] != 0), (reply[3], reply[4] != 0)))
    }

    /// How far ahead of the card the sound is kept, and was, and its
    /// underruns (k239-lead-1): the sound playing now, else the last.
    pub fn latency(&self) -> Result<audio::Latency, AudioError> {
        let mut reply = [0u8; 160];
        let n = self.ask(&[audio::LATENCY], &mut reply)?;
        audio::Latency::decode(&reply[1..=n]).ok_or(AudioError::Unreachable(Error::InvalidArgument))
    }

    /// The cards the sound may go to (K240): the audio service's alone
    /// (a driver refuses: `Refused(BAD_REQUEST)`).
    pub fn cards(&self) -> Result<CardList, AudioError> {
        let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let n = self.ask(&[audio::CARDS], &mut reply)?;
        let list = audio::Cards::decode(&reply[1..=n]).ok_or(AudioError::Unreachable(Error::InvalidArgument))?;
        Ok(CardList {
            chosen: (!list.chosen.is_empty()).then(|| list.chosen.into()),
            follow: list.follow,
            cards: list.iter().map(|(flags, name)| (flags, name.into())).collect(),
        })
    }

    /// The card the sound goes to (K240): `name`, or None for automatic;
    /// `follow`, a card plugged in later takes over. Not kept: that is
    /// `keep_output`'s.
    pub fn choose(&self, name: Option<&str>, follow: bool) -> Result<(), AudioError> {
        let mut request = alloc::vec![audio::CHOOSE, u8::from(follow)];
        request.extend_from_slice(name.unwrap_or("").as_bytes());
        self.ask(&request, &mut [0; 160]).map(|_| ())
    }

    /// The card, described by its driver.
    pub fn info(&self, text: &mut [u8; 160]) -> Result<usize, AudioError> {
        let n = self.ask(&[audio::INFO], text)?;
        text.copy_within(1..=n, 0);
        Ok(n)
    }
}

/// The whole sound's volume written to settingsd's `audio.volume`
/// (K237, volume-kept-1), which `volumed` puts on the mixer at the next
/// start - as `setting set` does: waited for (5 s at most), so that a
/// change made just before switching off is on the disk (settingsd
/// answers once the file is written). False if there is no settings
/// service, no answer, or it refused. The `volume` command's
/// (settings-sound-1); the settings window sends it with
/// `send_keep_volume` and takes the answer in its loop (settings-sound-2).
pub fn keep_volume(level: u8, muted: bool) -> bool {
    let Some(answer) = send_keep_volume(level, muted) else { return false };
    let mut reply = [0u8; 8];
    let kept = matches!(crate::receive_until(answer, &mut reply, &mut [], crate::ticks() + KEEP_PATIENCE), Ok((1.., _)) if reply[0] == abi::settings::OK);
    let _ = crate::close(answer);
    kept
}

/// How long `keep_volume` waits for settingsd, in ticks: 5 s.
pub const KEEP_PATIENCE: u64 = 500;

/// `keep_volume`'s write sent, its answer not waited for
/// (settings-sound-2): the channel the answer comes on - ready when it
/// has come (or settingsd is gone), read with `kept_answer`, closed by
/// the caller. None if there is no settings service or the write could
/// not be sent.
pub fn send_keep_volume(level: u8, muted: bool) -> Option<Handle> {
    let mut value = [0u8; 10];
    send_keep(KEPT_VOLUME, kept_volume(level, muted, &mut value))
}

/// The card the sound goes to written to settingsd's `audio.output`
/// (K240, k240-switch-1), which `volumed` puts on the mixer at the next
/// start - waited for as `keep_volume` is. False if `name` is not a
/// card's name, or as `keep_volume`.
pub fn keep_output(name: Option<&str>, follow: bool) -> bool {
    let mut value = [0u8; audio::CARD_NAME_MAX + 7];
    let Some(text) = kept_output(name, follow, &mut value) else { return false };
    let Some(answer) = send_keep(KEPT_OUTPUT, text) else { return false };
    let mut reply = [0u8; 8];
    let kept = matches!(crate::receive_until(answer, &mut reply, &mut [], crate::ticks() + KEEP_PATIENCE), Ok((1.., _)) if reply[0] == abi::settings::OK);
    let _ = crate::close(answer);
    kept
}

/// `name=value` sent to settingsd: the channel its answer comes on.
fn send_keep(name: &str, value: &str) -> Option<Handle> {
    let settings = crate::services().and_then(|services| services.lookup("settings").ok())?;
    let mut request = alloc::vec![abi::settings::SET];
    request.extend_from_slice(name.as_bytes());
    request.push(b'=');
    request.extend_from_slice(value.as_bytes());
    let Ok((answer, theirs)) = crate::channel_create() else {
        let _ = crate::close(settings);
        return None;
    };
    let sent = crate::send(settings, &request, &[theirs]).is_ok();
    if !sent {
        let _ = crate::close(theirs);
        let _ = crate::close(answer);
    }
    // The answer comes on `answer`, not on this channel: closing it
    // now takes nothing back from settingsd.
    let _ = crate::close(settings);
    sent.then_some(answer)
}

/// settingsd's answer to `send_keep_volume`, without waiting: Some(true)
/// kept, Some(false) refused (or settingsd gone without an answer),
/// None not yet.
pub fn kept_answer(answer: Handle) -> Option<bool> {
    if !matches!(crate::poll(&[answer]), Ok(Some(_))) {
        return None;
    }
    let mut reply = [0u8; 8];
    Some(matches!(crate::receive(answer, &mut reply, &mut []), Ok((1.., _)) if reply[0] == abi::settings::OK))
}

impl Drop for Audio {
    fn drop(&mut self) {
        let _ = crate::close(self.driver);
    }
}
