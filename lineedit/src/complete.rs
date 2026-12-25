//! Completion of more than names (K267): what Tab offers after a
//! program's name - its options, its subcommands, the kind of thing its
//! arguments are - from a short description of the program, and
//! variables after a `$`.
//!
//! **The description** is a small text, one rule a line ('#' starts a
//! comment):
//!
//! ```text
//! -l            what the option does (shown in Tab's list, shell-9)
//! --color
//! 1 list status stop start restart
//! 2 services
//! * files
//! add 1 files   (shell-9: after the subcommand `add`, its first argument)
//! add -f        force
//! ```
//!
//! - a line starting with `-` is an **option**, offered when the word
//!   being completed starts with `-`;
//! - `N WORDS...` says what the Nth argument (from 1; options are not
//!   counted) is: one of the **kinds** `files`, `dirs`, `commands`,
//!   `services`, `variables`, `none` - or, if it is anything else, the
//!   words themselves;
//! - `* ...` says it for every argument no `N` line names;
//! - `WORD RULE` (shell-9) is a rule for a **subcommand**: when the first
//!   argument is `WORD`, RULE (an option, `N ...` or `* ...`) says what
//!   comes after it, counted from the subcommand (`pkg add FILE`: `add 1
//!   files`). A subcommand's options are offered with the program's. One
//!   level only: `git remote add` is described as `remote 1 add ...`.
//!
//! The text after an option is its **description**, shown beside it when
//! Tab lists options (shell-9), as fish and zsh do. A word gets one by a
//! line of its own, `WORD :: what it does` (shell-13: `add :: install
//! package files`). `packages` is the kind for the packages installed
//! (shell-13, `pkg remove`); `users` for the users' names (`userdel`,
//! `passwd`) - offered only where the shell can read the user list, an
//! administrator's: a user is not shown the others' names (K108).
//!
//! An argument nothing says anything about is a file, as before K267.
//!
//! **Where descriptions come from** (the shell's `Sources::spec`): the
//! file `/etc/complete/NAME` if there is one - for programs ported or
//! written later, and for the user's own - else `BUILT_IN`, the ones of
//! TheTaaJ's own programs and the shell's commands. Chosen over asking
//! each program (`PROGRAM --complete`): no program is started at a Tab
//! (a start is tens of milliseconds, and a program that does not know
//! the convention might do something else with the option), and a
//! program that cannot be changed can still be described.

use alloc::string::String;
use alloc::vec::Vec;

/// What an argument is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Files and directories (a directory's name with '/' after it).
    Files,
    /// Directories only.
    Dirs,
    /// Programs and the shell's commands, as at a line's start.
    Commands,
    /// The registry's services (what `services` lists).
    Services,
    /// The packages installed (shell-13: `pkg`'s list, `/packages/active`).
    Packages,
    /// The shell's variables' names.
    Variables,
    /// The users' names (K267's last part): where the shell may read the
    /// user list - an administrator's - and nothing elsewhere.
    Users,
    /// Nothing is offered.
    Nothing,
    /// These words.
    Words(Vec<String>),
}

/// A program's description, read (`Spec::parse`).
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Spec {
    /// Its options, as written (`-l`, `--color`).
    pub options: Vec<String>,
    /// What an option does, for those whose line says (shell-9).
    pub notes: Vec<(String, String)>,
    /// What argument N is (from 1), and what any other is.
    positions: Vec<(usize, Kind)>,
    rest: Option<Kind>,
    /// Subcommands' own rules (shell-9): each subcommand's word and what
    /// comes after it.
    subs: Vec<(String, Spec)>,
}

/// The most subcommands a description has: more is not a description.
pub const SUBS_MAX: usize = 64;

/// The most lines of a description read: more is not a description.
pub const SPEC_LINES_MAX: usize = 256;

impl Spec {
    /// A description's text read; a line it cannot read is passed over
    /// (a description is help, not a program: one bad line must not
    /// take the rest away).
    pub fn parse(text: &str) -> Spec {
        let mut spec = Spec::default();
        for line in text.lines().take(SPEC_LINES_MAX) {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some(first) = line.split_whitespace().next() else { continue };
            // A subcommand's rule (shell-9): a plain word, then a rule.
            let rule = |w: &str| w == "*" || w.parse::<usize>().is_ok() || (w.starts_with('-') && w.len() > 1);
            if !rule(first) {
                let after = line[first.len()..].trim_start();
                // A word's note (shell-13): `WORD :: what it does`, shown
                // beside it when Tab lists the words it is among.
                if let Some(note) = after.strip_prefix("::") {
                    let note = note.trim();
                    if !note.is_empty() && spec.notes.len() < SPEC_LINES_MAX {
                        spec.notes.retain(|(w, _)| w != first);
                        spec.notes.push((String::from(first), String::from(note)));
                    }
                    continue;
                }
                if after.split_whitespace().next().is_some_and(rule) {
                    let at = match spec.subs.iter().position(|(word, _)| word == first) {
                        Some(at) => at,
                        None if spec.subs.len() < SUBS_MAX => {
                            spec.subs.push((String::from(first), Spec::default()));
                            spec.subs.len() - 1
                        }
                        None => continue,
                    };
                    spec.subs[at].1.rule(after);
                }
                continue;
            }
            spec.rule(line);
        }
        spec
    }

