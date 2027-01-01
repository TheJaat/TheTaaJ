//! A setting watched in the machine's settings (K150's settingsd) by a
//! program that must never wait for it - a display, a terminal, power:
//! one helper, not a copy in each.
//!
//! `Watched` sends a Watch and then a Get, and leaves both answers in
//! channels for the program's own wait (`waits`), never waiting for
//! them itself: settingsd may start after the program, or be slow on
//! its disk. The watch goes first, so a change between the two is not
//! missed.
//!
//! settingsd may end and be started again by init; its watches were its
//! own, and go with it. The program sees it go when the watch's channel
//! closes (`event` gives `Gone`). Then, as power-setting-2 does
//! (`Retry`, in `settings_retry.rs`): looked for again after 2 s, each
//! gap doubled while it is not back, at most 60 s - watched again and
//! the value read back, since a change may have come meanwhile.
//!
//! What a value means is the program's: it gets the text, and reads it
//! untrusted (the file is anyone's who may change settings).

use alloc::string::String;
pub use crate::settings_retry::Retry;

use crate::message_buffer::MessageBuffer;
use crate::Handle;

/// The first look again after settingsd went: init has to start it.
pub const RETRY_FIRST: u64 = 2 * abi::TICKS_PER_SECOND;
/// The longest gap between looks.
pub const RETRY_MOST: u64 = 60 * abi::TICKS_PER_SECOND;

/// What came on one of the channels `waits` gave.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event {
    /// The read's answer: the value (`Some`), or none kept (`None`).
    Value(Option<String>),
    /// A watched change: its `name=value`.
    Changed(String),
    /// settingsd went (or its answer was not one): looked for again
    /// after `Watched::retry_at`.
    Gone,
    /// Nothing for the program.
    Nothing,
}

/// One setting (or a prefix of them) watched, and one read back.
pub struct Watched {
    settings: Handle,
    prefix: &'static str,
    name: &'static str,
    changes: Option<Handle>,
    answer: Option<Handle>,
    retry: Retry,
}

impl Watched {
    /// Watches `prefix` and reads `name` on `settings` ("settings" or
    /// "settings.change", a handle the caller keeps open). Sent at once;
    /// if it could not be, a look again is due (`retry_at`).
    pub fn start(settings: Handle, prefix: &'static str, name: &'static str) -> Watched {
        let mut watched = Watched { settings, prefix, name, changes: None, answer: None, retry: Retry::new(RETRY_FIRST, RETRY_MOST) };
        if !watched.ask() {
            watched.retry.lost(crate::ticks());
        }
        watched
    }

    /// The Watch and the Get, sent; false if settingsd's channel took
    /// neither.
    fn ask(&mut self) -> bool {
        self.drop_channels();
        let mut message = [0u8; 1 + 2 + abi::settings::NAME_MAX];
        let Ok((changes, events)) = crate::channel_create() else { return false };
        let watch = protocols::settings::Watch { prefix: self.prefix };
        let watched = match watch.encode(&mut message) {
            Some(n) => crate::channel_create().is_ok_and(|(ours, theirs)| {
                let sent = crate::send(self.settings, &message[..n], &[theirs, events]).is_ok();
                if !sent {
                    let _ = crate::close(theirs);
                    let _ = crate::close(events);
                }
                // The watch's own answer is not wanted: its end let go.
                let _ = crate::close(ours);
                sent
            }),
            None => false,
        };
        if watched {
            self.changes = Some(changes);
        } else {
            let _ = crate::close(changes);
            return false;
        }
        if let (Some(n), Ok((ours, theirs))) = (protocols::settings::Get { name: self.name }.encode(&mut message), crate::channel_create()) {
            if crate::send(self.settings, &message[..n], &[theirs]).is_ok() {
                self.answer = Some(ours);
            } else {
                let _ = crate::close(theirs);
                let _ = crate::close(ours);
            }
        }
        true
    }

    fn drop_channels(&mut self) {
        for handle in [self.changes.take(), self.answer.take()].into_iter().flatten() {
            let _ = crate::close(handle);
        }
    }

