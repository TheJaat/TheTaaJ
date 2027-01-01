//! A command's redirections, as the keyboard's shell does them (J82,
//! j82-shell-1): what its standard input, output and error are once all
//! of them are applied, left to right, as POSIX says (2.7).
//!
//! The language (`libc/src/sh.rs`) parses and expands them - here-
//! documents included, their text expanded unless the word was quoted -
//! and hands each command's list over. libc's own sh does them with
//! file descriptors (`dup2`); the keyboard's shell has none of its own
//! to change: each program gets channels, and the shell moves the bytes
//! between a channel and a file. So it needs to know, for each command,
//! where 0, 1 and 2 end up - and that is this, pure, so it is tested on
//! the host.
//!
//! Order matters, as in any shell: `ls 2>&1 > f` sends the errors where
//! the output went before (the screen) and the output to f; `ls > f
//! 2>&1` sends both to f. A copy (`2>&1`, `>&2`) takes what the other
//! descriptor is at that point - so the answer says it in terms of what
//! the command was given (`Target::Output`, `Target::Errors`) or a file.
//!
//! Descriptors 0, 1 and 2 only: a program here is given those three and
//! no others (`3> FILE` has nothing to reach). `N>&-` and `N<> FILE` are
//! refused too. A refused list is said, and the command not run: half a
//! redirection is worse than none.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// One redirection, as the language hands it over (`sh::Redirection`,
/// borrowed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step<'a> {
    /// `N< FILE`.
    In { fd: u32, path: &'a str },
    /// `N<< END`, `N<<- END`: the here-document's text, expanded already.
    Here { fd: u32, text: &'a str },
    /// `N> FILE`, `N>> FILE` (`append`).
    Out { fd: u32, path: &'a str, append: bool },
    /// `N>&M`, `N<&M`: N made a copy of M.
    Copy { fd: u32, to: u32 },
    /// `N>&-`.
    Close { fd: u32 },
    /// `N<> FILE`.
    ReadWrite { fd: u32, path: &'a str },
}

/// Where standard input comes from, if a redirection said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// `< FILE`: the file, by the name given.
    File(String),
    /// `<< END`: this text.
    Text(String),
}

/// Where standard output or standard error ends up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Where the command's output was going anyway: the next command of
    /// a pipeline, the line's file, the screen.
    Output,
    /// Where the command's errors were going anyway: the screen, unless
    /// something around it (`{ ...; } 2> log`) said otherwise.
    Errors,
    /// This file, by the name given: added to, once `files` has made it.
    File(String),
}

/// A command's redirections, applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub input: Option<Input>,
    pub output: Target,
    pub errors: Target,
    /// Every file an output redirection names, in order, and whether it
    /// is added to (`>>`) rather than emptied: each is made or emptied
    /// before the command runs - even one a later redirection replaces
    /// (`> a > b` empties both, as any shell does).
    pub files: Vec<(String, bool)>,
}

/// Applies `steps`, left to right. Why not, if one cannot be done here.
pub fn resolve<'a>(steps: impl IntoIterator<Item = Step<'a>>) -> Result<Resolved, String> {
    let mut resolved = Resolved { input: None, output: Target::Output, errors: Target::Errors, files: Vec::new() };
    for step in steps {
        match step {
            Step::In { fd: 0, path } => resolved.input = Some(Input::File(String::from(path))),
            Step::Here { fd: 0, text } => resolved.input = Some(Input::Text(String::from(text))),
            Step::Out { fd: fd @ (1 | 2), path, append } => {
                resolved.files.push((String::from(path), append));
                *slot(&mut resolved, fd) = Target::File(String::from(path));
            }
            // `>&1`, `2>&2`, `<&0`: nothing changes.
            Step::Copy { fd, to } if fd == to && fd <= 2 => {}
            Step::Copy { fd: fd @ (1 | 2), to: to @ (1 | 2) } => {
                let copied = slot(&mut resolved, to).clone();
                *slot(&mut resolved, fd) = copied;
            }
            other => return Err(refused(other)),
        }
    }
    Ok(resolved)
}

fn slot(resolved: &mut Resolved, fd: u32) -> &mut Target {
    if fd == 1 {
        &mut resolved.output
    } else {
        &mut resolved.errors
    }
}