    /// One rule (a line, its comment taken off), read into this spec: an
    /// option and what it does, or what an argument is. A line it cannot
    /// read says nothing.
    fn rule(&mut self, line: &str) {
        let mut words = line.split_whitespace();
        let Some(first) = words.next() else { return };
        if first.starts_with('-') && first.len() > 1 {
            if !self.options.iter().any(|o| o == first) {
                self.options.push(String::from(first));
            }
            let note = line[first.len()..].trim();
            if !note.is_empty() {
                self.notes.retain(|(o, _)| o != first);
                self.notes.push((String::from(first), String::from(note)));
            }
            return;
        }
        let rest: Vec<&str> = words.collect();
        if rest.is_empty() {
            return;
        }
        let kind = match rest.as_slice() {
            ["files"] => Kind::Files,
            ["dirs"] => Kind::Dirs,
            ["commands"] => Kind::Commands,
            ["services"] => Kind::Services,
            ["packages"] => Kind::Packages,
            ["variables"] => Kind::Variables,
            ["users"] => Kind::Users,
            ["none"] => Kind::Nothing,
            words => Kind::Words(words.iter().map(|w| String::from(*w)).collect()),
        };
        match first {
            "*" => self.rest = Some(kind),
            n => {
                if let Ok(n) = n.parse::<usize>() {
                    if n > 0 {
                        self.positions.retain(|(m, _)| *m != n);
                        self.positions.push((n, kind));
                    }
                }
            }
        }
    }

    /// The rules after subcommand `word` (shell-9), if it has any.
    pub fn sub(&self, word: &str) -> Option<&Spec> {
        self.subs.iter().find(|(w, _)| w == word).map(|(_, spec)| spec)
    }

    /// What option `option` does, if its line says.
    pub fn note(&self, option: &str) -> Option<&str> {
        self.notes.iter().find(|(o, _)| o == option).map(|(_, note)| note.as_str())
    }

    /// What argument `n` (from 1) is.
    pub fn argument(&self, n: usize) -> Kind {
        self.positions.iter().find(|(m, _)| *m == n).map(|(_, kind)| kind.clone()).or_else(|| self.rest.clone()).unwrap_or(Kind::Files)
    }
}

/// The descriptions TheTaaJ carries for its own programs and the shell's
/// commands: `/etc/complete/NAME` takes a name's place here.
pub const BUILT_IN: &[(&str, &str)] = &[
    ("service", "1 list status stop start restart\n2 services\n"),
    ("services", "* none\n"),
    ("ls", "-l  long: size and kind of each\n--color  colour by kind\n--color=auto  colour on the screen only\n--color=never  no colour\n* files\n"),
    ("cd", "1 dirs\n* none\n"),
    ("mkdir", "* dirs\n"),
    ("rm", "-r  directories and all in them\n-f  no error for a file not there\n* files\n"),
    ("cp", "-r  directories and all in them\n* files\n"),
    ("mv", "* files\n"),
    ("ln", "-s  a symbolic link\n* files\n"),
    ("wc", "-l  lines\n-w  words\n-c  bytes\n* files\n"),
    ("pkg", "1 list add remove\nlist :: the packages installed, and their versions\nadd :: install package files (.tpk)\nremove :: take installed packages away\nlist * none\nadd * files\nremove * packages\n"),
    ("display", "1 stall deaf bench keys layout accel contrast zoom reader crash\n2 on off terminal wm\n* none\n"),
    ("stty", "1 size raw\n* none\n"),
    ("help", "1 commands\n* none\n"),
    ("which", "* commands\n"),
    ("type", "* commands\n"),
    ("command", "-v  where it is found\n-V  what it is, in words\n1 commands\n* files\n"),
    ("time", "1 commands\n* files\n"),
    ("unset", "-v  variables\n-f  functions\n* variables\n"),
    ("export", "-p  list them\n* variables\n"),
    ("readonly", "-p  list them\n* variables\n"),
    ("set", "-o  an option on, by name\n+o  an option off, by name\n-e  end at a failing command\n-u  an unset variable is an error\n-x  show each command run\n1 errexit nounset pipefail xtrace\n* none\n"),
    ("trap", "-p  list them\n2 EXIT INT TERM HUP QUIT\n* none\n"),
    ("kill", "-l  the names of the signals\n-s  the signal, by name\n1 none\n* none\n"),
    ("terminal", "* none\n"),
    ("edit", "* files\n"),
    ("view", "* files\n"),
    ("fileman", "1 dirs\n* none\n"),
    ("setting", "1 list get set watch\n* none\n"),
    // The user list (K108), an administrator's commands.
    ("useradd", "--admin  an administrator\n* none\n"),
    ("userdel", "1 users\n* none\n"),
    ("passwd", "1 users\n* none\n"),
    ("users", "* none\n"),
    // Users' SSH keys (K185, logind-1): `sshkey add|list|remove NAME`.
    ("sshkey", "1 add list remove\n2 users\n* none\n"),
    // The system's own tools (k267-tools-1): each option as its
    // program's header says, checked against what its parser takes.
    ("top", "-n  how many times, then end\n-d  seconds between looks\n* none\n"),
    ("log", "-n  the last N lines\n-a  all of it, the oldest first\n-l  only this level and worse: info warn error crit\n-s  only what one writer wrote (kernel: the kernel's)\n-b  only since the system last started\n* none\n"),
    ("trace", "-s  seconds to watch\n-e  the last N events\n-c  and the round trips by channel_call\n* none\n"),
    ("profile", "-s  seconds to watch, the 15 busiest places\n-n  how many of the busiest\n* none\n"),
    ("ping", "* none\n"),
    ("record", "1 files\n* none\n"),
    ("debug", "1 commands\n* files\n"),
];

