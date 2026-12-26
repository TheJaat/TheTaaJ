//! USB selective suspend's policy (K83, usb-suspend-1): what `power`
//! tells the USB bus driver over `usb.power` - which kinds of device may
//! be suspended when idle, and after how long. The policy is power's;
//! suspending a port and waking it (the mechanism) is the bus's.
//!
//! Step 1 suspends only devices no class driver took: nothing uses them,
//! so nothing can be hurt. Every class is off until a boot proves it:
//! a keyboard or mouse must wake the machine (HID with remote wake), a
//! stick must not be suspended while mounted, a serial adapter while a
//! port is open - each a later step, with the class drivers' owners.
//!
//! The message: `usbp`, a version byte (1), the idle time in ms (u32,
//! little-endian), then a byte per class (CLASSES), 1 to allow.

pub const MAGIC: &[u8; 4] = b"usbp";
pub const VERSION: u8 = 1;

/// The classes, as indexes into `Policy::allow`.
pub const UNCLAIMED: usize = 0;
pub const HID: usize = 1;
pub const STORAGE: usize = 2;
pub const SERIAL: usize = 3;
pub const HUB: usize = 4;
pub const CLASSES: usize = 5;

pub const MESSAGE_BYTES: usize = 4 + 1 + 4 + CLASSES;

/// Where the policy's channel is among a program's startup handles - the
/// place of its `grant` line in the program's service file, counted
/// from 0. The bus driver's: `usb$n.power.rx` in usb.service, the same
/// for each controller's usb (k83-usb-two-1; one file of places since
/// K76 step 2). The test below reads the files, so a grant added before
/// them cannot move them unseen (TheJat-WSL's ask, mail 271).
pub const BUS_HANDLE: u64 = 7;
/// power's first: `usb.power.tx`, the first controller's bus, in
/// power.service - then one per controller (`each usb 1`), up to
/// usb::class::controllers::MOST (`power_handle`).
pub const POWER_HANDLE_FIRST: u64 = 4;

/// power's handle to controller `number`'s bus (from 0).
pub const fn power_handle(number: usize) -> u64 {
    POWER_HANDLE_FIRST + number as u64
}

/// Linux's default (`usbcore.autosuspend=2`): 2 s idle.
pub const IDLE_MS_DEFAULT: u32 = 2000;
/// Shorter is never asked for: a device suspended and woken every few
/// ms costs more than it saves (each resume takes ~20 ms of signalling).
pub const IDLE_MS_MIN: u32 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub idle_ms: u32,
    pub allow: [bool; CLASSES],
}

impl Policy {
    /// Nothing suspended: what the bus does before any message, and
    /// after a restart until power sends again.
    pub const OFF: Policy = Policy { idle_ms: IDLE_MS_DEFAULT, allow: [false; CLASSES] };

    /// Step 1's policy: only unclaimed devices, after 2 s.
    pub fn step1() -> Policy {
        let mut allow = [false; CLASSES];
        allow[UNCLAIMED] = true;
        Policy { idle_ms: IDLE_MS_DEFAULT, allow }
    }

    /// A power profile's policy (device-idle-3): step 1's classes after
    /// the profile's `usb_idle_ms`, or nothing suspended when it is 0
    /// (performance). Devices already suspended stay so - nobody drives
    /// them - until one is claimed, as under `OFF`.
    pub fn for_profile(profile: &crate::power::Profile) -> Policy {
        match profile.usb_idle_ms {
            0 => Policy::OFF,
            idle_ms => Policy { idle_ms: idle_ms.max(IDLE_MS_MIN), ..Policy::step1() },
        }
    }

    pub fn encode(&self) -> [u8; MESSAGE_BYTES] {
        let mut out = [0u8; MESSAGE_BYTES];
        out[..4].copy_from_slice(MAGIC);
        out[4] = VERSION;
        out[5..9].copy_from_slice(&self.idle_ms.to_le_bytes());
        for (n, allowed) in self.allow.iter().enumerate() {
            out[9 + n] = u8::from(*allowed);
        }
        out
    }