    /// The channels to wait on now: the read's answer while it is
    /// awaited, and the watch's changes.
    pub fn waits(&self) -> impl Iterator<Item = Handle> + '_ {
        self.answer.into_iter().chain(self.changes)
    }

    /// Whether the read's answer is still awaited.
    pub fn reading(&self) -> bool {
        self.answer.is_some()
    }

    /// The read's answer is not wanted any more (the user changed the
    /// setting meanwhile: what it says is older).
    pub fn forget_read(&mut self) {
        if let Some(answer) = self.answer.take() {
            let _ = crate::close(answer);
        }
    }

    /// The tick to wake at for the next look, while settingsd is away.
    pub fn retry_at(&self) -> Option<u64> {
        self.retry.at()
    }

    /// The gap the next look after a loss waits, in ticks (for a log).
    pub fn retry_gap(&self) -> u64 {
        self.retry.gap()
    }

    /// Looks again if a look is due at `now`: true if the Watch and Get
    /// were sent (their answers come as events).
    pub fn retry(&mut self, now: u64) -> bool {
        if !self.retry.due(now) {
            return false;
        }
        if self.ask() {
            true
        } else {
            self.retry.lost(now);
            false
        }
    }

    /// What came on `handle`, one of `waits`'s.
    pub fn event(&mut self, handle: Handle) -> Event {
        let mut message = MessageBuffer::zeroed();
        if self.answer == Some(handle) {
            self.answer = None;
            let got = crate::receive(handle, &mut message[..], &mut []);
            let _ = crate::close(handle);
            return match got {
                Ok((n, _)) if n >= 1 && message[0] == abi::settings::OK => {
                    self.retry.back();
                    Event::Value(Some(String::from_utf8_lossy(&message[1..n]).into_owned()))
                }
                Ok((n, _)) if n >= 1 && message[0] == abi::settings::NO_SUCH => {
                    self.retry.back();
                    Event::Value(None)
                }
                // Its answer's channel closed unanswered: settingsd went
                // with the request. The watch's channel says so too.
                _ => self.lose(),
            };
        }
        if self.changes == Some(handle) {
            return match crate::receive(handle, &mut message[..], &mut []) {
                Ok((n, _)) => match protocols::settings::Changed::decode(&message[..n]) {
                    Some(changed) => Event::Changed(String::from(changed.text)),
                    None => Event::Nothing,
                },
                Err(_) => self.lose(),
            };
        }
        Event::Nothing
    }

    /// settingsd went: its channels let go, a look again due.
    fn lose(&mut self) -> Event {
        if self.retry.at().is_none() {
            self.drop_channels();
            self.retry.lost(crate::ticks());
        }
        Event::Gone
    }

    /// Sets `name=value` (on "settings.change"), not waited for: the
    /// answer's end let go, settingsd's log says it was kept. False if
    /// settingsd's channel did not take it.
    pub fn set(&self, text: &str) -> bool {
        set_on(self.settings, text)
    }
}

/// Sets `name=value` on `settings` (a "settings.change" channel), not
/// waited for, as `Watched::set` - for a program that keeps a choice
/// without watching it (the shell's `profile NAME`, k246-kept-1).
pub fn set_on(settings: crate::Handle, text: &str) -> bool {
    let mut message = [0u8; 1 + 2 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX];
    // Encoded first: no channel made for a text that cannot be sent.
    let Some(n) = protocols::settings::Set { text }.encode(&mut message) else { return false };
    let Ok((ours, theirs)) = crate::channel_create() else { return false };
    let sent = crate::send(settings, &message[..n], &[theirs]).is_ok();
    if !sent {
        let _ = crate::close(theirs);
    }
    let _ = crate::close(ours);
    sent
}

/// Sets `name=value` through the "settings" name this program was given
/// (settings.change where its manifest says so), not waited for: the
/// channel settingsd's answer comes on, for `answered` - so a window can
/// keep a choice without freezing on a slow settingsd (ui-font-setting-1,
/// as the settings window's volume, `audio::send_keep_volume`). None if
/// it could not be sent.
pub fn send_set(text: &str) -> Option<crate::Handle> {
    let settings = crate::services().and_then(|services| services.lookup("settings").ok())?;
    let mut message = [0u8; 1 + 2 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX];
    // Encoded first: no channel made for a text that cannot be sent.
    let Some(n) = protocols::settings::Set { text }.encode(&mut message) else {
        let _ = crate::close(settings);
        return None;
    };
    let Ok((ours, theirs)) = crate::channel_create() else {
        let _ = crate::close(settings);
        return None;
    };
    let sent = crate::send(settings, &message[..n], &[theirs]).is_ok();
    if !sent {
        let _ = crate::close(theirs);
        let _ = crate::close(ours);
    }
    let _ = crate::close(settings);
    sent.then_some(ours)
}

/// settingsd's answer to `send_set`, without waiting: Some(true) kept,
/// Some(false) refused (or settingsd gone without an answer), None not
/// yet.
pub fn answered(answer: crate::Handle) -> Option<bool> {
    if !matches!(crate::poll(&[answer]), Ok(Some(_))) {
        return None;
    }
    let mut reply = [0u8; 8];
    Some(matches!(crate::receive(answer, &mut reply, &mut []), Ok((1.., _)) if reply[0] == abi::settings::OK))
}

/// What settingsd keeps for `name`, asked through the "settings" name
/// this program was given and waited for at most `patience` ticks:
/// Some(text), None if it keeps nothing for it, Err why it did not say
/// (no settings name, no answer in time, not text). For a program that
/// reads a setting once, at its start (the language, K307's
/// `taaj::intl::start`; the settings window's pages).
pub fn get(name: &str, patience: u64) -> Result<Option<alloc::string::String>, &'static str> {
    let settings = crate::services().and_then(|services| services.lookup("settings").ok()).ok_or("no settings service")?;
    let mut message = [0u8; 1 + 2 + abi::settings::NAME_MAX];
    let Some(n) = protocols::settings::Get { name }.encode(&mut message) else {
        let _ = crate::close(settings);
        return Err("not a setting's name");
    };
    let Ok((answer, theirs)) = crate::channel_create() else {
        let _ = crate::close(settings);
        return Err("no channel");
    };
    let sent = crate::send(settings, &message[..n], &[theirs]);
    let _ = crate::close(settings);
    if sent.is_err() {
        let _ = crate::close(theirs);
        let _ = crate::close(answer);
        return Err("settingsd did not take the request");
    }
    let mut reply = MessageBuffer::zeroed();
    let got = crate::receive_until(answer, &mut reply[..], &mut [], crate::ticks() + patience);
    let _ = crate::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::OK => core::str::from_utf8(&reply[1..n]).map(|text| Some(alloc::string::String::from(text))).map_err(|_| "not text"),
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::NO_SUCH => Ok(None),
        _ => Err("no answer from settingsd"),
    }
}