/// The directories the commands known are listed from (shell-13, 15),
/// in the order a bare name is looked for in them (`command_file`): the
/// root (where LLVM's tools go), /bin, and /system/bin - the programs of
/// the packages in use (J99, j99-system-1) - each watched while the
/// colours are on, so a program put in one turns its name green.
///
/// /system/bin is last: the system's own programs come first, so a
/// package cannot take `ls` or `pkg` from the system by carrying a
/// program of that name - it can only add names the system has not.
pub const COMMAND_DIRECTORIES: [&str; 3] = ["", "bin", "system/bin"];

/// What `command_file` is told of a path.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Found {
    /// No such name (or it could not be asked).
    Nothing,
    /// A file.
    File,
    /// Something else: a directory, a link.
    Other,
}

/// The file a bare command name means, from the root without the '/' in
/// front: the first of COMMAND_DIRECTORIES that has it - in the root
/// anything of that name (as the shell always took it), in the others
/// only a file. If none has it, the root's name, for the message. `look`
/// is asked for each place in order, and no more once one has it.
///
/// "." and ".." (and "") are never looked for in a directory: `..` must
/// not become `/bin/..`.
pub fn command_file(name: &str, mut look: impl FnMut(&str) -> Found) -> String {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return String::from(name);
    }
    for directory in COMMAND_DIRECTORIES {
        let path = if directory.is_empty() { String::from(name) } else { alloc::format!("{directory}/{name}") };
        match look(&path) {
            Found::File => return path,
            Found::Other if directory.is_empty() => return path,
            Found::Other | Found::Nothing => {}
        }
    }
    String::from(name)
}

/// What a watch on one of COMMAND_DIRECTORIES heard (shell-15).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Heard<'a> {
    /// A name made, removed, or renamed from one name to another.
    Names(&'a str, Option<&'a str>),
    /// A file's bytes or time changed: its name did not.
    Changed,
    /// Events were lost: anything may have changed.
    Overflowed,
}

/// Whether what was heard may change the commands known (shell-15): a
/// name came or went that is not hidden (a dot first, as the listing
/// leaves out), or events were lost. A file's bytes changing never - the
/// shell writes `.sh_history` in the root at each line, and that must not
/// list the root again each time.
pub fn changes_commands(heard: Heard) -> bool {
    let shown = |name: &str| !name.is_empty() && !name.starts_with('.');
    match heard {
        Heard::Names(name, to) => shown(name) || to.is_some_and(shown),
        Heard::Changed => false,
        Heard::Overflowed => true,
    }
}

/// The description `BUILT_IN` has for `program`.
pub fn built_in(program: &str) -> Option<Spec> {
    BUILT_IN.iter().find(|(name, _)| *name == program).map(|(_, text)| Spec::parse(text))
}

/// What is being completed, from the line up to the cursor.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Context {
    /// A command's name: the first word of a command.
    Command,
    /// A variable's name, after `$` (or `${`).
    Variable,
    /// One of `program`'s words after its name: an option if the word
    /// starts with '-', else argument number `position` (from 1, the
    /// options before it not counted). `first`: the first argument, when
    /// this is a later one - a subcommand, perhaps (shell-9).
    Argument { program: String, position: usize, first: Option<String> },
    /// A redirection's file, after `<` or `>`: whatever the program.
    File,
}

/// Whether `c` ends a command (and so starts the next one's name).
fn ends_command(c: char) -> bool {
    matches!(c, ';' | '|' | '&' | '(')
}

