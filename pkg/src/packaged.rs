//! A package's programs (J99, j99-system-1): what the shell needs to
//! start a program a package carries, by its name, from `/system/bin`.
//!
//! (`pkg::system` on j99-system-1; named `pkg::packaged` when it met
//! j100-updater-1's `pkg::system`, the system updates, in the night
//! stack stack-night-1: two modules, one name.)
//!
//! The packages service (packagefs, `fileserver::packages`) shows the
//! files of every package in use at `/system`, read-only, only after it
//! checked the package's signature with a key the machine trusts. Each
//! file there has the attribute `taaj:grants`: the SHA-256 the package
//! was signed with for that file (32 bytes), then the package's manifest
//! (K105's text, covered by the same signature). The shell reads the
//! program into a memory object, seals it, hashes it, and gives it its
//! manifest's names only if the hash is that one ([`grants`]) - the
//! bytes that run are the bytes that were signed, as for `/bin`'s
//! programs and `/bin/signed`.
//!
//! What a package's program may be given is cut to [`ALLOWED`]: the
//! names a user's own program may have (`developer::ALLOWED`) and
//! `packages`, its own files. A package is signed by a key an
//! administrator trusts, but it is not the system: nothing that
//! administers (disks, `mnt`, the keyring's or the network's
//! administration, settings, the log-in's doors) is ever given to one
//! by its manifest. A manifest asking for more gives no names at all,
//! and says which it asked for - never a quiet part of what it asked.

use alloc::vec::Vec;

/// Where a package's programs are, from the root: looked in for a bare
/// name after the root and `/bin` (the shell's `program_path`).
pub const BIN: &str = "system/bin";

/// The attribute: a file's signed hash, then its package's manifest
/// (`fileserver::packages::GRANTS`, said again here so the shell need
/// not know the store).
pub const GRANTS: &str = "taaj:grants";

/// The names a package's program may be given, sorted: a user's
/// program's (`developer::ALLOWED`), `packages` - /system, read-only -
/// and `drivers` (ddk-1): the packaged drivers' manager's clients'
/// channel, which opens a packaged driver's requests channel by name and
/// does nothing else (its administration is `drivers.admin`, never a
/// package's).
pub const ALLOWED: [&str; 12] = ["audio", "dev", "drivers", "files", "files.look", "init", "net", "packages", "proc", "tmp", "tmp.look", "windows"];

/// The most names one package's program may ask for.
pub const USES_MAX: usize = crate::developer::USES_MAX;

/// A name a package's program may have, as the static string the shell's
/// grants are made of.
pub fn allowed(name: &str) -> Option<&'static str> {
    ALLOWED.binary_search(&name).ok().map(|at| ALLOWED[at])
}

/// A manifest's names (as `servicefile::manifest` reads them: the
/// program's name for each, and the registry's) checked for a package's
/// program: each side allowed, each given name once, at most USES_MAX.
/// The first refused, if one is.
pub fn uses<'a>(names: &[(&'a str, &'a str)]) -> Result<Vec<(&'static str, &'static str)>, &'a str> {
    let mut out: Vec<(&'static str, &'static str)> = Vec::new();
    for &(given, from) in names {
        let given_ok = allowed(given).ok_or(given)?;
        let from_ok = allowed(from).ok_or(from)?;
        if out.iter().any(|&(was, _)| was == given_ok) || out.len() == USES_MAX {
            return Err(given);
        }
        out.push((given_ok, from_ok));
    }
    Ok(out)
}

/// A GRANTS attribute's value read: the file's signed SHA-256 and its
/// package's manifest. None if it is shorter than a hash, or the
/// manifest is not UTF-8.
pub fn grants(value: &[u8]) -> Option<([u8; 32], &str)> {
    let (hash, manifest) = value.split_at_checked(32)?;
    Some((hash.try_into().ok()?, core::str::from_utf8(manifest).ok()?))
}

/// Whether `path` (from the root, with or without a '/' in front) is a
/// file in /system - one whose names come from its package, never from
/// the shell's own manifests or `/bin/signed`.
pub fn in_system(path: &str) -> bool {
    path.trim_start_matches('/').strip_prefix("system/").is_some_and(|rest| !rest.is_empty())
}