    /// A message read back; None if it is not one. A longer message (a
    /// later version with more classes) is read as far as this one
    /// knows; an idle time under IDLE_MS_MIN is raised to it; any byte
    /// but 1 is "not allowed".
    pub fn decode(message: &[u8]) -> Option<Policy> {
        if message.len() < MESSAGE_BYTES || &message[..4] != MAGIC || message[4] < VERSION {
            return None;
        }
        let idle_ms = u32::from_le_bytes([message[5], message[6], message[7], message[8]]).max(IDLE_MS_MIN);
        let mut allow = [false; CLASSES];
        for (n, a) in allow.iter_mut().enumerate() {
            *a = message[9 + n] == 1;
        }
        Some(Policy { idle_ms, allow })
    }

    /// For the log: `unclaimed devices after 2000 ms idle`.
    pub fn describe(&self) -> alloc::string::String {
        const NAMES: [&str; CLASSES] = ["unclaimed devices", "HID", "storage", "serial", "hubs"];
        let names: alloc::vec::Vec<&str> = NAMES.iter().zip(self.allow).filter(|(_, a)| *a).map(|(n, _)| *n).collect();
        if names.is_empty() {
            alloc::string::String::from("no device")
        } else {
            alloc::format!("{} after {} ms idle", names.join(", "), self.idle_ms)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;

    /// The place of `grant NAME` among `program`'s service file's grant
    /// lines - after checking that none before it ends in `if` or
    /// `unless` (servicefile: such a line counts only on some machines,
    /// and would move every handle after it on the others).
    fn grant_place(program: &str, place: usize, name: &str) -> u64 {
        let grants = crate::grant_lines(program, place);
        let position = grants
            .iter()
            .position(|line| line.split_whitespace().nth(1) == Some(name))
            .unwrap_or_else(|| panic!("{program}.service has no grant {name}"));
        for line in &grants[..position] {
            let words: std::vec::Vec<&str> = line.split_whitespace().collect();
            assert!(!words.contains(&"if") && !words.contains(&"unless"), "{program}.service: \"{line}\" counts only on some machines, before grant {name}");
        }
        position as u64
    }

    #[test]
    fn the_service_files_put_the_channels_where_the_programs_read_them() {
        // Each controller's usb, and power's channel to each (K76 step 2:
        // as many as the device table drives).
        let most = crate::Kind::Usb.most();
        assert!(most >= 3, "the table drives more than two controllers");
        for number in 0..most {
            let suffix = if number == 0 { std::string::String::new() } else { std::format!("{}", number + 1) };
            assert_eq!(grant_place("usb", number + 1, &std::format!("usb{suffix}.power.rx")), BUS_HANDLE);
            assert_eq!(grant_place("power", 1, &std::format!("usb{suffix}.power.tx")), power_handle(number));
        }
    }

    #[test]
    fn the_policy_travels_and_is_checked() {
        let p = Policy::step1();
        assert_eq!(p.describe(), "unclaimed devices after 2000 ms idle");
        assert!(!p.allow[HID] && !p.allow[STORAGE] && !p.allow[SERIAL] && !p.allow[HUB], "step 1: no class");
        let bytes = p.encode();
        assert_eq!(&bytes[..9], b"usbp\x01\xd0\x07\x00\x00");
        assert_eq!(Policy::decode(&bytes), Some(p));
        assert_eq!(Policy::OFF.describe(), "no device");
        // Not one: short, another magic, version 0.
        assert_eq!(Policy::decode(&bytes[..MESSAGE_BYTES - 1]), None);
        assert_eq!(Policy::decode(b"usbq\x01\xd0\x07\x00\x00\x01\x00\x00\x00\x00"), None);
        assert_eq!(Policy::decode(b"usbp\x00\xd0\x07\x00\x00\x01\x00\x00\x00\x00"), None);
        // A later version's longer message is read as far as known; a
        // byte other than 1 does not allow; a tiny idle time is raised.
        let later = b"usbp\x02\x0a\x00\x00\x00\x01\x02\x00\xff\x00\x01\x01";
        let q = Policy::decode(later).unwrap();
        assert_eq!(q.idle_ms, IDLE_MS_MIN);
        assert_eq!(q.allow, [true, false, false, false, false]);
    }
}
