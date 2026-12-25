//! Programs a user builds (K106's rest, docs/design/developer-programs.md):
//! a user's own list of their programs, signed with a developer key an
//! administrator trusts for that user alone.
//!
//! ```text
//!   TheTaaJ user programs 1 USER       the first line: what it is, whose
//!   program NAME SIZE SHA256 USES      for each program in ~/bin, sorted
//!                                      by name, each once
//!   signature block                    context "TheTaaJ user programs 1"
//! ```
//!
//! USES is the program's names, as its manifest's lines say them: `-`
//! for none, else `GIVEN` or `GIVEN=FROM`, comma-separated, each GIVEN
//! once - `files=files.look` is `uses files from files.look`. Both sides
//! must be in [`GRANTABLE`]: a user's program never asks for a name that
//! administers, whatever its list says. What it is given is cut to its
//! user's set: [`ALLOWED`], unless an administrator wrote another in
//! `/packages/developers/USER.names` ([`names`], [`cut`]; from
//! [`GRANTABLE`] too, so never a name that administers).
//!
//! The list is `~/bin/signed`, made by `devsign`. It is checked against
//! the key in `/packages/developers/USER.pub` alone - never the keys in
//! `/packages/trusted`, and a developer key is never one of those: a
//! system list (`/bin/signed`, programs::CONTEXT) and a user's list have
//! different contexts, so neither can be taken for the other, and the
//! user's name in the first line keeps bob's list from passing as ann's.

use alloc::string::String;
use alloc::vec::Vec;

use crypto::Suite;

use crate::programs::{self, Program, Refusal, Verdict};
use crate::signature::{self, Policy, PublicKey, Signer};

/// What the list's signature signs.
pub const CONTEXT: &str = "TheTaaJ user programs 1";
/// The list's place, from the user's home.
pub const LIST: &str = "bin/signed";
/// Where an administrator puts the keys they trust, one per user:
/// `USER.pub`, from the disk's root.
pub const DEVELOPERS: &str = "packages/developers";
/// The longest user name taken.
pub const USER_MAX: usize = 32;
/// The most names one program may ask for.
pub const USES_MAX: usize = 16;

/// The names a user's program may be given when an administrator has
/// written no set for its user (`USER.names`), sorted: the files (to change
/// or only to read), /tmp, /dev, /proc, starting programs, windows, the
/// network and sound. Nothing that administers - no `mnt`, disks,
/// `packages`, `keyring.admin`, `net.admin`, settings - and the shell
/// cuts this again to what the user's session has.
pub const ALLOWED: [&str; 10] = ["audio", "dev", "files", "files.look", "init", "net", "proc", "tmp", "tmp.look", "windows"];

/// The names an administrator may add for one developer's programs
/// (`packages/developers/USER.names`), which none has by default: the
/// session's own key ring (devsign's `keyring`, never `keyring.admin`),
/// Bluetooth as a user's (never `bluetooth.admin`), settings read (never
/// `settings.change` or `settings.admin`). Nothing that administers.
pub const EXTRA: [&str; 3] = ["bluetooth", "keyring", "settings"];

/// Every name a user's list may say, sorted: [`ALLOWED`] and [`EXTRA`].
/// What a program is given of them is cut to its user's set
/// ([`names`], else [`ALLOWED`]) and then to the session's.
pub const GRANTABLE: [&str; 13] = ["audio", "bluetooth", "dev", "files", "files.look", "init", "keyring", "net", "proc", "settings", "tmp", "tmp.look", "windows"];

/// An administrator's set for one developer, from the disk's root:
/// `packages/developers/USER.names`.
pub const NAMES_SUFFIX: &str = ".names";
/// The longest set file taken.
pub const NAMES_MAX: usize = 1024;

/// A user's name as a list may have it: the users crate's rule
/// (`users::valid_name`, which `useradd` keeps), written again here so
/// that pkg needs no other crate: 1 to 32 bytes, a lower-case letter or
/// `_` first, then those, digits and `-`.
pub fn valid_user(user: &str) -> bool {
    let mut bytes = user.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z' | b'_')) && user.len() <= USER_MAX && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

/// A name a user's program may have: the allowed one, as the static
/// string the shell's grants are made of.
pub fn allowed(name: &str) -> Option<&'static str> {
    ALLOWED.binary_search(&name).ok().map(|at| ALLOWED[at])
}

/// A name a user's list may say: one of [`GRANTABLE`], as its static
/// string.
pub fn grantable(name: &str) -> Option<&'static str> {
    GRANTABLE.binary_search(&name).ok().map(|at| GRANTABLE[at])
}