/// The names a package's program is given when a program starts it: each
/// of `uses` - (the name it asks for, the starter's name it is to mean),
/// as `taaj::signed::package` checked them - whose second half is among
/// `has`, the starter's own names. With "imaged" beside "init", if the
/// starter has it, as the shell gives it (K216: who may start programs
/// may ask for their images). Empty: no names, no registry at all. The
/// runtime's `taaj::start` (gaps-1: Files starting a program from
/// /system/bin); libc's `command::granted` is the same rule for
/// posix_spawn.
pub fn granted<'a>(uses: &[(&'a str, &'a str)], has: &[&str]) -> Vec<(&'a str, &'a str)> {
    let mut given: Vec<(&'a str, &'a str)> = uses.iter().copied().filter(|&(_, from)| has.contains(&from)).collect();
    if given.iter().any(|&(name, _)| name == "init") && !given.iter().any(|&(name, _)| name == "imaged") && has.contains(&"imaged") {
        given.push(("imaged", "imaged"));
    }
    given
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_is_sorted_and_a_user_s_and_packages() {
        assert!(ALLOWED.windows(2).all(|pair| pair[0] < pair[1]), "binary_search needs it sorted");
        for name in crate::developer::ALLOWED {
            assert_eq!(allowed(name), Some(name));
        }
        assert_eq!(allowed("packages"), Some("packages"));
        assert_eq!(allowed("drivers"), Some("drivers"));
        assert_eq!(ALLOWED.len(), crate::developer::ALLOWED.len() + 2);
    }

    #[test]
    fn nothing_that_administers() {
        for name in ["mnt", "disk", "disk.look", "keyring.admin", "net.admin", "settings", "files.unlock", "windows.sessions", "keys", "display", "system", "init.power", "registry", "swap", "drivers.admin", ""] {
            assert_eq!(allowed(name), None, "{name}");
            assert_eq!(uses(&[(name, name)]), Err(name));
        }
        // Not by another name either: `uses files from mnt`.
        assert_eq!(uses(&[("files", "mnt")]), Err("mnt"));
        assert_eq!(uses(&[("mnt", "files")]), Err("mnt"));
    }

    #[test]
    fn uses_are_checked() {
        assert_eq!(uses(&[]), Ok(Vec::new()));
        assert_eq!(uses(&[("windows", "windows"), ("files", "files.look")]), Ok(alloc::vec![("windows", "windows"), ("files", "files.look")]));
        // A name given twice: refused, not the second dropped.
        assert_eq!(uses(&[("files", "files"), ("files", "files.look")]), Err("files"));
        // One refused refuses the whole manifest.
        assert_eq!(uses(&[("windows", "windows"), ("keyring.admin", "keyring.admin")]), Err("keyring.admin"));
        // At most USES_MAX.
        let many: Vec<(&str, &str)> = ALLOWED.iter().map(|&n| (n, n)).collect();
        assert!(many.len() <= USES_MAX);
        assert_eq!(uses(&many).map(|u| u.len()), Ok(ALLOWED.len()));
    }

    #[test]
    fn grants_are_a_hash_then_a_manifest() {
        let mut value = [7u8; 32].to_vec();
        assert_eq!(grants(&value), Some(([7; 32], "")));
        value.extend_from_slice(b"uses windows\n");
        assert_eq!(grants(&value), Some(([7; 32], "uses windows\n")));
        assert_eq!(grants(&value[..31]), None, "shorter than a hash");
        assert_eq!(grants(&[]), None);
        value.push(0xFF);
        assert_eq!(grants(&value), None, "not UTF-8");
    }

    #[test]
    fn what_is_in_system() {
        assert!(in_system("system/bin/greet"));
        assert!(in_system("/system/bin/greet"));
        assert!(in_system("system/libexec/x"));
        assert!(!in_system("system"));
        assert!(!in_system("system/"));
        assert!(!in_system("bin/system/greet"));
        assert!(!in_system("systems/bin/greet"));
        assert!(!in_system("home/bob/bin/greet"));
        assert!(!in_system("greet"));
    }

    #[test]
    fn granted_is_the_package_s_names_the_starter_has() {
        let uses = [("windows", "windows"), ("files", "files.look"), ("net", "net")];
        // Files' names (fileman.manifest): no net, no files.look - so
        // `files from files.look` is not given either.
        let files = ["windows", "init", "files", "tmp", "mnt", "dev", "proc", "packages", "imaged"];
        assert_eq!(granted(&uses, &files), alloc::vec![("windows", "windows")]);
        assert_eq!(granted(&uses, &["windows", "files.look", "net"]), uses.to_vec());
        assert_eq!(granted(&uses, &[]), Vec::new());
        assert_eq!(granted(&[], &files), Vec::new());
        // init brings imaged, only if the starter has it, never twice.
        assert_eq!(granted(&[("init", "init")], &["init", "imaged"]), alloc::vec![("init", "init"), ("imaged", "imaged")]);
        assert_eq!(granted(&[("init", "init")], &["init"]), alloc::vec![("init", "init")]);
        assert_eq!(granted(&[("windows", "windows")], &["windows", "imaged"]), alloc::vec![("windows", "windows")]);
    }
}