/// `before` as `context` reads it (shell-11): quotes and escapes taken
/// out, and what they kept from the language - blanks, operators, `=`,
/// `<`, `>`, and `$` inside '...' - made a plain letter, so that `cd 'my
/// d` is one argument and `'a;b'` ends no command. A `$` in "..." is
/// still a variable's.
fn unquoted(before: &str) -> String {
    let mut out = String::new();
    let mut open: Option<char> = None;
    let mut escaped = false;
    for c in before.chars() {
        let kept = if escaped {
            escaped = false;
            true
        } else {
            match (open, c) {
                (None, '\\') | (Some('"'), '\\') => {
                    escaped = true;
                    continue;
                }
                (None, '\'' | '"') => {
                    open = Some(c);
                    continue;
                }
                (Some(q), c) if c == q => {
                    open = None;
                    continue;
                }
                (None, _) => false,
                (Some(q), c) => !(q == '"' && c == '$'),
            }
        };
        let acts = c.is_whitespace() || ends_command(c) || matches!(c, '<' | '>' | '=' | '$' | ')');
        out.push(if kept && acts { 'x' } else { c });
    }
    out
}

/// The context of the word that ends at the end of `before` - the line
/// up to the cursor. Quotes are not looked at, as `Editor::word` does
/// not (a word with a quote in it is completed as typed).
pub fn context(before: &str) -> Context {
    let before = &unquoted(before);
    // The current command: after the last character that ends one.
    let command = before.rsplit(ends_command).next().unwrap_or("");
    let word_start = command.rfind(|c: char| c == ' ' || c == '\t' || c == '<' || c == '>').map_or(0, |at| at + 1);
    let word = &command[word_start..];
    if word.starts_with('$') {
        return Context::Variable;
    }
    if command[..word_start].trim_end().ends_with(['<', '>']) {
        return Context::File;
    }
    let mut words = command[..word_start].split_whitespace().filter(|w| !w.contains('=') || w.starts_with('-'));
    // Assignments before the name (`A=1 ls`) are not the name.
    let Some(program) = words.next() else { return Context::Command };
    // Options are not counted, nor redirections and their files.
    let mut position = 1;
    let mut file_next = false;
    let mut first = None;
    for w in words {
        let redirection = w.contains(['<', '>']) && w.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&').starts_with(['<', '>']);
        if core::mem::take(&mut file_next) || w.starts_with('-') {
            continue;
        }
        if redirection {
            // `<` alone: its file is the next word; `<file`: this one.
            file_next = w.trim_end_matches(['<', '>', '&']).chars().all(|c| c.is_ascii_digit());
            continue;
        }
        if position == 1 {
            first = Some(String::from(w));
        }
        position += 1;
    }
    Context::Argument { program: String::from(program), position, first }
}

