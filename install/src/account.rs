//! The first user (K108: the first is an administrator; K109: on an
//! encrypted disk their password unlocks it): the name's and the
//! password's checks, the strength shown as the password is typed, and
//! the files that make them the installed machine's user.
//!
//! A password is bytes here, never a `String`: it comes from the
//! toolkit's secret field (widgets-1), which hands it out only to be
//! read in place, and it is never copied but into Argon2id.
//!
//! Only printable ASCII (space to `~`): the first log-in reads keys in
//! the US layout (the design's "What is not there to set"), and the
//! window types the password in the US layout too (review round 1, B3),
//! so what is typed here is what the log-in will read.

use alloc::string::String;
use alloc::vec::Vec;

/// The fewest characters a password has, and the most.
pub const PASSWORD_MIN: usize = 8;
pub const PASSWORD_MAX: usize = 256;

/// Why a name is not a user's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    TooLong,
    /// Not a lower-case letter or `_` first.
    First,
    /// A character but a-z, 0-9, `_` and `-`.
    Character,
}

impl NameProblem {
    pub fn text(self) -> &'static str {
        match self {
            NameProblem::Empty => "Type a name for the first user.",
            NameProblem::TooLong => "A name has at most 32 characters.",
            NameProblem::First => "A name begins with a lower-case letter (a to z) or _.",
            NameProblem::Character => "A name has only a to z, 0 to 9, _ and -.",
        }
    }
}

/// The name's check: users::valid_name, with what is wrong.
pub fn check_name(name: &str) -> Result<(), NameProblem> {
    if users::valid_name(name) {
        return Ok(());
    }
    let first = name.bytes().next();
    Err(if first.is_none() {
        NameProblem::Empty
    } else if name.len() > users::NAME_MAX {
        NameProblem::TooLong
    } else if !matches!(first, Some(b'a'..=b'z' | b'_')) {
        NameProblem::First
    } else {
        NameProblem::Character
    })
}

/// Why a password is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordProblem {
    TooShort,
    TooLong,
    /// A character that is not printable ASCII.
    NotPlain,
    /// It has the name in it.
    HasName,
    /// The two typed differ.
    Differ,
}

impl PasswordProblem {
    pub fn text(self) -> &'static str {
        match self {
            PasswordProblem::TooShort => "A password has at least 8 characters.",
            PasswordProblem::TooLong => "A password has at most 256 characters.",
            PasswordProblem::NotPlain => "Only the characters of a US keyboard: letters a to z, A to Z, digits, space and punctuation.",
            PasswordProblem::HasName => "The password must not contain the name.",
            PasswordProblem::Differ => "The two passwords are not the same.",
        }
    }
}

/// How hard a password is to guess, as shown while it is typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    Weak,
    Fair,
    Strong,
}

impl Strength {
    pub fn text(self) -> &'static str {
        match self {
            Strength::Weak => "weak",
            Strength::Fair => "fair",
            Strength::Strong => "strong",
        }
    }
}

/// Passwords people choose first, and the keyboard's rows: weak at any
/// length they are typed at (a password that has one in it is weak).
const COMMON: &[&str] = &[
    "password", "passw0rd", "12345678", "123456789", "1234567890", "87654321", "qwertyui", "qwertyuiop", "asdfghjk", "zxcvbnm", "iloveyou", "letmein1", "welcome1", "admin123", "abcdefgh", "11111111",
    "00000000", "sunshine", "princess", "football", "baseball", "dragon12", "monkey12", "trustno1", "thetaaj", "taaj1234", "changeme",
];

