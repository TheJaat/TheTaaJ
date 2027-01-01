//! When a program colours what it prints (K268, colour-auto-1): GNU's
//! `--color[=WHEN]`, and the informal NO_COLOR rule (no-color.org).
//!
//! `ls --color` (shell-5) coloured always, because a program could not yet
//! tell a screen from a file or a pipe. It can now
//! (`taaj::output_is_screen`), so `--color=auto` colours only on the
//! screen. `ls | grep x`, or `ls > list`, gets plain names: escape
//! sequences in a file are noise, and a pipeline must not depend on who
//! reads it.
//!
//! Pure logic, so the host tests check every case. The program passes in
//! the screen check and its environment.

use alloc::string::String;

/// When to colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Never,
    Always,
    /// Only when the output is the screen, and the environment does not
    /// say no (`wanted`).
    Auto,
}

/// What `--color` or `--color=WHEN` asks for, with GNU's spellings. None:
/// not a colour option, or a WHEN not known. The caller tells those apart
/// by the `--color` prefix, and refuses an unknown WHEN rather than take it
/// for a path.
///
/// `--color` alone is Always, as in GNU's ls and as shell-5's `ls
/// --color` already behaved, so a `/.shrc` that uses it keeps working.
pub fn when_of(option: &str) -> Option<When> {
    match option.strip_prefix("--color")? {
        "" => Some(When::Always),
        "=always" | "=yes" | "=force" => Some(When::Always),
        "=never" | "=no" | "=none" => Some(When::Never),
        "=auto" | "=tty" | "=if-tty" => Some(When::Auto),
        _ => None,
    }
}

/// Whether to colour.
/// - Always and Never are what they say. Asking on the command line beats
///   the environment, as no-color.org's rule allows.
/// - Auto colours only on the screen, and not when `NO_COLOR` is set to
///   anything but the empty string, nor when `TERM` is `dumb` (a terminal
///   that reads no escape sequences).
///
/// A missing TERM is not taken as dumb. The shell keeps its own TERM
/// unexported (shell-env-1), so a program started from it sees none, on
/// `term`'s grid as on a serial console. Someone on a serial console that
/// shows escapes as text says `export TERM=dumb`, or `NO_COLOR=1`.
pub fn wanted(when: When, screen: bool, environment: &[String]) -> bool {
    let value = |name: &str| {
        environment.iter().rev().find_map(|word| word.strip_prefix(name).and_then(|rest| rest.strip_prefix('=')))
    };
    match when {
        When::Never => false,
        When::Always => true,
        When::Auto => screen && value("NO_COLOR").is_none_or(str::is_empty) && value("TERM") != Some("dumb"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn env(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| String::from(*w)).collect()
    }

    #[test]
    fn the_options_are_read_as_gnus() {
        assert_eq!(when_of("--color"), Some(When::Always), "alone: always, as shell-5's ls --color did");
        for (option, when) in [
            ("--color=always", When::Always),
            ("--color=yes", When::Always),
            ("--color=force", When::Always),
            ("--color=never", When::Never),
            ("--color=no", When::Never),
            ("--color=none", When::Never),
            ("--color=auto", When::Auto),
            ("--color=tty", When::Auto),
            ("--color=if-tty", When::Auto),
        ] {
            assert_eq!(when_of(option), Some(when), "{option}");
        }
        for not in ["--color=", "--color=pink", "--colour", "--colorx", "-l", "color", "--color=AUTO", ""] {
            assert_eq!(when_of(not), None, "{not:?}");
        }
    }

    #[test]
    fn auto_colours_only_the_screen_and_only_when_nothing_says_no() {
        let none = env(&[]);
        assert!(wanted(When::Auto, true, &none), "the screen, nothing said");
        assert!(!wanted(When::Auto, false, &none), "a file or a pipe");
        assert!(!wanted(When::Auto, true, &env(&["NO_COLOR=1"])), "NO_COLOR set");
        assert!(wanted(When::Auto, true, &env(&["NO_COLOR="])), "NO_COLOR empty is not set");
        assert!(!wanted(When::Auto, true, &env(&["TERM=dumb"])), "a dumb terminal");
        assert!(wanted(When::Auto, true, &env(&["TERM=xterm-256color", "HOME=/"])), "a terminal that reads them");
        assert!(wanted(When::Auto, true, &env(&["NO_COLORS=1", "XTERM=dumb"])), "only the exact names count");
        assert!(wanted(When::Auto, true, &env(&["TERM=dumb", "TERM=xterm"])), "the last of a name wins");
    }

    #[test]
    fn asking_beats_the_environment() {
        let no = env(&["NO_COLOR=1", "TERM=dumb"]);
        assert!(wanted(When::Always, false, &no), "always, even into a file");
        assert!(!wanted(When::Never, true, &env(&[])), "never, even on the screen");
    }
}
