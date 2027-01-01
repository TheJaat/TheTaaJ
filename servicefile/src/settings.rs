//! The machine's settings (K150): `name=value`, a line each, kept in a
//! file by the settings service and read back when it starts.

use alloc::string::String;
use alloc::vec::Vec;
use abi::settings::{NAME_MAX, VALUE_MAX};

/// A name: letters, digits, '.', '-' and '_', 1 to NAME_MAX of them.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// A value: text without a line break or a control character, at most
/// VALUE_MAX bytes.
pub fn valid_value(value: &str) -> bool {
    value.len() <= VALUE_MAX && !value.chars().any(char::is_control)
}

/// Names whose values may say something private about whoever uses the
/// machine - the directory a terminal's pane was in
/// (`terminal.directory.N`) - and so are left out of settingsd's log,
/// which the console shows and anyone at it reads. The values themselves
/// are kept, listed and told to watchers as any other's; only the log
/// line says their length instead.
pub const PRIVATE_PREFIXES: &[&str] = &["terminal.directory."];

/// The line settingsd logs for a change: `[settings] NAME=VALUE`, or, for
/// a name under `PRIVATE_PREFIXES`, `[settings] NAME=(N bytes, private)`.
pub fn log_line(name: &str, value: &str) -> String {
    if PRIVATE_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) {
        alloc::format!("[settings] {name}=({} bytes, private)", value.len())
    } else {
        alloc::format!("[settings] {name}={value}")
    }
}

/// Guarded names (settings-guard-1): a change to one is refused on
/// "settings.change" and taken only on "settings.admin", which only an
/// administrator's session holds (the shell's, and the `setting`
/// program it starts there). "settings.change" is also held by the
/// terminal and the display (their zoom, layout, theme, screen-off time,
/// reduce motion), which read untrusted input all the time - escape
/// sequences, client windows: one broken by it must not be able to weaken
/// the machine's log-in. Each prefix, and why:
///
/// - `ssh.`: the SSH server's policy. `ssh.admins` (U2, K185) lets
///   administrators log in over SSH when `yes` (logind reads it); any
///   later setting of the SSH server's goes under `ssh.` too.
/// - `swap.`: swapd's budget per program (K290, swap-limits-1:
///   `swap.program-share`, `swap.program-max`). Raised by a terminal or
///   a display broken into, one program could keep all of swap and push
///   every other program's heap to reserved memory again.
///
/// - `desktop.window-limit` (K125, k125-lock-1): how many windows one
///   program may have open. Raised, a program opening windows in a loop
///   takes more of the display's room; the terminal and the display hold
///   settings.change, and a program asking for it in its manifest would
///   be given it - none of them may loosen a limit kept on programs.
/// - `user.`: each user's own settings, kept by the log-in (K237,
///   small-audio-1: `user.NUMBER.volume`). Written from a session on
///   settings.change, one user could set another's.
/// - `audio.machine-volume`: the machine's volume while a session has
///   its own, and `audio.machine-volume-user`, the session marked open
///   (K237). Written from a session, it could choose the volume the
///   log-in screen gets back, or end another user's session's volume.
/// - `power.suspend-wait` (keyd-lock-1): how long a suspend waits for its
///   holders - the display drawing the lock, the log-in locking the
///   user's key ring. Lowered to nothing by a program in a session, the
///   machine would sleep with the ring unlocked and the windows showing.
/// - `mdns.` (mdns-1): `mdns.announce`, whether the machine says its
///   name, addresses and services to everyone on the link, and
///   `mdns.name`, the name it says. Turned on from a session, a program
///   would make the machine known on a network its administrator keeps
///   it quiet on.
///
/// A setting that weakens the log-in, keys, updates or the packet filter
/// must be named under one of these, or this list given its prefix. The
/// rest - every name in use besides those (terminal.*, desktop.*,
/// audio.volume, audio.output, speech.*, power.* but suspend-wait, test.*) - says how the machine looks,
/// sounds or behaves for whoever is at it, and stays on settings.change.
pub const GUARDED_PREFIXES: &[&str] = &["ssh.", "desktop.window-limit", "swap.", "power.suspend-wait", "user.", "audio.machine-volume", "mdns."];

/// Whether a change to `name` is taken only on "settings.admin"
/// (GUARDED_PREFIXES).
pub fn guarded(name: &str) -> bool {
    GUARDED_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// The channel a request came on, for what it may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// "settings": read and watch only.
    Look,
    /// "settings.change": any name but a guarded one.
    Change,
    /// "settings.admin": any name.
    Admin,
}

/// Why a Set of `name` on `channel` is refused, or Ok if it may be made.
/// The words are settingsd's answer, after REFUSED.
pub fn may_set(channel: Channel, name: &str) -> Result<(), &'static str> {
    match channel {
        Channel::Look => Err("settings are changed on settings.change only"),
        Channel::Change if guarded(name) => Err(GUARDED_REFUSAL),
        Channel::Change | Channel::Admin => Ok(()),
    }
}

/// settingsd's answer's text for a guarded name asked on settings.change:
/// the `setting` program knows the refusal by it.
pub const GUARDED_REFUSAL: &str = "guarded: changed in an administrator's session only (settings.admin)";

/// `name=value`, split, if both are valid.
pub fn split(text: &str) -> Option<(&str, &str)> {
    let (name, value) = text.split_once('=')?;
    (valid_name(name) && valid_value(value)).then_some((name, value))
}

/// Every setting, by name.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Settings {
    entries: Vec<(String, String)>,
}

impl Settings {
    /// The settings a file says: each valid line; the rest passed over.
    pub fn parse(text: &str) -> Settings {
        let mut settings = Settings::default();
        for line in text.lines() {
            if let Some((name, value)) = split(line) {
                let _ = settings.set(name, value);
            }
        }
        settings
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Sets `name` to `value`: Ok(true) if that changed anything.
    pub fn set(&mut self, name: &str, value: &str) -> Result<bool, &'static str> {
        if !valid_name(name) {
            return Err("not a setting's name");
        }
        if !valid_value(value) {
            return Err("not a setting's value");
        }
        match self.entries.binary_search_by(|(n, _)| n.as_str().cmp(name)) {
            Ok(at) if self.entries[at].1 == value => Ok(false),
            Ok(at) => {
                self.entries[at].1 = String::from(value);
                Ok(true)
            }
            Err(at) => {
                self.entries.insert(at, (String::from(name), String::from(value)));
                Ok(true)
            }
        }
    }

    /// The settings whose names begin with `prefix`, in order.
    pub fn list<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
        self.entries.iter().filter(move |(n, _)| n.starts_with(prefix)).map(|(n, v)| (n.as_str(), v.as_str()))
    }

    /// The file's text: a line each.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for (name, value) in &self.entries {
            text.push_str(name);
            text.push('=');
            text.push_str(value);
            text.push('\n');
        }
        text
    }
}