/// An administrator's set for one developer (`USER.names`) read: a name
/// a line, each one of [`GRANTABLE`], each once; blank lines and lines
/// starting '#' are not names. Strict: a set with a name not known, or
/// one twice, is refused whole, saying the name - a set half taken is
/// not what the administrator wrote. An empty set is a set: that
/// developer's programs get no names.
pub fn names(bytes: &[u8]) -> Result<Vec<&'static str>, String> {
    if bytes.len() > NAMES_MAX {
        return Err(String::from("larger than a set of names may be"));
    }
    let text = core::str::from_utf8(bytes).map_err(|_| String::from("not text"))?;
    let mut set: Vec<&'static str> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let name = grantable(line).ok_or_else(|| alloc::format!("\"{line}\" is no name a user's program may be given"))?;
        if set.contains(&name) {
            return Err(alloc::format!("\"{line}\" twice"));
        }
        set.push(name);
    }
    set.sort_unstable();
    Ok(set)
}

/// A program's names cut to `set` (its user's): each kept whose second
/// half - the name the session holds, `files.look` in `files=files.look`
/// - is in the set. The names cut, by that half, second.
pub fn cut(uses: &[(&'static str, &'static str)], set: &[&'static str]) -> (Vec<(&'static str, &'static str)>, Vec<&'static str>) {
    let (kept, dropped): (Vec<_>, Vec<_>) = uses.iter().partition(|(_, from)| set.contains(from));
    (kept, dropped.into_iter().map(|(_, from)| from).collect())
}

/// A program in a user's list, with its names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserProgram {
    pub program: Program,
    /// (its name for it, the name given), each from [`GRANTABLE`].
    pub uses: Vec<(&'static str, &'static str)>,
}

/// A user's list, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserPrograms {
    pub user: String,
    /// Sorted by name, each name once.
    pub programs: Vec<UserProgram>,
}

/// A manifest's names checked for a user's program: each side one a
/// user's list may say ([`GRANTABLE`]: [`ALLOWED`], or [`EXTRA`] for an
/// administrator to give),
/// each given name once, at most USES_MAX. The first refused, as a
/// word to say, if one is.
pub fn uses<'a>(names: &[(&'a str, &'a str)]) -> Result<Vec<(&'static str, &'static str)>, &'a str> {
    let mut out: Vec<(&'static str, &'static str)> = Vec::new();
    for &(given, from) in names {
        let given_ok = grantable(given).ok_or(given)?;
        let from_ok = grantable(from).ok_or(from)?;
        if out.iter().any(|&(was, _)| was == given_ok) || out.len() == USES_MAX {
            return Err(given);
        }
        out.push((given_ok, from_ok));
    }
    Ok(out)
}

fn uses_text(uses: &[(&str, &str)]) -> String {
    if uses.is_empty() {
        return String::from("-");
    }
    let words: Vec<String> = uses.iter().map(|&(given, from)| if given == from { String::from(given) } else { alloc::format!("{given}={from}") }).collect();
    words.join(",")
}