/// Where the words come from: the shell (its files, services, commands,
/// variables and descriptions), or a test's lists.
pub trait Sources {
    /// What a word could be, as names were completed before K267: files
    /// and directories (`dirs` only directories), each starting with
    /// `word`.
    fn files(&mut self, word: &str, dirs: bool) -> Vec<String>;
    /// The commands starting with `word`.
    fn commands(&mut self, word: &str) -> Vec<String>;
    /// The registry's services' names.
    fn services(&mut self) -> Vec<String>;
    /// The variables' names (without the `$`).
    fn variables(&mut self) -> Vec<String>;
    /// `program`'s description: its file's, else `built_in`'s.
    fn spec(&mut self, program: &str) -> Option<Spec>;
    /// The packages installed (shell-13). None by default: a source that
    /// cannot know them offers nothing.
    fn packages(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// The users' names. None by default: a source that may not read
    /// the user list - a user's own shell - offers nothing (K108).
    fn users(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// What Tab could put in place of `word`, the word the cursor ends, in
/// `context`: each starting with `word`, sorted, once each.
pub fn candidates(context: &Context, word: &str, sources: &mut impl Sources) -> Vec<String> {
    candidates_noted(context, word, sources).0
}

/// `candidates`, and what each option among them does where its
/// description says (shell-9): for Tab's list.
pub fn candidates_noted(context: &Context, word: &str, sources: &mut impl Sources) -> (Vec<String>, Vec<(String, String)>) {
    let mut notes = Vec::new();
    let mut words: Vec<String> = match context {
        Context::Command => sources.commands(word),
        Context::File => sources.files(word, false),
        Context::Variable => {
            let braced = word.starts_with("${");
            let prefix = if braced { "${" } else { "$" };
            sources.variables().into_iter().map(|name| if braced { alloc::format!("{prefix}{name}}}") } else { alloc::format!("{prefix}{name}") }).collect()
        }
        Context::Argument { program, position, first } => {
            let spec = sources.spec(program).unwrap_or_default();
            // After a subcommand (shell-9): its rules, counted from it,
            // and its options as well as the program's.
            let sub = first.as_deref().and_then(|first| spec.sub(first));
            let (rules, position) = match sub {
                Some(sub) => (sub, position - 1),
                None => (&spec, *position),
            };
            let options: Vec<&Spec> = sub.into_iter().chain(core::iter::once(&spec)).collect();
            if word.starts_with('-') && options.iter().any(|s| !s.options.is_empty()) {
                let mut all = Vec::new();
                for s in &options {
                    all.extend(s.options.iter().cloned());
                    for (option, note) in &s.notes {
                        if option.starts_with(word) && !notes.iter().any(|(o, _): &(String, String)| o == option) {
                            notes.push((option.clone(), note.clone()));
                        }
                    }
                }
                all
            } else {
                let words = match rules.argument(position) {
                    Kind::Files => sources.files(word, false),
                    Kind::Dirs => sources.files(word, true),
                    Kind::Commands => sources.commands(word),
                    Kind::Services => sources.services(),
                    Kind::Packages => sources.packages(),
                    Kind::Variables => sources.variables(),
                    Kind::Users => sources.users(),
                    Kind::Nothing => Vec::new(),
                    Kind::Words(words) => words,
                };
                // The words' notes (shell-13), the subcommand's first.
                for w in words.iter().filter(|w| w.starts_with(word)) {
                    if let Some(note) = rules.note(w).or_else(|| spec.note(w)) {
                        if !notes.iter().any(|(o, _): &(String, String)| o == w) {
                            notes.push((w.clone(), String::from(note)));
                        }
                    }
                }
                words
            }
        }
    };
    words.retain(|w| w.starts_with(word));
    words.sort();
    words.dedup();
    notes.sort();
    (words, notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;
    use alloc::vec;

    struct Lists;

    impl Sources for Lists {
        fn files(&mut self, word: &str, dirs: bool) -> Vec<String> {
            let all = ["bin/", "boot/", "notes.txt", "net.conf"];
            all.iter().filter(|f| !dirs || f.ends_with('/')).filter(|f| f.starts_with(word)).map(|f| f.to_string()).collect()
        }
        fn commands(&mut self, word: &str) -> Vec<String> {
            ["ls", "less", "service", "set"].iter().filter(|c| c.starts_with(word)).map(|c| c.to_string()).collect()
        }
        fn services(&mut self) -> Vec<String> {
            vec!["files".to_string(), "net".to_string(), "net.admin".to_string()]
        }
        fn variables(&mut self) -> Vec<String> {
            vec!["HOME".to_string(), "HISTFILE".to_string(), "PS1".to_string()]
        }
        fn spec(&mut self, program: &str) -> Option<Spec> {
            if program == "mine" {
                return Some(Spec::parse("# a program of my own\n--fast  goes fast\n-v\n1 red green\n2 dirs\n* none\n"));
            }
            built_in(program)
        }
    }

    fn offered(line: &str) -> Vec<String> {
        let word = line.rsplit(|c: char| " \t;|&<>()".contains(c)).next().unwrap_or("");
        candidates(&context(line), word, &mut Lists)
    }

    #[test]
    fn the_context_is_read_from_the_line() {
        assert_eq!(context(""), Context::Command);
        assert_eq!(context("ls"), Context::Command);
        assert_eq!(context("echo a | w"), Context::Command);
        assert_eq!(context("A=1 l"), Context::Command, "an assignment is not the name");
        assert_eq!(context("ls "), Context::Argument { program: "ls".into(), position: 1, first: None });
        assert_eq!(context("ls -l /b"), Context::Argument { program: "ls".into(), position: 1, first: None }, "options are not counted");
        assert_eq!(context("service start n"), Context::Argument { program: "service".into(), position: 2, first: Some("start".into()) });
        assert_eq!(context("echo $HO"), Context::Variable);
        assert_eq!(context("echo ${HO"), Context::Variable);
        assert_eq!(context("cat < no"), Context::File);
        assert_eq!(context("ls >n"), Context::File);
        assert_eq!(context("cat < notes.txt "), Context::Argument { program: "cat".into(), position: 1, first: None }, "a redirection and its file are not counted");
        assert_eq!(context("service 2>err list n"), Context::Argument { program: "service".into(), position: 2, first: Some("list".into()) });
    }

    #[test]
    fn the_context_reads_quotes() {
        // shell-11: a quoted blank or operator is the word's.
        assert_eq!(context("cd 'my d"), Context::Argument { program: "cd".into(), position: 1, first: None });
        assert_eq!(context("echo 'a;b"), Context::Argument { program: "echo".into(), position: 1, first: None });
        assert_eq!(context("echo 'a b' \"c d\" e\\ f "), Context::Argument { program: "echo".into(), position: 4, first: Some("axb".into()) });
        assert_eq!(context("'ls"), Context::Command);
        assert_eq!(context("'pkg' add "), Context::Argument { program: "pkg".into(), position: 2, first: Some("add".into()) });
        assert_eq!(context("echo \"$HO"), Context::Variable, "a $ in \"...\" is a variable's");
        assert_eq!(context("echo '$HO"), Context::Argument { program: "echo".into(), position: 1, first: None }, "in '...' it is not");
        assert_eq!(context("cat '<' "), Context::Argument { program: "cat".into(), position: 2, first: Some("x".into()) }, "a quoted < is no redirection");
    }

    #[test]
    fn a_programs_description_gives_its_words() {
        assert_eq!(offered("service "), ["list", "restart", "start", "status", "stop"]);
        assert_eq!(offered("service st"), ["start", "status", "stop"]);
        assert_eq!(offered("service restart ne"), ["net", "net.admin"]);
        assert_eq!(offered("ls --c"), ["--color", "--color=auto", "--color=never"]);
        assert_eq!(offered("ls --color="), ["--color=auto", "--color=never"], "colour-auto-1's WHENs");
        assert_eq!(offered("ls -"), ["--color", "--color=auto", "--color=never", "-l"]);
        assert_eq!(offered("cd "), ["bin/", "boot/"], "directories only");
        assert_eq!(offered("cd bin/ "), Vec::<String>::new(), "cd takes one");
        assert_eq!(offered("cat n"), ["net.conf", "notes.txt"], "no description: files, as before");
        assert_eq!(offered("which se"), ["service", "set"]);
        assert_eq!(offered("unset H"), ["HISTFILE", "HOME"]);
        // A description of one's own (/etc/complete/mine).
        assert_eq!(offered("mine "), ["green", "red"]);
        assert_eq!(offered("mine red b"), ["bin/", "boot/"]);
        assert_eq!(offered("mine red bin/ x"), Vec::<String>::new());
        assert_eq!(offered("mine --f"), ["--fast"]);
    }

    #[test]
    fn subcommands_have_their_own_arguments_and_options_say_what_they_do() {
        let text = "-v  say more\n--quiet\n1 add remove list\nadd 1 files\nadd -f  add again over the old\nremove 1 services\nremove * none\nlist * none\n";
        let spec = Spec::parse(text);
        assert_eq!(spec.note("-v"), Some("say more"));
        assert_eq!(spec.note("--quiet"), None);
        assert_eq!(spec.sub("add").map(|s| s.argument(1)), Some(Kind::Files));
        assert_eq!(spec.sub("remove").map(|s| s.argument(1)), Some(Kind::Services));
        assert_eq!(spec.sub("list").map(|s| s.argument(1)), Some(Kind::Nothing));
        assert_eq!(spec.sub("none"), None);
        struct Pkg;
        impl Sources for Pkg {
            fn files(&mut self, word: &str, _: bool) -> Vec<String> { Lists.files(word, false) }
            fn commands(&mut self, word: &str) -> Vec<String> { Lists.commands(word) }
            fn services(&mut self) -> Vec<String> { Lists.services() }
            fn variables(&mut self) -> Vec<String> { Lists.variables() }
            fn spec(&mut self, _: &str) -> Option<Spec> {
                Some(Spec::parse("-v  say more\n--quiet\n1 add remove list\nadd 1 files\nadd -f  add again over the old\nremove 1 services\nremove * none\nlist * none\n"))
            }
        }
        let offer = |line: &str| {
            let word = line.rsplit(' ').next().unwrap_or("");
            candidates_noted(&context(line), word, &mut Pkg)
        };
        assert_eq!(offer("pkg ").0, ["add", "list", "remove"]);
        assert_eq!(offer("pkg add n").0, ["net.conf", "notes.txt"], "add's first: files");
        assert_eq!(offer("pkg remove ne").0, ["net", "net.admin"], "remove's first: services");
        assert_eq!(offer("pkg remove net x").0, Vec::<String>::new());
        assert_eq!(offer("pkg list ").0, Vec::<String>::new());
        assert_eq!(offer("pkg other n").0, ["net.conf", "notes.txt"], "no rules for it: the program's, files");
        // Options: the subcommand's and the program's, with their notes.
        let (words, notes) = offer("pkg add -");
        assert_eq!(words, ["--quiet", "-f", "-v"]);
        assert_eq!(notes, [("-f".to_string(), "add again over the old".to_string()), ("-v".to_string(), "say more".to_string())]);
        assert_eq!(offer("pkg remove -").0, ["--quiet", "-v"], "add's -f is add's");
        assert_eq!(offer("pkg -v").1, [("-v".to_string(), "say more".to_string())]);
        // Before K267's subcommands a line like these said nothing; still
        // nothing (no rule after the word).
        assert_eq!(Spec::parse("nonsense\nfoo bar\n"), Spec::default());
        // At most SUBS_MAX subcommands.
        let many: String = (0..100).map(|n| alloc::format!("s{n} * none\n")).collect();
        assert!(Spec::parse(&many).sub("s63").is_some() && Spec::parse(&many).sub("s64").is_none());
    }

    #[test]
    fn the_ported_programs_descriptions_read() {
        // user/complete: put in /etc/complete on the disks with TCC or
        // LLVM (shell-9). Every line says something, every option what
        // it does, and the rest are files.
        let files = [
            ("tcc", include_str!("../../user/complete/tcc")),
            ("clang", include_str!("../../user/complete/clang")),
            ("ld.lld", include_str!("../../user/complete/ld.lld")),
            ("llc", include_str!("../../user/complete/llc")),
            ("llvm-mc", include_str!("../../user/complete/llvm-mc")),
        ];
        for (name, text) in files {
            let spec = Spec::parse(text);
            let rules = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).count();
            assert_eq!(spec.options.len() + 1, rules, "{name}: a line not read");
            for option in &spec.options {
                assert!(spec.note(option).is_some(), "{name}: {option} says nothing");
            }
            assert_eq!(spec.argument(1), Kind::Files, "{name}");
        }
    }

    #[test]
    fn packages_and_words_notes() {
        // shell-13: `pkg remove` offers the packages installed; the
        // subcommands are listed with what they do.
        struct Installed;
        impl Sources for Installed {
            fn files(&mut self, word: &str, _: bool) -> Vec<String> { Lists.files(word, false) }
            fn commands(&mut self, word: &str) -> Vec<String> { Lists.commands(word) }
            fn services(&mut self) -> Vec<String> { Lists.services() }
            fn variables(&mut self) -> Vec<String> { Lists.variables() }
            fn spec(&mut self, program: &str) -> Option<Spec> { built_in(program) }
            fn packages(&mut self) -> Vec<String> { vec!["hello".to_string(), "zlib".to_string()] }
        }
        let offer = |line: &str| {
            let word = line.rsplit(' ').next().unwrap_or("");
            candidates_noted(&context(line), word, &mut Installed)
        };
        assert_eq!(offer("pkg remove ").0, ["hello", "zlib"]);
        assert_eq!(offer("pkg remove hello z").0, ["zlib"], "any number of them");
        let (words, notes) = offer("pkg ");
        assert_eq!(words, ["add", "list", "remove"]);
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0], ("add".to_string(), "install package files (.tpk)".to_string()));
        assert_eq!(offer("pkg r").1.len(), 1, "only the words offered");
        // A source that cannot know them (the tests' Lists): nothing.
        assert_eq!(candidates(&context("pkg remove "), "", &mut Lists), Vec::<String>::new());
        // K267's last part: users' names for userdel and passwd, from a
        // source that may read the list; none from one that may not.
        struct Admin;
        impl Sources for Admin {
            fn files(&mut self, word: &str, _: bool) -> Vec<String> { Lists.files(word, false) }
            fn commands(&mut self, word: &str) -> Vec<String> { Lists.commands(word) }
            fn services(&mut self) -> Vec<String> { Lists.services() }
            fn variables(&mut self) -> Vec<String> { Lists.variables() }
            fn spec(&mut self, program: &str) -> Option<Spec> { built_in(program) }
            fn users(&mut self) -> Vec<String> { vec!["ann".to_string(), "bob".to_string(), "bea".to_string()] }
        }
        let users = |line: &str| {
            let word = line.rsplit(' ').next().unwrap_or("");
            candidates(&context(line), word, &mut Admin)
        };
        assert_eq!(users("userdel "), ["ann", "bea", "bob"]);
        assert_eq!(users("passwd b"), ["bea", "bob"]);
        assert_eq!(users("passwd bob "), Vec::<String>::new(), "one name only");
        assert_eq!(users("useradd -"), ["--admin"]);
        assert_eq!(users("useradd "), Vec::<String>::new(), "a new name: nothing to offer");
        // sshkey (logind-1): what to do, then whose keys; the key line itself
        // is pasted, not offered.
        assert_eq!(users("sshkey "), ["add", "list", "remove"]);
        assert_eq!(users("sshkey list b"), ["bea", "bob"]);
        assert_eq!(users("sshkey add ann "), Vec::<String>::new());
        assert_eq!(candidates(&context("userdel "), "", &mut Lists), Vec::<String>::new(), "a user's shell: no names");
        assert_eq!(Spec::parse("1 users\n").argument(1), Kind::Users);
        // `WORD ::` with no text says nothing; a later line wins.
        let spec = Spec::parse("a ::\nb :: one\nb :: two\n");
        assert_eq!((spec.note("a"), spec.note("b")), (None, Some("two")));
    }

    #[test]
    fn variables_after_a_dollar() {
        assert_eq!(offered("echo $H"), ["$HISTFILE", "$HOME"]);
        assert_eq!(offered("echo ${P"), ["${PS1}"]);
        assert_eq!(offered("echo $"), ["$HISTFILE", "$HOME", "$PS1"]);
        assert_eq!(offered("cd $HO"), ["$HOME"], "whatever the program");
    }

    /// k267-tools-1: the system's own tools have descriptions - options
    /// offered after `-`, with what each does, and nothing offered where
    /// a program takes no files.
    #[test]
    fn the_systems_tools_are_described() {
        let log = built_in("log").expect("log described");
        for option in ["-n", "-a", "-l", "-s", "-b"] {
            assert!(log.note(option).is_some(), "log {option} has its note");
        }
        assert_eq!(built_in("top").and_then(|t| t.note("-d").map(str::to_owned)).as_deref(), Some("seconds between looks"));
        assert!(built_in("trace").is_some_and(|t| t.note("-c").is_some()));
        assert!(built_in("profile").is_some_and(|p| p.note("-n").is_some() && p.note("-s").is_some()));
        assert_eq!(built_in("ping").map(|p| p.argument(1)), Some(Kind::Nothing), "an address, not a file");
        assert_eq!(built_in("record").map(|r| (r.argument(1), r.argument(2))), Some((Kind::Files, Kind::Nothing)));
        assert_eq!(built_in("debug").map(|d| (d.argument(1), d.argument(2))), Some((Kind::Commands, Kind::Files)));
    }

    #[test]
    fn a_description_is_read_forgivingly() {
        let spec = Spec::parse("1\nnonsense\n0 zero\n-x\n- \n3 a b\n3 c\n* dirs\n");
        assert_eq!(spec.options, ["-x"]);
        assert_eq!(spec.argument(1), Kind::Dirs, "a line with no kind says nothing");
        assert_eq!(spec.argument(3), Kind::Words(vec!["c".to_string()]), "the last line for 3");
        assert_eq!(spec.argument(9), Kind::Dirs);
        assert_eq!(Spec::parse("").argument(1), Kind::Files);
        // Every built-in description reads, and says something.
        for (name, text) in BUILT_IN {
            let spec = Spec::parse(text);
            assert!(spec != Spec::default(), "{name}'s description says nothing");
        }
        // A huge one is read to SPEC_LINES_MAX lines.
        let long: String = (0..1000).map(|n| alloc::format!("-o{n}\n")).collect();
        assert_eq!(Spec::parse(&long).options.len(), SPEC_LINES_MAX);
    }
}

#[cfg(test)]
mod heard_tests {
    use super::*;