/// The password's strength: weak if it is common, a keyboard row, one
/// character again and again, or counts up or down; else by its length
/// and the kinds of character in it (lower, upper, digits, the rest).
pub fn strength(password: &[u8]) -> Strength {
    // Compared in place, case ignored: no copy of the password is made
    // that would have to be wiped (review round 2, S-e).
    let has = |word: &str| password.windows(word.len()).any(|w| w.eq_ignore_ascii_case(word.as_bytes()));
    let steps = password.windows(2).filter(|w| w[1].wrapping_sub(w[0]) == 1 || w[0].wrapping_sub(w[1]) == 1).count();
    let distinct = {
        let mut seen = [false; 256];
        password.iter().filter(|&&b| !core::mem::replace(&mut seen[usize::from(b)], true)).count()
    };
    if password.len() < PASSWORD_MIN || COMMON.iter().any(|word| has(word)) || distinct <= 2 || steps + 1 >= password.len() {
        return Strength::Weak;
    }
    let kinds = [password.iter().any(u8::is_ascii_lowercase), password.iter().any(u8::is_ascii_uppercase), password.iter().any(u8::is_ascii_digit), password.iter().any(|b| !b.is_ascii_alphanumeric())]
        .iter()
        .filter(|&&k| k)
        .count();
    match (password.len(), kinds) {
        (16.., _) | (12.., 3..) => Strength::Strong,
        (12.., _) | (_, 3..) => Strength::Fair,
        _ => Strength::Weak,
    }
}

/// The password's checks, as Next asks them: the two typed the same,
/// 8 to 256 printable ASCII characters, without the name (in any
/// case). Its strength if it passes: a weak one is allowed - the person
/// was shown so - but never an empty or short one.
pub fn check_password(name: &str, password: &[u8], again: &[u8]) -> Result<Strength, PasswordProblem> {
    if password.len() < PASSWORD_MIN {
        return Err(PasswordProblem::TooShort);
    }
    if password.len() > PASSWORD_MAX {
        return Err(PasswordProblem::TooLong);
    }
    if !password.iter().all(|b| (0x20..0x7F).contains(b)) {
        return Err(PasswordProblem::NotPlain);
    }
    if !name.is_empty() && password.windows(name.len()).any(|w| w.eq_ignore_ascii_case(name.as_bytes())) {
        return Err(PasswordProblem::HasName);
    }
    if !crypto::ct::equal(password, again) {
        return Err(PasswordProblem::Differ);
    }
    Ok(strength(password))
}

/// The rehearsal (review round 1, B3): the password typed once more,
/// after the encryption step, as the first log-in will read it. Compared
/// in constant time.
pub fn rehearsed(password: &[u8], typed: &[u8]) -> bool {
    password.len() == typed.len() && crypto::ct::equal(password, typed)
}