fn parse_uses(text: &str) -> Result<Vec<(&'static str, &'static str)>, Refusal> {
    if text == "-" {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for word in text.split(',') {
        let (given, from) = word.split_once('=').unwrap_or((word, word));
        if from.contains('=') {
            return Err(Refusal::Format("a program's names this format does not have"));
        }
        names.push((given, from));
    }
    let parsed = uses(&names).map_err(|_| Refusal::Format("a program's name a user's program may not have, or one twice"))?;
    // Read back as it would be written: one spelling per list.
    if uses_text(&parsed) != text {
        return Err(Refusal::Format("a program's names this format does not have"));
    }
    Ok(parsed)
}

impl UserPrograms {
    /// `user`'s list of `programs`, sorted; None if the user's name or a
    /// program's is not allowed, a program is there twice, or there are
    /// too many.
    pub fn new(user: &str, mut programs: Vec<UserProgram>) -> Option<UserPrograms> {
        programs.sort_by(|a, b| a.program.name.cmp(&b.program.name));
        let names_ok = programs.iter().all(|p| programs::valid_name(&p.program.name) && uses(&p.uses).is_ok());
        let once = programs.windows(2).all(|pair| pair[0].program.name != pair[1].program.name);
        (valid_user(user) && names_ok && once && programs.len() <= programs::PROGRAMS_MAX).then(|| UserPrograms { user: String::from(user), programs })
    }

    /// Its text, as the list holds it before its signature.
    pub fn text(&self) -> String {
        let mut text = alloc::format!("{CONTEXT} {}\n", self.user);
        for p in &self.programs {
            let sha: String = p.program.sha256.iter().map(|b| alloc::format!("{b:02x}")).collect();
            text.push_str(&alloc::format!("program {} {} {} {}\n", p.program.name, p.program.size, sha, uses_text(&p.uses)));
        }
        text
    }

    /// The list's text read strictly: whose it is, sorted, each name once.
    pub fn parse(text: &str) -> Result<UserPrograms, Refusal> {
        let body = text.strip_suffix('\n').ok_or(Refusal::Format("its last line is not ended"))?;
        let mut lines = body.split('\n');
        let user = lines
            .next()
            .and_then(|first| first.strip_prefix(CONTEXT))
            .and_then(|rest| rest.strip_prefix(' '))
            .filter(|user| valid_user(user))
            .ok_or(Refusal::Format("its first line is not \"TheTaaJ user programs 1 USER\""))?;
        let mut programs: Vec<UserProgram> = Vec::new();
        for line in lines {
            let words: Vec<&str> = line.split(' ').collect();
            let ["program", name, size, sha256, uses] = words[..] else {
                return Err(Refusal::Format("a line this format does not have"));
            };
            if programs.len() == programs::PROGRAMS_MAX {
                return Err(Refusal::TooBig);
            }
            // The program's part read as a system list's line is.
            let one = programs::Programs::parse(&alloc::format!("{}\nprogram {name} {size} {sha256}\n", programs::MAGIC))?;
            let program = one.programs.into_iter().next().ok_or(Refusal::Format("a line this format does not have"))?;
            if programs.last().is_some_and(|last| last.program.name >= program.name) {
                return Err(Refusal::Format("programs not sorted by name, or one twice"));
            }
            programs.push(UserProgram { program, uses: parse_uses(uses)? });
        }
        Ok(UserPrograms { user: String::from(user), programs })
    }

    /// The program of this name, if the list names it.
    pub fn find(&self, name: &str) -> Option<&UserProgram> {
        self.programs.binary_search_by(|p| p.program.name.as_str().cmp(name)).ok().map(|at| &self.programs[at])
    }

    /// Whether the size is the list's, asked before the file is hashed.
    pub fn size_ok(&self, name: &str, size: u64) -> Verdict {
        match self.find(name) {
            None => Verdict::NotListed,
            Some(p) if p.program.size != size => Verdict::OtherSize,
            Some(_) => Verdict::Signed,
        }
    }

    /// What the list says of the program `name`, `size` bytes long, its
    /// SHA-256 `digest`: signed, with its names, or why not.
    pub fn check(&self, name: &str, size: u64, digest: &[u8; 32]) -> Result<&[(&'static str, &'static str)], Verdict> {
        match self.size_ok(name, size) {
            Verdict::Signed => match self.find(name) {
                Some(p) if p.program.sha256 == *digest => Ok(&p.uses),
                _ => Err(Verdict::Changed),
            },
            verdict => Err(verdict),
        }
    }
}

/// `user`'s list in `bytes` checked: the signature first, by `key` (the
/// one trusted for this user, and no other), then the text, which must
/// be this user's.
pub fn open<S: Suite>(bytes: &[u8], user: &str, key: &PublicKey, policy: Policy) -> Result<UserPrograms, Refusal> {
    if bytes.len() > programs::LIST_MAX {
        return Err(Refusal::TooBig);
    }
    let (text, _) = signature::verify::<S>(CONTEXT, bytes, core::slice::from_ref(key), policy).map_err(Refusal::Signature)?;
    let text = core::str::from_utf8(text).map_err(|_| Refusal::Format("not text"))?;
    let list = UserPrograms::parse(text)?;
    if list.user != user {
        return Err(Refusal::Format("another user's list"));
    }
    Ok(list)
}

/// The list's bytes, signed by `key` (tests and host tools; on TheTaaJ
/// `devsign` signs through the key ring, with [`digest`]).
pub fn build<S: Suite>(list: &UserPrograms, key: &Signer, random: &[u8; 32]) -> Vec<u8> {
    let mut bytes = list.text().into_bytes();
    let block = signature::sign::<S>(CONTEXT, &bytes, key, random);
    bytes.extend_from_slice(&block);
    bytes
}

/// The SHA-256 the key ring signs for this list (keyd's SignBlock with
/// [`CONTEXT`]): the block it answers goes after [`UserPrograms::text`].
pub fn digest<S: Suite>(list: &UserPrograms) -> [u8; 32] {
    S::sha256(list.text().as_bytes())
}

#[cfg(test)]
mod tests;