/// A redirection the keyboard's shell does not do, said - with what it
/// does, and where the rest is.
pub fn refused(step: Step) -> String {
    let what = match step {
        Step::In { fd, .. } => format!("{fd}< FILE"),
        Step::Here { fd, .. } => format!("{fd}<< END"),
        Step::Out { fd, append: false, .. } => format!("{fd}> FILE"),
        Step::Out { fd, append: true, .. } => format!("{fd}>> FILE"),
        Step::Copy { fd, to } => format!("{fd}>&{to}"),
        Step::Close { fd } => format!("{fd}>&-"),
        Step::ReadWrite { fd, .. } => format!("{fd}<> FILE"),
    };
    format!(
        "{what}: not at the keyboard - its programs have standard input, output and error only (<, <<, >, >>, 2>, 2>>, 2>&1, >&2); sh -c '...' has the rest"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn file(name: &str) -> Target {
        Target::File(String::from(name))
    }

    fn of(steps: &[Step]) -> Resolved {
        resolve(steps.iter().copied()).unwrap()
    }

    #[test]
    fn nothing_leaves_everything_where_it_was() {
        assert_eq!(of(&[]), Resolved { input: None, output: Target::Output, errors: Target::Errors, files: vec![] });
    }

    #[test]
    fn errors_to_a_file_and_added_to_one() {
        let r = of(&[Step::Out { fd: 2, path: "err", append: false }]);
        assert_eq!((r.output, r.errors, r.files), (Target::Output, file("err"), vec![(String::from("err"), false)]));
        let r = of(&[Step::Out { fd: 2, path: "log", append: true }]);
        assert_eq!((r.errors, r.files), (file("log"), vec![(String::from("log"), true)]));
    }

    #[test]
    fn order_decides_what_a_copy_takes() {
        // `> f 2>&1`: both to f.
        let r = of(&[Step::Out { fd: 1, path: "f", append: false }, Step::Copy { fd: 2, to: 1 }]);
        assert_eq!((r.output, r.errors), (file("f"), file("f")));
        // `2>&1 > f`: the errors where the output was; the output to f.
        let r = of(&[Step::Copy { fd: 2, to: 1 }, Step::Out { fd: 1, path: "f", append: false }]);
        assert_eq!((r.output, r.errors), (file("f"), Target::Output));
        // `>&2`: the output where the errors go.
        let r = of(&[Step::Copy { fd: 1, to: 2 }]);
        assert_eq!((r.output, r.errors), (Target::Errors, Target::Errors));
        // `2> e >&2`: both to e.
        let r = of(&[Step::Out { fd: 2, path: "e", append: false }, Step::Copy { fd: 1, to: 2 }]);
        assert_eq!((r.output, r.errors), (file("e"), file("e")));
        // `3>&1`-free swap attempt `2>&1 1>&2`: both end where 1 was.
        let r = of(&[Step::Copy { fd: 2, to: 1 }, Step::Copy { fd: 1, to: 2 }]);
        assert_eq!((r.output, r.errors), (Target::Output, Target::Output));
    }

    #[test]
    fn copies_of_themselves_change_nothing() {
        assert_eq!(of(&[Step::Copy { fd: 1, to: 1 }, Step::Copy { fd: 2, to: 2 }, Step::Copy { fd: 0, to: 0 }]), of(&[]));
    }

    #[test]
    fn the_last_input_counts() {
        let r = of(&[Step::In { fd: 0, path: "a" }, Step::Here { fd: 0, text: "hi\n" }]);
        assert_eq!(r.input, Some(Input::Text(String::from("hi\n"))));
        let r = of(&[Step::Here { fd: 0, text: "hi\n" }, Step::In { fd: 0, path: "a" }]);
        assert_eq!(r.input, Some(Input::File(String::from("a"))));
    }

    #[test]
    fn every_file_named_is_made_in_order() {
        let r = of(&[
            Step::Out { fd: 1, path: "a", append: false },
            Step::Out { fd: 2, path: "b", append: true },
            Step::Out { fd: 1, path: "c", append: false },
        ]);
        assert_eq!(r.files, vec![(String::from("a"), false), (String::from("b"), true), (String::from("c"), false)]);
        assert_eq!((r.output, r.errors), (file("c"), file("b")));
    }

    #[test]
    fn other_descriptors_are_refused_by_name() {
        for (step, what) in [
            (Step::Out { fd: 3, path: "x", append: false }, "3> FILE"),
            (Step::In { fd: 3, path: "x" }, "3< FILE"),
            (Step::Here { fd: 4, text: "" }, "4<< END"),
            (Step::Copy { fd: 2, to: 3 }, "2>&3"),
            (Step::Copy { fd: 0, to: 1 }, "0>&1"),
            (Step::Copy { fd: 3, to: 3 }, "3>&3"),
            (Step::Close { fd: 2 }, "2>&-"),
            (Step::ReadWrite { fd: 0, path: "x" }, "0<> FILE"),
            (Step::Out { fd: 0, path: "x", append: true }, "0>> FILE"),
        ] {
            let why = resolve([step]).unwrap_err();
            assert!(why.starts_with(&format!("{what}: not at the keyboard")), "{why}");
        }
    }
}
