//! Where a command - a name with no '/' - is found, and what a
//! package's program started from C is given (J99, j99-system-2). No
//! system in it: tested on the host alone (`rustc --test
//! libc/src/command.rs`, in `make libc-test`); spawn.rs asks it.
//!
//! **The order is the shell's.** With no PATH (TheTaaJ sets none) a
//! command is looked for in the root, then /bin, then /system/bin: the
//! shell's `lineedit::complete::COMMAND_DIRECTORIES`, which spawn.rs
//! hands to `search_path` - one list for the shell, posix_spawnp, the
//! exec family, system() and libc's sh, so that a name typed at the
//! keyboard and the same name started by a C program are the same file.
//! /system/bin is last: a package can add a command, never take one the
//! system has (a package's `ls` is passed over for /bin's).
//!
//! **A package's program is given its package's names, cut to its
//! starter's** (`granted`): before j99-system-2 a C program's child got
//! every name its starter had, whatever the file. A program in /system
//! is checked by `taaj::signed::package` (the bytes its package signed,
//! a manifest asking only for what a package's program may have) and
//! then gets what that manifest asks for that its starter has itself -
//! nothing can be handed on that the giver does not hold. One that does
//! not check gets no names (`granted` of nothing).

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Whether `name` is a command, to be looked for in the search path:
/// not empty, not "." or ".." (`..` must not become `/bin/..`, as the
/// shell's `command_file` says), and with no '/' - which makes it a path
/// from here.
pub fn searched(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/')
}

/// The directories a command is looked for in, in order: PATH's, split
/// at ':' (an empty one is the current directory, as POSIX says), or,
/// with no PATH, `directories` - the shell's list, each from the root
/// ("" the root itself).
pub fn search_path(path: Option<&str>, directories: &[&str]) -> Vec<String> {
    match path {
        Some(path) => path.split(':').map(String::from).collect(),
        None => directories.iter().map(|directory| format!("/{directory}")).collect(),
    }
}

/// The paths `name` is looked for at, one per directory, in order, not
/// yet resolved: an empty directory gives the bare name (from the
/// current directory), any other the directory, its '/'s at the end
/// taken off, then '/' and the name ("/" gives "/name").
pub fn candidates(name: &str, directories: &[String]) -> Vec<String> {
    directories
        .iter()
        .map(|directory| match directory.as_str() {
            "" => String::from(name),
            directory => format!("{}/{name}", directory.trim_end_matches('/')),
        })
        .collect()
}

/// The first of `candidates` that `is_file` says is a file, asked in
/// order and no more once one is: its place in the list. None if none.
pub fn first_file(candidates: &[String], mut is_file: impl FnMut(&str) -> bool) -> Option<usize> {
    candidates.iter().position(|candidate| is_file(candidate))
}

/// The names a package's program is given when this program starts it:
/// each of `uses` - (the name it asks for, the name here it is to mean),
/// as `taaj::signed::package` checked them - whose second half is among
/// `has`, this program's own names. With "imaged" beside "init", if this
/// program has it, as the shell gives it (K216: who may start programs
/// may ask for their images). Empty: no names, no registry at all.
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

    /// The shell's list, as lineedit says it - read from its source, so
    /// a change there that this file's tests do not expect fails here.
    fn shell_directories() -> Vec<&'static str> {
        let source = include_str!("../../lineedit/src/complete.rs");
        let line = source.lines().find(|line| line.starts_with("pub const COMMAND_DIRECTORIES")).expect("lineedit has COMMAND_DIRECTORIES");
        let list = line.split_once('=').unwrap().1;
        list.split('"').skip(1).step_by(2).collect()
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| String::from(*s)).collect()
    }

    #[test]
    fn with_no_path_the_shell_s_order_root_bin_system_bin() {
        let shell = shell_directories();
        assert_eq!(shell, ["", "bin", "system/bin"]);
        assert_eq!(search_path(None, &shell), ["/", "/bin", "/system/bin"]);
    }

    #[test]
    fn a_path_is_split_at_colons_an_empty_part_is_here() {
        assert_eq!(search_path(Some("/usr/bin::/bin"), &["", "bin"]), ["/usr/bin", "", "/bin"]);
        assert_eq!(search_path(Some(""), &["", "bin"]), [""]);
    }

    #[test]
    fn candidates_one_per_directory_in_order() {
        let path = search_path(None, &shell_directories());
        assert_eq!(candidates("pcat", &path), ["/pcat", "/bin/pcat", "/system/bin/pcat"]);
        assert_eq!(candidates("x", &strings(&["", "/usr//", "lib"])), ["x", "/usr/x", "lib/x"]);
    }

    #[test]
    fn the_first_file_wins_and_no_more_are_asked() {
        let path = search_path(None, &shell_directories());
        let disk = ["/bin/ls", "/system/bin/ls", "/system/bin/greet", "/clang"];
        let found = |name: &str| {
            let list = candidates(name, &path);
            first_file(&list, |p| disk.contains(&p)).map(|at| list[at].clone())
        };
        // The system's /bin before a package's: a package cannot take ls.
        assert_eq!(found("ls").as_deref(), Some("/bin/ls"));
        assert_eq!(found("greet").as_deref(), Some("/system/bin/greet"));
        assert_eq!(found("clang").as_deref(), Some("/clang"));
        assert_eq!(found("absent"), None);
        let mut asked = Vec::new();
        let list = candidates("ls", &path);
        first_file(&list, |p| {
            asked.push(String::from(p));
            p == "/bin/ls"
        });
        assert_eq!(asked, ["/ls", "/bin/ls"]);
    }

    #[test]
    fn dots_empty_and_paths_are_not_commands() {
        for name in ["", ".", "..", "./x", "/bin/ls", "a/b"] {
            assert!(!searched(name), "{name:?}");
        }
        for name in ["ls", "pcat", ".hidden", "..x", "a.b"] {
            assert!(searched(name), "{name:?}");
        }
    }

    #[test]
    fn a_package_s_program_gets_only_what_its_starter_has() {
        let uses = [("files", "files.look"), ("packages", "packages"), ("swap", "swap")];
        // sh's names (its manifest): files, not files.look; no swap here.
        let has = ["files", "files.look", "init", "imaged", "packages", "tmp"];
        assert_eq!(granted(&uses, &has), [("files", "files.look"), ("packages", "packages")]);
        // Without files.look, never the files that can change instead.
        assert_eq!(granted(&uses, &["files", "packages"]), [("packages", "packages")]);
        assert!(granted(&uses, &[]).is_empty());
        // Nothing asked for, nothing given, whatever the starter has.
        assert!(granted(&[], &has).is_empty());
        // The second half - the starter's name - is what is looked for,
        // never the first: "tmp" asked as files.look is not given tmp.
        assert_eq!(granted(&[("tmp", "files.look")], &["tmp"]), []);
    }

    #[test]
    fn imaged_goes_with_init_if_the_starter_has_it() {
        let uses = [("init", "init"), ("files", "files")];
        assert_eq!(granted(&uses, &["init", "imaged", "files"]), [("init", "init"), ("files", "files"), ("imaged", "imaged")]);
        assert_eq!(granted(&uses, &["init", "files"]), [("init", "init"), ("files", "files")]);
        // Not without init given.
        assert_eq!(granted(&[("files", "files")], &["init", "imaged", "files"]), [("files", "files")]);
        // Not twice.
        assert_eq!(granted(&[("init", "init"), ("imaged", "imaged")], &["init", "imaged"]), [("init", "init"), ("imaged", "imaged")]);
    }
}
