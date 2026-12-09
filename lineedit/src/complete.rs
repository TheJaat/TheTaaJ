//! Completion of more than names (K267): what Tab offers after a
//! program's name - its options, its subcommands, the kind of thing its
//! arguments are - from a short description of the program, and
//! variables after a `$`.
//!
//! **The description** is a small text, one rule a line ('#' starts a
//! comment):
//!
//! ```text
//! -l            what the option does (shown by nothing yet; kept for help)
//! --color
//! 1 list status stop start restart
//! 2 services
//! * files
//! ```
//!
//! - a line starting with `-` is an **option**, offered when the word
//!   being completed starts with `-`;
//! - `N WORDS...` says what the Nth argument (from 1; options are not
//!   counted) is: one of the **kinds** `files`, `dirs`, `commands`,
//!   `services`, `variables`, `none` - or, if it is anything else, the
//!   words themselves;
//! - `* ...` says it for every argument no `N` line names.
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
    /// The shell's variables' names.
    Variables,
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
    /// What argument N is (from 1), and what any other is.
    positions: Vec<(usize, Kind)>,
    rest: Option<Kind>,
}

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
            let mut words = line.split_whitespace();
            let Some(first) = words.next() else { continue };
            if first.starts_with('-') && first.len() > 1 {
                spec.options.push(String::from(first));
                continue;
            }
            let rest: Vec<&str> = words.collect();
            if rest.is_empty() {
                continue;
            }
            let kind = match rest.as_slice() {
                ["files"] => Kind::Files,
                ["dirs"] => Kind::Dirs,
                ["commands"] => Kind::Commands,
                ["services"] => Kind::Services,
                ["variables"] => Kind::Variables,
                ["none"] => Kind::Nothing,
                words => Kind::Words(words.iter().map(|w| String::from(*w)).collect()),
            };
            match first {
                "*" => spec.rest = Some(kind),
                n => {
                    if let Ok(n) = n.parse::<usize>() {
                        if n > 0 {
                            spec.positions.retain(|(m, _)| *m != n);
                            spec.positions.push((n, kind));
                        }
                    }
                }
            }
        }
        spec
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
    ("ls", "-l\n--color\n* files\n"),
    ("cd", "1 dirs\n* none\n"),
    ("mkdir", "* dirs\n"),
    ("rm", "-r\n-f\n* files\n"),
    ("cp", "-r\n* files\n"),
    ("mv", "* files\n"),
    ("ln", "-s\n* files\n"),
    ("wc", "-l\n-w\n-c\n* files\n"),
    ("pkg", "1 list add remove\n* files\n"),
    ("display", "1 stall deaf bench keys layout accel contrast zoom reader crash\n2 on off terminal wm\n* none\n"),
    ("stty", "1 size raw\n* none\n"),
    ("help", "1 commands\n* none\n"),
    ("which", "* commands\n"),
    ("type", "* commands\n"),
    ("command", "-v\n-V\n1 commands\n* files\n"),
    ("time", "1 commands\n* files\n"),
    ("unset", "-v\n-f\n* variables\n"),
    ("export", "-p\n* variables\n"),
    ("readonly", "-p\n* variables\n"),
    ("set", "-o\n+o\n-e\n-u\n-x\n1 errexit nounset pipefail xtrace\n* none\n"),
    ("trap", "-p\n2 EXIT INT TERM HUP QUIT\n* none\n"),
    ("kill", "-l\n-s\n1 none\n* none\n"),
    ("terminal", "* none\n"),
    ("edit", "* files\n"),
    ("view", "* files\n"),
    ("fileman", "1 dirs\n* none\n"),
    ("setting", "1 list get set watch\n* none\n"),
];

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
    /// options before it not counted).
    Argument { program: String, position: usize },
    /// A redirection's file, after `<` or `>`: whatever the program.
    File,
}

/// Whether `c` ends a command (and so starts the next one's name).
fn ends_command(c: char) -> bool {
    matches!(c, ';' | '|' | '&' | '(')
}

/// The context of the word that ends at the end of `before` - the line
/// up to the cursor. Quotes are not looked at, as `Editor::word` does
/// not (a word with a quote in it is completed as typed).
pub fn context(before: &str) -> Context {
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
        position += 1;
    }
    Context::Argument { program: String::from(program), position }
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
}

/// What Tab could put in place of `word`, the word the cursor ends, in
/// `context`: each starting with `word`, sorted, once each.
pub fn candidates(context: &Context, word: &str, sources: &mut impl Sources) -> Vec<String> {
    let mut words: Vec<String> = match context {
        Context::Command => sources.commands(word),
        Context::File => sources.files(word, false),
        Context::Variable => {
            let braced = word.starts_with("${");
            let prefix = if braced { "${" } else { "$" };
            sources.variables().into_iter().map(|name| if braced { alloc::format!("{prefix}{name}}}") } else { alloc::format!("{prefix}{name}") }).collect()
        }
        Context::Argument { program, position } => {
            let spec = sources.spec(program).unwrap_or_default();
            if word.starts_with('-') && !spec.options.is_empty() {
                spec.options.clone()
            } else {
                match spec.argument(*position) {
                    Kind::Files => sources.files(word, false),
                    Kind::Dirs => sources.files(word, true),
                    Kind::Commands => sources.commands(word),
                    Kind::Services => sources.services(),
                    Kind::Variables => sources.variables(),
                    Kind::Nothing => Vec::new(),
                    Kind::Words(words) => words,
                }
            }
        }
    };
    words.retain(|w| w.starts_with(word));
    words.sort();
    words.dedup();
    words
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
        assert_eq!(context("ls "), Context::Argument { program: "ls".into(), position: 1 });
        assert_eq!(context("ls -l /b"), Context::Argument { program: "ls".into(), position: 1 }, "options are not counted");
        assert_eq!(context("service start n"), Context::Argument { program: "service".into(), position: 2 });
        assert_eq!(context("echo $HO"), Context::Variable);
        assert_eq!(context("echo ${HO"), Context::Variable);
        assert_eq!(context("cat < no"), Context::File);
        assert_eq!(context("ls >n"), Context::File);
        assert_eq!(context("cat < notes.txt "), Context::Argument { program: "cat".into(), position: 1 }, "a redirection and its file are not counted");
        assert_eq!(context("service 2>err list n"), Context::Argument { program: "service".into(), position: 2 });
    }

    #[test]
    fn a_programs_description_gives_its_words() {
        assert_eq!(offered("service "), ["list", "restart", "start", "status", "stop"]);
        assert_eq!(offered("service st"), ["start", "status", "stop"]);
        assert_eq!(offered("service restart ne"), ["net", "net.admin"]);
        assert_eq!(offered("ls --c"), ["--color"]);
        assert_eq!(offered("ls -"), ["--color", "-l"]);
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
    fn variables_after_a_dollar() {
        assert_eq!(offered("echo $H"), ["$HISTFILE", "$HOME"]);
        assert_eq!(offered("echo ${P"), ["${PS1}"]);
        assert_eq!(offered("echo $"), ["$HISTFILE", "$HOME", "$PS1"]);
        assert_eq!(offered("cd $HO"), ["$HOME"], "whatever the program");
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