    #[test]
    fn only_names_coming_or_going_change_the_commands() {
        assert!(changes_commands(Heard::Names("llc", None)));
        assert!(changes_commands(Heard::Names("old", Some("new"))));
        assert!(changes_commands(Heard::Names(".tmp", Some("tool"))), "renamed to a shown name");
        assert!(changes_commands(Heard::Overflowed));
        assert!(!changes_commands(Heard::Changed), "the history written at each line");
        assert!(!changes_commands(Heard::Names(".sh_history", None)));
        assert!(!changes_commands(Heard::Names(".a", Some(".b"))));
        assert!(!changes_commands(Heard::Names("", None)), "the directory itself");
        assert_eq!(COMMAND_DIRECTORIES, ["", "bin", "system/bin"]);
    }

    /// A disk's names: (path, what it is).
    fn on(disk: &'static [(&'static str, Found)]) -> impl FnMut(&str) -> Found {
        move |path| disk.iter().find(|(p, _)| *p == path).map_or(Found::Nothing, |&(_, f)| f)
    }

    #[test]
    fn a_command_is_looked_for_in_the_root_then_bin_then_system_bin() {
        let disk: &[(&str, Found)] = &[("clang", Found::File), ("bin/ls", Found::File), ("system/bin/greet", Found::File), ("system/bin/ls", Found::File)];
        assert_eq!(command_file("clang", on(disk)), "clang");
        // The system's /bin before a package's: a package cannot take ls.
        assert_eq!(command_file("ls", on(disk)), "bin/ls");
        assert_eq!(command_file("greet", on(disk)), "system/bin/greet");
        // Nowhere: the root's name, for the message.
        assert_eq!(command_file("nothing", on(disk)), "nothing");
    }

    #[test]
    fn the_root_takes_anything_the_others_only_files() {
        // A directory in the root of that name is the root's (as before);
        // one in /bin or /system/bin is passed over.
        let disk: &[(&str, Found)] = &[("docs", Found::Other), ("bin/tool", Found::Other), ("system/bin/tool", Found::File), ("bin/x", Found::Other), ("system/bin/x", Found::Other)];
        assert_eq!(command_file("docs", on(disk)), "docs");
        assert_eq!(command_file("tool", on(disk)), "system/bin/tool");
        assert_eq!(command_file("x", on(disk)), "x");
    }

    #[test]
    fn asked_in_order_and_no_more() {
        let mut asked = Vec::new();
        let found = command_file("greet", |path| {
            asked.push(String::from(path));
            if path == "bin/greet" { Found::File } else { Found::Nothing }
        });
        assert_eq!(found, "bin/greet");
        assert_eq!(asked, ["greet", "bin/greet"], "/system/bin not asked once /bin has it");
        let mut asked = Vec::new();
        command_file("greet", |path| {
            asked.push(String::from(path));
            Found::Nothing
        });
        assert_eq!(asked, ["greet", "bin/greet", "system/bin/greet"]);
    }

    #[test]
    fn dots_and_paths_are_not_looked_for() {
        let mut asked = 0;
        for name in ["", ".", "..", "a/b", "/bin/ls"] {
            assert_eq!(command_file(name, |_| {
                asked += 1;
                Found::File
            }), name);
        }
        assert_eq!(asked, 0);
    }
}