/// The first user's files in the new volume, as `useradd` writes a first
/// user (login.rs): the private list, the user list with them as user
/// FIRST_NUMBER, an administrator, and the mark that the list was made.
/// In the order the engine writes them; `hash` made by the caller
/// (Argon2id, `users::Hash::try_new`, before anything is written). The
/// private list is the running system's (`live`, "" if it has none) with
/// `users::PRIVATE` added: what its administrator made private stays so
/// (code review of step 2).
pub fn user_files(name: &str, hash: users::Hash, live: &str) -> Result<[(&'static str, String); 3], users::AddError> {
    let mut list = Vec::new();
    if !users::valid_name(name) {
        return Err(users::AddError::BadName);
    }
    list.push(users::User { name: String::from(name), number: users::FIRST_NUMBER, admin: true, hash });
    Ok([
        (PRIVATE_FILE, users::private_list(live)),
        (users::USERS, users::format(&list)),
        (users::MADE, String::from(MADE_TEXT)),
    ])
}

/// The list of paths only administrators read (`users::private_list`).
pub const PRIVATE_FILE: &str = "etc/private";

/// `/etc/users.made`'s text, as useradd writes it.
pub const MADE_TEXT: &str = "users were made: a lost or damaged /etc/users never starts without a log-in\n";

/// The first user's home: `home/NAME`, theirs alone (owner and group
/// their number, mode 0700). `home` itself stays root's, 0755 (R6).
pub const HOME_MODE: u16 = 0o700;
pub const HOMES_MODE: u16 = 0o755;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_the_users_crate_s_with_what_is_wrong() {
        assert_eq!(check_name("ada"), Ok(()));
        assert_eq!(check_name("_x-1"), Ok(()));
        assert_eq!(check_name(""), Err(NameProblem::Empty));
        assert_eq!(check_name("Ada"), Err(NameProblem::First));
        assert_eq!(check_name("1ada"), Err(NameProblem::First));
        assert_eq!(check_name("ada lovelace"), Err(NameProblem::Character));
        assert_eq!(check_name("adá"), Err(NameProblem::Character));
        assert_eq!(check_name(&"a".repeat(33)), Err(NameProblem::TooLong));
        assert_eq!(check_name(&"a".repeat(32)), Ok(()));
    }

    #[test]
    fn passwords_are_checked_and_weak_ones_said() {
        let ok = |p: &str| check_password("ada", p.as_bytes(), p.as_bytes());
        assert_eq!(ok("short"), Err(PasswordProblem::TooShort));
        assert_eq!(ok(""), Err(PasswordProblem::TooShort));
        assert_eq!(ok(&"x".repeat(257)), Err(PasswordProblem::TooLong));
        assert_eq!(ok("pässwort1"), Err(PasswordProblem::NotPlain));
        assert_eq!(ok("tab\there!"), Err(PasswordProblem::NotPlain));
        assert_eq!(ok("my-ADA-pass"), Err(PasswordProblem::HasName));
        assert_eq!(check_password("ada", b"correct horse", b"correct horsf"), Err(PasswordProblem::Differ));
        assert_eq!(check_password("ada", b"correct horse", b"correct hors"), Err(PasswordProblem::Differ));
        assert_eq!(ok("password1"), Ok(Strength::Weak));
        assert_eq!(ok("abcdefghij"), Ok(Strength::Weak));
        assert_eq!(ok("zzzzzzzzzz"), Ok(Strength::Weak));
        assert_eq!(ok("hjkmnbvc"), Ok(Strength::Weak));
        assert_eq!(ok("Tulip7grove"), Ok(Strength::Fair));
        assert_eq!(ok("Tulip7grove!Rain"), Ok(Strength::Strong));
        assert_eq!(ok("correct horse battery"), Ok(Strength::Strong));
        assert_eq!(ok(&"x".repeat(256)), Ok(Strength::Weak));
    }

    #[test]
    fn any_typing_gives_an_answer_never_a_panic_and_nothing_unplain_passes() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..50_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let length = (seed % 300) as usize;
            let password: Vec<u8> = (0..length).map(|n| (seed.rotate_left(n as u32 % 64) as u8).wrapping_add(n as u8)).collect();
            let name = ["ada", "", "a", "zz"][(seed >> 60) as usize % 4];
            let again = if seed & 1 == 0 { password.clone() } else { password.iter().rev().copied().collect() };
            if let Ok(strength) = check_password(name, &password, &again) {
                assert!((PASSWORD_MIN..=PASSWORD_MAX).contains(&password.len()));
                assert!(password.iter().all(|b| (0x20..0x7F).contains(b)), "a password the log-in could not type");
                assert_eq!(password, again);
                assert_eq!(strength, super::strength(&password));
            }
            let _ = check_name(core::str::from_utf8(&password).unwrap_or("x"));
        }
    }

    #[test]
    fn the_rehearsal_needs_the_same_password() {
        assert!(rehearsed(b"Tulip7grove", b"Tulip7grove"));
        for wrong in [&b"tulip7grove"[..], b"Tulip7grove ", b"Tulip7grov", b""] {
            assert!(!rehearsed(b"Tulip7grove", wrong));
        }
    }

    #[test]
    fn the_first_user_is_an_administrator_the_log_in_reads() {
        let hash = users::Hash::try_new(b"Tulip7grove", [3; users::SALT], users::Params { passes: 1, memory: 64, lanes: 1 }).unwrap();
        let [(private, private_text), (list, list_text), (made, _)] = user_files("ada", hash.clone(), "srv/secret\n").unwrap();
        assert_eq!((private, list, made), ("etc/private", users::USERS, users::MADE));
        for path in users::PRIVATE {
            assert!(private_text.lines().any(|line| line == path), "{path}");
        }
        assert!(private_text.lines().any(|line| line == "srv/secret"), "the running system's own private paths are kept");
        let read = users::parse(&list_text).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!((read[0].name.as_str(), read[0].number, read[0].admin), ("ada", users::FIRST_NUMBER, true));
        assert!(read[0].hash.check(b"Tulip7grove") && !read[0].hash.check(b"tulip7grove"));
        assert!(matches!(users::start(&users::Read::Text(list_text.clone()), &users::Read::Missing, true), users::Start::Login { from_old: false, .. }));
        assert!(user_files("Ada", hash, "").is_err());
    }
}
