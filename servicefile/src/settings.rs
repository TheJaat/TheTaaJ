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

/// When to look for settingsd again after it went (power-setting-2's
/// rule, shared by every program that watches a setting): init restarts
/// it, and a watch is settingsd's own, so a watcher that saw it go must
/// watch again and read the value back. The first look after FIRST
/// ticks, then each gap doubled while it is still not back, at most
/// MOST; `back` (an answer came) starts over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Retry {
    first: u64,
    most: u64,
    gap: u64,
    at: Option<u64>,
}

impl Retry {
    pub const fn new(first: u64, most: u64) -> Retry {
        Retry { first, most, gap: first, at: None }
    }

    /// settingsd went (or did not answer) at `now`: the next look is
    /// due after the gap, and the gap after it doubled. The tick it is
    /// due at.
    pub fn lost(&mut self, now: u64) -> u64 {
        let at = now.saturating_add(self.gap);
        self.at = Some(at);
        self.gap = self.gap.saturating_mul(2).min(self.most).max(self.first);
        at
    }

    /// The tick the next look is due at, while one is.
    pub fn at(&self) -> Option<u64> {
        self.at
    }

    /// True once, when the look is due at `now`: the caller looks.
    pub fn due(&mut self, now: u64) -> bool {
        self.at.take_if(|at| now >= *at).is_some()
    }

    /// The gap a look after `lost` waits now.
    pub fn gap(&self) -> u64 {
        self.gap
    }

    /// It answered: back to the first gap, nothing due.
    pub fn back(&mut self) {
        self.gap = self.first;
        self.at = None;
    }
}
