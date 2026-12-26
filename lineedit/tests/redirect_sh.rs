//! j82-shell-1: lines as typed at the keyboard, parsed and expanded by
//! sh-1 (TheJat-WSL's `libc/src/sh.rs`, read here as it is, unchanged),
//! their redirections then applied by `lineedit::redirect` - as the
//! keyboard's shell does (shell.rs's `step` and `commands`, the same
//! mapping). So what is checked is the whole way from the typed text to
//! where a program's input, output and errors go: `2>`, `2>>`, `2>&1`,
//! `>&2` and their order, here-documents expanded or not, `<<-`.

#[path = "../../libc/src/sh.rs"]
#[allow(dead_code, unused_imports, unused_mut, unused_variables)]
mod sh;

use lineedit::redirect::{resolve, Input, Resolved, Step, Target};

/// shell.rs's `step`, the same code.
fn step(redirection: &sh::Redirection) -> Step<'_> {
    match redirection {
        sh::Redirection::In { fd, path } => Step::In { fd: *fd, path },
        sh::Redirection::Out { fd, path, append } => Step::Out { fd: *fd, path, append: *append },
        sh::Redirection::Copy { fd, to } => Step::Copy { fd: *fd, to: *to },
        sh::Redirection::Close { fd } => Step::Close { fd: *fd },
        sh::Redirection::ReadWrite { fd, path } => Step::ReadWrite { fd: *fd, path },
        sh::Redirection::Here { fd, text } => Step::Here { fd: *fd, text },
    }
}

/// A system that runs nothing: it keeps what the language hands over -
/// a program's redirections (`pipeline`), a builtin's (`redirect`).
#[derive(Default)]
struct Kept {
    handed: Vec<Vec<sh::Redirection>>,
    printed: String,
}

impl sh::System for Kept {
    type Saved = ();
    fn pipeline(&mut self, commands: &[sh::Command]) -> i32 {
        self.handed.extend(commands.iter().map(|command| command.redirections.clone()));
        0
    }
    fn capture(&mut self, _command: &sh::Command) -> (String, i32) {
        (String::new(), 0)
    }
    fn glob(&mut self, _pattern: &str) -> Vec<String> {
        Vec::new()
    }
    fn chdir(&mut self, _path: &str) -> Result<(), String> {
        Ok(())
    }
    fn cwd(&mut self) -> String {
        String::from("/")
    }
    fn kind(&mut self, _path: &str) -> Option<sh::Kind> {
        None
    }
    fn write(&mut self, fd: u32, text: &str) {
        self.printed.push_str(&format!("{fd}:{text}"));
    }
    fn read_line(&mut self) -> Option<String> {
        None
    }
    fn redirect(&mut self, redirections: &[sh::Redirection], _save: bool) -> Result<(), String> {
        self.handed.push(redirections.to_vec());
        Ok(())
    }
    fn restore(&mut self, _saved: ()) {}
    fn pid(&self) -> i32 {
        1
    }
}

/// What the line's first command (with redirections) comes to.
fn typed(script: &str) -> Result<Resolved, String> {
    let mut shell = sh::Shell::new(Kept::default(), &[], String::from("sh"), Vec::new());
    shell.run(script);
    let kept = &shell.system;
    let handed = kept.handed.first().unwrap_or_else(|| panic!("nothing handed over for {script:?}: {}", kept.printed));
    resolve(handed.iter().map(step))
}

fn file(name: &str) -> Target {
    Target::File(String::from(name))
}

#[test]
fn errors_to_a_file_and_added_to_one() {
    let r = typed("prog 2> err").unwrap();
    assert_eq!((r.output, r.errors, r.files), (Target::Output, file("err"), vec![(String::from("err"), false)]));
    let r = typed("prog 2>>log").unwrap();
    assert_eq!((r.errors, r.files), (file("log"), vec![(String::from("log"), true)]));
}

#[test]
fn the_order_of_a_copy_counts() {
    let r = typed("prog > f 2>&1").unwrap();
    assert_eq!((r.output, r.errors), (file("f"), file("f")));
    let r = typed("prog 2>&1 > f").unwrap();
    assert_eq!((r.output, r.errors), (file("f"), Target::Output));
    let r = typed("prog >&2").unwrap();
    assert_eq!((r.output, r.errors), (Target::Errors, Target::Errors));
    let r = typed("prog 1>&2 2>e").unwrap();
    assert_eq!((r.output, r.errors), (Target::Errors, file("e")));
}

#[test]
fn a_builtin_s_redirections_are_the_same() {
    // `echo` is the language's: its redirections come through `redirect`.
    let r = typed("echo oops >&2").unwrap();
    assert_eq!((r.output, r.errors), (Target::Errors, Target::Errors));
    let r = typed("cd /nowhere 2>/dev/null").unwrap();
    assert_eq!(r.errors, file("/dev/null"));
}

#[test]
fn file_names_are_expanded() {
    let r = typed("NAME=log; prog 2> $NAME.txt").unwrap();
    assert_eq!(r.errors, file("log.txt"));
}

#[test]
fn here_documents_are_expanded_unless_the_word_is_quoted() {
    let r = typed("X=hi\nprog <<END\nsay $X $((1+2))\nEND\n").unwrap();
    assert_eq!(r.input, Some(Input::Text(String::from("say hi 3\n"))));
    let r = typed("X=hi\nprog <<'END'\nsay $X\nEND\n").unwrap();
    assert_eq!(r.input, Some(Input::Text(String::from("say $X\n"))));
    let r = typed("X=hi\nprog <<\"END\"\nsay $X\nEND\n").unwrap();
    assert_eq!(r.input, Some(Input::Text(String::from("say $X\n"))));
}

#[test]
fn a_dash_takes_the_tabs_off() {
    let r = typed("prog <<-END\n\tone\n\t\ttwo\n\tEND\n").unwrap();
    assert_eq!(r.input, Some(Input::Text(String::from("one\ntwo\n"))));
}

#[test]
fn a_here_document_with_errors_to_a_file() {
    let r = typed("prog <<END 2>&1 >out\nline\nEND\n").unwrap();
    assert_eq!(r.input, Some(Input::Text(String::from("line\n"))));
    assert_eq!((r.output, r.errors), (file("out"), Target::Output));
}

#[test]
fn what_the_keyboard_cannot_do_is_refused_by_name() {
    assert!(typed("prog 2>&-").unwrap_err().starts_with("2>&-: not at the keyboard"));
    assert!(typed("prog 3> f").unwrap_err().starts_with("3> FILE: not at the keyboard"));
    assert!(typed("prog 2>&3").unwrap_err().starts_with("2>&3: not at the keyboard"));
    assert!(typed("prog <> f").unwrap_err().starts_with("0<> FILE: not at the keyboard"));
}
