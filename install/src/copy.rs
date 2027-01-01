//! What of the running system is not copied to the disk installed
//! (the design's "Not copied", review round 1's S6).
//!
//! An installed machine is a new one: it gets the system - its programs,
//! its libraries, its fonts, its settings of how things look - and none
//! of whoever used the machine it was installed from. Before
//! installer-gui-1 `install` copied every file but `etc/init/enabled`:
//! a live medium's users, with their passwords, became the new machine's;
//! its key ring and host keys, its Wi-Fi passwords and Bluetooth bonds
//! went with them (Bugs, in the journal).
//!
//! `left_out` is the rule, tested here and checked again on the
//! installed disk by installer-gui64-test.

use alloc::string::String;

/// Left out, with everything under it: each a path from the root, a
/// file or a directory.
pub const LEFT_OUT: &[(&str, &str)] = &[
    // The machine shell's history (what was typed on the live system, a
    // secret on a command line too) and the mail account (review round 2,
    // S-g).
    (".sh_history", "the shell's history"),
    ("etc/mail.conf", "the mail account"),
    // Who uses the machine (K108): written new, for the first user.
    ("etc/users", "the user list"),
    ("etc/users.old", "the user list's previous copy"),
    ("etc/users.made", "the mark that the user list was made"),
    ("etc/private", "the list of files only administrators read"),
    ("home", "the users' homes"),
    ("var/session", "who is logged in"),
    // Secrets.
    ("var/keys", "the key rings, the host keys and the kernels' keys"),
    ("etc/ssh/authorized", "the keys that log in over SSH"),
    ("etc/mnt/key", "the key of a volume at /mnt"),
    ("etc/mnt/options", "how /mnt's volume is opened"),
    ("var/wifi", "the Wi-Fi networks and their passwords"),
    ("var/bluetooth", "the Bluetooth bonds"),
    // This machine's state, not the new one's.
    ("var/hibernate", "a hibernation image"),
    ("var/hibernate.used", "a hibernation image's mark"),
    ("var/hibernate.failed", "a failed hibernation's mark"),
    ("var/swap", "the swap file"),
    ("var/log", "the log"),
    ("var/sysupdate", "an update's state"),
    ("tmp", "temporary files"),
    // Services kept on here (sshd-boot-1): the new machine starts with
    // its sshd off until its administrator turns it on.
    ("etc/init/enabled", "the services kept on"),
    ("etc/init/enabled.new", "the services kept on, half written"),
    ("etc/settings.new", "the settings, half written"),
];

/// The settings file: copied, but without the names `settings_copied`
/// leaves out.
pub const SETTINGS: &str = "etc/settings";

/// Whether `path` (from the root, no leading `/`) is left out - it, or a
/// directory it is in, is in LEFT_OUT. What for, if it is.
pub fn left_out(path: &str) -> Option<&'static str> {
    let path = path.trim_start_matches('/');
    LEFT_OUT.iter().find(|(out, _)| path == *out || path.strip_prefix(out).is_some_and(|rest| rest.starts_with('/'))).map(|(_, why)| *why)
}

/// The settings file's text as the installed machine gets it: every
/// line but the guarded names (`servicefile::settings::GUARDED_PREFIXES`:
/// the SSH policy, each user's own settings, swap's budget - an
/// administrator's choices on this machine, not the new one's) and the
/// private ones (`PRIVATE_PREFIXES`: where a user's terminal was). A line
/// that is not a setting is left out too.
pub fn settings_copied(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let Some((name, _)) = servicefile::settings::split(line) else { continue };
        if servicefile::settings::guarded(name) || servicefile::settings::PRIVATE_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_s_files_and_the_machine_s_secrets_are_left_out() {
        for path in [
            "etc/users",
            ".sh_history",
            "/etc/mail.conf",
            "etc/users.old",
            "etc/users.made",
            "etc/private",
            "home",
            "home/ann/notes.txt",
            "/home/ann",
            "var/keys",
            "var/keys/ring",
            "var/keys/users/1000",
            "etc/ssh/authorized/ann",
            "var/wifi/networks",
            "var/bluetooth/bonds",
            "var/log/system.log",
            "var/hibernate",
            "var/swap",
            "var/session",
            "var/sysupdate/plan",
            "etc/mnt/key",
            "etc/init/enabled",
            "etc/settings.new",
            "tmp/x",
        ] {
            assert!(left_out(path).is_some(), "{path} copied");
        }
        // The system itself, and names that only begin the same.
        for path in ["system", "bin/shell", "etc", "etc/settings", "etc/init", "etc/init/sshd.service", "etc/usersx", "homes", "var", "var/keysx", "var/packages", "var/logbook", "boot/kernel.elf", "etc/ssh"] {
            assert_eq!(left_out(path), None, "{path} left out");
        }
        // The list names what the users crate keeps private, and the
        // file init keeps services on in.
        for path in users::PRIVATE {
            assert!(left_out(path).is_some(), "{path}: users::PRIVATE, copied");
        }
        assert!(left_out(servicefile::enabled::FILE).is_some());
        assert!(left_out(users::OLD).is_some() && left_out(users::MADE).is_some());
    }

    #[test]
    fn settings_are_copied_without_an_administrator_s_or_a_user_s_own() {
        let text = "desktop.theme=dark\nssh.admins=yes\nuser.1000.volume=40\nterminal.directory.1=/home/ann/secret\nswap.program-share=50\naudio.volume=70\nnot a setting\n";
        assert_eq!(settings_copied(text), "desktop.theme=dark\naudio.volume=70\n");
        assert_eq!(settings_copied(""), "");
        for prefix in servicefile::settings::GUARDED_PREFIXES {
            let line = alloc::format!("{prefix}x=1\n");
            assert_eq!(settings_copied(&line), "", "{prefix} copied");
        }
    }
}
