//! The services kept on at boot though their file says `start
//! when-asked` (sshd-boot-1): `/etc/init/enabled`, one name a line.
//!
//! A `start when-asked` service - the machine's sshd, which lets people
//! in from the network - is never started at boot unless an
//! administrator turned it on: `service enable NAME`, which init
//! answers on "init.services" by writing this file, and `service
//! disable NAME`, which takes the name out. init reads it once at each
//! start and starts each when-asked service named in it.
//!
//! Why a file that init writes, and not a setting in settingsd (K150):
//! a setting can be changed by anyone given "settings.change" - the
//! terminal and the display services too, which hold it for a zoom and
//! a screen-off time and read untrusted input all day. One of them
//! broken could then turn sshd on for every later boot. /etc is the
//! root `files`' only: whoever holds those can already rewrite the user
//! list and every key list, so keeping this here gives no one a power
//! they did not have. And the command needs `init.services`, which the
//! shell gives the `service` program only, and only in an
//! administrator's session.
//!
//! The file is read untrusted all the same: a line that is no valid
//! name is passed over, and init acts only on names of `start
//! when-asked` services; anything else listed changes nothing.

use alloc::string::String;
use alloc::vec::Vec;

/// Where it is kept, from the root of the system's files.
pub const FILE: &str = "etc/init/enabled";
/// Its directory, made when init first writes it.
pub const DIRECTORY: &str = "etc/init";
/// Where init writes it first, then renames it over FILE: written whole
/// or not at all, as settingsd's (term-13).
pub const NEW_FILE: &str = "etc/init/enabled.new";
/// The longest file read: far more than every service's name. A longer
/// one is not read - nothing in it started, and said.
pub const SIZE_MAX: usize = 2048;
/// The longest name.
pub const NAME_MAX: usize = 32;

/// What init writes at the top of the file, for whoever reads it.
pub const HEADER: &str = "# Services started at every boot though their file says `start when-asked`\n# (sshd-boot-1): one name a line. Written by init on `service enable NAME`\n# and `service disable NAME`, which only an administrator can ask.\n";

/// A service's name: letters, digits, '.', '-' and '_', 1 to NAME_MAX.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// The names the file lists, in order: each line trimmed, blank lines
/// and `#` comments passed over, and lines that are no valid name.
pub fn names(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#') && valid_name(line))
}

/// Whether the file lists `name`.
pub fn lists(text: &str, name: &str) -> bool {
    names(text).any(|listed| listed == name)
}

/// The file with `name` turned on or off: every other line kept as it
/// was (an administrator's comments, other names), `name` added at the
/// end if turned on and not there, every line of it taken out if turned
/// off. The header is put first if the file has no comment at its top.
/// None if `name` is no valid name.
pub fn with(text: &str, name: &str, on: bool) -> Option<String> {
    if !valid_name(name) {
        return None;
    }
    let mut out = String::new();
    if !text.trim_start().starts_with('#') {
        out.push_str(HEADER);
    }
    let mut there = false;
    for line in text.lines() {
        if line.trim() == name {
            if !on || there {
                continue;
            }
            there = true;
        }
        out.push_str(line);
        out.push('\n');
    }
    if on && !there {
        out.push_str(name);
        out.push('\n');
    }
    Some(out)
}

/// The names listed, as one line for a log: `sshd, foo`, or `none`.
pub fn summary(text: &str) -> String {
    let listed: Vec<&str> = names(text).collect();
    if listed.is_empty() {
        String::from("none")
    } else {
        listed.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read_from_lines_and_the_rest_passed_over() {
        let text = "# a comment\n\nsshd\n  spaced  \nnot a name\nbad/slash\n#sshd2\nx\n";
        let listed: Vec<&str> = names(text).collect();
        assert_eq!(listed, ["sshd", "spaced", "x"]);
        assert!(lists(text, "sshd"));
        assert!(!lists(text, "sshd2"), "a commented-out name is not on");
        assert!(!lists(text, "not"), "a line with a space is no name");
        assert!(!lists("", "sshd"));
    }

    #[test]
    fn hostile_text_lists_nothing_it_should_not() {
        // Long names, control characters, names with NUL, a line of
        // only spaces: none listed.
        let long = "a".repeat(NAME_MAX + 1);
        let text = alloc::format!("{long}\nss\u{0}hd\nss\thd\n   \n\u{7f}\n");
        assert_eq!(names(&text).count(), 0);
        assert!(valid_name(&"a".repeat(NAME_MAX)));
        assert!(!valid_name(""));
    }

    #[test]
    fn turned_on_once_and_kept_with_the_header() {
        let on = with("", "sshd", true).unwrap();
        assert!(on.starts_with(HEADER));
        assert!(lists(&on, "sshd"));
        // Again: not listed twice, and the header not added again.
        let again = with(&on, "sshd", true).unwrap();
        assert_eq!(again, on);
        assert_eq!(names(&again).filter(|&n| n == "sshd").count(), 1);
    }

    #[test]
    fn turned_off_takes_every_line_of_it_and_keeps_the_rest() {
        let text = "# mine\nsshd\nother\n  sshd \nsshd\n";
        let off = with(text, "sshd", false).unwrap();
        assert_eq!(off, "# mine\nother\n");
        assert!(!lists(&off, "sshd"));
        assert!(lists(&off, "other"));
        // Off when it was never on: the file as it was.
        assert_eq!(with("# mine\nother\n", "sshd", false).unwrap(), "# mine\nother\n");
    }

    #[test]
    fn turned_on_where_it_was_listed_twice_keeps_one() {
        let on = with("# h\nsshd\nsshd\n", "sshd", true).unwrap();
        assert_eq!(on, "# h\nsshd\n");
    }

    #[test]
    fn an_invalid_name_is_not_written() {
        assert_eq!(with("", "a b", true), None);
        assert_eq!(with("", "x\nsshd", true), None);
        assert_eq!(with("", "", false), None);
    }

    #[test]
    fn a_file_without_a_last_line_break_gets_one() {
        let on = with("# h\nother", "sshd", true).unwrap();
        assert_eq!(on, "# h\nother\nsshd\n");
    }

    #[test]
    fn the_summary_names_them_or_says_none() {
        assert_eq!(summary(""), "none");
        assert_eq!(summary(HEADER), "none");
        assert_eq!(summary("sshd\nfoo\n"), "sshd, foo");
    }
}
