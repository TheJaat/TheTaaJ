//! A small POSIX shell's language - what `sh -c`, `system` and make's
//! recipes need of one:
//!   - lists (`;`, `&&`, `||`), pipelines (`|`, `!`), redirections
//!     (`<`, `>`, `>>`, `<>`, `N>&M`, `N>&-`), here-documents (`<<`,
//!     `<<-`);
//!   - `if`, `while`, `until`, `for`, `case`, `{ ...; }`, `( ... )`,
//!     functions, `break`, `continue`, `return`;
//!   - variables (`NAME=value`, `$NAME`, `${NAME:-word}`, `${NAME%.c}`,
//!     `"$@"`, `$?`), `$((...))`, command substitution (`$(...)` and
//!     backquotes), quoting, wildcards;
//!   - the builtins a recipe uses (cd, echo, test, read, export, set -e,
//!     eval, exec and the rest), and the rest of POSIX's that scripts
//!     use (trap, alias, getopts, command, type, readonly, umask,
//!     ulimit, times, hash: J120-J122);
//!   - from bash, only `local` and `set -o pipefail` (J123): otherwise
//!     POSIX's language, as the user decided.
//!
//! A builtin, a function or a compound command with redirections runs
//! here, in this shell, its descriptors changed around it and put back
//! after (`read x < file` sets x; `while read l; do ...; done < f`
//! keeps its variables); `exec` with only redirections changes them
//! for good (`exec 3< list`).
//!
//! Not yet: `&`. It is refused, by name, before anything runs - a
//! script half understood is worse than one refused.
//!
//! No system in it: what it asks of one - start a pipeline, read a
//! directory for a wildcard, change directory - is the `System` trait,
//! which `sh_system.rs` gives it on TheTaaJ. So it is tested on the
//! host, alone (`rustc --test libc/src/sh.rs`, in `make libc-test`),
//! against a pretend system.

extern crate alloc;

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

// ---- what the shell asks of a system ---------------------------------

/// Where one of a command's descriptors goes, as the system is to do
/// it, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Redirection {
    /// `< path`: read from the file.
    In { fd: u32, path: String },
    /// `> path`, `>> path` (`append`).
    Out { fd: u32, path: String, append: bool },
    /// `N>&M`, `N<&M`: `fd` a copy of `to`.
    Copy { fd: u32, to: u32 },
    /// `N>&-`: closed.
    Close { fd: u32 },
    /// `N<> path`: the file opened to read and to write, made if it is
    /// not there.
    ReadWrite { fd: u32, path: String },
    /// `N<< END`: `text` read from it - a here-document, expanded.
    Here { fd: u32, text: String },
}

impl Redirection {
    /// The descriptor it changes.
    pub fn fd(&self) -> u32 {
        match self {
            Redirection::In { fd, .. }
            | Redirection::Out { fd, .. }
            | Redirection::Copy { fd, .. }
            | Redirection::Close { fd }
            | Redirection::ReadWrite { fd, .. }
            | Redirection::Here { fd, .. } => *fd,
        }
    }
}

/// A script for another copy of this shell to run, as a Unix shell's
/// fork would: `sh -c 'FUNCTIONS SCRIPT' ZERO WORDS...`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    /// The definitions of this shell's functions, so that the copy has
    /// them too; empty if there are none.
    pub functions: String,
    pub script: String,
    /// Its `$0`.
    pub zero: String,
}

/// One command of a pipeline, its words expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// A program and its arguments; for a copy of the shell, its `$1`
    /// on.
    pub words: Vec<String>,
    pub redirections: Vec<Redirection>,
    /// `NAME=value` strings: what the program's environment is.
    pub environment: Vec<String>,
    /// Run by another copy of this shell, not as a program: a builtin
    /// or a function in a pipeline or with redirections (its script is
    /// `"$@"`), or a compound command (`for ...; done > list`).
    pub shell: Option<Copy>,
}

/// What a path is, for `test`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File { size: u64 },
    Directory,
}

/// What the shell needs done by the system it runs on.
pub trait System {
    /// What `redirect` keeps to put this shell's descriptors back.
    type Saved;
    /// Starts the commands, each one's output the next one's input,
    /// and waits for them: the last one's status, as `$?` has it (0 to
    /// 255; 128 + N for a program stopped by signal N; 127 for one not
    /// found, said on standard error).
    fn pipeline(&mut self, commands: &[Command]) -> i32;
    /// Runs a command - a copy of this shell - and gives what it wrote
    /// to standard output, and its status.
    fn capture(&mut self, command: &Command) -> (String, i32);
    /// The same, as the bytes it wrote (sh-fixes-2): a byte that is not
    /// UTF-8 is kept - `$(printf '\377')`. By default `capture`'s text
    /// as bytes: a `System` that can read bytes says so.
    fn capture_bytes(&mut self, command: &Command) -> (Vec<u8>, i32) {
        let (text, status) = self.capture(command);
        (text.into_bytes(), status)
    }
    /// The paths that match `pattern` (a backslash makes the next
    /// character itself), sorted; none if nothing does.
    fn glob(&mut self, pattern: &str) -> Vec<String>;
    fn chdir(&mut self, path: &str) -> Result<(), String>;
    /// The current directory, from the root.
    fn cwd(&mut self) -> String;
    fn kind(&mut self, path: &str) -> Option<Kind>;
    /// Writes to one of this shell's descriptors (1 or 2).
    fn write(&mut self, fd: u32, text: &str);
    /// The same, for bytes that need not be text - `printf '\303'`
    /// writes one byte (sh-fixes-1). By default `write` of them as text,
    /// a byte that is not UTF-8 then U+FFFD: a `System` that can write
    /// bytes says so.
    fn write_bytes(&mut self, fd: u32, bytes: &[u8]) {
        self.write(fd, &String::from_utf8_lossy(bytes));
    }
    /// A line of standard input, without its new line; None at the end.
    fn read_line(&mut self) -> Option<String>;
    /// Changes this shell's own descriptors, in order, as `redirections`
    /// say - for a builtin, a function or a compound command run here.
    /// With `save`, what is needed to put them back (`restore`); without,
    /// they stay so (`exec 3< f`). If one cannot be done, why is the
    /// error - and, with `save`, those done already are undone.
    fn redirect(&mut self, redirections: &[Redirection], save: bool) -> Result<Self::Saved, String>;
    /// Puts back the descriptors `redirect` changed.
    fn restore(&mut self, saved: Self::Saved);
    fn pid(&self) -> i32;

    // What a shell at the keyboard has that a script's does not (J82,
    // J84). Each has a default that keeps a script's shell as it was.

    /// Whether `&` can be run here: a command started and not waited
    /// for. If not, a script with one is refused before anything runs.
    fn backgrounds(&self) -> bool {
        false
    }
    /// Starts `commands` (a pipeline, as `pipeline` would) without
    /// waiting for them; `text` is the line as written, for a list of
    /// jobs. Its status: 0 if they were started.
    fn background(&mut self, commands: &[Command], text: &str) -> i32 {
        let _ = (commands, text);
        2
    }
    /// `$!`: the process number of the last command started with `&`
    /// (J84), None before one is. The keyboard's shell has its own jobs
    /// and leaves it empty.
    fn last_background(&self) -> Option<i32> {
        None
    }
    /// The `wait` builtin (J84): with no operands, every job started
    /// with `&` waited for, 0; with operands (a process number or `%N`,
    /// a job's), each waited for, the last's status - 127 for one that
    /// is not a job of this shell. Err if this system has no jobs.
    fn wait_jobs(&mut self, which: &[String]) -> Result<i32, String> {
        let _ = which;
        Err(String::from("wait: no jobs in this shell"))
    }
    /// The `jobs` builtin (J84): one line for each job started with `&`
    /// and not yet waited for - `[N] Running TEXT`, or `[N] Done TEXT`
    /// (`Done(STATUS)` when it failed), after which it is forgotten.
    fn list_jobs(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// Notes each job started with `&` that has ended, without waiting
    /// (sh-jobs-2): asked before each command, so that an ended job is
    /// reaped then, its status kept for `wait` and `jobs`.
    fn reap_jobs(&mut self) {}
    /// The `kill` builtin's operands (sh-jobs-2): each a process number,
    /// or a job (`%N`, `%%`, `%+`, `%-`, `%TEXT`, `%?TEXT`) - every
    /// process of it that has not ended - sent `signal`. What could not
    /// be done, each said as a line, if anything.
    fn kill_jobs(&mut self, signal: i32, which: &[String]) -> Result<(), Vec<String>> {
        let _ = (signal, which);
        Err(alloc::vec![String::from("kill: no jobs in this shell")])
    }
    /// `set -m` (sh-jobs-2): whether this system takes it. For a script's
    /// shell it means only that a job started with `&` keeps the
    /// script's input instead of /dev/null (POSIX 2.11).
    fn job_control(&mut self, on: bool) -> bool {
        let _ = on;
        false
    }
    /// A script's text, for `.` and `source`.
    fn read_file(&mut self, path: &str) -> Result<String, String> {
        let _ = path;
        Err(String::from("reading a script into this shell is not in this shell yet"))
    }
    /// Whether `name` is one of the system's own commands, run here
    /// (after this shell's functions and special builtins, before its
    /// other builtins and programs) with its redirections as a
    /// builtin's are.
    fn owns(&self, name: &str) -> bool {
        let _ = name;
        false
    }
    /// Runs one of the system's own commands. `environment` is what a
    /// program it starts gets (`with programs P`, `run P`): the exported
    /// variables and the command's own `NAME=value`, as for any program.
    fn own(&mut self, words: &[String], environment: &[String]) -> Own {
        let _ = (words, environment);
        Own::Done(127)
    }
    /// After the command of `Own::Around` has run, with its status.
    fn own_after(&mut self, token: u64, status: i32) {
        let _ = (token, status);
    }
    /// Each line of a script `source` runs, just before it runs (the
    /// keyboard's shell logs it).
    fn sourcing(&mut self, name: &str, line: usize, text: &str) {
        let _ = (name, line, text);
    }
    /// Whether the user asked, since the line began, for it to stop
    /// (Ctrl+C at the keyboard). Asked at each turn of a loop and each
    /// call of a function: a shell running its own builtins in a loop
    /// starts no program for Ctrl+C to stop, and would otherwise be
    /// deaf for ever.
    fn interrupted(&mut self) -> bool {
        false
    }
    /// Every command's status in a pipeline, in order, for `set -o
    /// pipefail` (J123). A system that knows only the last one's gives
    /// that alone, and pipefail then means no more than without it.
    fn pipeline_statuses(&mut self, commands: &[Command]) -> Vec<i32> {
        vec![self.pipeline(commands)]
    }
    /// What becomes of signal `signal` from now on (`trap`, J120): false
    /// if this system cannot do it - then the trap is refused, not kept
    /// as if it would run.
    fn trap_signal(&mut self, _signal: i32, _how: Disposition) -> bool {
        false
    }
    /// A signal caught (`Disposition::Catch`) since this was asked
    /// last; one at a time, None when there are no more.
    fn caught(&mut self) -> Option<i32> {
        None
    }
    /// Where a command - a name with no '/' - would be run from, as
    /// `pipeline` would find it: for `command -v`, `type` and `hash`.
    /// None if it would not be found, or the system cannot say.
    fn find_program(&mut self, _name: &str) -> Option<String> {
        None
    }
    /// A resource's limit, as getrlimit gives it (`ulimit`): the soft
    /// and the hard, `u64::MAX` for none. None: the system has no such
    /// limit to say.
    fn limit(&mut self, _resource: i32) -> Option<(u64, u64)> {
        None
    }
    /// Changes a resource's limit (`ulimit N`): the soft one, the hard
    /// one, or both. Why not, if it cannot be done.
    fn set_limit(&mut self, _resource: i32, _soft: Option<u64>, _hard: Option<u64>) -> Result<(), String> {
        Err(String::from("limits cannot be changed on this system"))
    }
    /// The permissions new files are not to get, from now on (`umask`).
    fn set_umask(&mut self, _mask: u32) {}
    /// The mask the shell starts with (J122): its starter's, where the
    /// system hands it down; 022 where it says none.
    fn mask_now(&mut self) -> u32 {
        0o022
    }
    /// The processor time this shell has used, and its children (for
    /// `times`), in nanoseconds; None for what is not counted.
    fn cpu_times(&mut self) -> (Option<u64>, Option<u64>) {
        (None, None)
    }
}

/// What becomes of a signal (`System::trap_signal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    /// Caught: `System::caught` says it came, and the trap runs.
    Catch,
    /// Nothing happens (`trap '' SIG`).
    Ignore,
    /// As it would be with no trap (`trap - SIG`).
    Default,
}

/// The signals `trap` knows by name, with their numbers (TheTaaJ's, as
/// Linux's: signal.h). 0 is EXIT: the shell's own end.
const SIGNALS: [(&str, i32); 22] = [
    ("EXIT", 0), ("HUP", 1), ("INT", 2), ("QUIT", 3), ("ILL", 4), ("TRAP", 5), ("ABRT", 6), ("BUS", 7), ("FPE", 8),
    ("KILL", 9), ("USR1", 10), ("SEGV", 11), ("USR2", 12), ("PIPE", 13), ("ALRM", 14), ("TERM", 15), ("CHLD", 17),
    ("CONT", 18), ("STOP", 19), ("TSTP", 20), ("TTIN", 21), ("TTOU", 22),
];

/// A signal named as `trap` and `kill` take one - `INT`, `SIGINT`,
/// `int` or `2` - and its number.
fn signal_named(name: &str) -> Option<i32> {
    if let Ok(n) = name.parse::<i32>() {
        return SIGNALS.iter().any(|&(_, number)| number == n).then_some(n);
    }
    let upper = name.to_ascii_uppercase();
    let bare = upper.strip_prefix("SIG").unwrap_or(&upper);
    SIGNALS.iter().find(|(known, _)| *known == bare).map(|&(_, n)| n)
}

/// A signal's name, as `trap` prints it.
fn signal_name(signal: i32) -> String {
    SIGNALS.iter().find(|&&(_, n)| n == signal).map_or_else(|| signal.to_string(), |(name, _)| String::from(*name))
}

/// What one of the system's own commands did (`System::own`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Own {
    /// It ran: its status.
    Done(i32),
    /// It wraps a command (`time COMMAND`): this shell runs `words` as a
    /// command - a builtin, a function, `source`, a program - then
    /// tells the system with `own_after(token, status)`.
    Around { words: Vec<String>, token: u64 },
}

// ---- the language: words ----------------------------------------------

/// A word as written, before it is expanded: its parts in order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Word {
    parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    /// Characters as written, outside quotes: wildcards work in them.
    Plain(String),
    /// Quoted or escaped characters: themselves.
    Quoted(String),
    /// `$NAME`, `${NAME...}`; `quoted` inside double quotes.
    Parameter { name: String, op: Op, quoted: bool },
    /// `$(script)` or `` `script` ``: its output.
    Substitution { script: String, quoted: bool },
    /// `$((expression))`: its value.
    Arithmetic { expression: String, quoted: bool },
    /// `~` starting a word: $HOME.
    Home,
}

/// What `${NAME...}` does with NAME's value.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Op {
    Value,
    /// `${#NAME}`
    Length,
    /// `${NAME-word}`, `${NAME:-word}` (`colon`: empty counts as unset).
    Default { colon: bool, word: Word },
    /// `${NAME=word}`, `${NAME:=word}`: and NAME is set to it.
    Assign { colon: bool, word: Word },
    /// `${NAME+word}`, `${NAME:+word}`: word if NAME is set.
    Alternative { colon: bool, word: Word },
    /// `${NAME?word}`, `${NAME:?word}`: NAME's value - or, if it is not
    /// set, word (or POSIX's words) on standard error, and the expansion
    /// fails: a shell not at the keyboard ends.
    Error { colon: bool, word: Word },
    /// `${NAME%pattern}`, `%%` (`longest`), and from the front (`prefix`)
    /// `${NAME#pattern}`, `##`: the value without what matches.
    Remove { prefix: bool, longest: bool, pattern: Word },
}

impl Word {
    /// The word's text, if it is only plain characters - for reserved
    /// words, names and descriptor numbers.
    fn plain(&self) -> Option<&str> {
        match self.parts.as_slice() {
            [Part::Plain(text)] => Some(text),
            _ => None,
        }
    }
}

// ---- the language: what can go wrong -----------------------------------

/// Why a script cannot be run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// A mistake: what was found, where something else was expected.
    Syntax(String),
    /// Something sh has that this one does not have yet.
    Missing(&'static str),
}

/// Why wordexp refuses words before expanding them (`wordexp_check`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unwordable {
    /// One of `| & ; < > ( ) { }` or a new line, not quoted: words
    /// cannot hold a list, a redirection or a group (WRDE_BADCHAR).
    BadCharacter,
    /// `$(...)` or backquotes, with command substitution not allowed
    /// (WRDE_NOCMD; WRDE_CMDSUB).
    CommandSubstitution,
    /// A backslash with nothing after it (WRDE_SYNTAX).
    Syntax,
}

/// Where the command substitution whose script starts at `start` - just
/// after its `$(` - ends: the index just past the `)` that closes it.
///
/// By the shell's grammar, not by counting (POSIX 2.6.3): the first `)`
/// after which the script so far parses. So a `case` pattern's `)`, as
/// in `$(case $A in a) echo x;; esac)`, does not close it - the script
/// before it is a `case` with no `esac`. If none parses - a script with
/// a mistake in it - the first `)` counting would close it at, and the
/// mistake is the script's to report. None: there is no such `)`.
fn command_end(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 1;
    let mut first = None;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let script: String = chars[start..i].iter().collect();
                    if parse(&script).is_ok() {
                        return Some(i + 1);
                    }
                    first.get_or_insert(i + 1);
                    depth = 1;
                }
            }
            '\\' => i += 1,
            '\'' => {
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
            }
            '"' => {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    first
}

/// What `arithmetic_scan` found.
enum Scanned {
    /// The index just past the `))`.
    End(usize),
    /// A `)` alone closed it: a command substitution.
    Command,
    /// A quote or a `${` left open.
    Open,
}

fn arithmetic_scan(chars: &[char], start: usize) -> Scanned {
    let mut depth = 0;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '\'' => match skip_quote(chars, i) {
                Some(after) => i = after - 1,
                None => return Scanned::Open,
            },
            '"' => match skip_quote(chars, i) {
                Some(after) => i = after - 1,
                None => return Scanned::Open,
            },
            '$' if chars.get(i + 1) == Some(&'{') => match skip_braced(chars, i + 2) {
                Some(after) => i = after - 1,
                None => return Scanned::Open,
            },
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' if chars.get(i + 1) == Some(&')') => return Scanned::End(i + 2),
            ')' => return Scanned::Command,
            _ => {}
        }
        i += 1;
    }
    Scanned::Open
}

/// The index just past the quote that opens at `at` (`'` or `"`), or
/// None if it does not close.
fn skip_quote(chars: &[char], at: usize) -> Option<usize> {
    let quote = chars[at];
    let mut i = at + 1;
    while i < chars.len() {
        match chars[i] {
            c if c == quote => return Some(i + 1),
            '\\' if quote == '"' => i += 1,
            _ => {}
        }
        i += 1;
    }
    None
}

/// The index just past the `}` closing a `${` whose name starts at
/// `start`, quotes and inner `${`s skipped; None if none does.
fn skip_braced(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '\'' | '"' => i = skip_quote(chars, i)? - 1,
            '$' if chars.get(i + 1) == Some(&'{') => i = skip_braced(chars, i + 2)? - 1,
            // Arithmetic inside: its `}`s are its own (`${X-$((}))}`).
            '$' if chars.get(i + 1) == Some(&'(') && chars.get(i + 2) == Some(&'(') => match arithmetic_scan(chars, i + 3) {
                Scanned::End(end) => i = end - 1,
                _ => return None,
            },
            '}' => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
}

/// What wordexp checks before expanding: no character that would make
/// the words more than words, outside quotes - but `(` `)` inside `$(`
/// and `$((`, and `{` `}` of `${NAME}` and inside it, are words' own. With `nocmd`,
/// any command substitution. Quotes left open are the expansion's to
/// refuse.
///
/// J108 (TheTaaJ libc-1), as libc-test's functional/wordexp has it:
/// - a `(` or `)` alone is a syntax error, or with `nocmd` a bad
///   character; inside `${...}` it is a word's own;
/// - a `#` starting a word starts a comment, to the end of its line;
/// - POSIX 2024's `$'...'`, with its backslash escapes; inside a
///   `${...}` that is not quoted within it, a syntax error (shells
///   differ on it);
/// - with `nocmd`, a bare `{` inside `${...}` is a character, not a
///   brace that nests: only `${` nests (`${X-"$"{A}B}` ends at `A}`);
/// - arithmetic with a quote or `${` left open in it is a syntax error,
///   and one with `$'` in it.
pub fn wordexp_check(words: &str, nocmd: bool) -> Result<(), Unwordable> {
    let text: Vec<char> = words.chars().collect();
    let mut single = false;
    // Inside double quotes: the brace depth they were opened at.
    let mut double: Option<usize> = None;
    // How deep in $( ... ) parentheses, and in ${ ... } braces.
    let (mut parens, mut braces) = (0usize, 0usize);
    // For each ${ open: whether it was opened inside double quotes, and
    // whether its word is a pattern (`%` or `#`), where quotes quote.
    let mut opened: Vec<(bool, bool)> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        if single {
            if c == '\'' {
                single = false;
            }
            i += 1;
            continue;
        }
        let word_start = i == 0 || matches!(text[i - 1], ' ' | '\t' | '\n');
        match c {
            '#' if word_start && double.is_none() && braces == 0 && parens == 0 => {
                while i < text.len() && text[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '\\' => {
                if i + 1 >= text.len() {
                    return Err(Unwordable::Syntax);
                }
                i += 2;
                continue;
            }
            '$' if text.get(i + 1) == Some(&'\'') && double.is_none() => {
                if braces > 0 {
                    return Err(Unwordable::Syntax);
                }
                // To its closing `'`, past escaped ones.
                let mut j = i + 2;
                loop {
                    match text.get(j) {
                        None => return Err(Unwordable::Syntax),
                        Some('\\') => j += 2,
                        Some('\'') => break,
                        Some(_) => j += 1,
                    }
                }
                i = j + 1;
                continue;
            }
            '$' if text.get(i + 1) == Some(&'\'') && double.is_some_and(|level| level < braces) => {
                return Err(Unwordable::Syntax);
            }
            '\'' if double.is_none() => single = true,
            // Inside double quotes, in a `${...}` opened inside them, with
            // nocmd: in a pattern a `'` quotes; in a word (`-`, `=`, ...)
            // shells differ on it, and it is refused. (Without nocmd it
            // is a character, as it always was here.)
            '\'' if nocmd && double.is_some_and(|level| level < braces) => {
                let pattern = opened.iter().skip(double.unwrap_or(0)).any(|&(_, pattern)| pattern);
                if !pattern {
                    return Err(Unwordable::Syntax);
                }
                single = true;
            }
            '"' => double = if double.is_some() { None } else { Some(braces) },
            '`' => {
                if nocmd {
                    return Err(Unwordable::CommandSubstitution);
                }
            }
            '$' if text.get(i + 1) == Some(&'(') => {
                // Arithmetic: its whole expression, where `<`, `>`, `&`
                // and `|` are operators - but a command substitution in
                // it is still one.
                if text.get(i + 2) == Some(&'(') {
                    match arithmetic_scan(&text, i + 3) {
                        Scanned::End(end) => {
                            let inside = &text[i + 3..end - 2];
                            if (0..inside.len()).any(|j| inside[j] == '$' && inside.get(j + 1) == Some(&'\'')) {
                                return Err(Unwordable::Syntax);
                            }
                            // A `#` in arithmetic: not one of its operators.
                            if arithmetic_has_hash(inside) {
                                return Err(Unwordable::Syntax);
                            }
                            if nocmd && command_in_arithmetic(inside) {
                                return Err(Unwordable::CommandSubstitution);
                            }
                            i = end;
                            continue;
                        }
                        Scanned::Open if nocmd => return Err(Unwordable::Syntax),
                        _ => {}
                    }
                }
                if nocmd {
                    return Err(Unwordable::CommandSubstitution);
                }
                // A command substitution: its script, to the `)` the
                // grammar closes it at - a list, `;` and all, is its own.
                match command_end(&text, i + 2) {
                    Some(end) => i = end,
                    // No `)` at all: open as far as the words go, which
                    // the expansion then refuses.
                    None => {
                        parens += 1;
                        i += 2;
                    }
                }
                continue;
            }
            '$' if text.get(i + 1) == Some(&'{') => {
                braces += 1;
                // Its name, then the operator: a pattern after % or #.
                let mut j = i + 2;
                if text.get(j) == Some(&'#') {
                    j += 1;
                }
                while text.get(j).is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    j += 1;
                }
                let pattern = matches!(text.get(j), Some('%' | '#'));
                opened.push((double.is_some(), pattern));
                i += 2;
                continue;
            }
            '(' if parens > 0 => parens += 1,
            ')' if parens > 0 => parens -= 1,
            // Inside ${...} a parenthesis is the word's.
            '(' | ')' if braces > 0 => {}
            // Inside ${...} braces are the word's: they nest - but with
            // nocmd only `${` does, as libc-test has it.
            '{' if braces > 0 && parens == 0 && (!nocmd || opened.last().is_some_and(|&(quoted, _)| quoted)) => {
                braces += 1;
                opened.push((true, false));
            }
            '{' if braces > 0 && parens == 0 => {}
            '}' if braces > 0 && parens == 0 => {
                braces -= 1;
                opened.pop();
                if double.is_some_and(|level| level > braces) {
                    // A quote opened inside the braces just closed is
                    // left open: the expansion refuses it.
                    double = None;
                }
            }
            '(' | ')' if double.is_none() && parens == 0 => {
                return Err(if nocmd { Unwordable::BadCharacter } else { Unwordable::Syntax });
            }
            '|' | '&' | ';' | '<' | '>' | '{' | '}' | '\n' if double.is_none() && parens == 0 => {
                return Err(Unwordable::BadCharacter);
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

/// Whether arithmetic's expression `inside` has a `#` outside quotes and
/// `${...}`.
fn arithmetic_has_hash(inside: &[char]) -> bool {
    let mut j = 0;
    while j < inside.len() {
        match inside[j] {
            '\\' => j += 1,
            '\'' | '"' => match skip_quote(inside, j) {
                Some(after) => j = after - 1,
                None => return false,
            },
            '$' if inside.get(j + 1) == Some(&'{') => match skip_braced(inside, j + 2) {
                Some(after) => j = after - 1,
                None => return false,
            },
            '#' => return true,
            _ => {}
        }
        j += 1;
    }
    false
}

/// Whether arithmetic's expression `inside` holds a command
/// substitution: a `` ` ``, or a `$(` that is not `$((`, outside single
/// quotes.
fn command_in_arithmetic(inside: &[char]) -> bool {
    let mut j = 0;
    let mut double = false;
    while j < inside.len() {
        match inside[j] {
            '\\' => j += 1,
            // Inside double quotes a `'` is a character: `"'$(cmd)'"` runs it.
            '"' => double = !double,
            '\'' if !double => {
                if let Some(after) = skip_quote(inside, j) {
                    j = after - 1;
                }
            }
            '`' => return true,
            '$' if inside.get(j + 1) == Some(&'(') && inside.get(j + 2) != Some(&'(') => return true,
            _ => {}
        }
        j += 1;
    }
    false
}

/// Why `fields_of_checked` gave no fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unexpanded {
    /// The words were not shell words (Refused's reasons).
    Refused(Refused),
    /// A variable used that is not set, with `nounset`.
    Unset(String),
    /// The expansion failed: `${NAME?word}` on a variable not set, or
    /// arithmetic that is not arithmetic (wordexp's WRDE_SYNTAX).
    Failed,
}

impl Refused {
    pub fn describe(&self) -> String {
        match self {
            Refused::Syntax(what) => format!("syntax error: {what}"),
            Refused::Missing(what) => format!("{what} is not in this shell yet"),
        }
    }
}

// ---- reading a script into tokens ---------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(Word),
    /// Digits just before `<` or `>`: the descriptor redirected.
    Number(u32),
    Operator(&'static str),
}

/// The operators, longest first, so that `&&` is not read as `&`.
const OPERATORS: [&str; 18] = ["<<-", "&&", "||", ";;", "<<", ">>", "<&", ">&", "<>", ">|", "&", "|", ";", "<", ">", "(", ")", "\n"];

/// A here-document whose `<<` has been read, waiting for the end of
/// its line: the lines after that are its text.
struct Pending {
    /// The line that ends it.
    end: String,
    /// The delimiter was quoted (`<< 'END'`): the text is as written,
    /// not expanded.
    quoted: bool,
    /// `<<-`: tabs at the start of each line are taken away.
    tabs: bool,
}

struct Lexer {
    chars: Vec<char>,
    at: usize,
    /// After `<<` or `<<-` (`Some(tabs)`): the next word is a delimiter.
    delimiter: Option<bool>,
    pending: Vec<Pending>,
    /// The here-documents' texts, in the order of their `<<`s: the
    /// parser takes them in that order.
    heres: Vec<Word>,
}

impl Lexer {
    fn new(chars: Vec<char>) -> Lexer {
        Lexer { chars, at: 0, delimiter: None, pending: Vec::new(), heres: Vec::new() }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    /// The tokens, each with where it starts and ends in the script.
    fn tokens(&mut self) -> Result<Vec<(Token, usize, usize)>, Refused> {
        let mut tokens = Vec::new();
        loop {
            let start = self.at;
            match self.peek() {
                None => {
                    if let Some(pending) = self.pending.first() {
                        return Err(Refused::Syntax(format!("a here-document with no lines: nothing after the line with << {}", pending.end)));
                    }
                    return Ok(tokens);
                }
                Some(' ' | '\t') => self.at += 1,
                Some('\\') if self.peek_at(1) == Some('\n') => self.at += 2,
                Some('#') => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                Some(_) => {
                    if let Some(op) = OPERATORS.iter().find(|op| self.chars[self.at..].starts_with(&op.chars().collect::<Vec<_>>())) {
                        self.at += op.chars().count();
                        tokens.push((Token::Operator(op), start, self.at));
                        self.delimiter = match *op {
                            "<<" => Some(false),
                            "<<-" => Some(true),
                            _ => None,
                        };
                        if *op == "\n" {
                            // The here-documents begun on the line that
                            // just ended: their texts come next.
                            for pending in core::mem::take(&mut self.pending) {
                                let text = self.here_document(&pending)?;
                                self.heres.push(text);
                            }
                        }
                        continue;
                    }
                    let word = self.word()?;
                    if let Some(tabs) = self.delimiter.take() {
                        let (end, quoted) = delimiter(&word)?;
                        self.pending.push(Pending { end, quoted, tabs });
                    }
                    let number = word.plain().filter(|text| text.bytes().all(|b| b.is_ascii_digit()));
                    let token = match number {
                        Some(digits) if matches!(self.peek(), Some('<' | '>')) => {
                            Token::Number(digits.parse().map_err(|_| Refused::Syntax(format!("descriptor {digits}")))?)
                        }
                        _ => Token::Word(word),
                    };
                    tokens.push((token, start, self.at));
                }
            }
        }
    }

    /// A word, up to a blank or an operator outside quotes.
    fn word(&mut self) -> Result<Word, Refused> {
        let mut parts = Vec::new();
        let start = self.at;
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\n' | '|' | '&' | ';' | '<' | '>' | '(' | ')' => break,
                '\'' => {
                    self.at += 1;
                    let text = self.single_quoted()?;
                    push_text(&mut parts, &text, true);
                }
                '"' => {
                    self.at += 1;
                    self.double_quoted(&mut parts)?;
                }
                '\\' => {
                    self.at += 1;
                    match self.next() {
                        Some('\n') => {}
                        Some(c) => push_text(&mut parts, c.encode_utf8(&mut [0; 4]), true),
                        None => return Err(Refused::Syntax(String::from("a \\ at the end"))),
                    }
                }
                '$' => {
                    self.at += 1;
                    let part = self.dollar(false)?;
                    parts.push(part);
                }
                '`' => {
                    self.at += 1;
                    let script = self.backquoted()?;
                    parts.push(Part::Substitution { script, quoted: false });
                }
                '~' if self.at == start && matches!(self.peek_at(1), None | Some('/' | ' ' | '\t' | '\n' | ';' | '&' | '|' | ')')) => {
                    self.at += 1;
                    parts.push(Part::Home);
                }
                c => {
                    self.at += 1;
                    push_text(&mut parts, c.encode_utf8(&mut [0; 4]), false);
                }
            }
        }
        Ok(Word { parts })
    }

    /// A here-document's lines, from here up to the line that is its
    /// end: its text, as a word - quoted all through, so that it is not
    /// split or matched against file names, but with `$` and `` ` ``
    /// still working in it unless the delimiter was quoted.
    fn here_document(&mut self, pending: &Pending) -> Result<Word, Refused> {
        let mut text = String::new();
        loop {
            if self.at >= self.chars.len() {
                return Err(Refused::Syntax(format!("a here-document that does not end: no line {} after it", pending.end)));
            }
            let mut line: String = self.chars[self.at..].iter().take_while(|&&c| c != '\n').collect();
            self.at = (self.at + line.chars().count() + 1).min(self.chars.len());
            if pending.tabs {
                line = String::from(line.trim_start_matches('\t'));
            }
            if line == pending.end {
                break;
            }
            text.push_str(&line);
            text.push('\n');
        }
        if pending.quoted {
            return Ok(Word { parts: vec![Part::Quoted(text)] });
        }
        Lexer::new(text.chars().collect()).here_text()
    }

    /// An unquoted here-document's text: as inside double quotes, but
    /// a `"` is itself.
    fn here_text(&mut self) -> Result<Word, Refused> {
        let mut parts = vec![Part::Quoted(String::new())];
        while let Some(c) = self.next() {
            match c {
                '\\' => match self.next() {
                    Some('\n') => {}
                    Some(c @ ('$' | '`' | '\\')) => push_text(&mut parts, c.encode_utf8(&mut [0; 4]), true),
                    Some(c) => {
                        push_text(&mut parts, "\\", true);
                        push_text(&mut parts, c.encode_utf8(&mut [0; 4]), true);
                    }
                    None => push_text(&mut parts, "\\", true),
                },
                '$' => {
                    let part = self.dollar(true)?;
                    parts.push(part);
                }
                '`' => {
                    let script = self.backquoted()?;
                    parts.push(Part::Substitution { script, quoted: true });
                }
                c => push_text(&mut parts, c.encode_utf8(&mut [0; 4]), true),
            }
        }
        Ok(Word { parts })
    }

    /// After a `'`: up to the closing one.
    fn single_quoted(&mut self) -> Result<String, Refused> {
        let mut text = String::new();
        loop {
            match self.next() {
                Some('\'') => return Ok(text),
                Some(c) => text.push(c),
                None => return Err(Refused::Syntax(String::from("a ' with no ' after it"))),
            }
        }
    }

    /// After a `"`: up to the closing one.
    fn double_quoted(&mut self, parts: &mut Vec<Part>) -> Result<(), Refused> {
        let before = parts.len();
        loop {
            match self.next() {
                None => return Err(Refused::Syntax(String::from("a \" with no \" after it"))),
                Some('"') => {
                    // An empty "" is still a word: an empty quoted part.
                    // ("$@" with no arguments is not: it is no word.)
                    if parts.len() == before && !matches!(parts.last(), Some(Part::Quoted(_))) {
                        parts.push(Part::Quoted(String::new()));
                    }
                    return Ok(());
                }
                Some('\\') => match self.next() {
                    Some('\n') => {}
                    Some(c @ ('$' | '`' | '"' | '\\')) => push_text(parts, c.encode_utf8(&mut [0; 4]), true),
                    Some(c) => {
                        push_text(parts, "\\", true);
                        push_text(parts, c.encode_utf8(&mut [0; 4]), true);
                    }
                    None => return Err(Refused::Syntax(String::from("a \" with no \" after it"))),
                },
                Some('$') => {
                    let part = self.dollar(true)?;
                    parts.push(part);
                }
                Some('`') => {
                    let script = self.backquoted()?;
                    parts.push(Part::Substitution { script, quoted: true });
                }
                Some(c) => push_text(parts, c.encode_utf8(&mut [0; 4]), true),
            }
        }
    }

    /// After a `$`.
    fn dollar(&mut self, quoted: bool) -> Result<Part, Refused> {
        match self.peek() {
            Some('{') => {
                self.at += 1;
                self.braced(quoted)
            }
            Some('(') if self.peek_at(1) == Some('(') => {
                self.at += 2;
                let expression = self.arithmetic()?;
                Ok(Part::Arithmetic { expression, quoted })
            }
            Some('(') => {
                self.at += 1;
                let script = self.parenthesised()?;
                Ok(Part::Substitution { script, quoted })
            }
            Some(c) if c == '_' || c.is_ascii_alphabetic() => {
                let name = self.name();
                Ok(Part::Parameter { name, op: Op::Value, quoted })
            }
            Some(c @ ('0'..='9' | '?' | '#' | '@' | '*' | '$' | '!' | '-')) => {
                self.at += 1;
                Ok(Part::Parameter { name: c.to_string(), op: Op::Value, quoted })
            }
            // POSIX 2024's $'...': quoted, with C's backslash escapes.
            // Inside double quotes it is a `$` and a `'`.
            Some('\'') if !quoted => {
                self.at += 1;
                Ok(Part::Quoted(self.dollar_single_quoted()?))
            }
            // A `$` before anything else is itself.
            _ => Ok(if quoted { Part::Quoted(String::from("$")) } else { Part::Plain(String::from("$")) }),
        }
    }

    /// After `$'`: up to the closing `'`, its escapes made what they
    /// stand for (\n, \t, \\, \', \xHH, \277 in octal, \cX, ...).
    fn dollar_single_quoted(&mut self) -> Result<String, Refused> {
        let open = || Refused::Syntax(String::from("a $' with no ' after it"));
        let mut text = String::new();
        loop {
            match self.next().ok_or_else(open)? {
                '\'' => return Ok(text),
                '\\' => {
                    let c = self.next().ok_or_else(open)?;
                    match c {
                        'n' => text.push('\n'),
                        't' => text.push('\t'),
                        'r' => text.push('\r'),
                        'a' => text.push('\u{7}'),
                        'b' => text.push('\u{8}'),
                        'e' | 'E' => text.push('\u{1b}'),
                        'f' => text.push('\u{c}'),
                        'v' => text.push('\u{b}'),
                        '\\' | '\'' | '"' | '?' => text.push(c),
                        'c' => {
                            let x = self.next().ok_or_else(open)?;
                            text.push(char::from((x as u8) & 0x1f));
                        }
                        'x' => {
                            let mut value = 0u32;
                            let mut digits = 0;
                            while digits < 2 && self.peek().is_some_and(|d| d.is_ascii_hexdigit()) {
                                value = value * 16 + self.next().and_then(|d| d.to_digit(16)).unwrap_or(0);
                                digits += 1;
                            }
                            text.push(char::from_u32(value).unwrap_or('?'));
                        }
                        '0'..='7' => {
                            let mut value = c.to_digit(8).unwrap_or(0);
                            let mut digits = 1;
                            while digits < 3 && self.peek().is_some_and(|d| ('0'..='7').contains(&d)) {
                                value = value * 8 + self.next().and_then(|d| d.to_digit(8)).unwrap_or(0);
                                digits += 1;
                            }
                            text.push(char::from_u32(value & 0xff).unwrap_or('?'));
                        }
                        other => {
                            text.push('\\');
                            text.push(other);
                        }
                    }
                }
                c => text.push(c),
            }
        }
    }

    fn name(&mut self) -> String {
        let mut name = String::new();
        while let Some(c) = self.peek().filter(|&c| c == '_' || c.is_ascii_alphanumeric()) {
            name.push(c);
            self.at += 1;
        }
        name
    }

    /// After `${`.
    fn braced(&mut self, quoted: bool) -> Result<Part, Refused> {
        let unclosed = || Refused::Syntax(String::from("a ${ with no } after it"));
        let length = self.peek() == Some('#') && self.peek_at(1).is_some_and(|c| c != '}');
        if length {
            self.at += 1;
        }
        let name = match self.peek() {
            Some(c) if c == '_' || c.is_ascii_alphabetic() => self.name(),
            Some('0'..='9') => {
                let mut digits = String::new();
                while let Some(d) = self.peek().filter(char::is_ascii_digit) {
                    digits.push(d);
                    self.at += 1;
                }
                digits
            }
            Some(c @ ('?' | '#' | '@' | '*' | '$' | '!' | '-')) => {
                self.at += 1;
                c.to_string()
            }
            _ => return Err(Refused::Syntax(String::from("a ${...} with no name in it"))),
        };
        if length {
            return match self.next() {
                Some('}') => Ok(Part::Parameter { name, op: Op::Length, quoted }),
                _ => Err(unclosed()),
            };
        }
        if let Some(c @ ('%' | '#')) = self.peek() {
            self.at += 1;
            let longest = self.peek() == Some(c);
            if longest {
                self.at += 1;
            }
            // A pattern is one inside double quotes too: "${f##*/}".
            let pattern = self.word_to_brace(false)?;
            return Ok(Part::Parameter { name, op: Op::Remove { prefix: c == '#', longest, pattern }, quoted });
        }
        let colon = self.peek() == Some(':');
        if colon {
            self.at += 1;
        }
        let kind = match self.next() {
            Some('}') if !colon => return Ok(Part::Parameter { name, op: Op::Value, quoted }),
            Some(c @ ('-' | '=' | '+' | '?')) => c,
            None => return Err(unclosed()),
            Some(c) => return Err(Refused::Syntax(format!("'{c}' in ${{{name}...}}"))),
        };
        let word = self.word_to_brace(quoted)?;
        let op = match kind {
            '-' => Op::Default { colon, word },
            '=' => Op::Assign { colon, word },
            '?' => Op::Error { colon, word },
            _ => Op::Alternative { colon, word },
        };
        Ok(Part::Parameter { name, op, quoted })
    }

    /// The word in `${NAME-word}`, up to the `}` that closes it.
    ///
    /// Inside double quotes ("${X-word}") the word is as if in them: a `"`
    /// in it starts a quoted string of its own, as bash and dash read it
    /// ("${X-"'"}" is '); `'` is itself; a backslash keeps its meaning
    /// only before `$`, `` ` ``, `"`, `\` and `}`, and is itself before
    /// anything else ("${X-\'}" is \'). Outside them, `~` starting the
    /// word is $HOME, as starting any word.
    fn word_to_brace(&mut self, quoted: bool) -> Result<Word, Refused> {
        let mut parts = Vec::new();
        if !quoted && self.peek() == Some('~') && matches!(self.peek_at(1), Some('/' | '}')) {
            self.at += 1;
            parts.push(Part::Home);
        }
        loop {
            match self.next() {
                None => return Err(Refused::Syntax(String::from("a ${ with no } after it"))),
                Some('}') => return Ok(Word { parts }),
                Some('\'') if !quoted => {
                    let text = self.single_quoted()?;
                    push_text(&mut parts, &text, true);
                }
                Some('"') => self.double_quoted(&mut parts)?,
                Some('\\') if quoted => match self.next() {
                    Some('\n') => {}
                    Some(c @ ('$' | '`' | '"' | '\\' | '}')) => push_text(&mut parts, c.encode_utf8(&mut [0; 4]), true),
                    Some(c) => {
                        push_text(&mut parts, "\\", true);
                        push_text(&mut parts, c.encode_utf8(&mut [0; 4]), true);
                    }
                    None => return Err(Refused::Syntax(String::from("a \\ at the end"))),
                },
                Some('\\') => match self.next() {
                    Some(c) => push_text(&mut parts, c.encode_utf8(&mut [0; 4]), true),
                    None => return Err(Refused::Syntax(String::from("a \\ at the end"))),
                },
                Some('$') => {
                    let part = self.dollar(quoted)?;
                    parts.push(part);
                }
                Some(c) => push_text(&mut parts, c.encode_utf8(&mut [0; 4]), quoted),
            }
        }
    }

    /// After `$((`: the expression, up to the `))` that closes it.
    fn arithmetic(&mut self) -> Result<String, Refused> {
        // Where it ends as wordexp's check finds it: a parenthesis in
        // quotes or in a `${...}` is not one of its own (J108).
        match arithmetic_scan(&self.chars, self.at) {
            Scanned::End(end) => {
                let expression = self.chars[self.at..end - 2].iter().collect();
                self.at = end;
                Ok(expression)
            }
            Scanned::Command => Err(Refused::Syntax(String::from("a $(( closed by one ) only"))),
            Scanned::Open => Err(Refused::Syntax(String::from("a $(( with no )) after it"))),
        }
    }

    /// After `$(`: the script, up to the `)` the shell's grammar closes
    /// it at (`command_end`): not a `case` pattern's.
    fn parenthesised(&mut self) -> Result<String, Refused> {
        let start = self.at;
        let end = command_end(&self.chars, start).ok_or_else(|| Refused::Syntax(String::from("a $( with no ) after it")))?;
        self.at = end;
        Ok(self.chars[start..end - 1].iter().collect())
    }

    /// After a backquote: the script, up to the next one; `\``, `\\`
    /// and `\$` there are the character.
    fn backquoted(&mut self) -> Result<String, Refused> {
        let mut script = String::new();
        loop {
            match self.next() {
                None => return Err(Refused::Syntax(String::from("a ` with no ` after it"))),
                Some('`') => return Ok(script),
                Some('\\') => match self.next() {
                    Some(c @ ('`' | '\\' | '$')) => script.push(c),
                    Some(c) => {
                        script.push('\\');
                        script.push(c);
                    }
                    None => return Err(Refused::Syntax(String::from("a ` with no ` after it"))),
                },
                Some(c) => script.push(c),
            }
        }
    }
}

/// A here-document's delimiter, as the line that ends it is written:
/// quotes taken away; and whether there were any.
fn delimiter(word: &Word) -> Result<(String, bool), Refused> {
    let mut end = String::new();
    let mut quoted = false;
    for part in &word.parts {
        match part {
            Part::Plain(text) => end.push_str(text),
            Part::Quoted(text) => {
                end.push_str(text);
                quoted = true;
            }
            _ => return Err(Refused::Missing("a here-document's delimiter with $ or ` in it")),
        }
    }
    Ok((end, quoted))
}

/// Adds text to a word, to the last part if that is the same kind.
fn push_text(parts: &mut Vec<Part>, text: &str, quoted: bool) {
    match (parts.last_mut(), quoted) {
        (Some(Part::Quoted(last)), true) | (Some(Part::Plain(last)), false) => last.push_str(text),
        _ => parts.push(if quoted { Part::Quoted(String::from(text)) } else { Part::Plain(String::from(text)) }),
    }
}

// ---- the language: commands -----------------------------------------------

/// A script: and-or lists, run one after another.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Script {
    lists: Vec<AndOr>,
    /// Whether a `&` is anywhere in it.
    background: bool,
    /// Where in the text each of `lists` ends - after its `;`, `&` or
    /// new line: the text after an `alias` is read again with it
    /// (`Shell::run_text`).
    ends: Vec<usize>,
}

/// `a && b || c`: pipelines, each run or not by the status before it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AndOr {
    first: Pipeline,
    /// `true` for `&&`, `false` for `||`.
    rest: Vec<(bool, Pipeline)>,
    /// Ended by `&`: run in the background; the list as written.
    background: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Pipeline {
    negated: bool,
    commands: Vec<Cmd>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Cmd {
    Simple(Simple),
    /// `source`: the command as written, without its redirections (for
    /// a subshell, what is inside the parentheses) - what a copy of the
    /// shell runs when this one cannot.
    Compound { body: Compound, redirections: Vec<Redirect>, source: String },
    /// `name() command`; `source` the whole definition.
    Function { name: String, body: Box<Cmd>, source: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Compound {
    /// `{ list; }`
    Group(Vec<AndOr>),
    /// `( list )`: run by a copy of the shell, so that nothing it does
    /// changes this one.
    Subshell(Vec<AndOr>),
    /// `if list; then list; [elif list; then list;]... [else list;] fi`
    If { arms: Vec<(Vec<AndOr>, Vec<AndOr>)>, otherwise: Option<Vec<AndOr>> },
    /// `for name [in word...]; do list; done`: without `in`, "$@".
    For { name: String, words: Option<Vec<Word>>, body: Vec<AndOr> },
    /// `while list; do list; done`, and `until` (`until`).
    Loop { until: bool, condition: Vec<AndOr>, body: Vec<AndOr> },
    /// `case word in pattern|pattern) list;; ... esac`
    Case { word: Word, arms: Vec<(Vec<Word>, Vec<AndOr>)> },
}

/// `NAME=value ... word ... redirection ...`
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Simple {
    assignments: Vec<(String, Word)>,
    words: Vec<Word>,
    redirections: Vec<Redirect>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Redirect {
    fd: u32,
    kind: RedirectKind,
    target: Word,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RedirectKind {
    In,
    Out,
    Append,
    /// `>&` and `<&`: a number, or `-`.
    Copy,
    /// `<>`
    ReadWrite,
    /// `<<`, `<<-`: the target is the text.
    Here,
}

/// Reserved words that only end or continue a compound command: said
/// first in a command where nothing is open, a mistake.
const CLOSERS: [&str; 9] = ["then", "else", "elif", "fi", "do", "done", "esac", "}", "in"];

/// A script, read: its commands, or why it cannot be run.
pub fn parse(script: &str) -> Result<Script, Refused> {
    parse_with(script, &[])
}

/// A script read with `aliases` (name, text): a command's first word
/// that is one of them is read as its text (J121).
fn parse_with(script: &str, aliases: &[(String, String)]) -> Result<Script, Refused> {
    let chars: Vec<char> = script.chars().collect();
    let mut lexer = Lexer::new(chars.clone());
    let tokens = lexer.tokens()?;
    let mut parser = Parser {
        tokens,
        chars,
        at: 0,
        heres: lexer.heres.into_iter(),
        background: false,
        aliases: aliases.to_vec(),
        expanded: Vec::new(),
        alias_next: None,
        top: Some(Vec::new()),
    };
    let lists = parser.list(&[])?;
    match parser.peek() {
        None => Ok(Script { lists, background: parser.background, ends: parser.top.take().unwrap_or_default() }),
        Some(token) => Err(Refused::Syntax(format!("{} where a command should end", describe(token)))),
    }
}

/// A token, as said in a message.
fn describe(token: &Token) -> String {
    match token {
        Token::Operator("\n") => String::from("the end of a line"),
        Token::Operator(op) => format!("'{op}'"),
        Token::Number(n) => format!("'{n}'"),
        Token::Word(word) => format!("'{}'", word.plain().unwrap_or("a word")),
    }
}

struct Parser {
    tokens: Vec<(Token, usize, usize)>,
    chars: Vec<char>,
    at: usize,
    /// The here-documents' texts, for the `<<`s in order.
    heres: alloc::vec::IntoIter<Word>,
    /// A `&` was read.
    background: bool,
    /// The aliases a command's first word is read as (J121); each one
    /// being read, with the token where its text ends - inside it, it
    /// is not read again, so `alias ls='ls -F'` ends; and the token
    /// after an alias whose text ends in a blank, which is looked up
    /// too (`alias sudo='sudo '`), as POSIX has it.
    aliases: Vec<(String, String)>,
    expanded: Vec<(String, usize)>,
    alias_next: Option<usize>,
    /// While the top list is read: where each of its lists ends.
    top: Option<Vec<usize>>,
}

impl Parser {
    /// The command word at the token read next, read as its alias's
    /// text if it is one - again for what that text starts with, but
    /// never an alias inside its own text.
    fn expand_alias(&mut self) -> Result<(), Refused> {
        loop {
            let Some((Token::Word(word), start, end)) = self.tokens.get(self.at) else { return Ok(()) };
            let (start, end) = (*start, *end);
            let Some(name) = word.plain() else { return Ok(()) };
            let at = self.at;
            if self.expanded.iter().any(|(expanding, ends)| expanding == name && at < *ends) {
                return Ok(());
            }
            let Some((name, text)) = self.aliases.iter().find(|(alias, _)| alias == name).cloned() else { return Ok(()) };
            let mut lexer = Lexer::new(text.chars().collect());
            let tokens = lexer.tokens().map_err(|refused| match refused {
                Refused::Syntax(why) => Refused::Syntax(format!("in the alias {name}: {why}")),
                missing => missing,
            })?;
            if !lexer.heres.is_empty() {
                return Err(Refused::Missing("a here-document in an alias"));
            }
            // Its tokens stand where the alias's name stood: a function's
            // text, kept for copies of the shell, is the script as
            // written (copies are given the aliases too).
            let added = tokens.len();
            self.tokens.splice(at..=at, tokens.into_iter().map(|(token, _, _)| (token, start, end)));
            for (_, ends) in self.expanded.iter_mut().filter(|(_, ends)| *ends > at) {
                *ends = *ends + added - 1;
            }
            self.expanded.push((name, at + added));
            // The word after an alias ending in a blank is looked up too
            // - still, when the text starts with another alias.
            if let Some(next) = self.alias_next.as_mut().filter(|next| **next > at) {
                *next = *next + added - 1;
            }
            if text.ends_with([' ', '\t']) {
                self.alias_next = Some(at + added);
            }
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|(token, _, _)| token)
    }

    fn peek_at(&self, ahead: usize) -> Option<&Token> {
        self.tokens.get(self.at + ahead).map(|(token, _, _)| token)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.peek().cloned();
        self.at += 1;
        token
    }

    /// The next token's text, if it is a plain word: a reserved word
    /// where one may be.
    fn keyword(&self) -> Option<&str> {
        match self.peek() {
            Some(Token::Word(word)) => word.plain(),
            _ => None,
        }
    }

    fn skip_newlines(&mut self) {
        while self.peek() == Some(&Token::Operator("\n")) {
            self.at += 1;
        }
    }

    /// Where the next token starts in the script.
    fn here(&self) -> usize {
        self.tokens.get(self.at).map_or(self.chars.len(), |&(_, start, _)| start)
    }

    /// The script from `start` to the end of the last token read.
    fn source(&self, start: usize) -> String {
        let end = self.at.checked_sub(1).and_then(|n| self.tokens.get(n)).map_or(start, |&(_, _, end)| end);
        self.chars[start..end.max(start)].iter().collect()
    }

    /// What is found, for a message.
    fn found(&self) -> String {
        self.peek().map_or_else(|| String::from("the end"), describe)
    }

    /// Reserved word `keyword`, next, or a mistake.
    fn expect(&mut self, keyword: &str) -> Result<(), Refused> {
        if self.keyword() == Some(keyword) {
            self.at += 1;
            Ok(())
        } else {
            Err(Refused::Syntax(format!("{} where '{keyword}' should be", self.found())))
        }
    }

    fn expect_operator(&mut self, op: &'static str) -> Result<(), Refused> {
        if self.peek() == Some(&Token::Operator(op)) {
            self.at += 1;
            Ok(())
        } else {
            Err(Refused::Syntax(format!("{} where '{op}' should be", self.found())))
        }
    }

    /// And-or lists, separated by `;` or new lines, up to one of the
    /// reserved words `stops` said first in a command, a `)` or `;;`,
    /// or the end.
    fn list(&mut self, stops: &[&str]) -> Result<Vec<AndOr>, Refused> {
        // Only the outermost list's ends are kept: lists inside it take
        // none.
        let mut top = self.top.take();
        let lists = self.list_in(stops, &mut top);
        self.top = top;
        lists
    }

    fn list_in(&mut self, stops: &[&str], top: &mut Option<Vec<usize>>) -> Result<Vec<AndOr>, Refused> {
        let mut lists = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                None | Some(Token::Operator(")" | ";;")) => break,
                Some(Token::Word(word)) if word.plain().is_some_and(|text| stops.contains(&text)) => break,
                _ => {}
            }
            let start = self.here();
            lists.push(self.and_or()?);
            let ended = match self.peek() {
                Some(Token::Operator(";" | "\n")) => {
                    self.at += 1;
                    true
                }
                Some(Token::Operator("&")) => {
                    let text = self.source(start);
                    self.at += 1;
                    self.background = true;
                    if let Some(list) = lists.last_mut() {
                        list.background = Some(text);
                    }
                    true
                }
                _ => false,
            };
            if let Some(ends) = top.as_mut() {
                ends.push(if ended { self.here() } else { self.chars.len() });
            }
            if !ended {
                break;
            }
        }
        Ok(lists)
    }

    /// A list that must have something in it, before `keyword`.
    fn some_list(&mut self, stops: &[&str], keyword: &str) -> Result<Vec<AndOr>, Refused> {
        let list = self.list(stops)?;
        if list.is_empty() {
            return Err(Refused::Syntax(format!("{} where a command should be, before '{keyword}'", self.found())));
        }
        Ok(list)
    }

    fn and_or(&mut self) -> Result<AndOr, Refused> {
        let first = self.pipeline()?;
        let mut rest = Vec::new();
        while let Some(Token::Operator(op @ ("&&" | "||"))) = self.peek() {
            let and = *op == "&&";
            self.at += 1;
            self.skip_newlines();
            rest.push((and, self.pipeline()?));
        }
        Ok(AndOr { first, rest, background: None })
    }

    fn pipeline(&mut self) -> Result<Pipeline, Refused> {
        let negated = self.keyword() == Some("!");
        if negated {
            self.at += 1;
        }
        let mut commands = vec![self.command()?];
        while self.peek() == Some(&Token::Operator("|")) {
            self.at += 1;
            self.skip_newlines();
            commands.push(self.command()?);
        }
        Ok(Pipeline { negated, commands })
    }

    fn command(&mut self) -> Result<Cmd, Refused> {
        self.expand_alias()?;
        let start = self.here();
        let keyword = self.keyword().map(String::from);
        let body = match keyword.as_deref() {
            _ if self.peek() == Some(&Token::Operator("(")) => {
                self.at += 1;
                let inside = self.here();
                let list = self.some_list(&[], ")")?;
                let source = self.source(inside);
                self.expect_operator(")")?;
                let redirections = self.redirections()?;
                return Ok(Cmd::Compound { body: Compound::Subshell(list), redirections, source });
            }
            Some("if") => self.if_clause()?,
            Some(word @ ("while" | "until")) => {
                let until = word == "until";
                self.at += 1;
                let condition = self.some_list(&["do"], "do")?;
                self.expect("do")?;
                let body = self.some_list(&["done"], "done")?;
                self.expect("done")?;
                Compound::Loop { until, condition, body }
            }
            Some("for") => self.for_clause()?,
            Some("case") => self.case_clause()?,
            Some("{") => {
                self.at += 1;
                let list = self.some_list(&["}"], "}")?;
                self.expect("}")?;
                Compound::Group(list)
            }
            Some(closer) if CLOSERS.contains(&closer) => {
                return Err(Refused::Syntax(format!("'{closer}' where a command should be")));
            }
            Some(name)
                if is_name(name)
                    && self.peek_at(1) == Some(&Token::Operator("("))
                    && self.peek_at(2) == Some(&Token::Operator(")")) =>
            {
                let name = String::from(name);
                self.at += 3;
                self.skip_newlines();
                let body = self.command()?;
                if !matches!(body, Cmd::Compound { .. }) {
                    return Err(Refused::Syntax(format!("the function {name}'s body is not a compound command, such as {{ ...; }}")));
                }
                let source = self.source(start);
                return Ok(Cmd::Function { name, body: Box::new(body), source });
            }
            _ => return Ok(Cmd::Simple(self.simple()?)),
        };
        let source = self.source(start);
        let redirections = self.redirections()?;
        Ok(Cmd::Compound { body, redirections, source })
    }

    fn if_clause(&mut self) -> Result<Compound, Refused> {
        self.at += 1;
        let mut arms = Vec::new();
        loop {
            let condition = self.some_list(&["then"], "then")?;
            self.expect("then")?;
            let body = self.some_list(&["elif", "else", "fi"], "fi")?;
            arms.push((condition, body));
            match self.keyword() {
                Some("elif") => self.at += 1,
                Some("else") => {
                    self.at += 1;
                    let otherwise = self.some_list(&["fi"], "fi")?;
                    self.expect("fi")?;
                    return Ok(Compound::If { arms, otherwise: Some(otherwise) });
                }
                _ => {
                    self.expect("fi")?;
                    return Ok(Compound::If { arms, otherwise: None });
                }
            }
        }
    }

    fn for_clause(&mut self) -> Result<Compound, Refused> {
        self.at += 1;
        let name = match self.next() {
            Some(Token::Word(word)) if word.plain().is_some_and(is_name) => String::from(word.plain().unwrap_or_default()),
            _ => return Err(Refused::Syntax(String::from("no name after 'for'"))),
        };
        let mut words = None;
        if self.peek() == Some(&Token::Operator(";")) {
            self.at += 1;
        } else {
            self.skip_newlines();
            if self.keyword() == Some("in") {
                self.at += 1;
                let mut list = Vec::new();
                while let Some(Token::Word(word)) = self.peek() {
                    list.push(word.clone());
                    self.at += 1;
                }
                match self.next() {
                    Some(Token::Operator(";" | "\n")) => {}
                    _ => return Err(Refused::Syntax(String::from("no ';' or new line after a for's words"))),
                }
                words = Some(list);
            }
        }
        self.skip_newlines();
        self.expect("do")?;
        let body = self.some_list(&["done"], "done")?;
        self.expect("done")?;
        Ok(Compound::For { name, words, body })
    }

    fn case_clause(&mut self) -> Result<Compound, Refused> {
        self.at += 1;
        let word = match self.next() {
            Some(Token::Word(word)) => word,
            _ => return Err(Refused::Syntax(String::from("no word after 'case'"))),
        };
        self.skip_newlines();
        self.expect("in")?;
        let mut arms = Vec::new();
        loop {
            self.skip_newlines();
            if self.keyword() == Some("esac") {
                self.at += 1;
                return Ok(Compound::Case { word, arms });
            }
            if self.peek() == Some(&Token::Operator("(")) {
                self.at += 1;
            }
            let mut patterns = Vec::new();
            loop {
                match self.next() {
                    Some(Token::Word(pattern)) => patterns.push(pattern),
                    other => {
                        let found = other.as_ref().map_or_else(|| String::from("the end"), describe);
                        return Err(Refused::Syntax(format!("{found} where a case's pattern should be")));
                    }
                }
                if self.peek() != Some(&Token::Operator("|")) {
                    break;
                }
                self.at += 1;
            }
            self.expect_operator(")")?;
            let body = self.list(&["esac"])?;
            arms.push((patterns, body));
            if self.peek() == Some(&Token::Operator(";;")) {
                self.at += 1;
            } else {
                self.skip_newlines();
                self.expect("esac")?;
                return Ok(Compound::Case { word, arms });
            }
        }
    }

    /// The redirections after a compound command.
    fn redirections(&mut self) -> Result<Vec<Redirect>, Refused> {
        let mut redirections = Vec::new();
        loop {
            match self.peek().cloned() {
                Some(Token::Number(fd)) => {
                    self.at += 1;
                    let Some(Token::Operator(op)) = self.next() else {
                        return Err(Refused::Syntax(format!("the descriptor {fd} with no redirection after it")));
                    };
                    self.redirect(&mut redirections, Some(fd), op)?;
                }
                Some(Token::Operator(op @ ("<" | ">" | ">>" | ">|" | "<&" | ">&" | "<<" | "<<-" | "<>"))) => {
                    self.at += 1;
                    self.redirect(&mut redirections, None, op)?;
                }
                _ => return Ok(redirections),
            }
        }
    }

    fn simple(&mut self) -> Result<Simple, Refused> {
        let mut simple = Simple::default();
        loop {
            if self.alias_next.is_some_and(|next| next == self.at) {
                self.alias_next = None;
                self.expand_alias()?;
            }
            match self.peek().cloned() {
                Some(Token::Word(word)) => {
                    self.at += 1;
                    if simple.words.is_empty() {
                        if let Some(assignment) = assignment(&word) {
                            simple.assignments.push(assignment);
                            continue;
                        }
                    }
                    simple.words.push(word);
                }
                Some(Token::Number(fd)) => {
                    self.at += 1;
                    let Some(Token::Operator(op)) = self.next() else {
                        return Err(Refused::Syntax(format!("the descriptor {fd} with no redirection after it")));
                    };
                    self.redirect(&mut simple.redirections, Some(fd), op)?;
                }
                Some(Token::Operator(op @ ("<" | ">" | ">>" | ">|" | "<&" | ">&" | "<<" | "<<-" | "<>"))) => {
                    self.at += 1;
                    self.redirect(&mut simple.redirections, None, op)?;
                }
                Some(Token::Operator("(")) if !simple.words.is_empty() => {
                    return Err(Refused::Syntax(String::from("'(' in the middle of a command")));
                }
                _ => break,
            }
        }
        if simple.words.is_empty() && simple.assignments.is_empty() && simple.redirections.is_empty() {
            return Err(Refused::Syntax(format!("{} where a command should be", self.found())));
        }
        Ok(simple)
    }

    fn redirect(&mut self, redirections: &mut Vec<Redirect>, fd: Option<u32>, op: &'static str) -> Result<(), Refused> {
        let (default, kind) = match op {
            "<" => (0, RedirectKind::In),
            ">" | ">|" => (1, RedirectKind::Out),
            ">>" => (1, RedirectKind::Append),
            "<&" => (0, RedirectKind::Copy),
            ">&" => (1, RedirectKind::Copy),
            "<>" => (0, RedirectKind::ReadWrite),
            _ => (0, RedirectKind::Here),
        };
        match self.next() {
            Some(Token::Word(_)) if kind == RedirectKind::Here => {
                // The delimiter: the lexer has the text it ended.
                let text = self.heres.next().ok_or_else(|| Refused::Syntax(String::from("a here-document with no text")))?;
                redirections.push(Redirect { fd: fd.unwrap_or(default), kind, target: text });
                Ok(())
            }
            Some(Token::Word(target)) => {
                if kind == RedirectKind::Copy && !target.plain().is_some_and(|t| t == "-" || t.bytes().all(|b| b.is_ascii_digit())) {
                    return Err(Refused::Missing("a redirection to a file with >&"));
                }
                redirections.push(Redirect { fd: fd.unwrap_or(default), kind, target });
                Ok(())
            }
            other => Err(Refused::Syntax(format!(
                "{} after '{op}', where a file should be",
                other.as_ref().map_or_else(|| String::from("the end"), describe)
            ))),
        }
    }
}

/// `NAME=value`, plain before the `=`: the name and the value's word.
fn assignment(word: &Word) -> Option<(String, Word)> {
    let Some(Part::Plain(first)) = word.parts.first() else { return None };
    let equals = first.find('=')?;
    let name = &first[..equals];
    if !is_name(name) {
        return None;
    }
    let mut parts = word.parts.clone();
    let rest = String::from(&first[equals + 1..]);
    if rest.is_empty() {
        parts.remove(0);
    } else {
        parts[0] = Part::Plain(rest);
    }
    Some((String::from(name), Word { parts }))
}

fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic()) && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

// ---- patterns ---------------------------------------------------------------

/// Whether `text` matches `pattern`: `*`, `?` and `[...]` where not
/// quoted, every other character itself. (case, `${NAME%pattern}`.)
fn matches(pattern: &[(char, bool)], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    // The last `*`, and where in the text it was tried up to.
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        let step = match pattern.get(p) {
            Some(&('*', false)) => {
                star = Some((p, t));
                p += 1;
                continue;
            }
            Some(&('?', false)) => Some(p + 1),
            Some(&('[', false)) => match bracket(pattern, p, text[t]) {
                Some((true, next)) => Some(next),
                Some((false, _)) => None,
                // No `]`: the `[` is itself.
                None => (text[t] == '[').then_some(p + 1),
            },
            Some(&(c, _)) => (c == text[t]).then_some(p + 1),
            None => None,
        };
        match (step, star) {
            (Some(next), _) => {
                p = next;
                t += 1;
            }
            (None, Some((at, tried))) => {
                p = at + 1;
                t = tried + 1;
                star = Some((at, tried + 1));
            }
            (None, None) => return false,
        }
    }
    pattern[p..].iter().all(|&c| c == ('*', false))
}

/// The paths that match `pattern` - as `System::glob` is asked: a
/// backslash makes the next character itself - for a system with no
/// glob of its own (the keyboard's shell, J82). `list(directory)`
/// gives a directory's names, each with whether it is a directory
/// itself; `directory` is as the pattern wrote it: "" for the current
/// one, "/" for the root, "docs/" and so on. None: it cannot be read.
///
/// Each part between slashes is matched against the names of the
/// directories the parts before it found; a part with no wildcard
/// must be there as written. A name starting with `.` is matched only
/// by a part that starts with one (POSIX 2.13.3). Sorted; empty if
/// nothing matches.
pub fn glob(pattern: &str, list: &mut dyn FnMut(&str) -> Option<Vec<(String, bool)>>) -> Vec<String> {
    let mut chars = Vec::new();
    let mut escaped = pattern.chars();
    while let Some(c) = escaped.next() {
        match c {
            '\\' => chars.extend(escaped.next().map(|c| (c, true))),
            c => chars.push((c, false)),
        }
    }
    let absolute = chars.first() == Some(&('/', false));
    let directories_only = chars.last().is_some_and(|&(c, _)| c == '/');
    let parts: Vec<&[(char, bool)]> = chars.split(|&(c, _)| c == '/').filter(|part| !part.is_empty()).collect();
    let mut found = vec![String::from(if absolute { "/" } else { "" })];
    for (n, part) in parts.iter().enumerate() {
        let last = n + 1 == parts.len();
        let wild = part.iter().any(|&(c, quoted)| !quoted && matches!(c, '*' | '?' | '['));
        let literal: String = part.iter().map(|&(c, _)| c).collect();
        let mut next = Vec::new();
        for base in &found {
            let Some(mut names) = list(base) else { continue };
            names.sort();
            for (name, directory) in names {
                if (!last || directories_only) && !directory {
                    continue;
                }
                let fits = if wild {
                    let text: Vec<char> = name.chars().collect();
                    (!name.starts_with('.') || part[0].0 == '.') && matches(part, &text)
                } else {
                    name == literal
                };
                if fits {
                    next.push(format!("{base}{name}{}", if last { "" } else { "/" }));
                }
            }
        }
        found = next;
    }
    if parts.is_empty() {
        return Vec::new();
    }
    if directories_only {
        for path in &mut found {
            path.push('/');
        }
    }
    found.sort();
    found
}

/// `[...]` at `at` in the pattern: whether `c` is in it, and where the
/// pattern goes on after it; None if it has no `]`.
fn bracket(pattern: &[(char, bool)], at: usize, c: char) -> Option<(bool, usize)> {
    let mut i = at + 1;
    let negated = matches!(pattern.get(i), Some(&('!' | '^', false)));
    if negated {
        i += 1;
    }
    let first = i;
    let mut found = false;
    loop {
        let &(here, quoted) = pattern.get(i)?;
        if here == ']' && !quoted && i > first {
            return Some((found != negated, i + 1));
        }
        match (pattern.get(i + 1), pattern.get(i + 2)) {
            (Some(&('-', false)), Some(&(high, _))) if high != ']' => {
                found |= (here..=high).contains(&c);
                i += 3;
            }
            _ => {
                found |= here == c;
                i += 1;
            }
        }
    }
}

// ---- arithmetic -------------------------------------------------------------

/// `$((...))`: whole numbers, with C's operators but assignment and
/// `?:`; a name, or `$NAME`, is the variable's value (0 if unset or
/// empty).
struct Arithmetic<'a> {
    tokens: Vec<Atom>,
    at: usize,
    lookup: &'a dyn Fn(&str) -> Option<String>,
    /// Parentheses open around where the parser is: each is two calls
    /// deeper, so how many is limited (NESTING_MAX).
    nesting: usize,
}

/// The most parentheses an arithmetic expression may nest: 1000, two
/// calls each - well inside even a thread's smaller stack. libc-test's
/// deepest is 300; past this, an error instead of a stack overflow.
const NESTING_MAX: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Atom {
    Number(i64),
    Name(String),
    Operator(&'static str),
}

/// The binary operators, from the loosest to the tightest.
const LEVELS: [&[&str]; 10] =
    [&["||"], &["&&"], &["|"], &["^"], &["&"], &["==", "!="], &["<=", ">=", "<", ">"], &["<<", ">>"], &["+", "-"], &["*", "/", "%"]];
const ARITHMETIC_OPERATORS: [&str; 22] =
    ["<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "<", ">", "+", "-", "*", "/", "%", "(", ")", "!", "~", "&", "|", "^"];

/// A number as C writes one: `0x1f`, `017`, `15`.
fn number(text: &str) -> Option<i64> {
    let text = text.trim();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let value = if let Some(hex) = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16).ok()?
    } else if digits.len() > 1 && digits.starts_with('0') {
        i64::from_str_radix(&digits[1..], 8).ok()?
    } else {
        digits.parse().ok()?
    };
    Some(if negative { value.wrapping_neg() } else { value })
}

fn arithmetic(expression: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Result<i64, String> {
    let chars: Vec<char> = expression.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            tokens.push(Atom::Number(number(&text).ok_or_else(|| format!("{text}: not a number"))?));
        } else if c == '_' || c.is_ascii_alphabetic() || c == '$' {
            if c == '$' {
                i += 1;
                if chars.get(i) == Some(&'(') {
                    return Err(String::from("a command substitution in $((...)) is not in this shell yet"));
                }
            }
            let braced = chars.get(i) == Some(&'{');
            if braced {
                i += 1;
            }
            let start = i;
            while i < chars.len() && (chars[i] == '_' || chars[i].is_ascii_alphanumeric()) {
                i += 1;
            }
            if start == i && i < chars.len() && "?#".contains(chars[i]) {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            if braced {
                if chars.get(i) != Some(&'}') {
                    return Err(String::from("a ${ with no } after it"));
                }
                i += 1;
            }
            if name.is_empty() {
                return Err(String::from("a $ with no name after it"));
            }
            tokens.push(Atom::Name(name));
        } else {
            let rest: String = chars[i..].iter().collect();
            match ARITHMETIC_OPERATORS.iter().find(|op| rest.starts_with(**op)) {
                Some(op) => {
                    i += op.len();
                    tokens.push(Atom::Operator(op));
                }
                None if c == '=' => return Err(String::from("assignment in $((...)) is not in this shell yet")),
                None => return Err(format!("'{c}' is not an operator")),
            }
        }
    }
    let mut parser = Arithmetic { tokens, at: 0, lookup, nesting: 0 };
    let value = parser.binary(0)?;
    match parser.tokens.get(parser.at) {
        None => Ok(value),
        Some(token) => Err(format!("{token:?} where the expression should end")),
    }
}

impl Arithmetic<'_> {
    /// An expression of operators at least as tight as LEVELS[`min`]
    /// (0 is the loosest, `||`), by precedence climbing: one call deeper
    /// for each operator met, not one for each level - so a parenthesis
    /// costs two calls (`unary`, then this), and a deep expression a
    /// small stack. Left-associative: the right operand takes only
    /// tighter operators.
    fn binary(&mut self, min: usize) -> Result<i64, String> {
        let mut left = self.unary()?;
        while let Some(&Atom::Operator(op)) = self.tokens.get(self.at) {
            let Some(level) = LEVELS.iter().position(|ops| ops.contains(&op)) else {
                break;
            };
            if level < min {
                break;
            }
            self.at += 1;
            let right = self.binary(level + 1)?;
            left = match op {
                "||" => i64::from(left != 0 || right != 0),
                "&&" => i64::from(left != 0 && right != 0),
                "|" => left | right,
                "^" => left ^ right,
                "&" => left & right,
                "==" => i64::from(left == right),
                "!=" => i64::from(left != right),
                "<=" => i64::from(left <= right),
                ">=" => i64::from(left >= right),
                "<" => i64::from(left < right),
                ">" => i64::from(left > right),
                "<<" => left.wrapping_shl(right as u32),
                ">>" => left.wrapping_shr(right as u32),
                "+" => left.wrapping_add(right),
                "-" => left.wrapping_sub(right),
                "*" => left.wrapping_mul(right),
                _ if right == 0 => return Err(String::from("division by zero")),
                "/" => left.wrapping_div(right),
                _ => left.wrapping_rem(right),
            };
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<i64, String> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        match token {
            Some(Atom::Number(n)) => Ok(n),
            Some(Atom::Name(name)) => match (self.lookup)(&name) {
                None => Ok(0),
                Some(value) if value.trim().is_empty() => Ok(0),
                Some(value) => number(&value).ok_or_else(|| format!("{name}: {value}: not a number")),
            },
            Some(Atom::Operator("-")) => Ok(self.unary()?.wrapping_neg()),
            Some(Atom::Operator("+")) => self.unary(),
            Some(Atom::Operator("!")) => Ok(i64::from(self.unary()? == 0)),
            Some(Atom::Operator("~")) => Ok(!self.unary()?),
            Some(Atom::Operator("(")) => {
                self.nesting += 1;
                if self.nesting > NESTING_MAX {
                    return Err(format!("parentheses nested deeper than {NESTING_MAX}"));
                }
                let value = self.binary(0)?;
                self.nesting -= 1;
                match self.tokens.get(self.at) {
                    Some(Atom::Operator(")")) => {
                        self.at += 1;
                        Ok(value)
                    }
                    _ => Err(String::from("a ( with no ) after it")),
                }
            }
            Some(other) => Err(format!("{other:?} where a number should be")),
            None => Err(String::from("the end where a number should be")),
        }
    }
}

// ---- the shell -------------------------------------------------------------

#[derive(Debug, Clone)]
struct Variable {
    name: String,
    value: String,
    exported: bool,
}

struct Function {
    name: String,
    body: Cmd,
    /// The definition as written: what a copy of the shell is given.
    source: String,
}

/// What `break`, `continue` and `return` leave for the commands around
/// them to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// Out of this many loops.
    Break(u32),
    /// To the next round of the loop this many out.
    Continue(u32),
    Return,
}

/// A shell: its variables, functions, arguments and options, and the
/// system it runs commands on.
pub struct Shell<S: System> {
    pub system: S,
    variables: Vec<Variable>,
    functions: Vec<Function>,
    /// `alias` (J121): each name and the text it is read as.
    aliases: Vec<(String, String)>,
    /// An `alias` or `unalias` ran: the rest of the script is read again.
    aliases_changed: bool,
    /// `trap` (J120): each signal's command (0 EXIT); an empty one, the
    /// signal ignored.
    traps: Vec<(i32, String)>,
    /// A trap's command is running: no trap runs inside another.
    trapping: bool,
    /// `readonly` (J122): names that may not change, set or not.
    readonly: Vec<String>,
    /// `local` (J123): for each function running, the variables it made
    /// its own, and what each was before (None: not set).
    locals: Vec<Vec<(String, Option<Variable>)>>,
    /// `getopts` (J122): OPTIND as it was last left, and where in that
    /// argument the next option is (1: after its '-').
    getopts: (String, usize),
    /// `umask` (J122).
    umask: u32,
    /// `set -o pipefail` (J123): a pipeline's status is its last
    /// command's that failed, 0 if none did.
    pipefail: bool,
    /// How deeply `run` is inside itself: at 1 a script's shell ends, and
    /// its EXIT trap runs.
    running: u32,
    /// `$0`, and `$1` on.
    zero: String,
    arguments: Vec<String>,
    /// `$?`
    status: i32,
    /// `set -e`: stop at a command that fails.
    errexit: bool,
    /// Whether expanding a variable that is not set is an error (`set
    /// -u`'s rule; wordexp's WRDE_UNDEF): the first such name, kept in
    /// `unset_used` by `expand` and reported by `fields_of_checked`.
    nounset: bool,
    unset_used: Option<String>,
    /// For wordexp: a variable not set is reported, not said.
    quiet_unset: bool,
    /// For wordexp without WRDE_SHOWERR: no error is said at all.
    quiet: bool,
    /// `${NAME?word}` failed (wordexp's WRDE_SYNTAX, not WRDE_BADVAL).
    error_said: bool,
    /// `set -x`: each command said on standard error before it runs.
    xtrace: bool,
    /// Set by `exit`, or by `set -e` stopping: the shell's status.
    exited: Option<i32>,
    control: Option<Flow>,
    /// How many loops are running, and functions, and conditions (an
    /// if's or a while's, where set -e does not stop the shell).
    loops: u32,
    calls: u32,
    conditions: u32,
    /// The status of the last command substitution in the command
    /// being expanded: a command with no words has it as its own.
    substituted: Option<i32>,
    /// An expansion failed (`$((1/0))`): the command is not run.
    failed: bool,
    /// At the keyboard (J82): an error that ends a script's shell (an
    /// expansion that failed, `${X?}`) ends only the line typed.
    interactive: bool,
    /// The line typed was ended so: nothing more of it runs.
    aborted: bool,
    /// How many `.` and `source` scripts are running inside each other.
    dots: u32,
    /// `set -m`, if the system took it (sh-jobs-2).
    monitor: bool,
}

/// The most `.` and `source` scripts running inside each other: deep
/// enough for any real use, and a script that reads itself stops
/// instead of running for ever.
const DOTS_MAX: u32 = 4;
/// How deep functions may call functions. Each call is a few nested
/// calls of this code, on the stack: a function that calls itself for
/// ever would end the shell - the keyboard's, too - by running out of
/// it. 200 deep is far past what scripts do (bash's recursion tests go
/// 100 deep), and well inside even a host test thread's 2 MiB
/// (`functions_called_too_deep_stop`).
const CALLS_MAX: u32 = 200;

/// The builtins that change the shell itself: run here, always.
const SPECIAL: [&str; 18] = [
    "cd", "exit", "export", "unset", "set", "shift", "read", "eval", "return", "break", "continue", ".", "source", "exec", "trap", "readonly",
    "local", "times",
];
/// The other builtins: run here when alone or with redirections, and by
/// another copy of the shell in a pipeline. (`alias`, `getopts`, `umask`
/// and `hash` change this shell too - in a pipeline, as POSIX allows,
/// only the copy's.)
// `wait` and `jobs` (J84): regular builtins, so that the keyboard's
// shell's own commands of those names come first (`System::owns`).
const REGULAR: [&str; 19] = [
    ":", "true", "false", "echo", "printf", "pwd", "test", "[", "alias", "unalias", "getopts", "command", "type", "umask", "ulimit", "hash",
    "wait", "jobs", "kill",
];
/// The reserved words, as `type` and `command -v` name them.
const KEYWORDS: [&str; 16] = ["if", "then", "else", "elif", "fi", "while", "until", "for", "do", "done", "case", "esac", "in", "{", "}", "!"];

/// `ulimit`'s options: the letter, the resource (getrlimit's number),
/// the unit a value is counted in (bytes), and what `-a` calls it.
const LIMITS: [(char, i32, u64, &str); 7] = [
    ('t', 0, 1, "cpu time (seconds)"),
    ('f', 1, 512, "file size (blocks)"),
    ('d', 2, 1024, "data seg size (kbytes)"),
    ('s', 3, 1024, "stack size (kbytes)"),
    ('c', 4, 512, "core file size (blocks)"),
    ('n', 7, 1, "open files"),
    ('v', 9, 1024, "virtual memory (kbytes)"),
];

/// The builtins' names: for Tab at the keyboard's shell (J83).
pub fn builtins() -> impl Iterator<Item = &'static str> {
    SPECIAL.iter().chain(REGULAR.iter()).copied()
}

/// Whether `name` is one of this shell's builtins.
pub fn is_builtin(name: &str) -> bool {
    SPECIAL.contains(&name) || REGULAR.contains(&name)
}

/// Where a byte that is not UTF-8 is kept in the shell's text. The shell
/// holds its words and variables as Rust strings, which can only be UTF-8;
/// a byte that is not - always 0x80 to 0xFF, ASCII being UTF-8 - is kept
/// as one character of Unicode's last private-use plane, U+10FF00 plus
/// the byte (U+10FF80 to U+10FFFF), and goes back to being that byte
/// wherever the shell's text becomes bytes: written out, a `printf` value,
/// a here-document (`text_bytes`). As Python's "surrogateescape", without
/// surrogates, which a Rust string cannot hold. Field splitting and
/// patterns see one character, never a separator.
///
/// So that this is never ambiguous, a real character of U+10FF00 to
/// U+10FFFF in what comes in is kept the same way, as its four UTF-8
/// bytes (F4 8F BC-BF xx, each 0x80 or more): every character of that
/// range in the shell's text means "this byte", and what goes out is
/// exactly what came in.
const BYTE_BASE: u32 = 0x10FF00;

/// Bytes as the shell's text: UTF-8 as it is, each other byte - and each
/// byte of a character of U+10FF00 to U+10FFFF - as its character
/// (BYTE_BASE).
pub fn text_from_bytes(bytes: &[u8]) -> String {
    fn keep(out: &mut String, text: &str) {
        for c in text.chars() {
            if u32::from(c) >= BYTE_BASE {
                for &byte in c.encode_utf8(&mut [0u8; 4]).as_bytes() {
                    out.push(char::from_u32(BYTE_BASE + u32::from(byte)).unwrap_or(char::REPLACEMENT_CHARACTER));
                }
            } else {
                out.push(c);
            }
        }
    }
    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        match core::str::from_utf8(rest) {
            Ok(text) => {
                keep(&mut out, text);
                return out;
            }
            Err(error) => {
                let (good, after) = rest.split_at(error.valid_up_to());
                keep(&mut out, core::str::from_utf8(good).unwrap_or_default());
                let bad = error.error_len().unwrap_or(after.len());
                for &byte in &after[..bad] {
                    out.push(char::from_u32(BYTE_BASE + u32::from(byte)).unwrap_or(char::REPLACEMENT_CHARACTER));
                }
                rest = &after[bad..];
            }
        }
    }
}

/// The shell's text as the bytes it stands for: each kept byte (BYTE_BASE)
/// itself again, everything else its UTF-8.
pub fn text_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        match u32::from(c).checked_sub(BYTE_BASE) {
            Some(byte @ 0x80..=0xFF) => out.push(byte as u8),
            _ => out.extend_from_slice(c.encode_utf8(&mut [0u8; 4]).as_bytes()),
        }
    }
    out
}

/// The shell's text as text again, for what takes text rather than bytes -
/// a file's name, a program's arguments: its kept bytes put back, so a
/// real U+10FFxx is itself again; a byte that is not UTF-8 is then
/// U+FFFD, TheTaaJ's names and arguments being UTF-8.
pub fn outside(text: &str) -> String {
    if text.chars().all(|c| u32::from(c) < BYTE_BASE) {
        return String::from(text);
    }
    String::from_utf8_lossy(&text_bytes(text)).into_owned()
}

/// The `printf` builtin's work: `format` with its escapes and
/// conversions (%s %b %c %d %i %u %o %x %X %%, with flags, width and
/// precision), used again while values are left, as POSIX has it. False
/// if a number was not one.
///
/// Bytes, not text: `\NNN` is one byte, the octal number's, as in C and
/// every shell - `printf '\303\251'` writes C3 A9, the two bytes of "é"
/// in UTF-8, not the characters U+00C3 U+00A9 (four bytes; found by
/// MaK-WSL). A number over 0o377 (`\777`) keeps its low eight bits, as
/// bash and dash do (they store it in a `char`). Text - the format's
/// own and every argument - goes out as its UTF-8 bytes.
fn printf(format: &str, values: &[String]) -> (Vec<u8>, bool) {
    let mut out: Vec<u8> = Vec::new();
    // A character, as its UTF-8 bytes - or a kept byte, as itself.
    fn put(out: &mut Vec<u8>, c: char) {
        let mut buffer = [0u8; 4];
        out.extend_from_slice(&text_bytes(c.encode_utf8(&mut buffer)));
    }
    let mut ok = true;
    let mut next = 0;
    let chars: Vec<char> = format.chars().collect();
    loop {
        let mut used = false;
        let mut i = 0;
        while i < chars.len() {
            match chars[i] {
                '\\' => {
                    i += 1;
                    match chars.get(i) {
                        Some('n') => out.push(b'\n'),
                        Some('t') => out.push(b'\t'),
                        Some('r') => out.push(b'\r'),
                        Some('\\') => out.push(b'\\'),
                        Some('a') => out.push(0x07),
                        Some('b') => out.push(0x08),
                        Some('f') => out.push(0x0c),
                        Some('v') => out.push(0x0b),
                        Some(&c) if c.is_digit(8) => {
                            let mut value = 0;
                            let mut n = 0;
                            while n < 3 && chars.get(i).is_some_and(|d| d.is_digit(8)) {
                                value = value * 8 + chars[i].to_digit(8).unwrap_or(0);
                                i += 1;
                                n += 1;
                            }
                            i -= 1;
                            // One byte: the low eight bits (see above).
                            out.push((value & 0xFF) as u8);
                        }
                        Some(&c) => {
                            out.push(b'\\');
                            put(&mut out, c);
                        }
                        None => out.push(b'\\'),
                    }
                    i += 1;
                }
                '%' if chars.get(i + 1) == Some(&'%') => {
                    out.push(b'%');
                    i += 2;
                }
                '%' => {
                    let start = i;
                    i += 1;
                    while chars.get(i).is_some_and(|c| "-+ #0".contains(*c)) {
                        i += 1;
                    }
                    while chars.get(i).is_some_and(char::is_ascii_digit) {
                        i += 1;
                    }
                    if chars.get(i) == Some(&'.') {
                        i += 1;
                        while chars.get(i).is_some_and(char::is_ascii_digit) {
                            i += 1;
                        }
                    }
                    let Some(&conversion) = chars.get(i) else {
                        chars[start..].iter().for_each(|&c| put(&mut out, c));
                        break;
                    };
                    i += 1;
                    let spec: String = chars[start + 1..i - 1].iter().collect();
                    let value = values.get(next).map_or("", String::as_str);
                    if next < values.len() {
                        next += 1;
                    }
                    used = true;
                    let (left, zero, rest) = (spec.contains('-'), spec.starts_with('0') || spec.contains("+0") || spec.contains(" 0"), spec.trim_start_matches(['-', '+', ' ', '#', '0']));
                    let (width, precision) = match rest.split_once('.') {
                        Some((w, p)) => (w.parse::<usize>().unwrap_or(0), Some(p.parse::<usize>().unwrap_or(0))),
                        None => (rest.parse::<usize>().unwrap_or(0), None),
                    };
                    let body: Vec<u8> = match conversion {
                        's' => text_bytes(&precision.map_or(String::from(value), |p| value.chars().take(p).collect())),
                        // Its argument's escapes, as bytes too.
                        'b' => printf(value, &[]).0,
                        // The argument's first character, whole.
                        'c' => text_bytes(&value.chars().next().map(String::from).unwrap_or_default()),
                        'd' | 'i' | 'u' | 'o' | 'x' | 'X' => {
                            let number = if value.is_empty() {
                                Some(0)
                            } else if let Some(c) = value.strip_prefix(['\'', '"']).and_then(|v| v.chars().next()) {
                                Some(c as i64)
                            } else {
                                number(value)
                            };
                            let number = number.unwrap_or_else(|| {
                                ok = false;
                                0
                            });
                            match conversion {
                                'o' => format!("{:o}", number),
                                'x' => format!("{:x}", number),
                                'X' => format!("{:X}", number),
                                _ if spec.contains('+') && number >= 0 => format!("+{number}"),
                                _ => number.to_string(),
                            }
                            .into_bytes()
                        }
                        _ => {
                            chars[start..i].iter().for_each(|&c| put(&mut out, c));
                            continue;
                        }
                    };
                    // The width counts characters where the body is text,
                    // as before; bytes where `%b` made bytes that are not.
                    let shown = core::str::from_utf8(&body).map_or(body.len(), |text| text.chars().count());
                    let pad = width.saturating_sub(shown);
                    if left {
                        out.extend_from_slice(&body);
                        out.extend(core::iter::repeat_n(b' ', pad));
                    } else if zero && conversion != 's' && conversion != 'c' {
                        let signed = matches!(body.first(), Some(b'-' | b'+'));
                        let (sign, digits) = if signed { body.split_at(1) } else { (&body[..0], &body[..]) };
                        out.extend_from_slice(sign);
                        out.extend(core::iter::repeat_n(b'0', pad));
                        out.extend_from_slice(digits);
                    } else {
                        out.extend(core::iter::repeat_n(b' ', pad));
                        out.extend_from_slice(&body);
                    }
                }
                c => {
                    put(&mut out, c);
                    i += 1;
                }
            }
        }
        if !used || next >= values.len() {
            return (out, ok);
        }
    }
}

/// Splits on these, if IFS is not set.
const IFS: &str = " \t\n";

/// The script a copy of the shell runs for a builtin or a function:
/// its arguments, as a command.
const ITS_ARGUMENTS: &str = "\"$@\"";

impl<S: System> Shell<S> {
    /// A shell with `environment` (`NAME=value` strings) as its exported
    /// variables, `zero` as `$0` and `arguments` as `$1` on.
    pub fn new(mut system: S, environment: &[String], zero: String, arguments: Vec<String>) -> Self {
        // The mask it was started with (J122), not a 022 of its own:
        // `sh -c umask` under a shell that said `umask 077` says 0077.
        let umask = system.mask_now() & 0o777;
        let variables = environment
            .iter()
            .filter_map(|entry| entry.split_once('='))
            .filter(|(name, _)| is_name(name))
            .map(|(name, value)| Variable { name: String::from(name), value: String::from(value), exported: true })
            .collect();
        Shell {
            system,
            variables,
            functions: Vec::new(),
            zero,
            arguments,
            status: 0,
            errexit: false,
            nounset: false,
            unset_used: None,
            quiet_unset: false,
            quiet: false,
            error_said: false,
            xtrace: false,
            exited: None,
            control: None,
            loops: 0,
            calls: 0,
            conditions: 0,
            substituted: None,
            failed: false,
            interactive: false,
            aborted: false,
            dots: 0,
            monitor: false,
            aliases: Vec::new(),
            aliases_changed: false,
            traps: Vec::new(),
            trapping: false,
            readonly: Vec::new(),
            locals: Vec::new(),
            getopts: (String::new(), 1),
            umask,
            pipefail: false,
            running: 0,
        }
    }

    /// Ends the shell: its EXIT trap, if one is set, run once (J120).
    /// The status it ends with - `exit`'s in the trap, if it ran one.
    /// A script's shell does this at the end of `run`; the keyboard's
    /// calls it when it ends.
    pub fn finish(&mut self) -> i32 {
        let status = self.exited.unwrap_or(self.status);
        let Some(at) = self.traps.iter().position(|(signal, _)| *signal == 0) else { return status };
        let (_, command) = self.traps.remove(at);
        if command.is_empty() {
            return status;
        }
        self.exited = None;
        self.control = None;
        self.aborted = false;
        self.status = status;
        self.trapping = true;
        self.run_text(&command);
        self.trapping = false;
        let status = self.exited.unwrap_or(status);
        self.exited = Some(status);
        status
    }

    /// At the keyboard (J82): an error that would end a script's shell
    /// ends only the line it was in; `exit` is left to the caller
    /// (`take_exit`).
    pub fn set_interactive(&mut self, on: bool) {
        self.interactive = on;
    }

    /// `exit`'s status (or `exec`'s, or set -e's), if the shell was
    /// told to end; and forgets it.
    pub fn take_exit(&mut self) -> Option<i32> {
        self.exited.take()
    }

    /// `$?`.
    pub fn status(&self) -> i32 {
        self.status
    }

    pub fn set_errexit(&mut self, on: bool) {
        self.errexit = on;
    }

    /// `set -u`: a variable used that is not set is an error.
    pub fn set_nounset(&mut self, on: bool) {
        self.nounset = on;
    }

    pub fn set_xtrace(&mut self, on: bool) {
        self.xtrace = on;
    }

    /// Runs a script: the shell's status after it (`exit`'s, if it
    /// ran). One that cannot be read is not run at all: status 2, and
    /// why, on standard error.
    pub fn run(&mut self, script: &str) -> i32 {
        self.aborted = false;
        self.running += 1;
        let ran = self.run_text(script);
        self.running -= 1;
        if !ran {
            self.status = 2;
            return 2;
        }
        // A return outside a function, or a break outside a loop, ends
        // here.
        self.control = None;
        self.aborted = false;
        // A script's shell ends here: its EXIT trap runs.
        if self.running == 0 && !self.interactive {
            return self.finish();
        }
        self.exited.unwrap_or(self.status)
    }

    /// A script's text run here: false, said, if it cannot be read.
    /// Its lists are run one by one; after one that changed the aliases
    /// (J121), the rest is read again with them - as a shell reading a
    /// script a command at a time would - so `alias` applies from the
    /// next command on. Everything is read once before anything runs:
    /// a script that cannot be read does not half run.
    fn run_text(&mut self, text: &str) -> bool {
        let mut chars: Vec<char> = text.chars().collect();
        let mut script = match self.parsed(text) {
            Ok(script) => script,
            Err(why) => {
                self.complain(&why);
                return false;
            }
        };
        if script.lists.is_empty() {
            self.status = 0;
        }
        let mut n = 0;
        while n < script.lists.len() {
            self.aliases_changed = false;
            self.run_one(&script.lists[n]);
            if self.stopping() {
                break;
            }
            if core::mem::take(&mut self.aliases_changed) && n + 1 < script.lists.len() {
                let rest: String = chars[script.ends[n].min(chars.len())..].iter().collect();
                match self.parsed(&rest) {
                    Ok(again) => {
                        chars = rest.chars().collect();
                        script = again;
                        n = 0;
                        continue;
                    }
                    Err(why) => {
                        self.complain(&why);
                        self.status = 2;
                        return true;
                    }
                }
            }
            n += 1;
        }
        true
    }

    /// A script parsed - refused, with why, if it cannot be run here
    /// (a `&` where the system cannot run one: refused before anything
    /// of it runs, as a script half understood is worse than none).
    fn parsed(&self, script: &str) -> Result<Script, String> {
        let script = parse_with(script, &self.aliases).map_err(|refused| refused.describe())?;
        if script.background && !self.system.backgrounds() {
            return Err(Refused::Missing("running a command in the background, &,").describe());
        }
        Ok(script)
    }

    /// Whether the line is to stop because the user asked (Ctrl+C):
    /// then it is abandoned, status 130 (128 + SIGINT, as for a program
    /// Ctrl+C stopped), and said once.
    fn interrupted(&mut self) -> bool {
        if !self.aborted && self.system.interrupted() {
            self.complain("stopped (Ctrl+C)");
            self.aborted = true;
            self.status = 130;
        }
        self.aborted
    }

    /// An error that ends a script's shell: at the keyboard, the line.
    fn end_with(&mut self, status: i32) {
        if self.interactive {
            self.aborted = true;
        } else {
            self.exited = Some(status);
        }
    }

    fn complain(&mut self, text: &str) {
        if !self.quiet {
            // At the keyboard the line is the shell's: no "sh:" before it.
            let from = if self.interactive { "" } else { "sh: " };
            self.system.write(2, &format!("{from}{text}\n"));
        }
    }

    /// Whether the commands that follow are not to run: the shell
    /// exited, or a break, continue or return is on its way out.
    fn stopping(&self) -> bool {
        self.exited.is_some() || self.control.is_some() || self.aborted
    }

    fn run_list(&mut self, lists: &[AndOr]) -> i32 {
        if lists.is_empty() {
            self.status = 0;
        }
        for list in lists {
            self.run_one(list);
            if self.stopping() {
                break;
            }
        }
        self.status
    }

    /// One list - and then the traps of the signals that came while it
    /// ran (J120), as a shell runs them: between commands.
    fn run_one(&mut self, list: &AndOr) {
        self.system.reap_jobs();
        match &list.background {
            Some(text) => self.run_background(list, text),
            None => self.run_and_or(list),
        }
        self.run_traps();
    }

    /// The traps of the signals caught since last asked: each one's
    /// command, `$?` kept as it was unless the command exits.
    fn run_traps(&mut self) {
        if self.trapping {
            return;
        }
        while let Some(signal) = self.system.caught() {
            let Some(command) = self.traps.iter().find(|(n, _)| *n == signal).map(|(_, command)| command.clone()) else { continue };
            if command.is_empty() {
                continue;
            }
            let status = self.status;
            self.trapping = true;
            self.run_text(&command);
            self.trapping = false;
            if self.exited.is_none() {
                self.status = status;
            }
        }
    }

    /// `LIST &` (J84): started, not waited for. A pipeline is started
    /// as `pipeline` would start it; anything more (`a && b &`, `! a &`)
    /// by a copy of this shell running the list as written.
    fn run_background(&mut self, list: &AndOr, text: &str) {
        let commands: Vec<Command> = if list.rest.is_empty() && !list.first.negated {
            let mut commands = Vec::new();
            for command in &list.first.commands {
                let prepared = self.prepare(command);
                commands.push(prepared);
            }
            commands
        } else {
            vec![self.compound_copy(text, Vec::new())]
        };
        self.trace(&commands);
        self.status = self.system.background(&commands, text);
    }

    /// A script for `.` or `source`: its name and text. None, said, if
    /// there is no one name, or it cannot be read, or scripts are
    /// already `DOTS_MAX` deep.
    fn read_script(&mut self, what: &str, arguments: &[String]) -> Option<(String, String)> {
        let [name] = arguments else {
            self.complain(&format!("usage: {what} FILE"));
            return None;
        };
        if self.dots >= DOTS_MAX {
            self.complain(&format!("{what}: {name}: scripts {DOTS_MAX} deep - does one read itself?"));
            return None;
        }
        match self.system.read_file(name) {
            Ok(text) => Some((name.clone(), text)),
            Err(why) => {
                self.complain(&format!("{what}: {name}: {why}"));
                None
            }
        }
    }

    /// `. FILE`: the file run in this shell, as one script; `return`
    /// ends it.
    fn dot(&mut self, arguments: &[String]) -> i32 {
        let Some((name, text)) = self.read_script(".", arguments) else { return 1 };
        if let Err(why) = self.parsed(&text) {
            self.complain(&format!(".: {name}: {why}"));
            return 2;
        }
        self.dots += 1;
        self.run_text(&text);
        let status = self.status;
        self.dots -= 1;
        if self.control == Some(Flow::Return) {
            self.control = None;
        }
        status
    }

    /// `source FILE` (the keyboard shell's, kept as it was): the file's
    /// lines run one after another, each shown first ("+ LINE"), blank
    /// ones and comments skipped; the first that fails stops it ("source:
    /// FILE: stopped at line N"), and its status is the script's.
    fn source(&mut self, arguments: &[String]) -> i32 {
        let Some((name, text)) = self.read_script("source", arguments) else { return 1 };
        self.dots += 1;
        let mut status = 0;
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            self.system.sourcing(&name, n + 1, line);
            self.system.write(2, &format!("+ {line}\n"));
            status = match self.parsed(line) {
                Ok(script) => self.run_list(&script.lists),
                Err(why) => {
                    self.complain(&why);
                    self.status = 2;
                    2
                }
            };
            if self.control == Some(Flow::Return) {
                self.control = None;
                break;
            }
            if self.exited.is_some() || self.aborted {
                break;
            }
            if status != 0 {
                self.complain(&format!("source: {name}: stopped at line {}", n + 1));
                break;
            }
        }
        self.dots -= 1;
        status
    }

    fn run_and_or(&mut self, list: &AndOr) {
        let mut status = self.run_pipeline(&list.first);
        // Whether the status is the list's last pipeline's, and that
        // one not negated: only then does set -e stop the shell.
        let mut counts = list.rest.is_empty() && !list.first.negated;
        for (n, (and, pipeline)) in list.rest.iter().enumerate() {
            if self.stopping() {
                return;
            }
            if (status == 0) == *and {
                status = self.run_pipeline(pipeline);
                counts = n + 1 == list.rest.len() && !pipeline.negated;
            }
        }
        self.status = status;
        if self.errexit && counts && status != 0 && self.conditions == 0 && !self.stopping() {
            self.exited = Some(status);
        }
    }

    fn run_pipeline(&mut self, pipeline: &Pipeline) -> i32 {
        let status = if let [command] = pipeline.commands.as_slice() {
            self.run_command(command)
        } else {
            let mut commands = Vec::new();
            for command in &pipeline.commands {
                let prepared = self.prepare(command);
                commands.push(prepared);
            }
            self.trace(&commands);
            if self.pipefail {
                // The last that failed, as bash says it.
                self.system.pipeline_statuses(&commands).into_iter().rev().find(|&status| status != 0).unwrap_or(0)
            } else {
                self.system.pipeline(&commands)
            }
        };
        if self.stopping() && pipeline.negated {
            return self.status;
        }
        self.status = if pipeline.negated { i32::from(status == 0) } else { status };
        self.status
    }

    /// A command of a pipeline, as the system is to start it: a
    /// program, or a copy of this shell for anything else.
    fn prepare(&mut self, command: &Cmd) -> Command {
        match command {
            Cmd::Simple(simple) => {
                let words = self.fields(&simple.words);
                if words.is_empty() {
                    // Nothing to run (`a | X=1 | b`): a command that
                    // does nothing stands in its place.
                    let redirections = self.redirections(&simple.redirections);
                    return self.copy_running(vec![String::from(":")], redirections, Vec::new());
                }
                self.prepare_with(simple, words)
            }
            Cmd::Compound { redirections, source, .. } => {
                let redirections = self.redirections(redirections);
                self.compound_copy(source, redirections)
            }
            Cmd::Function { .. } => self.copy_running(vec![String::from(":")], Vec::new(), Vec::new()),
        }
    }

    /// A simple command, its words already expanded.
    fn prepare_with(&mut self, simple: &Simple, words: Vec<String>) -> Command {
        let assigned: Vec<(String, String)> =
            simple.assignments.iter().map(|(name, word)| (name.clone(), self.single(word))).collect();
        let redirections = self.redirections(&simple.redirections);
        if is_builtin(&words[0]) || self.function(&words[0]).is_some() {
            return self.copy_running(words, redirections, assigned);
        }
        Command { environment: self.environment(&assigned), words, redirections, shell: None }
    }

    /// A copy of this shell, running `words` as a command: a builtin's,
    /// or a function's.
    fn copy_running(&self, words: Vec<String>, redirections: Vec<Redirection>, assigned: Vec<(String, String)>) -> Command {
        let copy = Copy { functions: self.definitions(&assigned), script: String::from(ITS_ARGUMENTS), zero: String::from("sh") };
        Command { words, redirections, environment: self.environment(&assigned), shell: Some(copy) }
    }

    /// A copy of this shell, running `source`, with this one's `$0` and
    /// arguments.
    fn compound_copy(&self, source: &str, redirections: Vec<Redirection>) -> Command {
        let copy = Copy { functions: self.definitions(&[]), script: String::from(source), zero: self.zero.clone() };
        Command { words: self.arguments.clone(), redirections, environment: self.environment(&[]), shell: Some(copy) }
    }

    /// What a copy of this shell must be given to see what this one
    /// does, as a script: the variables that are not exported (those
    /// that are travel in its environment, as for any program), then
    /// the functions. The variables as assignments, not in the
    /// environment: a copy given them there would export them all to
    /// the programs it starts - and the keyboard's shell, whose programs
    /// get no environment, would have to refuse every pipeline with a
    /// builtin in it once `cd` had set OLDPWD (J82).
    fn definitions(&self, assigned: &[(String, String)]) -> String {
        // The aliases first: the copy reads what follows them - the
        // functions' text among it - with them (`run_text`).
        let mut script: String = self.aliases.iter().map(|(name, text)| format!("alias {name}={}\n", quote_always(text))).collect();
        if self.pipefail {
            script.push_str("set -o pipefail\n");
        }
        script += &self
            .variables
            .iter()
            .filter(|v| !v.exported && !assigned.iter().any(|(name, _)| *name == v.name))
            .map(|v| format!("{}={}\n", v.name, quote(&v.value)))
            .collect::<String>();
        script.extend(self.functions.iter().map(|function| format!("{}\n", function.source)));
        // What is read only stays so.
        script.extend(self.readonly.iter().map(|name| format!("readonly {name}\n")));
        script
    }

    fn function(&self, name: &str) -> Option<usize> {
        self.functions.iter().position(|function| function.name == name)
    }

    fn redirections(&mut self, redirects: &[Redirect]) -> Vec<Redirection> {
        redirects
            .iter()
            .map(|redirect| {
                let target = self.single(&redirect.target);
                let fd = redirect.fd;
                match redirect.kind {
                    RedirectKind::In => Redirection::In { fd, path: target },
                    RedirectKind::Out => Redirection::Out { fd, path: target, append: false },
                    RedirectKind::Append => Redirection::Out { fd, path: target, append: true },
                    RedirectKind::Copy if target == "-" => Redirection::Close { fd },
                    RedirectKind::Copy => Redirection::Copy { fd, to: target.parse().unwrap_or(0) },
                    RedirectKind::ReadWrite => Redirection::ReadWrite { fd, path: target },
                    RedirectKind::Here => Redirection::Here { fd, text: target },
                }
            })
            .collect()
    }

    fn trace(&mut self, commands: &[Command]) {
        if self.xtrace {
            let line: Vec<String> = commands
                .iter()
                .map(|command| match &command.shell {
                    Some(copy) if copy.script != ITS_ARGUMENTS => copy.script.clone(),
                    _ => command.words.join(" "),
                })
                .collect();
            self.system.write(2, &format!("+ {}\n", line.join(" | ")));
        }
    }

    fn run_command(&mut self, command: &Cmd) -> i32 {
        match command {
            Cmd::Simple(simple) => self.run_simple(simple),
            Cmd::Compound { body, redirections, source } => {
                if matches!(body, Compound::Subshell(_)) {
                    let redirections = self.redirections(redirections);
                    let copy = self.compound_copy(source, redirections);
                    self.trace(core::slice::from_ref(&copy));
                    self.status = self.system.pipeline(&[copy]);
                    return self.status;
                }
                if redirections.is_empty() {
                    return self.run_compound(body);
                }
                self.status = self.redirected(redirections, |shell| shell.run_compound(body));
                self.status
            }
            Cmd::Function { name, body, source } => {
                let function = Function { name: name.clone(), body: (**body).clone(), source: source.clone() };
                match self.function(name) {
                    Some(n) => self.functions[n] = function,
                    None => self.functions.push(function),
                }
                self.status = 0;
                0
            }
        }
    }

    /// After a loop's body or condition: whether the loop ends here,
    /// and what a break or continue leaves for the loops around it.
    fn loop_ends(&mut self) -> bool {
        match self.control.take() {
            // A line abandoned (at the keyboard), or Ctrl+C: the loop
            // ends too - one that went on would be deaf.
            None => self.exited.is_some() || self.aborted || self.interrupted(),
            Some(Flow::Break(n)) => {
                if n > 1 {
                    self.control = Some(Flow::Break(n - 1));
                }
                true
            }
            Some(Flow::Continue(n)) => {
                if n > 1 {
                    self.control = Some(Flow::Continue(n - 1));
                }
                n > 1
            }
            Some(Flow::Return) => {
                self.control = Some(Flow::Return);
                true
            }
        }
    }

    /// A condition's list: set -e does not stop the shell in it.
    fn condition(&mut self, list: &[AndOr]) -> i32 {
        self.conditions += 1;
        let status = self.run_list(list);
        self.conditions -= 1;
        status
    }

    fn run_compound(&mut self, body: &Compound) -> i32 {
        match body {
            Compound::Group(list) | Compound::Subshell(list) => self.run_list(list),
            Compound::If { arms, otherwise } => {
                for (condition, then) in arms {
                    let status = self.condition(condition);
                    if self.stopping() {
                        return self.status;
                    }
                    if status == 0 {
                        return self.run_list(then);
                    }
                }
                match otherwise {
                    Some(list) => self.run_list(list),
                    None => {
                        self.status = 0;
                        0
                    }
                }
            }
            Compound::Loop { until, condition, body } => {
                let mut status = 0;
                self.loops += 1;
                loop {
                    let held = self.condition(condition);
                    if self.loop_ends() {
                        break;
                    }
                    if (held == 0) == *until {
                        break;
                    }
                    status = self.run_list(body);
                    if self.loop_ends() {
                        break;
                    }
                }
                self.loops -= 1;
                // Stopped (Ctrl+C, or the line abandoned): the status
                // that says so stays.
                if !self.aborted {
                    self.status = status;
                }
                self.status
            }
            Compound::For { name, words, body } => {
                let values = match words {
                    Some(words) => self.fields(words),
                    None => self.arguments.clone(),
                };
                let mut status = 0;
                self.loops += 1;
                for value in values {
                    if !self.assign(name, value) {
                        self.assignment_failed();
                        status = 2;
                        break;
                    }
                    status = self.run_list(body);
                    if self.loop_ends() {
                        break;
                    }
                }
                self.loops -= 1;
                // Stopped (Ctrl+C, or the line abandoned): the status
                // that says so stays.
                if !self.aborted {
                    self.status = status;
                }
                self.status
            }
            Compound::Case { word, arms } => {
                let subject: Vec<char> = self.single(word).chars().collect();
                for (patterns, list) in arms {
                    for pattern in patterns {
                        let pattern = self.pattern(pattern);
                        if matches(&pattern, &subject) {
                            self.status = 0;
                            return self.run_list(list);
                        }
                    }
                }
                self.status = 0;
                0
            }
        }
    }

    fn run_simple(&mut self, simple: &Simple) -> i32 {
        self.substituted = None;
        let words = self.fields(&simple.words);
        if self.failed {
            // POSIX: an expansion's error ends a shell that is not
            // interactive.
            self.failed = false;
            self.status = 2;
            self.end_with(2);
            return 2;
        }
        if words.is_empty() {
            for (name, word) in &simple.assignments {
                let value = self.single(word);
                if !self.assign(name, value) {
                    self.assignment_failed();
                    return self.status;
                }
            }
            if simple.redirections.is_empty() {
                // A command substitution's status is the command's, if
                // it has no words of its own.
                self.status = self.substituted.unwrap_or(0);
                return self.status;
            }
            // `> file` by itself: the file made, here, and nothing run.
            self.status = self.redirected(&simple.redirections, |_| 0);
            return self.status;
        }
        self.run_words(simple, words)
    }

    /// A simple command, its words already expanded: a builtin or a
    /// function, run here, or a program.
    fn run_words(&mut self, simple: &Simple, words: Vec<String>) -> i32 {
        self.run_words_as(simple, words, true)
    }

    /// The same; without `functions`, a function of the name is passed
    /// over (`command NAME`, J122).
    fn run_words_as(&mut self, simple: &Simple, words: Vec<String>, functions: bool) -> i32 {
        let name = words[0].as_str();
        if name == "exec" {
            return self.exec(simple, &words);
        }
        // `command NAME ...`: NAME run as a builtin or a program, never
        // a function. (`command -v`/`-V` only says: a builtin.)
        if name == "command" {
            let mut rest: Vec<String> = words[1..].iter().skip_while(|w| *w == "-p").cloned().collect();
            if rest.first().is_some_and(|w| w == "--") {
                rest.remove(0);
            }
            match rest.first().map(String::as_str) {
                None => {
                    self.status = 0;
                    return 0;
                }
                Some("-v" | "-V") => {}
                Some(_) => return self.run_words_as(simple, rest, false),
            }
        }
        let function = if functions { self.function(name) } else { None };
        // The system's own commands (the keyboard shell's: `ps`,
        // `time`, `jobs`, ...): after the special builtins and the
        // functions, before the other builtins and programs; redirected
        // as a builtin is.
        if !SPECIAL.contains(&name) && function.is_none() && self.system.owns(name) {
            let line = Command { words: words.clone(), redirections: Vec::new(), environment: Vec::new(), shell: None };
            self.trace(core::slice::from_ref(&line));
            // Some start a program (`with programs P`, `run P`): it gets
            // the environment as any program does. Without it, `export
            // RUSTC_BOOTSTRAP=1` never reached the cargo `with programs`
            // started (user-build-1).
            let assigned: Vec<(String, String)> =
                simple.assignments.iter().map(|(name, word)| (name.clone(), self.single(word))).collect();
            let environment = self.environment(&assigned);
            let run = |shell: &mut Self| shell.own(&words, &environment);
            self.status = if simple.redirections.is_empty() { run(self) } else { self.redirected(&simple.redirections, run) };
            return self.status;
        }
        if SPECIAL.contains(&name) || function.is_some() || REGULAR.contains(&name) {
            let line = Command { words: words.clone(), redirections: Vec::new(), environment: Vec::new(), shell: None };
            self.trace(core::slice::from_ref(&line));
            let run = |shell: &mut Self| match function {
                Some(n) if !SPECIAL.contains(&name) => shell.call(n, &words),
                _ => shell.builtin(&words),
            };
            self.status = if simple.redirections.is_empty() { run(self) } else { self.redirected(&simple.redirections, run) };
            return self.status;
        }
        let command = self.prepare_with(simple, words);
        self.trace(core::slice::from_ref(&command));
        self.status = self.system.pipeline(&[command]);
        self.status
    }

    /// One of the system's own commands; one that wraps a command
    /// (`time ...`) has it run here, then is told how it went.
    fn own(&mut self, words: &[String], environment: &[String]) -> i32 {
        match self.system.own(words, environment) {
            Own::Done(status) => status,
            Own::Around { words: inner, token } => {
                let status = if inner.is_empty() {
                    0
                } else {
                    let bare = Simple { assignments: Vec::new(), words: Vec::new(), redirections: Vec::new() };
                    self.run_words(&bare, inner)
                };
                self.system.own_after(token, status);
                status
            }
        }
    }

    /// Runs `run` here with this shell's descriptors redirected, and
    /// puts them back after: a builtin's, a function's or a compound
    /// command's redirections. One that cannot be done (no such file)
    /// is said, and nothing is run: status 1.
    fn redirected(&mut self, redirects: &[Redirect], run: impl FnOnce(&mut Self) -> i32) -> i32 {
        let Some(redirections) = self.expanded_redirections(redirects) else { return 2 };
        match self.system.redirect(&redirections, true) {
            Ok(saved) => {
                let status = run(self);
                self.system.restore(saved);
                status
            }
            Err(why) => {
                self.complain(&why);
                1
            }
        }
    }

    /// The redirections, their words expanded; None, and the shell
    /// ended, if an expansion failed (`> $((1/0))`).
    fn expanded_redirections(&mut self, redirects: &[Redirect]) -> Option<Vec<Redirection>> {
        let redirections = self.redirections(redirects);
        if self.failed {
            self.failed = false;
            self.status = 2;
            self.end_with(2);
            return None;
        }
        Some(redirections)
    }

    /// `exec`: with no command, its redirections are this shell's from
    /// now on (`exec 3< list`, `exec > log`). With one, the command is
    /// run and the shell ends, with its status - which is how a Unix
    /// shell's exec, the shell becoming the command, looks from
    /// outside. A redirection that cannot be done ends the shell too.
    fn exec(&mut self, simple: &Simple, words: &[String]) -> i32 {
        if words.len() > 1 {
            let status = self.run_words(simple, words[1..].to_vec());
            if self.exited.is_none() {
                self.exited = Some(status);
            }
            return status;
        }
        let Some(redirections) = self.expanded_redirections(&simple.redirections) else { return 2 };
        self.status = match self.system.redirect(&redirections, false) {
            Ok(_) => 0,
            Err(why) => {
                self.complain(&format!("exec: {why}"));
                // A script's shell ends (POSIX: a special builtin's
                // redirection that fails); one at the keyboard only
                // abandons the line - an extra terminal must not close
                // over a mistyped file name.
                self.end_with(1);
                1
            }
        };
        self.status
    }

    /// Runs function `n` with `words` (its name, then its arguments).
    fn call(&mut self, n: usize, words: &[String]) -> i32 {
        if self.calls >= CALLS_MAX {
            self.complain(&format!("{}: functions called {CALLS_MAX} deep - does one call itself?", words[0]));
            self.status = 2;
            self.end_with(2);
            return 2;
        }
        if self.interrupted() {
            return self.status;
        }
        let body = self.functions[n].body.clone();
        let saved = core::mem::replace(&mut self.arguments, words[1..].to_vec());
        self.calls += 1;
        self.locals.push(Vec::new());
        self.run_command(&body);
        // Its `local` variables as they were before it.
        for (name, before) in self.locals.pop().unwrap_or_default().into_iter().rev() {
            self.variables.retain(|v| v.name != name);
            if let Some(before) = before {
                self.variables.push(before);
            }
        }
        self.calls -= 1;
        self.arguments = saved;
        if self.control == Some(Flow::Return) {
            self.control = None;
        }
        self.status
    }

    // ---- variables ------------------------------------------------------

    fn get(&self, name: &str) -> Option<String> {
        match name {
            "?" => Some(self.status.to_string()),
            "#" => Some(self.arguments.len().to_string()),
            "$" => Some(self.system.pid().to_string()),
            "!" => Some(self.system.last_background().map(|pid| pid.to_string()).unwrap_or_default()),
            "-" => Some(
                [(self.errexit, 'e'), (self.monitor, 'm'), (self.nounset, 'u'), (self.xtrace, 'x')]
                    .iter()
                    .filter(|(on, _)| *on)
                    .map(|(_, c)| *c)
                    .collect(),
            ),
            "0" => Some(self.zero.clone()),
            "@" | "*" => Some(self.arguments.join(" ")),
            _ if name.bytes().all(|b| b.is_ascii_digit()) => {
                name.parse::<usize>().ok().and_then(|n| self.arguments.get(n.checked_sub(1)?)).cloned()
            }
            _ => self.variables.iter().find(|v| v.name == name).map(|v| v.value.clone()),
        }
    }

    /// Sets a variable: false, said, if it is read only (J122).
    fn assign(&mut self, name: &str, value: String) -> bool {
        if self.readonly.iter().any(|locked| locked == name) {
            self.complain(&format!("{name}: is read only"));
            return false;
        }
        match self.variables.iter_mut().find(|v| v.name == name) {
            Some(variable) => variable.value = value,
            None => self.variables.push(Variable { name: String::from(name), value, exported: false }),
        }
        true
    }

    /// An assignment that failed outside a builtin (`X=1`, `for X`,
    /// `${X:=1}` with X read only): as an expansion's error, it ends a
    /// shell that is not interactive (POSIX).
    fn assignment_failed(&mut self) {
        self.status = 2;
        self.end_with(2);
    }

    /// The exported variables, with `assigned` in place of or beside
    /// them: a program's environment.
    fn environment(&self, assigned: &[(String, String)]) -> Vec<String> {
        let mut out: Vec<String> = self
            .variables
            .iter()
            .filter(|v| v.exported && !assigned.iter().any(|(name, _)| *name == v.name))
            .map(|v| format!("{}={}", v.name, v.value))
            .collect();
        out.extend(assigned.iter().map(|(name, value)| format!("{name}={value}")));
        out
    }

    // ---- expansion ------------------------------------------------------

    /// Words expanded into fields: variables and substitutions, then
    /// split where they were not quoted, then wildcards.
    pub fn fields_of(&mut self, script_words: &str) -> Result<Vec<String>, Refused> {
        let tokens = Lexer::new(script_words.chars().collect()).tokens()?;
        let words: Vec<Word> = tokens
            .into_iter()
            .filter_map(|(token, _, _)| match token {
                Token::Word(word) => Some(word),
                _ => None,
            })
            .collect();
        Ok(self.fields(&words))
    }

    /// As `fields_of`, and with `nounset` (wordexp's WRDE_UNDEF): a
    /// variable used that is not set fails it, naming the variable.
    /// `fields_of` for wordexp: `nounset` its WRDE_UNDEF; `show_errors`
    /// its WRDE_SHOWERR (else nothing is said on standard error).
    pub fn fields_of_checked(&mut self, script_words: &str, nounset: bool, show_errors: bool) -> Result<Vec<String>, Unexpanded> {
        let before = self.nounset;
        self.nounset = nounset;
        self.quiet_unset = true;
        self.quiet = !show_errors;
        self.unset_used = None;
        self.error_said = false;
        self.failed = false;
        let fields = self.fields_of(script_words);
        self.nounset = before;
        self.quiet_unset = false;
        self.quiet = false;
        let failed = core::mem::take(&mut self.failed);
        let error_said = core::mem::take(&mut self.error_said);
        match (fields, self.unset_used.take()) {
            (Err(refused), _) => Err(Unexpanded::Refused(refused)),
            (Ok(_), _) if error_said => Err(Unexpanded::Failed),
            (Ok(_), Some(name)) => Err(Unexpanded::Unset(name)),
            (Ok(_), None) if failed => Err(Unexpanded::Failed),
            (Ok(fields), None) => Ok(fields),
        }
    }

    fn fields(&mut self, words: &[Word]) -> Vec<String> {
        let mut out = Vec::new();
        for word in words {
            let mut fields = Fields::default();
            self.expand(word, &mut fields, false, false);
            fields.finish();
            for field in fields.done {
                self.wildcards(field, &mut out);
            }
        }
        out
    }

    /// A word expanded into one string, not split and without
    /// wildcards: an assignment's value, a redirection's file.
    fn single(&mut self, word: &Word) -> String {
        self.pattern(word).into_iter().map(|(c, _)| c).collect()
    }

    /// A word expanded as `single` does, each character with whether
    /// it was quoted: a pattern for case or `${NAME%pattern}`.
    fn pattern(&mut self, word: &Word) -> Vec<(char, bool)> {
        let mut fields = Fields::default();
        self.expand(word, &mut fields, true, false);
        fields.finish();
        let mut out = Vec::new();
        for (n, field) in fields.done.into_iter().enumerate() {
            if n > 0 {
                out.push((' ', true));
            }
            out.extend(field);
        }
        out
    }

    /// A value, into the fields: as it is if quoted, else split.
    fn put(fields: &mut Fields, text: &str, quoted: bool, separators: &str) {
        if quoted {
            fields.push(text, true);
        } else {
            fields.split(text, separators);
        }
    }

    /// `whole`: not to be split (quoted, or an assignment's value).
    /// `nested`: the word in `${NAME:-word}`, whose plain text is split
    /// as the value would be.
    fn expand(&mut self, word: &Word, fields: &mut Fields, whole: bool, nested: bool) {
        let separators = self.get("IFS").unwrap_or_else(|| String::from(IFS));
        for part in &word.parts {
            match part {
                Part::Plain(text) if nested && !whole => fields.split(text, &separators),
                Part::Plain(text) => fields.push(text, false),
                Part::Quoted(text) => fields.push(text, true),
                Part::Home => {
                    let home = self.get("HOME").unwrap_or_else(|| String::from("/"));
                    fields.push(&home, true);
                }
                Part::Substitution { script, quoted } => {
                    let copy = Copy { functions: self.definitions(&[]), script: script.clone(), zero: self.zero.clone() };
                    let command = Command {
                        words: self.arguments.clone(),
                        redirections: Vec::new(),
                        environment: self.environment(&[]),
                        shell: Some(copy),
                    };
                    // As bytes, a byte that is not UTF-8 kept (text_from_bytes).
                    let (output, status) = self.system.capture_bytes(&command);
                    let output = text_from_bytes(&output);
                    self.substituted = Some(status);
                    Self::put(fields, output.trim_end_matches('\n'), *quoted || whole, &separators);
                }
                Part::Arithmetic { expression, quoted } => {
                    // The expression is first expanded as if in double
                    // quotes, a `"` being itself (POSIX 2.6.4) - its
                    // parameters, command substitutions and arithmetic
                    // expansions, `$((1+$((2))))` and `${X-1}` - then
                    // evaluated.
                    let expanded = match Lexer::new(expression.chars().collect()).here_text() {
                        Ok(word) => self.single(&word),
                        Err(why) => {
                            self.complain(&format!("$(({expression})): {}", why.describe()));
                            self.failed = true;
                            continue;
                        }
                    };
                    if self.failed {
                        continue;
                    }
                    let lookup = |name: &str| self.get(name);
                    match arithmetic(&expanded, &lookup) {
                        Ok(value) => Self::put(fields, &value.to_string(), *quoted || whole, &separators),
                        Err(why) => {
                            self.complain(&format!("$(({expression})): {why}"));
                            self.failed = true;
                        }
                    }
                }
                Part::Parameter { name, op, quoted } => {
                    let quoted = *quoted || whole;
                    if (name == "@" || name == "*") && *op == Op::Value {
                        let arguments = self.arguments.clone();
                        if quoted && name == "@" {
                            for (n, argument) in arguments.iter().enumerate() {
                                if n > 0 {
                                    fields.end();
                                }
                                fields.push(argument, true);
                            }
                        } else if quoted {
                            let first = separators.chars().next().map(String::from).unwrap_or_default();
                            fields.push(&arguments.join(&first), true);
                        } else {
                            for argument in &arguments {
                                fields.split(argument, &separators);
                                fields.end();
                            }
                        }
                        continue;
                    }
                    let value = self.get(name);
                    // `set -u`: the value of a variable that is not set,
                    // its length or a part of it, is an error; a default
                    // or alternative (`${NAME-word}`) is what that is for.
                    if self.nounset && value.is_none() && matches!(op, Op::Value | Op::Length | Op::Remove { .. }) {
                        if !self.quiet_unset && !self.failed {
                            self.complain(&format!("{name}: parameter not set"));
                        }
                        self.failed = true;
                        if self.unset_used.is_none() {
                            self.unset_used = Some(name.clone());
                        }
                    }
                    let unset = |colon: bool| value.as_ref().is_none_or(|v| colon && v.is_empty());
                    let text = match op {
                        Op::Value => value.clone(),
                        Op::Length => Some(value.clone().unwrap_or_default().chars().count().to_string()),
                        Op::Default { colon, word } => {
                            if unset(*colon) {
                                self.expand(word, fields, quoted, true);
                                None
                            } else {
                                value.clone()
                            }
                        }
                        Op::Assign { colon, word } => {
                            if unset(*colon) {
                                let new = self.single(word);
                                if is_name(name) && !self.assign(name, new.clone()) {
                                    self.failed = true;
                                }
                                Some(new)
                            } else {
                                value.clone()
                            }
                        }
                        Op::Alternative { colon, word } => {
                            if !unset(*colon) {
                                self.expand(word, fields, quoted, true);
                            }
                            None
                        }
                        Op::Error { colon, word } => {
                            if unset(*colon) {
                                let mut message = self.single(word);
                                if message.is_empty() {
                                    message = String::from(if *colon { "parameter null or not set" } else { "parameter not set" });
                                }
                                self.complain(&format!("{name}: {message}"));
                                self.failed = true;
                                self.error_said = true;
                                if self.unset_used.is_none() {
                                    self.unset_used = Some(name.clone());
                                }
                                None
                            } else {
                                value.clone()
                            }
                        }
                        Op::Remove { prefix, longest, pattern } => {
                            let pattern = self.pattern(pattern);
                            let value: Vec<char> = value.clone().unwrap_or_default().chars().collect();
                            Some(remove(&value, &pattern, *prefix, *longest))
                        }
                    };
                    if let Some(text) = text {
                        Self::put(fields, &text, quoted, &separators);
                    }
                }
            }
        }
    }

    /// A field, with its wildcards (outside quotes) matched against the
    /// files: the paths, or the field itself if none match.
    fn wildcards(&mut self, field: Vec<(char, bool)>, out: &mut Vec<String>) {
        let text: String = field.iter().map(|&(c, _)| c).collect();
        if !field.iter().any(|&(c, quoted)| !quoted && matches!(c, '*' | '?' | '[')) {
            out.push(text);
            return;
        }
        let mut pattern = String::new();
        for &(c, quoted) in &field {
            if c == '\\' || (quoted && matches!(c, '*' | '?' | '[')) {
                pattern.push('\\');
            }
            pattern.push(c);
        }
        let found = self.system.glob(&pattern);
        if found.is_empty() {
            out.push(text);
        } else {
            out.extend(found);
        }
    }

    // ---- builtins -------------------------------------------------------

    /// Runs builtin `words[0]` here: its status.
    pub fn builtin(&mut self, words: &[String]) -> i32 {
        let arguments = &words[1..];
        match words[0].as_str() {
            ":" | "true" => 0,
            "false" => 1,
            "echo" => {
                let (newline, arguments) = match arguments.first().map(String::as_str) {
                    Some("-n") => (false, &arguments[1..]),
                    _ => (true, arguments),
                };
                let mut line = arguments.join(" ");
                if newline {
                    line.push('\n');
                }
                self.system.write(1, &line);
                0
            }
            "printf" => match arguments.split_first() {
                Some((format, values)) => {
                    let (bytes, ok) = printf(format, values);
                    self.system.write_bytes(1, &bytes);
                    i32::from(!ok)
                }
                None => {
                    self.complain("printf: usage: printf FORMAT [ARGUMENT...]");
                    2
                }
            },
            // Jobs started with `&` (J84): the system keeps them.
            "wait" => match self.system.wait_jobs(arguments) {
                Ok(status) => status,
                Err(why) => {
                    self.complain(&why);
                    2
                }
            },
            "kill" => self.kill(arguments),
            "jobs" => {
                for line in self.system.list_jobs() {
                    self.system.write(1, &format!("{line}\n"));
                }
                0
            }
            "pwd" => {
                let cwd = self.system.cwd();
                self.system.write(1, &format!("{cwd}\n"));
                0
            }
            "cd" => self.cd(arguments),
            "exit" => {
                let status = match self.count(arguments, "exit") {
                    Ok(None) => self.status,
                    Ok(Some(n)) => n & 0xff,
                    Err(status) => status,
                };
                self.exited = Some(status);
                status
            }
            "return" => {
                let status = match self.count(arguments, "return") {
                    Ok(None) => self.status,
                    Ok(Some(n)) => n & 0xff,
                    Err(status) => status,
                };
                if self.calls > 0 || self.dots > 0 {
                    self.control = Some(Flow::Return);
                } else {
                    // Outside a function: the end of the script.
                    self.exited = Some(status);
                }
                status
            }
            loop_word @ ("break" | "continue") => {
                let n = match self.count(arguments, loop_word) {
                    Ok(None) => 1,
                    Ok(Some(n)) if n >= 1 => n as u32,
                    Ok(Some(_)) => {
                        self.complain(&format!("{loop_word}: the count must be 1 or more"));
                        return 1;
                    }
                    Err(status) => return status,
                };
                if self.loops == 0 {
                    self.complain(&format!("{loop_word}: only in a loop"));
                    return 0;
                }
                let n = n.min(self.loops);
                self.control = Some(if loop_word == "break" { Flow::Break(n) } else { Flow::Continue(n) });
                0
            }
            "eval" => {
                let script = arguments.join(" ");
                if let Err(why) = self.parsed(&script) {
                    self.complain(&format!("eval: {why}"));
                    return 2;
                }
                self.run_text(&script);
                self.status
            }
            "." => self.dot(arguments),
            "source" => self.source(arguments),
            "read" => self.read(arguments),
            "export" => {
                if arguments.is_empty() {
                    let lines: String = self
                        .variables
                        .iter()
                        .filter(|v| v.exported)
                        .map(|v| format!("export {}={}\n", v.name, quote(&v.value)))
                        .collect();
                    self.system.write(1, &lines);
                    return 0;
                }
                let mut status = 0;
                for argument in arguments {
                    let (name, value) = match argument.split_once('=') {
                        Some((name, value)) => (name, Some(String::from(value))),
                        None => (argument.as_str(), None),
                    };
                    if !is_name(name) {
                        self.complain(&format!("export: {name}: not a name"));
                        status = 1;
                        continue;
                    }
                    if let Some(value) = value {
                        if !self.assign(name, value) {
                            status = 1;
                            continue;
                        }
                    }
                    match self.variables.iter_mut().find(|v| v.name == name) {
                        Some(variable) => variable.exported = true,
                        None => self.variables.push(Variable { name: String::from(name), value: String::new(), exported: true }),
                    }
                }
                status
            }
            "unset" => {
                let functions = arguments.first().is_some_and(|a| a == "-f");
                let mut status = 0;
                for name in arguments.iter().filter(|a| *a != "-v" && *a != "-f") {
                    if functions {
                        self.functions.retain(|function| function.name != *name);
                    } else if self.readonly.contains(name) {
                        self.complain(&format!("unset: {name}: is read only"));
                        status = 1;
                    } else {
                        self.variables.retain(|v| v.name != *name);
                    }
                }
                status
            }
            "set" => self.set(arguments),
            "shift" => {
                let n = match self.count(arguments, "shift") {
                    Ok(None) => 1,
                    Ok(Some(n)) => n as usize,
                    Err(status) => return status,
                };
                if n > self.arguments.len() {
                    self.complain("shift: there are not that many arguments");
                    return 1;
                }
                self.arguments.drain(..n);
                0
            }
            "trap" => self.trap(arguments),
            "alias" => self.alias(arguments),
            "unalias" => self.unalias(arguments),
            "readonly" => self.readonly(arguments),
            "local" => self.local(arguments),
            "getopts" => self.getopts(arguments),
            "command" => self.command_says(arguments),
            "type" => self.type_of(arguments),
            "hash" => self.hash(arguments),
            "umask" => self.umask(arguments),
            "ulimit" => self.ulimit(arguments),
            "times" => self.times(),
            "test" => self.test(arguments),
            "[" => match arguments.split_last() {
                Some((last, rest)) if last == "]" => self.test(rest),
                _ => {
                    self.complain("[: no ] at the end");
                    2
                }
            },
            other => {
                self.complain(&format!("{other}: not a builtin"));
                127
            }
        }
    }

    /// The number a builtin is given, if any; or the status for one
    /// that is not a number.
    fn count(&mut self, arguments: &[String], builtin: &str) -> Result<Option<i32>, i32> {
        match arguments.first() {
            None => Ok(None),
            Some(n) => n.parse::<i32>().map(Some).map_err(|_| {
                self.complain(&format!("{builtin}: {n}: not a number"));
                2
            }),
        }
    }

    /// `read [-r] [NAME...]`: a line of standard input, split as words
    /// are, into the names (REPLY if none), the last taking the rest of
    /// the line. 1 at the end of the input.
    fn read(&mut self, arguments: &[String]) -> i32 {
        let raw = arguments.first().is_some_and(|a| a == "-r");
        let mut names: Vec<String> = arguments.iter().filter(|a| *a != "-r").cloned().collect();
        if names.is_empty() {
            names.push(String::from("REPLY"));
        }
        if let Some(bad) = names.iter().find(|name| !is_name(name)) {
            self.complain(&format!("read: {bad}: not a name"));
            return 2;
        }
        let Some(mut line) = self.system.read_line() else {
            for name in &names {
                self.assign(name, String::new());
            }
            return 1;
        };
        let mut status = 0;
        if !raw {
            let mut unescaped = String::new();
            let mut chars = line.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(next) = chars.next() {
                        unescaped.push(next);
                    }
                } else {
                    unescaped.push(c);
                }
            }
            line = unescaped;
        }
        let separators = self.get("IFS").unwrap_or_else(|| String::from(IFS));
        let is_separator = |c: char| separators.contains(c);
        let mut rest = line.trim_matches(is_separator);
        for (n, name) in names.iter().enumerate() {
            let value = if n + 1 == names.len() {
                core::mem::take(&mut rest)
            } else {
                let end = rest.find(is_separator).unwrap_or(rest.len());
                let (field, after) = rest.split_at(end);
                rest = after.trim_start_matches(is_separator);
                field
            };
            let value = String::from(value);
            if !self.assign(name, value) {
                status = 1;
            }
        }
        status
    }

    fn cd(&mut self, arguments: &[String]) -> i32 {
        // One directory at most: `cd a b` is a mistake (a name with a
        // space not quoted, often), not "go to a" - as bash says too.
        if arguments.len() > 1 {
            self.complain("cd: too many arguments");
            return 1;
        }
        let target = match arguments.first() {
            Some(dir) if dir == "-" => self.get("OLDPWD").unwrap_or_else(|| String::from(".")),
            Some(dir) => dir.clone(),
            None => self.get("HOME").unwrap_or_else(|| String::from("/")),
        };
        let before = self.system.cwd();
        match self.system.chdir(&target) {
            Ok(()) => {
                let now = self.system.cwd();
                // (Gone to, even if PWD is read only: said, and 1.)
                let told = self.assign("OLDPWD", before) & self.assign("PWD", now);
                i32::from(!told)
            }
            Err(why) => {
                self.complain(&format!("cd: {target}: {why}"));
                1
            }
        }
    }

    fn set(&mut self, arguments: &[String]) -> i32 {
        if arguments.is_empty() {
            let lines: String = self.variables.iter().map(|v| format!("{}={}\n", v.name, quote(&v.value))).collect();
            self.system.write(1, &lines);
            return 0;
        }
        let mut rest = arguments;
        while let Some(first) = rest.first() {
            if first == "--" {
                self.arguments = rest[1..].to_vec();
                return 0;
            }
            let on = match first.chars().next() {
                Some('-') => true,
                Some('+') => false,
                _ => break,
            };
            // `set -o NAME` (J123: pipefail), and `set -o` alone: the
            // options, as `set +o` would set them again.
            if first == "-o" || first == "+o" {
                let Some(option) = rest.get(1) else {
                    let options = [("errexit", self.errexit), ("nounset", self.nounset), ("pipefail", self.pipefail), ("xtrace", self.xtrace)];
                    let lines: String = options.iter().map(|(name, set)| format!("set {}o {name}\n", if *set { '-' } else { '+' })).collect();
                    self.system.write(1, &lines);
                    return 0;
                };
                match option.as_str() {
                    "errexit" => self.errexit = on,
                    "nounset" => self.nounset = on,
                    "xtrace" => self.xtrace = on,
                    "pipefail" => self.pipefail = on,
                    "monitor" if self.system.job_control(on) => self.monitor = on,
                    other => {
                        self.complain(&format!("set: -o {other}: not an option this shell has"));
                        return 2;
                    }
                }
                rest = &rest[2..];
                continue;
            }
            for option in first.chars().skip(1) {
                match option {
                    'e' => self.errexit = on,
                    'x' => self.xtrace = on,
                    'u' => self.nounset = on,
                    'm' if self.system.job_control(on) => self.monitor = on,
                    _ => {
                        self.complain(&format!("set: -{option}: not an option this shell has"));
                        return 2;
                    }
                }
            }
            rest = &rest[1..];
        }
        if !rest.is_empty() {
            self.arguments = rest.to_vec();
        }
        0
    }

    // ---- J120-J123: trap, alias, readonly, local, getopts, command,
    // type, hash, umask, ulimit, times --------------------------------

    /// `trap [ACTION] SIGNAL...`: ACTION run when SIGNAL comes (EXIT:
    /// when the shell ends); `''` the signal ignored; `-` (or a first
    /// operand that is a number) back to what it was. `trap` alone, or
    /// `trap -p`: the traps, as commands that set them again. A signal
    /// this system cannot catch is refused rather than kept as if it
    /// would run.
    fn trap(&mut self, arguments: &[String]) -> i32 {
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).skip_while(|a| *a == "--").collect();
        if arguments.is_empty() || arguments[0] == "-p" {
            // `trap -p NAME...`: those only.
            let only: Vec<i32> = arguments.iter().skip(1).filter_map(|name| signal_named(name)).collect();
            let mut traps: Vec<(i32, String)> = self.traps.iter().filter(|(n, _)| only.is_empty() || only.contains(n)).cloned().collect();
            traps.sort();
            let lines: String = traps.iter().map(|(signal, command)| format!("trap -- {} {}\n", quote_always(command), signal_name(*signal))).collect();
            self.system.write(1, &lines);
            return 0;
        }
        // One operand, or a first that is a number: each signal reset.
        let (action, signals) = if arguments.len() == 1 || arguments[0].parse::<u32>().is_ok() {
            ("-", &arguments[..])
        } else {
            (arguments[0], &arguments[1..])
        };
        let mut status = 0;
        for name in signals {
            let Some(signal) = signal_named(name) else {
                self.complain(&format!("trap: {name}: not a signal"));
                status = 1;
                continue;
            };
            if signal == 9 || signal == 19 {
                self.complain(&format!("trap: {}: cannot be caught or ignored", signal_name(signal)));
                status = 1;
                continue;
            }
            let how = match action {
                "-" => Disposition::Default,
                "" => Disposition::Ignore,
                _ => Disposition::Catch,
            };
            if signal != 0 && !self.system.trap_signal(signal, how) {
                self.complain(&format!("trap: {}: this system cannot catch signals here", signal_name(signal)));
                status = 1;
                continue;
            }
            self.traps.retain(|(n, _)| *n != signal);
            if how != Disposition::Default {
                self.traps.push((signal, String::from(action)));
            }
        }
        status
    }

    /// `alias [NAME[=TEXT]...]`: NAME read as TEXT where a command
    /// starts, from the next command on; NAME alone, or nothing, says
    /// them.
    fn alias(&mut self, arguments: &[String]) -> i32 {
        if arguments.is_empty() {
            let lines: String = self.aliases.iter().map(|(name, text)| format!("alias {name}={}\n", quote_always(text))).collect();
            self.system.write(1, &lines);
            return 0;
        }
        let mut status = 0;
        for argument in arguments {
            match argument.split_once('=') {
                Some((name, text)) if is_alias_name(name) => {
                    self.aliases.retain(|(alias, _)| alias != name);
                    self.aliases.push((String::from(name), String::from(text)));
                    self.aliases_changed = true;
                }
                Some((name, _)) => {
                    self.complain(&format!("alias: {name}: not a name an alias can have"));
                    status = 1;
                }
                None => match self.aliases.iter().find(|(alias, _)| alias == argument) {
                    Some((name, text)) => {
                        let line = format!("alias {name}={}\n", quote_always(text));
                        self.system.write(1, &line);
                    }
                    None => {
                        self.complain(&format!("alias: {argument}: not found"));
                        status = 1;
                    }
                },
            }
        }
        status
    }

    /// `unalias NAME...`, `unalias -a`.
    fn unalias(&mut self, arguments: &[String]) -> i32 {
        if arguments.first().is_some_and(|a| a == "-a") {
            self.aliases.clear();
            self.aliases_changed = true;
            return 0;
        }
        if arguments.is_empty() {
            self.complain("usage: unalias NAME... | unalias -a");
            return 2;
        }
        let mut status = 0;
        for name in arguments {
            let before = self.aliases.len();
            self.aliases.retain(|(alias, _)| alias != name);
            if self.aliases.len() == before {
                self.complain(&format!("unalias: {name}: not found"));
                status = 1;
            } else {
                self.aliases_changed = true;
            }
        }
        status
    }

    /// `readonly NAME[=VALUE]...`: NAME may not be set or unset again.
    /// `readonly` alone, or `-p`: each, as a command that makes it so.
    fn readonly(&mut self, arguments: &[String]) -> i32 {
        if arguments.is_empty() || arguments.iter().all(|a| a == "-p") {
            let lines: String = self
                .readonly
                .iter()
                .map(|name| match self.get(name) {
                    Some(value) => format!("readonly {name}={}\n", quote(&value)),
                    None => format!("readonly {name}\n"),
                })
                .collect();
            self.system.write(1, &lines);
            return 0;
        }
        let mut status = 0;
        for argument in arguments.iter().filter(|a| *a != "-p") {
            let (name, value) = match argument.split_once('=') {
                Some((name, value)) => (name, Some(String::from(value))),
                None => (argument.as_str(), None),
            };
            if !is_name(name) {
                self.complain(&format!("readonly: {name}: not a name"));
                status = 1;
                continue;
            }
            if let Some(value) = value {
                if !self.assign(name, value) {
                    status = 1;
                    continue;
                }
            }
            if !self.readonly.iter().any(|locked| locked == name) {
                self.readonly.push(String::from(name));
            }
        }
        status
    }

    /// `local NAME[=VALUE]...` (J123, from bash): in a function, NAME is
    /// its own until it returns, and then what it was before. Without a
    /// value it keeps the one it has, as dash and ash do.
    fn local(&mut self, arguments: &[String]) -> i32 {
        if self.locals.is_empty() {
            self.complain("local: only in a function");
            return 1;
        }
        let mut status = 0;
        for argument in arguments {
            let (name, value) = match argument.split_once('=') {
                Some((name, value)) => (name, Some(String::from(value))),
                None => (argument.as_str(), None),
            };
            if !is_name(name) {
                self.complain(&format!("local: {name}: not a name"));
                status = 1;
                continue;
            }
            if self.readonly.iter().any(|locked| locked == name) {
                self.complain(&format!("local: {name}: is read only"));
                status = 1;
                continue;
            }
            let before = self.variables.iter().find(|v| v.name == name).cloned();
            let frame = self.locals.last_mut().expect("in a function");
            if !frame.iter().any(|(kept, _)| kept == name) {
                frame.push((String::from(name), before));
            }
            if let Some(value) = value {
                self.assign(name, value);
            }
        }
        status
    }

    /// `getopts OPTIONS NAME [ARGUMENT...]`: the next option of the
    /// arguments (`$1` on, if none are given) into NAME, its value - for
    /// a letter followed by ':' in OPTIONS - into OPTARG, and OPTIND the
    /// argument after. 1 when no options are left. An OPTIONS starting
    /// with ':' says nothing of a wrong option: NAME is '?' (or ':' for
    /// a missing value) and OPTARG the letter.
    fn getopts(&mut self, arguments: &[String]) -> i32 {
        let [options, name, given @ ..] = arguments else {
            self.complain("usage: getopts OPTIONS NAME [ARGUMENT...]");
            return 2;
        };
        if !is_name(name) {
            self.complain(&format!("getopts: {name}: not a name"));
            return 2;
        }
        let words: Vec<String> = if given.is_empty() { self.arguments.clone() } else { given.to_vec() };
        let optind_text = self.get("OPTIND").unwrap_or_else(|| String::from("1"));
        let mut index = optind_text.parse::<usize>().ok().filter(|&n| n >= 1).unwrap_or(1);
        // Where in the argument: kept from last time if OPTIND is as it
        // was left; a script that sets OPTIND starts again.
        let mut at = if self.getopts.0 == optind_text { self.getopts.1 } else { 1 };
        let silent = options.starts_with(':');
        let letters = options.strip_prefix(':').unwrap_or(options);
        let done = |shell: &mut Self, index: usize| {
            shell.assign(name, String::from("?"));
            shell.variables.retain(|v| v.name != "OPTARG");
            shell.assign("OPTIND", index.to_string());
            shell.getopts = (index.to_string(), 1);
            1
        };
        let Some(word) = words.get(index - 1) else { return done(self, index) };
        let chars: Vec<char> = word.chars().collect();
        if at == 1 {
            if word == "--" {
                return done(self, index + 1);
            }
            if chars.len() < 2 || chars[0] != '-' {
                return done(self, index);
            }
        }
        let Some(&letter) = chars.get(at) else { return done(self, index) };
        // The next option: the rest of this argument, or the next one.
        at += 1;
        let rest: String = chars[at.min(chars.len())..].iter().collect();
        if at >= chars.len() {
            index += 1;
            at = 1;
        }
        let spec = letters.find(letter).filter(|_| letter != ':');
        let (found, value): (String, Option<String>) = match spec {
            None => {
                if silent {
                    (String::from("?"), Some(letter.to_string()))
                } else {
                    self.complain(&format!("getopts: -{letter}: not an option"));
                    (String::from("?"), None)
                }
            }
            Some(n) if letters[n + letter.len_utf8()..].starts_with(':') => {
                if !rest.is_empty() {
                    // `-ovalue`: the rest of this argument.
                    index += 1;
                    at = 1;
                    (letter.to_string(), Some(rest))
                } else if let Some(next) = words.get(index - 1) {
                    index += 1;
                    (letter.to_string(), Some(next.clone()))
                } else if silent {
                    (String::from(":"), Some(letter.to_string()))
                } else {
                    self.complain(&format!("getopts: -{letter}: needs a value"));
                    (String::from("?"), None)
                }
            }
            Some(_) => (letter.to_string(), None),
        };
        let mut status = 0;
        if !self.assign(name, found) {
            status = 2;
        }
        match value {
            Some(value) => {
                self.assign("OPTARG", value);
            }
            None => self.variables.retain(|v| v.name != "OPTARG"),
        }
        self.assign("OPTIND", index.to_string());
        self.getopts = (index.to_string(), at);
        status
    }

    /// What a name would run as: an alias, a reserved word, a function,
    /// a builtin, or a program's path. None if nothing.
    fn resolve(&mut self, name: &str) -> Option<Resolved> {
        if let Some((_, text)) = self.aliases.iter().find(|(alias, _)| alias == name) {
            return Some(Resolved::Alias(text.clone()));
        }
        if KEYWORDS.contains(&name) {
            return Some(Resolved::Keyword);
        }
        if self.function(name).is_some() {
            return Some(Resolved::Function);
        }
        if SPECIAL.contains(&name) {
            return Some(Resolved::Special);
        }
        if REGULAR.contains(&name) || self.system.owns(name) {
            return Some(Resolved::Builtin);
        }
        if name.contains('/') {
            return matches!(self.system.kind(name), Some(Kind::File { .. })).then(|| Resolved::Program(String::from(name)));
        }
        self.system.find_program(name).map(Resolved::Program)
    }

    /// `command -v NAME...` (how each would be run, briefly) and
    /// `command -V NAME...` (as `type` says it). 1 if one is nothing.
    fn command_says(&mut self, arguments: &[String]) -> i32 {
        let arguments: Vec<String> = arguments.iter().skip_while(|a| *a == "-p").cloned().collect();
        let verbose = match arguments.first().map(String::as_str) {
            Some("-v") => false,
            Some("-V") => true,
            // (`command NAME` runs NAME: `run_words_as`.)
            _ => return 0,
        };
        let mut status = 0;
        for name in &arguments[1..] {
            if verbose {
                status |= self.type_of(core::slice::from_ref(name));
                continue;
            }
            match self.resolve(name) {
                Some(Resolved::Alias(text)) => {
                    let line = format!("alias {name}={}\n", quote_always(&text));
                    self.system.write(1, &line);
                }
                Some(Resolved::Program(path)) => self.system.write(1, &format!("{path}\n")),
                Some(_) => self.system.write(1, &format!("{name}\n")),
                None => status = 1,
            }
        }
        status
    }

    /// `type NAME...`: what each would run as. 1 if one is nothing.
    fn type_of(&mut self, arguments: &[String]) -> i32 {
        let mut status = 0;
        for name in arguments {
            let line = match self.resolve(name) {
                Some(Resolved::Alias(text)) => format!("{name} is an alias for {text}\n"),
                Some(Resolved::Keyword) => format!("{name} is a shell keyword\n"),
                Some(Resolved::Function) => format!("{name} is a function\n"),
                Some(Resolved::Special) => format!("{name} is a special shell builtin\n"),
                Some(Resolved::Builtin) => format!("{name} is a shell builtin\n"),
                Some(Resolved::Program(path)) => format!("{name} is {path}\n"),
                None => {
                    self.complain(&format!("type: {name}: not found"));
                    status = 1;
                    continue;
                }
            };
            self.system.write(1, &line);
        }
        status
    }

    /// `hash [NAME...]`, `hash -r`: this shell keeps no table of where
    /// programs are - each is looked for as it starts - so there is
    /// nothing to list or forget; a NAME that would not be found is
    /// said, as POSIX asks.
    fn hash(&mut self, arguments: &[String]) -> i32 {
        let mut status = 0;
        for name in arguments.iter().filter(|a| *a != "-r") {
            if self.resolve(name).is_none() {
                self.complain(&format!("hash: {name}: not found"));
                status = 1;
            }
        }
        status
    }

    /// `umask [-S] [MASK]`: the permissions new files are not to get,
    /// said (in octal, or with -S as `u=rwx,g=rx,o=rx`) or set (octal,
    /// or symbolic: `u=rwx,go=`, `g-w`, `a+r`).
    fn umask(&mut self, arguments: &[String]) -> i32 {
        let symbolic = arguments.first().is_some_and(|a| a == "-S");
        let rest = if symbolic { &arguments[1..] } else { arguments };
        let Some(mask) = rest.first() else {
            let line = if symbolic {
                let allowed = !self.umask & 0o777;
                let part = |shift: u32| -> String {
                    [('r', 4), ('w', 2), ('x', 1)].iter().filter(|(_, bit)| allowed >> shift & bit != 0).map(|(c, _)| *c).collect()
                };
                format!("u={},g={},o={}\n", part(6), part(3), part(0))
            } else {
                format!("{:04o}\n", self.umask)
            };
            self.system.write(1, &line);
            return 0;
        };
        match umask_from(mask, self.umask) {
            Some(new) => {
                self.umask = new;
                self.system.set_umask(new);
                0
            }
            None => {
                self.complain(&format!("umask: {mask}: not a mask"));
                1
            }
        }
    }

    /// `ulimit [-H|-S] [-a | -c|-d|-f|-n|-s|-t|-v [LIMIT]]`: a limit
    /// said (`-f`, the file size, if none is named) or set (`unlimited`
    /// or a number, in the unit `-a` says); both soft and hard unless
    /// -H or -S says which. A limit this system has not is said as
    /// unlimited.
    fn ulimit(&mut self, arguments: &[String]) -> i32 {
        let (mut hard, mut soft, mut all) = (false, false, false);
        let mut which = None;
        let mut value = None;
        for argument in arguments {
            match argument.strip_prefix('-') {
                Some(flags) if !flags.is_empty() => {
                    for flag in flags.chars() {
                        match flag {
                            'H' => hard = true,
                            'S' => soft = true,
                            'a' => all = true,
                            _ => match LIMITS.iter().find(|limit| limit.0 == flag) {
                                Some(limit) => which = Some(*limit),
                                None => {
                                    self.complain(&format!("ulimit: -{flag}: not a limit this shell knows"));
                                    return 2;
                                }
                            },
                        }
                    }
                }
                _ => value = Some(argument.as_str()),
            }
        }
        let say = |shell: &mut Self, limit: (char, i32, u64, &str)| -> String {
            match shell.system.limit(limit.1) {
                Some((s, h)) => {
                    let n = if hard && !soft { h } else { s };
                    if n == u64::MAX {
                        String::from("unlimited")
                    } else {
                        (n / limit.2).to_string()
                    }
                }
                None => String::from("unlimited"),
            }
        };
        if all {
            let mut lines = String::new();
            for limit in LIMITS {
                let said = say(self, limit);
                lines.push_str(&format!("-{}: {:<26}{said}\n", limit.0, limit.3));
            }
            self.system.write(1, &lines);
            return 0;
        }
        let limit = which.unwrap_or(LIMITS[1]);
        let Some(value) = value else {
            let line = format!("{}\n", say(self, limit));
            self.system.write(1, &line);
            return 0;
        };
        let n = if value == "unlimited" {
            u64::MAX
        } else {
            match value.parse::<u64>().ok().and_then(|n| n.checked_mul(limit.2)) {
                Some(n) => n,
                None => {
                    self.complain(&format!("ulimit: {value}: not a limit"));
                    return 2;
                }
            }
        };
        let (set_soft, set_hard) = if !hard && !soft { (true, true) } else { (soft, hard) };
        match self.system.set_limit(limit.1, set_soft.then_some(n), set_hard.then_some(n)) {
            Ok(()) => 0,
            Err(why) => {
                self.complain(&format!("ulimit: {why}"));
                1
            }
        }
    }

    /// `times`: the processor time this shell and its children have
    /// used, as POSIX lays it out (user, then system time). Time not
    /// counted apart as the system's is said under user; time the
    /// system does not count at all, as 0.
    /// `kill [-s SIGNAL | -SIGNAL] PID|%JOB...`, `kill -l [STATUS]`
    /// (sh-jobs-2, POSIX's kill): SIGTERM if no signal is named; the
    /// system finds each operand (`kill_jobs`). 1 if one could not be
    /// sent, 2 for a usage error.
    fn kill(&mut self, arguments: &[String]) -> i32 {
        let mut rest = arguments;
        if rest.first().is_some_and(|a| a == "-l") {
            let names: Vec<String> = match rest.get(1) {
                Some(status) => {
                    let number = status.parse::<i32>().ok().map(|n| if n > 128 { n - 128 } else { n });
                    match number.filter(|&n| n > 0 && SIGNALS.iter().any(|&(_, known)| known == n)) {
                        Some(n) => alloc::vec![signal_name(n)],
                        None => {
                            self.complain(&format!("kill: {status}: not a signal"));
                            return 1;
                        }
                    }
                }
                None => SIGNALS.iter().filter(|&&(_, n)| n != 0).map(|&(name, _)| String::from(name)).collect(),
            };
            self.system.write(1, &format!("{}\n", names.join(" ")));
            return 0;
        }
        let mut signal = 15;
        match rest.first().map(String::as_str) {
            Some("-s") => {
                match rest.get(1).and_then(|name| signal_named(name)).filter(|&n| n != 0 || rest[1] == "0") {
                    Some(found) => signal = found,
                    None => {
                        self.complain("kill: -s needs a signal's name");
                        return 2;
                    }
                }
                rest = &rest[2..];
            }
            Some("--") => rest = &rest[1..],
            Some(option) if option.len() > 1 && option.starts_with('-') => {
                match signal_named(&option[1..]).filter(|&n| n != 0 || option == "-0") {
                    Some(found) => signal = found,
                    None => {
                        self.complain(&format!("kill: {option}: not a signal"));
                        return 2;
                    }
                }
                rest = &rest[1..];
            }
            _ => {}
        }
        if rest.is_empty() {
            self.complain("usage: kill [-s SIGNAL | -SIGNAL] PID|%JOB..., kill -l [STATUS]");
            return 2;
        }
        match self.system.kill_jobs(signal, rest) {
            Ok(()) => 0,
            Err(problems) => {
                for problem in problems {
                    self.complain(&problem);
                }
                1
            }
        }
    }

    fn times(&mut self) -> i32 {
        let (own, children) = self.system.cpu_times();
        let clock = |ns: u64| {
            let ms = ns / 1_000_000;
            format!("{}m{}.{:03}s", ms / 60_000, ms / 1000 % 60, ms % 1000)
        };
        let line = format!("{} {}\n{} {}\n", clock(own.unwrap_or(0)), clock(0), clock(children.unwrap_or(0)), clock(0));
        self.system.write(1, &line);
        0
    }

    /// `test`'s expression: 0 true, 1 false, 2 not understood.
    fn test(&mut self, arguments: &[String]) -> i32 {
        let strings: Vec<&str> = arguments.iter().map(String::as_str).collect();
        match self.truth(&strings) {
            Some(true) => 0,
            Some(false) => 1,
            None => {
                self.complain(&format!("test: {}: not understood", strings.join(" ")));
                2
            }
        }
    }

    fn truth(&mut self, arguments: &[&str]) -> Option<bool> {
        match arguments {
            [] => Some(false),
            ["!", rest @ ..] if !rest.is_empty() && !(rest.len() == 2 && is_binary(rest[0])) => self.truth(rest).map(|t| !t),
            [one] => Some(!one.is_empty()),
            [op, operand] => self.unary(op, operand),
            [left, op, right] if is_binary(op) => binary(left, op, right),
            _ => None,
        }
    }

    fn unary(&mut self, op: &str, operand: &str) -> Option<bool> {
        Some(match op {
            "-n" => !operand.is_empty(),
            "-z" => operand.is_empty(),
            "-e" => self.system.kind(operand).is_some(),
            "-f" => matches!(self.system.kind(operand), Some(Kind::File { .. })),
            "-d" => matches!(self.system.kind(operand), Some(Kind::Directory)),
            "-s" => matches!(self.system.kind(operand), Some(Kind::File { size }) if size > 0),
            // Every file can be read and written, and run if it is a
            // program: there are no permissions to say otherwise.
            "-r" | "-w" | "-x" => self.system.kind(operand).is_some(),
            _ => return None,
        })
    }
}

/// `${NAME%pattern}` and the rest: `value` without the shortest (or
/// `longest`) end - or, with `prefix`, start - that `pattern` matches.
fn remove(value: &[char], pattern: &[(char, bool)], prefix: bool, longest: bool) -> String {
    let n = value.len();
    let cut = if prefix {
        let mut lengths: Vec<usize> = (0..=n).collect();
        if longest {
            lengths.reverse();
        }
        lengths.into_iter().find(|&len| matches(pattern, &value[..len])).map(|len| (len, n))
    } else {
        let mut starts: Vec<usize> = (0..=n).rev().collect();
        if longest {
            starts.reverse();
        }
        starts.into_iter().find(|&start| matches(pattern, &value[start..])).map(|start| (0, start))
    };
    let (from, to) = cut.unwrap_or((0, n));
    value[from..to].iter().collect()
}

fn is_binary(op: &str) -> bool {
    matches!(op, "=" | "!=" | "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge")
}

fn binary(left: &str, op: &str, right: &str) -> Option<bool> {
    match op {
        "=" => Some(left == right),
        "!=" => Some(left != right),
        _ => {
            let (l, r) = (left.trim().parse::<i64>().ok()?, right.trim().parse::<i64>().ok()?);
            Some(match op {
                "-eq" => l == r,
                "-ne" => l != r,
                "-lt" => l < r,
                "-le" => l <= r,
                "-gt" => l > r,
                _ => l >= r,
            })
        }
    }
}

/// A value as sh would read it back: in single quotes if it needs them.
/// What a name would run as (`type`, `command -v`).
enum Resolved {
    Alias(String),
    Keyword,
    Function,
    Special,
    Builtin,
    Program(String),
}

/// A name an alias may have: letters, digits and `_!%,@` (POSIX's
/// portable set) and `.` and `-` (which other shells allow, and names
/// like `ls.` or `git-log` use), and not a reserved word.
fn is_alias_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "_!%,@.-".contains(c)) && !KEYWORDS.contains(&name)
}

/// A value in single quotes, always - for what is to be read back as
/// one word (`alias`, `trap -p`).
fn quote_always(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// A umask from `text` - octal, or symbolic (`u=rwx,g=rx,o=`, `go-w`,
/// `a+r`) changing `now`. None if it is neither.
fn umask_from(text: &str, now: u32) -> Option<u32> {
    if !text.is_empty() && text.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return u32::from_str_radix(text, 8).ok().filter(|&m| m <= 0o777);
    }
    // Symbolic modes say what is allowed: worked on the complement.
    let mut allowed = !now & 0o777;
    for clause in text.split(',') {
        let op_at = clause.find(['=', '+', '-'])?;
        let (who, rest) = clause.split_at(op_at);
        let mut who_bits = 0;
        for c in who.chars() {
            who_bits |= match c {
                'u' => 0o700,
                'g' => 0o070,
                'o' => 0o007,
                'a' => 0o777,
                _ => return None,
            };
        }
        if who.is_empty() {
            who_bits = 0o777;
        }
        let mut ops = rest.chars().peekable();
        while let Some(op) = ops.next() {
            let mut perm = 0;
            while let Some(&c) = ops.peek() {
                perm |= match c {
                    'r' => 0o444,
                    'w' => 0o222,
                    'x' => 0o111,
                    '=' | '+' | '-' => break,
                    _ => return None,
                };
                ops.next();
            }
            let bits = perm & who_bits;
            match op {
                '=' => allowed = (allowed & !who_bits) | bits,
                '+' => allowed |= bits,
                '-' => allowed &= !bits,
                _ => return None,
            }
        }
    }
    Some(!allowed & 0o777)
}

fn quote(value: &str) -> String {
    if !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || "_-./:=+,@%".contains(c)) {
        return value.to_owned();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Fields being made: characters, each with whether it was quoted.
#[derive(Default)]
struct Fields {
    done: Vec<Vec<(char, bool)>>,
    current: Vec<(char, bool)>,
    /// Whether there is a current field, even an empty one ("").
    live: bool,
}

impl Fields {
    fn push(&mut self, text: &str, quoted: bool) {
        self.current.extend(text.chars().map(|c| (c, quoted)));
        // Plain text that is empty makes no field: `${X:-}` alone.
        if quoted || !text.is_empty() {
            self.live = true;
        }
    }

    /// An expansion outside quotes: split at the separators.
    fn split(&mut self, text: &str, separators: &str) {
        for c in text.chars() {
            if separators.contains(c) {
                self.end();
            } else {
                self.current.push((c, false));
                self.live = true;
            }
        }
    }

    fn end(&mut self) {
        if self.live {
            self.done.push(core::mem::take(&mut self.current));
            self.live = false;
        }
    }

    fn finish(&mut self) {
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A system that runs nothing: it remembers what it was asked, and
    /// answers from what the test gave it.
    #[derive(Default)]
    struct Pretend {
        /// sh-jobs-2: how many times `reap_jobs` was asked.
        reaps: usize,
        ran: Vec<Command>,
        /// What a program exits with, by name (0 if not given).
        statuses: BTreeMap<String, i32>,
        /// What a program prints, by name, when its output is captured.
        outputs: BTreeMap<String, String>,
        /// The same as bytes, which need not be UTF-8 (sh-fixes-2).
        byte_outputs: BTreeMap<String, Vec<u8>>,
        captured: Vec<String>,
        /// Standard input's lines, for read.
        input: Vec<String>,
        files: Vec<String>,
        directories: Vec<String>,
        cwd: String,
        out: String,
        err: String,
        /// Standard output as bytes, every write to it (sh-fixes-1): what
        /// `out` holds, where all of it was text.
        out_bytes: Vec<u8>,
        /// Files there are to read, by name: their text.
        contents: BTreeMap<String, String>,
        /// What was written to files, by name.
        written: BTreeMap<String, String>,
        /// The shell's descriptors that are not as it began (0 standard
        /// input, 1 `out`, 2 `err`): None for one closed.
        table: BTreeMap<u32, Option<Open>>,
        /// The lines still to be read from each file or here-document
        /// opened, shared by the descriptors that are copies of one.
        streams: Vec<Vec<String>>,
        /// J82, J84: whether `&` may run; what was started so; the own
        /// commands' names; what they were asked, in order; the lines
        /// `source` said it ran.
        backgrounds: bool,
        started: Vec<(Vec<Command>, String)>,
        own: Vec<String>,
        asked: Vec<String>,
        /// The environment each own command was given (user-build-1).
        own_environments: Vec<Vec<String>>,
        sourced: Vec<(String, usize, String)>,
        /// Ctrl+C, pressed when `interrupted` has been asked this many
        /// times more (None: never).
        interrupt_after: Option<usize>,
        /// J120-J123: no signals at all (a system that cannot catch
        /// them); what `trap` asked of each; the signals that come, one
        /// each time `caught` is asked; the programs `find_program`
        /// finds (in /bin); the limits, of which only lowering works;
        /// the umask set, and the one it starts with (None: 022); the
        /// processor times.
        no_signals: bool,
        trapped: Vec<(i32, Disposition)>,
        arriving: Vec<i32>,
        programs: Vec<String>,
        limits: BTreeMap<i32, (u64, u64)>,
        umask_set: Option<u32>,
        umask_given: Option<u32>,
        times: (Option<u64>, Option<u64>),
    }

    /// One of the pretend shell's descriptors.
    #[derive(Debug, Clone, PartialEq)]
    enum Open {
        Input,
        Out,
        Err,
        /// Writing to the file of this name.
        File(String),
        /// Reading `streams[n]`.
        Reading(usize),
    }

    impl Pretend {
        fn open(&self, fd: u32) -> Option<Open> {
            match self.table.get(&fd) {
                Some(open) => open.clone(),
                None => [Open::Input, Open::Out, Open::Err].get(fd as usize).cloned(),
            }
        }

        fn reading(&mut self, text: &str) -> Open {
            self.streams.push(text.lines().map(String::from).collect());
            Open::Reading(self.streams.len() - 1)
        }
    }

    impl System for Pretend {
        type Saved = Vec<(u32, Option<Open>)>;

        fn redirect(&mut self, redirections: &[Redirection], save: bool) -> Result<Self::Saved, String> {
            let mut saved: Self::Saved = Vec::new();
            for redirection in redirections {
                let fd = redirection.fd();
                if save && !saved.iter().any(|(n, _)| *n == fd) {
                    saved.push((fd, self.open(fd)));
                }
                let open = match redirection {
                    Redirection::In { path, .. } => match self.contents.get(path).cloned() {
                        Some(text) => Ok(Some(self.reading(&text))),
                        None => Err(format!("{path}: no such file")),
                    },
                    Redirection::Out { path, append, .. } => {
                        let file = self.written.entry(path.clone()).or_default();
                        if !append {
                            file.clear();
                        }
                        Ok(Some(Open::File(path.clone())))
                    }
                    Redirection::ReadWrite { path, .. } => Ok(Some(Open::File(path.clone()))),
                    Redirection::Copy { to, .. } => match self.open(*to) {
                        Some(open) => Ok(Some(open)),
                        None => Err(format!("{to}: not an open descriptor")),
                    },
                    Redirection::Close { .. } => Ok(None),
                    Redirection::Here { text, .. } => Ok(Some(self.reading(text))),
                };
                match open {
                    Ok(open) => {
                        self.table.insert(fd, open);
                    }
                    Err(why) => {
                        self.restore(saved);
                        return Err(why);
                    }
                }
            }
            Ok(saved)
        }

        fn restore(&mut self, saved: Self::Saved) {
            for (fd, open) in saved.into_iter().rev() {
                self.table.insert(fd, open);
            }
        }

        fn pipeline(&mut self, commands: &[Command]) -> i32 {
            self.ran.extend(commands.iter().cloned());
            let last = &commands[commands.len() - 1];
            if last.shell.is_some() {
                return i32::from(last.words.first().is_some_and(|w| w == "false"));
            }
            if last.words[0] == "nothing" {
                self.err.push_str("sh: nothing: not found\n");
                return 127;
            }
            *self.statuses.get(&last.words[0]).unwrap_or(&0)
        }

        fn capture(&mut self, command: &Command) -> (String, i32) {
            let script = command.shell.as_ref().map(|copy| copy.script.clone()).unwrap_or_default();
            self.captured.push(script.clone());
            let name = script.split(' ').next().unwrap_or("");
            (self.outputs.get(name).cloned().unwrap_or_default(), *self.statuses.get(name).unwrap_or(&0))
        }

        /// Bytes from `byte_outputs` if the command is named there, else
        /// `capture`'s text.
        fn capture_bytes(&mut self, command: &Command) -> (Vec<u8>, i32) {
            let script = command.shell.as_ref().map(|copy| copy.script.clone()).unwrap_or_default();
            let name = String::from(script.split(' ').next().unwrap_or(""));
            match self.byte_outputs.get(&name).cloned() {
                Some(bytes) => {
                    self.captured.push(script);
                    (bytes, *self.statuses.get(&name).unwrap_or(&0))
                }
                None => {
                    let (text, status) = self.capture(command);
                    (text.into_bytes(), status)
                }
            }
        }

        fn glob(&mut self, pattern: &str) -> Vec<String> {
            let mut found: Vec<String> = self.files.iter().filter(|f| matches(pattern.as_bytes(), f.as_bytes())).cloned().collect();
            found.sort();
            found
        }

        fn chdir(&mut self, path: &str) -> Result<(), String> {
            let full = if path.starts_with('/') { String::from(path) } else { format!("{}/{}", self.cwd.trim_end_matches('/'), path) };
            if self.directories.contains(&full) {
                self.cwd = full;
                Ok(())
            } else {
                Err(String::from("no such directory"))
            }
        }

        fn cwd(&mut self) -> String {
            self.cwd.clone()
        }

        fn kind(&mut self, path: &str) -> Option<Kind> {
            if self.directories.iter().any(|d| d == path) {
                Some(Kind::Directory)
            } else if self.files.iter().any(|f| f == path) {
                Some(Kind::File { size: path.len() as u64 - 1 })
            } else {
                None
            }
        }

        fn write(&mut self, fd: u32, text: &str) {
            self.write_bytes(fd, &text_bytes(text));
        }

        fn write_bytes(&mut self, fd: u32, bytes: &[u8]) {
            let text = &String::from_utf8_lossy(bytes);
            match self.open(fd) {
                Some(Open::Out) => {
                    self.out_bytes.extend_from_slice(bytes);
                    self.out.push_str(text);
                }
                Some(Open::Err) => self.err.push_str(text),
                Some(Open::File(name)) => self.written.entry(name).or_default().push_str(text),
                _ => {}
            }
        }

        fn read_line(&mut self) -> Option<String> {
            let lines = match self.open(0)? {
                Open::Input => &mut self.input,
                Open::Reading(n) => &mut self.streams[n],
                _ => return None,
            };
            (!lines.is_empty()).then(|| lines.remove(0))
        }

        fn pid(&self) -> i32 {
            42
        }

        fn backgrounds(&self) -> bool {
            self.backgrounds
        }

        fn background(&mut self, commands: &[Command], text: &str) -> i32 {
            self.started.push((commands.to_vec(), String::from(text)));
            0
        }

        /// Process 77, once anything was started.
        fn last_background(&self) -> Option<i32> {
            (!self.started.is_empty()).then_some(77)
        }

        fn wait_jobs(&mut self, which: &[String]) -> Result<i32, String> {
            if !self.backgrounds {
                return Err(String::from("wait: no jobs in this shell"));
            }
            self.asked.push(format!("wait {}", which.join(" ")).trim_end().to_string());
            Ok(if which.is_empty() { 0 } else { 5 })
        }

        fn list_jobs(&mut self) -> Vec<String> {
            self.started.iter().enumerate().map(|(n, (_, text))| format!("[{}] Done {text}", n + 1)).collect()
        }

        fn reap_jobs(&mut self) {
            self.reaps += 1;
        }

        /// `%9` is no job.
        fn kill_jobs(&mut self, signal: i32, which: &[String]) -> Result<(), Vec<String>> {
            if !self.backgrounds {
                return Err(vec![String::from("kill: no jobs in this shell")]);
            }
            self.asked.push(format!("kill {signal} {}", which.join(" ")));
            match which.iter().find(|w| *w == "%9") {
                Some(_) => Err(vec![String::from("kill: %9: no such job")]),
                None => Ok(()),
            }
        }

        fn job_control(&mut self, on: bool) -> bool {
            self.asked.push(format!("monitor {on}"));
            self.backgrounds
        }

        fn read_file(&mut self, path: &str) -> Result<String, String> {
            self.contents.get(path).cloned().ok_or_else(|| String::from("no such file"))
        }

        fn owns(&self, name: &str) -> bool {
            self.own.iter().any(|own| own == name)
        }

        fn own(&mut self, words: &[String], environment: &[String]) -> Own {
            self.asked.push(words.join(" "));
            self.own_environments.push(environment.to_vec());
            match words[0].as_str() {
                "time" => Own::Around { words: words[1..].to_vec(), token: 7 },
                "ps" => {
                    self.write(1, "PID NAME\n");
                    Own::Done(0)
                }
                _ => Own::Done(3),
            }
        }

        fn own_after(&mut self, token: u64, status: i32) {
            self.asked.push(format!("after {token} {status}"));
        }

        fn sourcing(&mut self, name: &str, line: usize, text: &str) {
            self.sourced.push((String::from(name), line, String::from(text)));
        }

        fn interrupted(&mut self) -> bool {
            match &mut self.interrupt_after {
                Some(0) => true,
                Some(n) => {
                    *n -= 1;
                    false
                }
                None => false,
            }
        }

        fn pipeline_statuses(&mut self, commands: &[Command]) -> Vec<i32> {
            self.ran.extend(commands.iter().cloned());
            commands
                .iter()
                .map(|command| match (&command.shell, command.words.first()) {
                    // A copy of the shell: as `pipeline` says of one.
                    (Some(_), first) => i32::from(first.is_some_and(|w| w == "false")),
                    (None, Some(name)) => *self.statuses.get(name).unwrap_or(&0),
                    (None, None) => 0,
                })
                .collect()
        }

        fn trap_signal(&mut self, signal: i32, how: Disposition) -> bool {
            self.trapped.push((signal, how));
            !self.no_signals
        }

        fn caught(&mut self) -> Option<i32> {
            (!self.arriving.is_empty()).then(|| self.arriving.remove(0))
        }

        fn find_program(&mut self, name: &str) -> Option<String> {
            self.programs.iter().any(|p| p == name).then(|| format!("/bin/{name}"))
        }

        fn limit(&mut self, resource: i32) -> Option<(u64, u64)> {
            self.limits.get(&resource).copied()
        }

        fn set_limit(&mut self, resource: i32, soft: Option<u64>, hard: Option<u64>) -> Result<(), String> {
            let Some(now) = self.limits.get_mut(&resource) else { return Err(String::from("no such limit here")) };
            if soft.is_some_and(|n| n > now.1) || hard.is_some_and(|n| n > now.1) {
                return Err(String::from("a limit can only be lowered"));
            }
            *now = (soft.unwrap_or(now.0), hard.unwrap_or(now.1));
            Ok(())
        }

        fn set_umask(&mut self, mask: u32) {
            self.umask_set = Some(mask);
        }

        fn mask_now(&mut self) -> u32 {
            self.umask_given.unwrap_or(0o022)
        }

        fn cpu_times(&mut self) -> (Option<u64>, Option<u64>) {
            self.times
        }
    }

    /// `*`, `?` and `\` - enough of a wildcard for the tests.
    fn matches(pattern: &[u8], name: &[u8]) -> bool {
        match (pattern.first(), name.first()) {
            (None, None) => true,
            (Some(b'*'), _) => matches(&pattern[1..], name) || (!name.is_empty() && matches(pattern, &name[1..])),
            (Some(b'?'), Some(_)) => matches(&pattern[1..], &name[1..]),
            (Some(b'\\'), Some(&n)) => pattern.get(1) == Some(&n) && matches(&pattern[2..], &name[1..]),
            (Some(&p), Some(&n)) => p == n && matches(&pattern[1..], &name[1..]),
            _ => false,
        }
    }

    fn shell() -> Shell<Pretend> {
        let system = Pretend { cwd: String::from("/t"), directories: vec![String::from("/t"), String::from("/t/sub")], ..Pretend::default() };
        Shell::new(system, &[String::from("HOME=/home"), String::from("CC=tcc")], String::from("sh"), Vec::new())
    }

    fn words(command: &Command) -> Vec<&str> {
        command.words.iter().map(String::as_str).collect()
    }

    fn ran(shell: &Shell<Pretend>) -> Vec<Vec<&str>> {
        shell.system.ran.iter().map(words).collect()
    }

    fn run(script: &str) -> Shell<Pretend> {
        let mut shell = shell();
        shell.run(script);
        shell
    }

    #[test]
    fn words_are_split_and_quoted_as_sh_does() {
        let shell = run("cc  -c x.c\t-o 'a b' \"c d\" e\\ f '' \"\"");
        assert_eq!(ran(&shell), vec![vec!["cc", "-c", "x.c", "-o", "a b", "c d", "e f", "", ""]]);
        let shell = run("echo \"say \\\"hi\\\" \\x\" 'it''s' a\\\nb");
        assert_eq!(shell.system.out, "say \"hi\" \\x its ab\n");
        let shell = run("cc -DX=1 a=b # a comment\n");
        assert_eq!(ran(&shell), vec![vec!["cc", "-DX=1", "a=b"]]);
    }

    #[test]
    fn lists_run_one_after_another() {
        let done = run("a; b\nc ;");
        assert_eq!(ran(&done), vec![vec!["a"], vec!["b"], vec!["c"]]);
        let mut shell = self::shell();
        shell.system.statuses.insert(String::from("bad"), 3);
        assert_eq!(shell.run("bad && skipped; bad || rescued && after"), 0);
        assert_eq!(ran(&shell), vec![vec!["bad"], vec!["bad"], vec!["rescued"], vec!["after"]]);
        let mut shell = self::shell();
        shell.system.statuses.insert(String::from("bad"), 3);
        assert_eq!(shell.run("good &&\n bad && x"), 3, "x skipped: the status is bad's");
        assert_eq!(shell.run("bad && x || y"), 0);
        assert_eq!(ran(&shell), vec![vec!["good"], vec!["bad"], vec!["bad"], vec!["y"]]);
    }

    #[test]
    fn a_status_is_the_last_commands_and_can_be_negated() {
        let mut shell = shell();
        shell.system.statuses.insert(String::from("bad"), 3);
        assert_eq!(shell.run("bad"), 3);
        assert_eq!(shell.run("! bad"), 0);
        assert_eq!(shell.run("! good"), 1);
        assert_eq!(shell.run("bad; echo $?"), 0);
        assert_eq!(shell.system.out, "3\n");
        assert_eq!(shell.run("nothing"), 127);
        assert_eq!(shell.run("exit 5; echo no"), 5);
        assert_eq!(shell.system.out, "3\n");
    }

    #[test]
    fn set_e_stops_at_a_failure_that_is_not_a_condition() {
        let mut shell = shell();
        shell.system.statuses.insert(String::from("bad"), 4);
        assert_eq!(shell.run("set -e; bad && x; ! bad; ! good; bad || y; echo still; bad; echo not"), 4);
        assert_eq!(shell.system.out, "still\n");
        assert_eq!(ran(&shell), vec![vec!["bad"], vec!["bad"], vec!["good"], vec!["bad"], vec!["y"], vec!["bad"]]);
        let mut shell = self::shell();
        shell.system.statuses.insert(String::from("bad"), 4);
        shell.set_errexit(true);
        assert_eq!(shell.run("good && bad; echo not"), 4, "the last of an && list counts");
        assert_eq!(shell.system.out, "");
    }

    #[test]
    fn pipelines_and_redirections() {
        let shell = run("a x | b 2>&1 | c > out 2>err < in >> log 3>&- 1<&0");
        let commands = &shell.system.ran;
        assert_eq!(commands.len(), 3);
        assert_eq!(words(&commands[0]), vec!["a", "x"]);
        assert_eq!(commands[1].redirections, vec![Redirection::Copy { fd: 2, to: 1 }]);
        assert_eq!(
            commands[2].redirections,
            vec![
                Redirection::Out { fd: 1, path: String::from("out"), append: false },
                Redirection::Out { fd: 2, path: String::from("err"), append: false },
                Redirection::In { fd: 0, path: String::from("in") },
                Redirection::Out { fd: 1, path: String::from("log"), append: true },
                Redirection::Close { fd: 3 },
                Redirection::Copy { fd: 1, to: 0 },
            ]
        );
        let shell = run("echo 2 > f; echo \"2\">g");
        assert_eq!(shell.system.written.get("f").map(String::as_str), Some("2\n"), "a number apart, or quoted, is a word");
        assert_eq!(shell.system.written.get("g").map(String::as_str), Some("2\n"));
        let shell = run("a <> f; b 3<>g");
        assert_eq!(shell.system.ran[0].redirections, vec![Redirection::ReadWrite { fd: 0, path: String::from("f") }]);
        assert_eq!(shell.system.ran[1].redirections, vec![Redirection::ReadWrite { fd: 3, path: String::from("g") }]);
        let shell = run("X=out; echo hi > $X.txt");
        assert_eq!(shell.system.written.get("out.txt").map(String::as_str), Some("hi\n"));
    }

    #[test]
    fn a_builtin_alone_runs_here_and_in_a_pipeline_elsewhere() {
        let shell = run("echo one two; echo -n three");
        assert_eq!(shell.system.out, "one two\nthree");
        assert!(shell.system.ran.is_empty());
        let shell = run("echo hi | wc");
        assert_eq!(shell.system.ran.len(), 2);
        assert!(shell.system.ran[0].shell.is_some() && shell.system.ran[1].shell.is_none());
        assert_eq!(shell.system.out, "", "not said here: the pipeline's echo says it");
        let shell = run("> made");
        assert!(shell.system.ran.is_empty(), "made here: nothing is run");
        assert_eq!(shell.system.written.get("made").map(String::as_str), Some(""));
    }

    #[test]
    fn variables_are_set_used_and_exported() {
        let shell = run("X=1 Y='a b'; echo $X \"$Y\" ${X} ${CC} ${NO} end");
        assert_eq!(shell.system.out, "1 a b 1 tcc end\n");
        let shell = run("X=1; cc; export X; cc; Z=9 cc; export W=2; unset CC; cc");
        let env: Vec<&Vec<String>> = shell.system.ran.iter().map(|c| &c.environment).collect();
        assert_eq!(*env[0], vec!["HOME=/home", "CC=tcc"]);
        assert_eq!(*env[1], vec!["HOME=/home", "CC=tcc", "X=1"]);
        assert_eq!(*env[2], vec!["HOME=/home", "CC=tcc", "X=1", "Z=9"]);
        assert_eq!(*env[3], vec!["HOME=/home", "X=1", "W=2"]);
        let shell = run("CC=clang cc; echo $CC");
        assert_eq!(shell.system.ran[0].environment, vec!["HOME=/home", "CC=clang"], "for the command only");
        assert_eq!(shell.system.out, "tcc\n");
        let shell = run("A=x B=$A; echo $B");
        assert_eq!(shell.system.out, "x\n", "assignments in order");
    }

    #[test]
    fn wordexp_refuses_what_is_more_than_words() {
        use Unwordable::*;
        for fine in ["a b", "'a|b' \"c;d\" e\\&f", "$(ls | wc) $((1+(2*3)))", "${HOME} ${X:-a b}", "~/x *.c", "`date`", "${X-{}", "${X-\"$\"{A}B}"] {
            assert_eq!(wordexp_check(fine, false), Ok(()), "{fine}");
        }
        for bad in ["a|b", "a;b", "a&", "a>b", "<x", "{ a; }", "a\nb", "a}"] {
            assert_eq!(wordexp_check(bad, false), Err(BadCharacter), "{bad}");
        }
        // A parenthesis alone: libc-test's WRDE_SYNTAX, or with nocmd
        // WRDE_BADCHAR (J108).
        assert_eq!(wordexp_check("(a)", false), Err(Syntax));
        assert_eq!(wordexp_check("(a)", true), Err(BadCharacter));
        assert_eq!(wordexp_check("$(ls)", true), Err(CommandSubstitution));
        assert_eq!(wordexp_check("`ls`", true), Err(CommandSubstitution));
        assert_eq!(wordexp_check("'$(ls)' \\`ls\\` $((1+2))", true), Ok(()), "quoted, escaped, or arithmetic");
        assert_eq!(wordexp_check("a\\", false), Err(Syntax));
    }

    #[test]
    fn the_rest_of_libc_tests_wordexp() {
        use Unwordable::*;
        // J108: comments, $'...', parentheses and braces inside ${...},
        // arithmetic with quotes and ${...} in it.
        assert_eq!(wordexp_check("#!@$^%&*(_+=<<-0>[{`${", true), Ok(()), "a comment");
        assert_eq!(wordexp_check("#'\necho x\\'", true), Err(BadCharacter), "a comment ends at its line");
        assert_eq!(wordexp_check("$'\\''$(echo bad)\\'", true), Err(CommandSubstitution));
        assert_eq!(wordexp_check("$'\\'$(echo bad)'\\'", true), Ok(()), "inside $'...'");
        assert_eq!(wordexp_check("$'\\'", true), Err(Syntax), "open");
        assert_eq!(wordexp_check("${X-$''}", true), Err(Syntax));
        assert_eq!(wordexp_check("${X-\"$'$(cmd)'y\"}", true), Err(CommandSubstitution));
        assert_eq!(wordexp_check("\"${X-$'$(cmd)'y}\"", true), Err(Syntax));
        assert_eq!(wordexp_check("$((${X-$'$(cmd)'y}))", true), Err(Syntax));
        assert_eq!(wordexp_check("${X-\"$\"(echo x)}", true), Ok(()));
        assert_eq!(wordexp_check("${X-\"$\"{A}B}", true), Err(BadCharacter));
        assert_eq!(wordexp_check("${X=2} $((${X-))}+1))", true), Ok(()));
        assert_eq!(wordexp_check("${X=2} $((${X-')'}+1))", true), Ok(()));
        assert_eq!(wordexp_check("${X=1} $((${X-'}))", true), Err(Syntax));
        assert_eq!(wordexp_check("\"${X-\"$\"{A}B}\"", true), Ok(()), "inside double quotes a {{ nests");
        assert_eq!(wordexp_check("${X=12} $((${X%\"'$(cmd)'\"}))", true), Err(CommandSubstitution), "' is a character in \"...\"");
        assert_eq!(wordexp_check("\"${AB%${X-'$(echo b)'}}\"", true), Ok(()), "in a pattern ' quotes");
        assert_eq!(wordexp_check("\"${X-'$'A}\"", true), Err(Syntax), "in a quoted word ' is refused");
        assert_eq!(wordexp_check("\"${X-'\"'}\"}\"\"'$(echo bad)'\"'\"\\'", false), Ok(()), "but not without nocmd");
        assert_eq!(wordexp_check("${X=2} \"$((${X-$((}))}+1))\"", true), Ok(()));
        assert_eq!(wordexp_check("$((1 + #x))\n1))", true), Err(Syntax), "a # in arithmetic");
        let mut shell = shell();
        let mut all = |words: &str| shell.fields_of_checked(words, false, false);
        assert_eq!(all("$'x' $'$' $'a\\tb'"), Ok(vec![String::from("x"), String::from("$"), String::from("a\tb")]));
        assert_eq!(all("\"$'x'\""), Ok(vec![String::from("$'x'")]), "not inside double quotes");
        assert_eq!(all("${X=2} $((${X-))}+1))"), Ok(vec![String::from("2"), String::from("3")]));
        assert_eq!(all("$((X(+)1))"), Err(Unexpanded::Failed), "not arithmetic");
        assert_eq!(all("$((\"1\"))"), Err(Unexpanded::Failed));
        assert_eq!(all("${NO?no}"), Err(Unexpanded::Failed));
        assert_eq!(shell.system.err, "", "nothing said without WRDE_SHOWERR");
        // printf, built in.
        let shell = run("printf 'a\\nb\\n'; printf '%s-%d|%5s|%-3d|%03d\\n' x 7 r 4 9; printf '%s\\n' one two");
        assert_eq!(shell.system.out, "a\nb\nx-7|    r|4  |009\none\ntwo\n");
    }

    /// A command substitution's bytes are kept, a byte that is not UTF-8
    /// too, through a variable, field splitting and `printf` (sh-fixes-2).
    #[test]
    fn a_substitution_keeps_its_bytes() {
        let with = |output: &[u8], script: &str| {
            let mut shell = shell();
            shell.system.byte_outputs.insert(String::from("printf"), output.to_vec());
            shell.run(script);
            shell.system.out_bytes
        };
        // "é" in UTF-8, and a lone byte that is not UTF-8.
        assert_eq!(with(&[0xC3, 0xA9], "x=$(printf '\\303\\251'); printf '%s' \"$x\""), [0xC3, 0xA9]);
        assert_eq!(with(&[0xFF], "x=$(printf '\\377'); printf '%s' \"$x\""), [0xFF]);
        assert_eq!(with(&[0xFF], "printf '%s' \"$(printf '\\377')\""), [0xFF], "without a variable");
        assert_eq!(with(&[0xC3], "x=$(printf '\\303'); printf '[%s]' $x"), [b'[', 0xC3, b']'], "a lone first byte, unquoted");
        // Field splitting splits at spaces, never inside a kept byte; the
        // trailing new line is taken off as before.
        assert_eq!(with(&[0xFF, b' ', 0xFE, b'\n'], "for w in $(printf x); do printf '<%s>' \"$w\"; done"), [b'<', 0xFF, b'>', b'<', 0xFE, b'>']);
        // echo writes it too; %c takes the kept byte whole; %.1s one character.
        assert_eq!(with(&[0x80, b'a'], "echo $(printf x)"), [0x80, b'a', b'\n']);
        assert_eq!(with(&[0x80, b'a'], "printf '%c|%.1s' \"$(printf x)\" \"$(printf x)\""), [0x80, b'|', 0x80]);
        // U+10FF00's own UTF-8 (F4 8F BC 80) and U+10FFFF's come out as the
        // same bytes: a real character of that range is kept as its bytes,
        // never taken for a kept byte.
        assert_eq!(with(&[0xF4, 0x8F, 0xBC, 0x80], "x=$(printf '\\364\\217\\274\\200'); printf '%s' \"$x\""), [0xF4, 0x8F, 0xBC, 0x80]);
        assert_eq!(with(&[0xF4, 0x8F, 0xBF, 0xBF, 0xFF], "printf '%s' \"$(printf x)\""), [0xF4, 0x8F, 0xBF, 0xBF, 0xFF]);
        // Text that is UTF-8 - é, the euro, a character just below the
        // range - is unchanged, in the shell's text and out.
        assert_eq!(with("é€\u{10FEFF}".as_bytes(), "printf '%s' \"$(printf x)\""), "é€\u{10FEFF}".as_bytes());
        assert_eq!(text_from_bytes("é€ plain".as_bytes()), "é€ plain");
        assert_eq!(text_from_bytes("\u{10FF00}".as_bytes()).chars().count(), 4, "a real U+10FF00: its four bytes, each kept");
        assert_eq!(text_bytes(&text_from_bytes(b"plain \xE2\x82\xAC")), b"plain \xE2\x82\xAC");
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(text_bytes(&text_from_bytes(&all)), all);
        assert_eq!(text_from_bytes(&[0xE2, 0x82]).chars().count(), 2, "a cut-off sequence: each byte kept");
    }

    /// sh-fixes-1 (MaK-WSL's finding): an octal escape is one byte, not
    /// a character - in the format and in `%b`'s argument; text goes out
    /// as its UTF-8 bytes, unchanged.
    #[test]
    fn printf_writes_an_octal_escape_as_one_byte() {
        let bytes = |script: &str| run(script).system.out_bytes;
        assert_eq!(bytes("printf '\\303\\251'"), [0xC3, 0xA9], "the two bytes of é, not four");
        assert_eq!(bytes("printf 'a\\0b'"), [b'a', 0, b'b'], "\\0: a NUL byte");
        assert_eq!(bytes("printf '\\377'"), [0xFF]);
        assert_eq!(bytes("printf '\\101'"), *b"A");
        assert_eq!(bytes("printf '\\1011'"), *b"A1", "three digits at most");
        assert_eq!(bytes("printf '\\777'"), [0xFF], "over 0o377: the low eight bits, as bash and dash");
        assert_eq!(bytes("printf '%b' '\\303\\251'"), [0xC3, 0xA9], "%b's escapes too");
        assert_eq!(bytes("printf '[%b]' 'x\\0y'"), [b'[', b'x', 0, b'y', b']']);
        assert_eq!(bytes("printf '%s' \u{e9}"), "\u{e9}".as_bytes(), "text: its UTF-8 bytes, unchanged");
        assert_eq!(bytes("printf '%c' \u{e9}t"), "\u{e9}".as_bytes(), "%c: the whole first character");
        assert_eq!(bytes("printf '\u{e9}%s\\n' \u{fc}"), "\u{e9}\u{fc}\n".as_bytes(), "the format's own text too");
        assert_eq!(bytes("printf '%3s|%-3s|' \u{e9} \u{e9}"), "  \u{e9}|\u{e9}  |".as_bytes(), "the width counts characters, as before");
        // What was text before reads as before.
        assert_eq!(run("printf '\\303\\251'").system.out, "\u{e9}");
    }

    #[test]
    fn words_inside_braces_as_posix_has_them() {
        let mut shell = shell();
        let one = |shell: &mut Shell<Pretend>, words: &str| shell.fields_of(words).unwrap();
        assert_eq!(one(&mut shell, "\"${X-\\'}\""), vec![String::from("\\'")], "a backslash before ' kept");
        assert_eq!(one(&mut shell, "\"${X-\"'\"}\""), vec![String::from("'")], "a quoted string inside");
        assert_eq!(one(&mut shell, "\"${X-\\{}\""), vec![String::from("\\{")]);
        assert_eq!(one(&mut shell, "\"${X-\\}}\""), vec![String::from("}")], "a backslashed brace is a brace");
        assert_eq!(one(&mut shell, "\"${X-\"$\"A}\""), vec![String::from("$A")]);
        assert_eq!(one(&mut shell, "${X-~} ${X-~/src}"), vec![String::from("/home"), String::from("/home/src")]);
        assert_eq!(one(&mut shell, "\"${X-~}\""), vec![String::from("~")], "quoted: no ~");
        assert_eq!(one(&mut shell, "${X-'a  b'}"), vec![String::from("a  b")]);
        // ${NAME?word}: the value if set; if not, an error that names it.
        assert_eq!(one(&mut shell, "${CC?unset} ${CC:?}"), vec![String::from("tcc"), String::from("tcc")]);
        assert_eq!(shell.fields_of_checked("${NO?not here}", false, true), Err(Unexpanded::Failed));
        assert!(shell.system.err.contains("NO: not here"), "{}", shell.system.err);
        assert_eq!(shell.fields_of_checked("${NO:?}", false, true), Err(Unexpanded::Failed));
        assert!(shell.system.err.contains("NO: parameter null or not set"));
        // In a script: the error ends it, before the command runs.
        let shell = run("echo before; echo ${NO?gone} never; echo after");
        assert_eq!(shell.system.out, "before\n");
        assert_eq!(shell.status, 2);
    }

    #[test]
    fn set_u_ends_a_script_at_a_variable_not_set() {
        let shell = run("set -u; echo $- ${NO-ok}; echo $CC; echo $NO; echo never");
        assert_eq!(shell.system.out, "u ok\ntcc\n");
        assert_eq!(shell.system.err, "sh: NO: parameter not set\n");
        assert_eq!(shell.status, 2);
        let shell = run("set -u; set +u; echo $NO end");
        assert_eq!(shell.system.out, "end\n", "set +u: as before");
        let shell = run("set -eux; echo $-");
        assert_eq!(shell.system.out, "eux\n");
    }

    #[test]
    fn fields_checked_for_unset_variables() {
        let mut shell = shell();
        assert_eq!(shell.fields_of_checked("a $CC 'b c'", true, false), Ok(vec![String::from("a"), String::from("tcc"), String::from("b c")]));
        assert_eq!(shell.fields_of_checked("x $NO y", false, false), Ok(vec![String::from("x"), String::from("y")]));
        assert_eq!(shell.fields_of_checked("x $NO y", true, false), Err(Unexpanded::Unset(String::from("NO"))));
        assert_eq!(shell.fields_of_checked("${#NO}", true, false), Err(Unexpanded::Unset(String::from("NO"))));
        assert_eq!(shell.fields_of_checked("${NO-default} ${NO:+alt}", true, false), Ok(vec![String::from("default")]));
        assert!(matches!(shell.fields_of_checked("'open", true, false), Err(Unexpanded::Refused(_))));
        // And the setting does not stay: the next expansion is plain.
        assert_eq!(shell.fields_of("$NO z").unwrap(), vec![String::from("z")]);
    }

    #[test]
    fn parameters_with_defaults_and_lengths() {
        let shell = run("E=; echo ${NO-d1} ${E-d2}. ${E:-d3} ${CC:-d4} ${NO+a1}. ${CC+a2} ${E:+a3}. ${#CC} ${#NO}");
        assert_eq!(shell.system.out, "d1 . d3 tcc . a2 . 3 0\n");
        let shell = run("echo ${N=set}; echo $N ${M:-\"two words\"} ${M:-$CC.c}");
        assert_eq!(shell.system.out, "set\nset two words tcc.c\n");
        let shell = run("echo \"${NO:-a  b}\" ${NO:-a  b}");
        assert_eq!(shell.system.out, "a  b a b\n");
        let shell = run("echo $$ $- $1 $# $0; set -e; echo $-");
        assert_eq!(shell.system.out, "42 0 sh\ne\n", "$- and $1 empty: no words");
    }

    #[test]
    fn unquoted_expansions_are_split() {
        let shell = run("F='-c   x.c'; cc $F \"$F\" a${F}b; E=; cc $E \"$E\" x$E");
        assert_eq!(ran(&shell), vec![vec!["cc", "-c", "x.c", "-c   x.c", "a-c", "x.cb"], vec!["cc", "", "x"]]);
        let shell = run("IFS=:; P=a:b::c; cc $P");
        assert_eq!(ran(&shell), vec![vec!["cc", "a", "b", "c"]]);
    }

    #[test]
    fn the_arguments_and_quoted_at() {
        let mut shell = Shell::new(Pretend::default(), &[], String::from("me"), vec![String::from("a b"), String::from("c")]);
        shell.run("cc \"$@\"; cc $@; cc \"$*\"; cc \"x$@y\"; shift; cc \"$@\" $#; set -- p q r; cc $2 $#");
        assert_eq!(
            ran(&shell),
            vec![
                vec!["cc", "a b", "c"],
                vec!["cc", "a", "b", "c"],
                vec!["cc", "a b c"],
                vec!["cc", "xa b", "cy"],
                vec!["cc", "c", "1"],
                vec!["cc", "q", "3"]
            ]
        );
        let mut shell = Shell::new(Pretend::default(), &[], String::from("me"), Vec::new());
        shell.run("cc \"$@\" end");
        assert_eq!(ran(&shell), vec![vec!["cc", "end"]], "no arguments: no word at all");
    }

    #[test]
    fn command_substitution() {
        let mut shell = shell();
        shell.system.outputs.insert(String::from("pwd"), String::from("/t/sub\n\n"));
        shell.system.outputs.insert(String::from("list"), String::from("a b\nc\n"));
        shell.run("cd $(pwd); cc `list` \"$(list)\"; X=$(list); echo \"$X\"");
        assert_eq!(shell.system.cwd, "/t/sub");
        assert_eq!(ran(&shell), vec![vec!["cc", "a", "b", "c", "a b\nc"]]);
        assert_eq!(shell.system.out, "a b\nc\n");
        assert_eq!(shell.system.captured, vec!["pwd", "list", "list", "list"]);
        let mut shell = self::shell();
        shell.system.statuses.insert(String::from("fails"), 6);
        assert_eq!(shell.run("X=$(fails)"), 6, "an assignment's status is its substitution's");
        let mut shell = self::shell();
        shell.run("cc $(echo \"(a)\" ')' | x) end");
        assert_eq!(shell.system.captured, vec!["echo \"(a)\" ')' | x"]);
    }

    #[test]
    fn wildcards_match_files_outside_quotes() {
        let mut shell = shell();
        shell.system.files = ["b.o", "a.o", "x.c", "*.z", "a.z"].iter().map(|f| String::from(*f)).collect();
        shell.run("rm *.o; rm '*.o' \"*\".?; rm *.none; rm x.?; P='*.o'; rm $P \"$P\"");
        assert_eq!(
            ran(&shell),
            vec![vec!["rm", "a.o", "b.o"], vec!["rm", "*.o", "*.z"], vec!["rm", "*.none"], vec!["rm", "x.c"], vec!["rm", "a.o", "b.o", "*.o"]],
            "\"*\".?: the quoted * only itself, not a.z or a.o"
        );
    }

    #[test]
    fn cd_pwd_and_home() {
        let mut shell = shell();
        shell.system.directories.push(String::from("/home"));
        assert_eq!(shell.run("cd sub && pwd && cd /nowhere"), 1);
        assert_eq!(shell.system.out, "/t/sub\n");
        assert_eq!(shell.system.err, "sh: cd: /nowhere: no such directory\n");
        shell.run("cd; pwd; cd -; echo ~ ~/x a~ \"~\"");
        assert_eq!(shell.system.out, "/t/sub\n/home\n/home /home/x a~ ~\n");
        assert_eq!(shell.system.cwd, "/t/sub");
        // Two directories: refused, and nowhere is gone to.
        shell.system.err.clear();
        assert_eq!(shell.run("cd /home sub"), 1);
        assert_eq!(shell.system.err, "sh: cd: too many arguments\n");
        assert_eq!(shell.system.cwd, "/t/sub");
    }

    #[test]
    fn test_and_brackets() {
        let mut shell = shell();
        shell.system.files = vec![String::from("full"), String::from("e")];
        let cases = [
            ("test -f full", 0),
            ("test -d full", 1),
            ("[ -d sub ]", 1),
            ("[ -d /t ]", 0),
            ("[ -e none ]", 1),
            ("[ -s full ]", 0),
            ("[ -s e ]", 1),
            ("test a = a", 0),
            ("test a != a", 1),
            ("[ 3 -lt 10 ]", 0),
            ("[ 3 -ge 10 ]", 1),
            ("[ -z '' ]", 0),
            ("[ -n '' ]", 1),
            ("[ x ]", 0),
            ("[ '' ]", 1),
            ("[ ]", 1),
            ("[ ! -f full ]", 1),
            ("[ ! x = y ]", 0),
            ("[ x = y", 2),
            ("[ 1 -lt x ]", 2),
        ];
        for (script, status) in cases {
            assert_eq!(shell.run(script), status, "{script}");
        }
    }

    #[test]
    fn set_x_says_each_command() {
        let shell = run("set -x; X=a; cc $X | wc; echo hi");
        assert_eq!(shell.system.err, "+ cc a | wc\n+ echo hi\n");
    }

    #[test]
    fn what_this_shell_does_not_have_is_refused_before_anything_runs() {
        for (script, what) in [
            ("a; b &", "running a command in the background, &, is not in this shell yet"),
            ("cat << $X", "a here-document's delimiter with $ or ` in it is not in this shell yet"),
            ("a >& file", "a redirection to a file with >& is not in this shell yet"),
        ] {
            let mut shell = shell();
            assert_eq!(shell.run(script), 2, "{script}");
            assert_eq!(shell.system.err, format!("sh: {what}\n"), "{script}");
            assert!(shell.system.ran.is_empty() && shell.system.out.is_empty(), "{script}");
        }
        for (script, what) in [
            ("echo 'open", "a ' with no ' after it"),
            ("echo \"open", "a \" with no \" after it"),
            ("a |", "the end where a command should be"),
            ("| a", "'|' where a command should be"),
            ("a && && b", "'&&' where a command should be"),
            ("a ;; b", "';;' where a command should end"),
            ("a; fi", "'fi' where a command should be"),
            ("if a; then b; done", "'done' where a command should be"),
            ("if a; then b; fi fi", "'fi' where a command should end"),
            ("if a; then fi", "'fi' where a command should be, before 'fi'"),
            ("while a; b; done", "'done' where a command should be"),
            ("for 1 in a; do b; done", "no name after 'for'"),
            ("for x in a b do c; done", "'done' where 'do' should be"),
            ("case x in a) b;; c esac", "'esac' where ')' should be"),
            ("{ a; ", "the end where '}' should be"),
            ("(a", "the end where ')' should be"),
            ("cat << END", "a here-document with no lines: nothing after the line with << END"),
            ("cat << END\nx\nEN", "a here-document that does not end: no line END after it"),
            ("cat <<\n", "the end of a line after '<<', where a file should be"),
            ("f() echo x", "the function f's body is not a compound command"),
            ("echo $((1+2)", "a $(( closed by one ) only"),
            ("a > ", "the end after '>', where a file should be"),
            ("; a", "';' where a command should be"),
            ("echo ${", "a ${...} with no name in it"),
            ("echo ${X", "a ${ with no } after it"),
            ("echo $(x", "a $( with no ) after it"),
        ] {
            let mut shell = shell();
            assert_eq!(shell.run(script), 2, "{script}");
            assert!(shell.system.err.contains(what), "{script}: {}", shell.system.err);
            assert!(shell.system.ran.is_empty(), "{script}");
        }
        assert!(run("echo if then fi").system.err.is_empty(), "not first, they are words");
        assert_eq!(run("echo if then fi").system.out, "if then fi\n");
    }

    #[test]
    fn export_and_set_say_what_is_set() {
        let shell = run("X='a b'; export Y=1; export; set");
        assert_eq!(shell.system.out, "export HOME=/home\nexport CC=tcc\nexport Y=1\nHOME=/home\nCC=tcc\nX='a b'\nY=1\n");
        assert_eq!(run("export 1x").system.err, "sh: export: 1x: not a name\n");
    }

    fn run_with(script: &str, setup: impl FnOnce(&mut Pretend)) -> Shell<Pretend> {
        let mut shell = shell();
        setup(&mut shell.system);
        shell.run(script);
        shell
    }

    #[test]
    fn if_elif_else() {
        let shell = run_with("if bad; then echo 1; elif good; then echo 2; else echo 3; fi; if bad; then echo 4; fi; echo $?", |s| {
            s.statuses.insert(String::from("bad"), 1);
        });
        assert_eq!(shell.system.out, "2\n0\n");
        let shell = run_with("if bad\nthen\n  echo no\nelse\n  echo else\nfi", |s| {
            s.statuses.insert(String::from("bad"), 1);
        });
        assert_eq!(shell.system.out, "else\n");
        let shell = run("if ! false; then if true; then echo nested; fi; fi");
        assert_eq!(shell.system.out, "nested\n");
    }

    #[test]
    fn for_loops_over_words_and_the_arguments() {
        let mut shell = shell();
        shell.system.files = vec![String::from("a.c"), String::from("b.c")];
        shell.run("for f in *.c 'x y' $NONE; do echo \"[$f]\"; done; echo $f");
        assert_eq!(shell.system.out, "[a.c]\n[b.c]\n[x y]\nx y\n");
        let mut shell = Shell::new(Pretend::default(), &[], String::from("me"), vec![String::from("p"), String::from("q r")]);
        shell.run("for a; do echo $a; done\nfor a\ndo echo \"<$a>\"\ndone");
        assert_eq!(shell.system.out, "p\nq r\n<p>\n<q r>\n");
        let shell = run("for x in; do echo never; done; echo $?");
        assert_eq!(shell.system.out, "0\n");
    }

    #[test]
    fn while_and_until() {
        let shell = run("n=0; while [ $n -lt 3 ]; do echo $n; n=$((n + 1)); done; until [ $n -eq 0 ]; do n=$((n - 1)); done; echo end $n");
        assert_eq!(shell.system.out, "0\n1\n2\nend 0\n");
        let shell = run("while false; do echo no; done; echo $?");
        assert_eq!(shell.system.out, "0\n");
    }

    #[test]
    fn break_and_continue() {
        let shell = run("for i in 1 2 3 4; do if [ $i = 2 ]; then continue; fi; if [ $i = 4 ]; then break; fi; echo $i; done");
        assert_eq!(shell.system.out, "1\n3\n");
        let shell = run("for i in a b; do for j in 1 2; do [ $j = 2 ] && continue 2; [ $i = b ] && break 2; echo $i$j; done; echo never; done; echo out");
        assert_eq!(shell.system.out, "a1\nout\n");
        let shell = run("break; echo after");
        assert_eq!(shell.system.out, "after\n");
        assert_eq!(shell.system.err, "sh: break: only in a loop\n");
    }

    #[test]
    fn case_with_patterns() {
        let script = "for f in main.c x.h Makefile .hidden 'a b'; do case $f in *.c) echo \"$f: C\";; *.h|*.hpp) echo \"$f: header\";; [A-Z]*) echo \"$f: capital\";; '.'*) echo \"$f: dot\";; *) echo \"$f: other\";; esac; done";
        let shell = run(script);
        assert_eq!(shell.system.out, "main.c: C\nx.h: header\nMakefile: capital\n.hidden: dot\na b: other\n");
        let shell = run("case 'a*' in 'a*') echo quoted;; esac; case abc in 'a*') echo no;; a\\*) echo no;; a*) echo yes;; esac");
        assert_eq!(shell.system.out, "quoted\nyes\n");
        let shell = run("case x in\n  (y) echo y ;;\n  ([!y]) echo not-y\nesac\ncase z in y) ;; esac; echo $?");
        assert_eq!(shell.system.out, "not-y\n0\n");
    }

    #[test]
    fn patterns_match_as_sh_does() {
        let cases = [
            ("*", "", true),
            ("a*b", "ab", true),
            ("a*b", "axxb", true),
            ("a*b", "axxbc", false),
            ("*.c", "x.c.c", true),
            ("?", "", false),
            ("??", "ab", true),
            ("[abc]", "b", true),
            ("[!abc]", "b", false),
            ("[a-c]x", "cx", true),
            ("[]]", "]", true),
            ("[", "[", true),
            ("x[", "x[", true),
            ("*[0-9]", "file7", true),
            ("*[0-9]", "file", false),
        ];
        for (pattern, text, expected) in cases {
            let pattern: Vec<(char, bool)> = pattern.chars().map(|c| (c, false)).collect();
            let text: Vec<char> = text.chars().collect();
            assert_eq!(super::matches(&pattern, &text), expected, "{pattern:?} {text:?}");
        }
        assert!(!super::matches(&[('*', true)], &['x']), "a quoted * is itself");
    }

    #[test]
    fn groups_and_subshells() {
        let shell = run("{ echo a; echo b; }; { cd sub; }; pwd");
        assert_eq!(shell.system.out, "a\nb\n/t/sub\n", "a group runs here: its cd stays");
        let shell = run("(cd sub; echo in) ; pwd");
        assert_eq!(shell.system.out, "/t\n", "a subshell is a copy: its output is its own, and its cd too");
        let copy = shell.system.ran[0].shell.as_ref().expect("a copy of the shell");
        assert_eq!(copy.script, "cd sub; echo in");
        let shell = run("{ echo a; X=1; } > out; for f in x; do echo $f; done | wc; echo $X");
        assert_eq!(shell.system.out, "1\n", "a group with a redirection runs here: its X stays");
        assert_eq!(shell.system.written.get("out").map(String::as_str), Some("a\n"));
        let ran = &shell.system.ran;
        assert_eq!(ran[0].shell.as_ref().map(|c| c.script.as_str()), Some("for f in x; do echo $f; done"));
        assert_eq!(words(&ran[1]), vec!["wc"]);
    }

    #[test]
    fn functions() {
        let shell = run("greet() { echo \"hello $1\"; return 3; echo never; }\ngreet you; echo $? $#");
        assert_eq!(shell.system.out, "hello you\n3 0\n");
        let shell = run("f() { for i in 1 2 3; do [ $i = 2 ] && return; echo $i; done; }; f; echo after");
        assert_eq!(shell.system.out, "1\nafter\n");
        let shell = run("f() { echo x; }; f | wc; f > out");
        assert_eq!(shell.system.written.get("out").map(String::as_str), Some("x\n"), "run here, its output to the file");
        let ran = &shell.system.ran;
        assert_eq!(ran.len(), 2);
        let copy = ran[0].shell.as_ref().expect("the function, run by a copy");
        assert_eq!(copy.functions, "f() { echo x; }\n", "the copy is given the function");
        assert_eq!(copy.script, "\"$@\"");
        assert_eq!(words(&ran[0]), vec!["f"]);
        let shell = run("cd() { echo mine; }; cd sub; pwd");
        assert_eq!(shell.system.out, "/t/sub\n", "a special builtin before a function");
        let shell = run("return 4; echo no");
        assert_eq!(shell.system.out, "");
    }

    #[test]
    fn arithmetic_expansion() {
        let shell = run("x=7; echo $((x * 2 + 1)) $(( (x + 1) / 3 )) $((x % 4)) $((-x)) $((x > 5 && x < 10)) $((0x10 + 010)) $(($x<<2)) $((y + 1)) $((!x)) $((~0))");
        assert_eq!(shell.system.out, "15 2 3 -7 1 24 28 1 0 -1\n");
        let mut shell = self::shell();
        assert_eq!(shell.run("echo $((1 / 0)); echo after"), 2);
        assert_eq!(shell.system.out, "");
        assert_eq!(shell.system.err, "sh: $((1 / 0)): division by zero\n");
        let shell = run("x=abc; echo $((x + 1))");
        assert_eq!(shell.system.err, "sh: $((x + 1)): x: abc: not a number\n");
        let shell = run("echo $((x = 1))");
        assert!(shell.system.err.contains("assignment in $((...)) is not in this shell yet"));
    }

    #[test]
    fn a_case_in_a_command_substitution_and_deep_arithmetic() {
        // J107: a `case` pattern's `)` does not close `$( )`: the whole
        // `case` is the script run.
        let shell = run("A=a; echo $(case $A in a) echo x ;; *) echo y ;; esac) $(case b in (a) echo 1;; (*) echo 2;; esac) end");
        assert_eq!(shell.system.captured, vec!["case $A in a) echo x ;; *) echo y ;; esac", "case b in (a) echo 1;; (*) echo 2;; esac"]);
        assert_eq!(shell.system.out, "end\n");
        // What libc-test's functional/wordexp asks of the check.
        use Unwordable::*;
        let case = "$(case $A in a) echo x ;; *) echo y ;; esac)";
        assert_eq!(wordexp_check(case, false), Ok(()));
        assert_eq!(wordexp_check(case, true), Err(CommandSubstitution));
        // `$((` closed by one `)`: a command substitution starting with
        // a subshell.
        assert_eq!(wordexp_check("$((case $A in a) echo x ;; *) echo y ;; esac))", true), Err(CommandSubstitution));
        assert_eq!(wordexp_check("$((echo a);(echo b))", true), Err(CommandSubstitution));
        // Arithmetic's operators are not a list or a redirection; a
        // command substitution inside it still is one.
        assert_eq!(wordexp_check("$((1 < 2 && 3 | 4)) $((1+$((2))))", true), Ok(()));
        assert_eq!(wordexp_check("$((1 + $(echo 2)))", true), Err(CommandSubstitution));
        // The expression expanded first: nested arithmetic, defaults,
        // command substitutions.
        let mut shell = self::shell();
        shell.system.outputs.insert(String::from("four"), String::from("4\n"));
        shell.run("echo $((1+$((2*3)))) $(( ${X-1} + 1 )) $(( $(four) * 2 ))");
        assert_eq!(shell.system.out, "7 2 8\n");
        // libc-test's deepest: `$` and 300 parentheses - its `$((` and 298
        // more - around 1+$(((${X-1}+1))), and 300 closing them.
        let deep = format!("${}1+$(((${{X-1}}+1))){}", "(".repeat(300), ")".repeat(300));
        assert_eq!(wordexp_check(&deep, true), Ok(()));
        let shell = run(&format!("echo {deep}"));
        assert_eq!((shell.system.out.as_str(), shell.system.err.as_str()), ("3\n", ""));
        // Deeper than any stack should go: an error, not a crash.
        let shell = run(&format!("echo $(({}1{}))", "(".repeat(5000), ")".repeat(5000)));
        assert!(shell.system.err.contains("parentheses nested deeper than 1000"), "{}", shell.system.err);
    }

    #[test]
    fn removing_patterns_from_values() {
        let shell = run("f=dir/sub/main.tar.gz; echo ${f%.*} ${f%%.*} ${f#*/} ${f##*/} ${f%.zip} ${NONE%x}.");
        assert_eq!(shell.system.out, "dir/sub/main.tar dir/sub/main sub/main.tar.gz main.tar.gz dir/sub/main.tar.gz .\n");
        let shell = run("f='a*b'; echo ${f#'a*'} ${f#a*}");
        assert_eq!(shell.system.out, "b *b\n");
        let shell = run("f='../d/x y.c'; echo \"[${f##*/}]\" \"[${f%.?}]\" \"[${f#'../'}]\"");
        assert_eq!(shell.system.out, "[x y.c] [../d/x y] [d/x y.c]\n", "inside double quotes, a pattern still matches");
    }

    #[test]
    fn read_splits_a_line() {
        let shell = run_with("read a b; echo \"[$a] [$b]\"; read -r line; echo \"$line\"; read x; echo $? \"[$x]\"", |s| {
            s.input = vec![String::from("  one two  three "), String::from("back\\slash")];
        });
        assert_eq!(shell.system.out, "[one] [two  three]\nback\\slash\n1 []\n");
        let shell = run_with("while read l; do echo \"got $l\"; done; echo done", |s| {
            s.input = vec![String::from("x"), String::from("y")];
        });
        assert_eq!(shell.system.out, "got x\ngot y\ndone\n");
        let shell = run("read x < file; echo $?");
        assert_eq!((shell.system.err.as_str(), shell.system.out.as_str()), ("sh: file: no such file\n", "1\n"));
    }

    #[test]
    fn here_documents() {
        let shell = run("X=1; cat <<END\nhi $X \\$X \"q\" 'q' \\a $(( X + 1 ))\n  two\nEND\necho after");
        assert_eq!(shell.system.ran[0].redirections, vec![Redirection::Here { fd: 0, text: String::from("hi 1 $X \"q\" 'q' \\a 2\n  two\n") }]);
        assert_eq!(shell.system.out, "after\n");
        for quoted in ["'END'", "\"END\"", "\\END", "E'N'D"] {
            let shell = run(&format!("cat <<{quoted}\nhi $X `x`\nEND\n"));
            assert_eq!(shell.system.ran[0].redirections, vec![Redirection::Here { fd: 0, text: String::from("hi $X `x`\n") }], "{quoted}");
        }
        let shell = run("cat <<-END\n\tone\n\t\ttwo\n\tEND\nb");
        assert_eq!(shell.system.ran[0].redirections, vec![Redirection::Here { fd: 0, text: String::from("one\ntwo\n") }]);
        assert_eq!(ran(&shell), vec![vec!["cat"], vec!["b"]]);
        let shell = run("a <<A 3<<B; b <<C\n1\nA\n2\nB\n3\nC\nd <<E\nE");
        let texts: Vec<&Vec<Redirection>> = shell.system.ran.iter().map(|c| &c.redirections).collect();
        let here = |fd, text: &str| Redirection::Here { fd, text: String::from(text) };
        assert_eq!(texts, vec![&vec![here(0, "1\n"), here(3, "2\n")], &vec![here(0, "3\n")], &vec![here(0, "")]], "in the order of their <<s");
        let shell = run_with("cat <<E\n[$(name)]\nE", |s| {
            s.outputs.insert(String::from("name"), String::from("N\n"));
        });
        assert_eq!(shell.system.ran[0].redirections, vec![here(0, "[N]\n")]);
        let shell = run("read a b <<E\none two\nE\necho $b $a");
        assert_eq!(shell.system.out, "two one\n", "read here: its variables stay");
        let shell = run("while read l; do echo \"[$l]\"; done <<E | wc\nx\nE\nwhile read l; do echo \"[$l]\"; done <<E\nx\ny\nE\necho \"$l.\"");
        assert_eq!(shell.system.out, "[x]\n[y]\n.\n");
        assert_eq!(shell.system.ran[0].redirections, vec![here(0, "x\n")], "in a pipeline, the copy's");
        let shell = run("f() {\ncat <<E\nin f\nE\n}\nf | wc");
        assert_eq!(shell.system.ran[0].shell.as_ref().map(|c| c.functions.as_str()), Some("f() {\ncat <<E\nin f\nE\n}\n"), "a copy is given the text");
    }

    #[test]
    fn builtins_and_groups_redirected_run_here() {
        let input = |s: &mut Pretend| {
            s.contents.insert(String::from("in"), String::from("first\nsecond\n"));
        };
        let shell = run_with("echo hi > f; echo more >> f; echo err 2> e >&2; echo back", input);
        assert_eq!(shell.system.written.get("f").map(String::as_str), Some("hi\nmore\n"));
        assert_eq!(shell.system.written.get("e").map(String::as_str), Some("err\n"));
        assert_eq!(shell.system.out, "back\n", "put back after");
        assert!(shell.system.ran.is_empty());
        let shell = run_with("read x < in; { read a; read b; } < in; echo $x $a $b", input);
        assert_eq!(shell.system.out, "first first second\n");
        let shell = run_with("while read l; do echo \"<$l>\"; n=$l; done < in > out; echo $n", input);
        assert_eq!(shell.system.written.get("out").map(String::as_str), Some("<first>\n<second>\n"));
        assert_eq!(shell.system.out, "second\n");
        let shell = run_with("{ echo a; read x; echo $x >&2; } < none 2> e; echo $?", input);
        assert_eq!((shell.system.err.as_str(), shell.system.out.as_str()), ("sh: none: no such file\n", "1\n"), "nothing run");
        assert!(!shell.system.written.contains_key("e"), "and what was done undone");
        let shell = run_with("echo x 3>&-; echo y >&3; echo $?", input);
        assert_eq!((shell.system.err.as_str(), shell.system.out.as_str()), ("sh: 3: not an open descriptor\n", "x\n1\n"));
    }

    #[test]
    fn exec_changes_this_shells_descriptors_or_ends_it() {
        let input = |s: &mut Pretend| {
            s.contents.insert(String::from("in"), String::from("first\nsecond\n"));
            s.statuses.insert(String::from("prog"), 3);
        };
        let shell = run_with("exec 3< in; read x <&3; read y <&3; echo $x $y; exec > log; echo one; echo two >&2", input);
        assert_eq!(shell.system.out, "first second\n");
        assert_eq!(shell.system.written.get("log").map(String::as_str), Some("one\n"));
        assert_eq!(shell.system.err, "two\n");
        let mut shell = self::shell();
        input(&mut shell.system);
        assert_eq!(shell.run("exec prog a > o; echo no"), 3);
        assert_eq!(ran(&shell), vec![vec!["prog", "a"]]);
        assert_eq!(shell.system.out, "");
        let mut shell = self::shell();
        assert_eq!(shell.run("exec < none; echo no"), 1);
        assert_eq!((shell.system.err.as_str(), shell.system.out.as_str()), ("sh: exec: none: no such file\n", ""));
        // At the keyboard the line is abandoned, and the shell stays.
        let mut shell = self::shell();
        shell.set_interactive(true);
        assert_eq!(shell.run("exec < none; echo no"), 1);
        assert_eq!((shell.take_exit(), shell.system.out.as_str()), (None, ""));
        assert_eq!(shell.run("echo yes"), 0);
        assert_eq!(shell.system.out, "yes\n");
        let mut shell = self::shell();
        assert_eq!(shell.run("exec; echo $?"), 0);
        assert_eq!(shell.system.out, "0\n");
    }

    #[test]
    fn set_e_and_conditions() {
        let mut shell = shell();
        shell.system.statuses.insert(String::from("bad"), 5);
        assert_eq!(shell.run("set -e; if bad; then echo no; fi; while bad; do :; done; echo still; bad; echo not"), 5);
        assert_eq!(shell.system.out, "still\n");
    }

    #[test]
    fn eval_runs_its_arguments() {
        let shell = run("x='echo one; echo two'; eval $x; eval 'y=3'; echo $y");
        assert_eq!(shell.system.out, "one\ntwo\n3\n");
    }

    #[test]
    fn background_lists_are_started_and_not_waited_for() {
        let mut sh = shell();
        sh.system.backgrounds = true;
        sh.run("a | b x & c");
        let (commands, text) = &sh.system.started[0];
        assert_eq!(commands.iter().map(|c| c.words.join(" ")).collect::<Vec<_>>(), ["a", "b x"]);
        assert_eq!(text, "a | b x");
        assert_eq!(words(&sh.system.ran[0]), ["c"], "c, after, is waited for");
        // An and-or list, or a negated one: a copy of the shell runs it.
        sh.run("x && y & ! z &");
        assert_eq!(sh.system.started[1].0[0].shell.as_ref().unwrap().script, "x && y");
        assert_eq!(sh.system.started[2].1, "! z");
        assert_eq!(sh.status(), 0);
        // A system without it: refused before anything runs, as before.
        let mut sh = shell();
        assert_eq!(sh.run("a; b &"), 2);
        assert!(sh.system.ran.is_empty());
    }

    #[test]
    fn wait_jobs_and_the_last_jobs_number_are_the_systems() {
        // J84: `$!`, `wait` and `jobs` in a script, as at the keyboard.
        let mut sh = shell();
        sh.system.backgrounds = true;
        sh.run("echo x$!x; a & echo $!; wait $!; echo $?; wait; echo $?; jobs");
        assert_eq!(sh.system.out, "xx\n77\n5\n0\n[1] Done a\n");
        assert_eq!(sh.system.asked, ["wait 77", "wait"]);
        assert!(is_builtin("wait") && is_builtin("jobs"));
        // The keyboard's own `wait` and `jobs` come first.
        let mut sh = shell();
        sh.system.backgrounds = true;
        sh.system.own.push(String::from("wait"));
        sh.run("wait");
        assert!(sh.system.asked.iter().any(|asked| asked == "wait"), "{:?}", sh.system.asked);
        assert_eq!(sh.status(), 3, "the own command's status, not the builtin's");
        // A system with no jobs says so.
        let mut sh = shell();
        assert_eq!(sh.run("wait"), 2);
        assert!(sh.system.err.contains("wait: no jobs in this shell"), "{}", sh.system.err);
    }

    #[test]
    fn kill_names_a_signal_and_the_system_finds_the_jobs() {
        // sh-jobs-2: kill's options here, its operands the system's.
        let mut sh = shell();
        sh.system.backgrounds = true;
        sh.run("kill %1; kill -s KILL 7 %2; kill -INT %?x; kill -9 %%; kill -0 5; kill %9; echo $?; kill -l 143; kill -l");
        let asked: Vec<&String> = sh.system.asked.iter().filter(|a| a.starts_with("kill")).collect();
        assert_eq!(asked, ["kill 15 %1", "kill 9 7 %2", "kill 2 %?x", "kill 9 %%", "kill 0 5", "kill 15 %9"]);
        assert!(sh.system.out.starts_with("1\nTERM\nHUP INT QUIT"), "{}", sh.system.out);
        assert_eq!(sh.system.err, "sh: kill: %9: no such job\n");
        // Usage errors are 2, and nothing is sent.
        let mut sh = shell();
        sh.system.backgrounds = true;
        sh.run("kill; echo $?; kill -NOPE 3; echo $?; kill -s; echo $?");
        assert_eq!(sh.system.out, "2\n2\n2\n");
        assert!(!sh.system.asked.iter().any(|a| a.starts_with("kill")));
        // A system with no jobs says so.
        let mut sh = shell();
        assert_eq!(sh.run("kill %1"), 1);
        assert_eq!(sh.system.err, "sh: kill: no jobs in this shell\n");
    }

    #[test]
    fn jobs_are_reaped_before_each_command_and_set_m_is_the_systems() {
        let mut sh = shell();
        sh.system.backgrounds = true;
        sh.run("a & b; set -m; echo $-; set +m; echo \"[$-]\"");
        assert_eq!(sh.system.reaps, 6, "one before each of the six lists");
        assert!(sh.system.asked.contains(&String::from("monitor true")));
        assert_eq!(sh.system.out, "m\n[]\n");
        // One that does not take it (the keyboard's): refused, as before.
        let mut sh = shell();
        assert_eq!(sh.run("set -m"), 2);
        assert_eq!(sh.system.err, "sh: set: -m: not an option this shell has\n");
    }

    #[test]
    fn a_dot_script_runs_here_and_return_ends_it() {
        let mut sh = shell();
        sh.system.contents.insert(String::from("lib"), String::from("X=1\nif true; then\n  Y=2\nfi\nreturn 4\nZ=3\n"));
        assert_eq!(sh.run(". lib; echo $X$Y$Z $?"), 0);
        assert_eq!(sh.system.out, "12 4\n");
        // One that reads itself stops, 4 deep.
        sh.system.contents.insert(String::from("me"), String::from(". me\n"));
        sh.run(". me");
        assert!(sh.system.err.contains(".: me: scripts 4 deep"), "{}", sh.system.err);
        // No file, no name.
        assert_eq!(sh.run(". nothing"), 1);
        assert_eq!(sh.run("."), 1);
    }

    #[test]
    fn source_runs_line_by_line_and_stops_at_the_first_that_fails() {
        let mut sh = shell();
        sh.system.statuses.insert(String::from("bad"), 5);
        sh.system.contents.insert(String::from("build"), String::from("# a comment\necho one\n\nbad x\necho never\n"));
        assert_eq!(sh.run("source build"), 5);
        assert_eq!(sh.system.out, "one\n");
        assert!(sh.system.err.contains("+ echo one\n+ bad x\nsh: source: build: stopped at line 4\n"), "{}", sh.system.err);
        assert_eq!(sh.system.sourced.iter().map(|(_, n, _)| *n).collect::<Vec<_>>(), [2, 4]);
        // A script that ends well: 0.
        sh.system.contents.insert(String::from("good"), String::from("echo a\necho b"));
        assert_eq!(sh.run("source good"), 0);
    }

    #[test]
    fn the_systems_own_commands_run_here_redirected_and_around_others() {
        let mut sh = shell();
        sh.system.own = vec![String::from("ps"), String::from("time"), String::from("other")];
        sh.run("ps > list");
        assert_eq!(sh.system.written["list"], "PID NAME\n");
        assert_eq!(sh.system.out, "");
        // time COMMAND: the command run by this shell - a builtin, here -
        // then the system told its status.
        sh.run("time echo hi");
        assert_eq!(sh.system.out, "hi\n");
        assert_eq!(sh.system.asked, ["ps", "time echo hi", "after 7 0"]);
        // A command the system has and this shell does not.
        sh.run("other");
        assert_eq!(sh.status(), 3);
        // A function of the same name wins.
        sh.run("other() { true; }; other");
        assert_eq!(sh.status(), 0);
        assert!(sh.system.ran.is_empty(), "nothing started as a program");
    }

    #[test]
    fn the_systems_own_commands_get_the_environment() {
        // `with programs P` starts P: it gets the exported variables and
        // the command's own, as any program does (user-build-1: the cargo
        // started so never saw RUSTC_BOOTSTRAP). Not the unexported.
        let mut sh = shell();
        sh.system.own = vec![String::from("with")];
        sh.run("export A=1; B=2; with programs p; C=3 with programs q");
        assert_eq!(sh.system.asked, ["with programs p", "with programs q"]);
        // The test shell starts with HOME and CC exported.
        assert_eq!(sh.system.own_environments, [vec!["HOME=/home", "CC=tcc", "A=1"], vec!["HOME=/home", "CC=tcc", "A=1", "C=3"]]);
        assert_eq!(sh.run("echo $C"), 0);
        assert_eq!(sh.system.out, "\n", "C=3 was the command's only");
    }

    #[test]
    fn at_the_keyboard_an_error_ends_the_line_not_the_shell() {
        let mut sh = shell();
        sh.set_interactive(true);
        assert_eq!(sh.run("echo ${NOPE?not set}; echo after"), 2);
        assert_eq!(sh.system.out, "");
        assert!(sh.system.err.starts_with("NOPE"), "no sh: before it: {}", sh.system.err);
        assert_eq!(sh.take_exit(), None);
        assert_eq!(sh.run("echo next"), 0);
        assert_eq!(sh.system.out, "next\n");
        sh.run("exit 3");
        assert_eq!(sh.take_exit(), Some(3));
        assert_eq!(sh.take_exit(), None);
    }

    #[test]
    fn a_copy_gets_variables_as_a_script_and_exports_as_its_environment() {
        let mut sh = shell();
        sh.run("unset HOME CC; x='a b'; export y=2; f() { :; }; echo hi | cat");
        let copy = sh.system.ran.iter().find(|command| command.shell.is_some()).expect("echo run by a copy");
        assert_eq!(copy.environment, vec!["y=2"], "only what is exported travels as the environment");
        let functions = &copy.shell.as_ref().unwrap().functions;
        assert!(functions.starts_with("x='a b'\n"), "the others as assignments: {functions:?}");
        assert!(!functions.contains("y="), "an exported one only once: {functions:?}");
        assert!(functions.contains("f()"), "and the functions after them: {functions:?}");
        // A command's own assignment goes in its environment, not twice.
        sh.system.ran.clear();
        sh.run("x=c echo hi | cat");
        let copy = sh.system.ran.iter().find(|command| command.shell.is_some()).expect("a copy");
        assert_eq!(copy.environment, vec!["y=2", "x=c"]);
        assert!(!copy.shell.as_ref().unwrap().functions.contains("x="));
    }

    #[test]
    fn glob_walks_directories() {
        // / has bin/ (ls, sh), docs/ (a.c, b.h, .hidden, deep/), notes.
        let mut list = |dir: &str| -> Option<Vec<(String, bool)>> {
            let names: &[(&str, bool)] = match dir {
                "/" | "" => &[("bin", true), ("docs", true), ("notes", false)],
                "/bin/" | "bin/" => &[("sh", false), ("ls", false)],
                "/docs/" | "docs/" => &[("b.h", false), ("a.c", false), (".hidden", false), ("deep", true), ("*star", false)],
                "docs/deep/" => &[("x.c", false)],
                _ => return None,
            };
            Some(names.iter().map(|&(n, d)| (String::from(n), d)).collect())
        };
        let cases: &[(&str, &[&str])] = &[
            ("*", &["bin", "docs", "notes"]),
            ("/*", &["/bin", "/docs", "/notes"]),
            ("*/", &["bin/", "docs/"]),
            ("docs/*.c", &["docs/a.c"]),
            ("docs/*", &["docs/*star", "docs/a.c", "docs/b.h", "docs/deep"]),
            ("docs/.*", &["docs/.hidden"]),
            ("*/*.c", &["docs/a.c"]),
            ("*/deep/*", &["docs/deep/x.c"]),
            ("/bin/?s", &["/bin/ls"]),
            ("docs/[ab].?", &["docs/a.c", "docs/b.h"]),
            ("docs/[!a]*", &["docs/*star", "docs/b.h", "docs/deep"]),
            ("docs/\\**", &["docs/*star"]),
            ("nothing/*", &[]),
            ("*.none", &[]),
            ("notes/*", &[]),
        ];
        for &(pattern, want) in cases {
            assert_eq!(glob(pattern, &mut list), want, "{pattern}");
        }
    }

    #[test]
    fn functions_called_too_deep_stop() {
        // On the test thread's own stack (2 MiB): CALLS_MAX deep must
        // fit, with room to spare - the keyboard's shell has 8 MiB.
        let mut sh = shell();
        assert_eq!(sh.run("f() { f; }; f; echo not reached"), 2);
        assert_eq!(sh.system.err, format!("sh: f: functions called {CALLS_MAX} deep - does one call itself?\n"));
        assert_eq!(sh.system.out, "");
        // At the keyboard: the line ends, the shell stays.
        let mut sh = shell();
        sh.set_interactive(true);
        assert_eq!(sh.run("f() { g; }; g() { f; }; f; echo not reached"), 2);
        assert_eq!(sh.take_exit(), None);
        assert_eq!(sh.run("n=0; f() { n=$((n + 1)); [ $n -lt 150 ] && f; :; }; f; echo $n"), 0);
        assert_eq!(sh.system.out, "150\n");
    }

    #[test]
    fn ctrl_c_stops_a_loop_of_builtins() {
        let mut sh = shell();
        sh.set_interactive(true);
        sh.system.interrupt_after = Some(5);
        assert_eq!(sh.run("while :; do echo x; done; echo after"), 130);
        // Asked after the condition and after the body: 5 asks, 3 turns.
        assert_eq!(sh.system.out, "x\nx\nx\n");
        assert_eq!(sh.system.err, "stopped (Ctrl+C)\n");
        sh.system.interrupt_after = None;
        assert_eq!(sh.run("echo next; for i in 1 2; do echo $i; done"), 0);
        assert_eq!(sh.system.out, "x\nx\nx\nnext\n1\n2\n");
        // A function calling itself until stopped.
        sh.system.interrupt_after = Some(3);
        assert_eq!(sh.run("f() { f; }; f"), 130);
        assert_eq!(sh.take_exit(), None);
    }

    // ---- J120-J123 ----------------------------------------------------

    /// A pretend shell's standard output after `script`, and its status.
    fn ran_out(script: &str) -> (String, i32) {
        let mut sh = shell();
        let status = sh.run(script);
        (core::mem::take(&mut sh.system.out), status)
    }

    #[test]
    fn pipefail_gives_the_last_failure_of_a_pipeline() {
        let mut sh = shell();
        sh.system.statuses.insert(String::from("three"), 3);
        sh.system.statuses.insert(String::from("five"), 5);
        assert_eq!(sh.run("three | ok; echo $?"), 0);
        assert_eq!(sh.run("set -o pipefail; three | ok; echo $?"), 0);
        assert_eq!(sh.run("three | five | ok; echo $?; five | three | ok; echo $?; ok | ok; echo $?"), 0);
        assert_eq!(sh.run("set -o | grep pipefail; set +o pipefail; three | ok; echo $?"), 0);
        assert_eq!(sh.system.out, "0\n3\n5\n3\n0\n0\n");
        // One command alone is as before; set -e sees the pipeline's.
        assert_eq!(sh.run("set -o pipefail -e; three | ok; echo not reached"), 3);
        // A copy of the shell keeps it.
        let mut sh = shell();
        assert_eq!(sh.run("set -o pipefail; { three | ok; } | cat"), 0);
        let copy = sh.system.ran[0].shell.as_ref().expect("a copy");
        assert!(copy.functions.starts_with("set -o pipefail\n"), "{}", copy.functions);
        let mut sh = shell();
        assert_eq!(sh.run("set -o"), 0);
        assert_eq!(sh.system.out, "set +o errexit\nset +o nounset\nset +o pipefail\nset +o xtrace\n");
        assert_eq!(sh.run("set -o noclobber"), 2);
        assert_eq!(sh.system.err, "sh: set: -o noclobber: not an option this shell has\n");
    }

    #[test]
    fn local_variables_are_a_functions_own_until_it_returns() {
        let (out, _) = ran_out("x=out; f() { local x=in y=new; echo $x $y; x=changed; g; }; g() { echo in g: $x; }; f; echo $x ${y-unset}");
        assert_eq!(out, "in new\nin g: changed\nout unset\n");
        // Without a value it keeps the one it has (dash's way), and is
        // still put back.
        let (out, _) = ran_out("x=1; f() { local x; echo $x; x=2; echo $x; }; f; echo $x");
        assert_eq!(out, "1\n2\n1\n");
        // Called inside itself: each call's own.
        let (out, _) = ran_out("n=3; f() { local n=$(($1 - 1)); [ $n -gt 0 ] && f $n; echo $n; }; f 3; echo $n");
        assert_eq!(out, "0\n1\n2\n3\n");
        // An exported variable made local is put back exported.
        let mut sh = shell();
        assert_eq!(sh.run("f() { local HOME=/tmp; echo $HOME; }; f; echo $HOME; export -p | grep HOME"), 0);
        let mut sh2 = shell();
        assert_eq!(sh2.run("local x=1"), 1);
        assert_eq!(sh2.system.err, "sh: local: only in a function\n");
        assert_eq!(sh.system.out.lines().take(2).collect::<Vec<_>>(), ["/tmp", "/home"]);
    }

    #[test]
    fn readonly_variables_cannot_change() {
        let mut sh = shell();
        assert_eq!(sh.run("readonly r=1; r=2; echo not reached"), 2);
        assert_eq!(sh.system.err, "sh: r: is read only\n");
        assert_eq!(sh.system.out, "");
        let mut sh = shell();
        sh.set_interactive(true);
        assert_eq!(sh.run("readonly r=1 s; unset r; echo $?; export r=3; echo $?; readonly r=4; echo $?; echo $r"), 0);
        assert_eq!(sh.system.out, "1\n1\n1\n1\n");
        assert_eq!(sh.run("for r in a; do echo no; done"), 2, "a for loop's name is assigned too");
        assert_eq!(sh.run("f() { local r=5; }; f; echo $?"), 0);
        assert_eq!(sh.run("echo ${s:=x}"), 2, "nor ${{NAME:=word}}");
        sh.system.out.clear();
        assert_eq!(sh.run("readonly -p"), 0);
        assert_eq!(sh.system.out, "readonly r=1\nreadonly s\n");
    }

    #[test]
    fn aliases_are_read_where_a_command_starts() {
        let mut sh = shell();
        assert_eq!(sh.run("alias ll='echo long' e='echo E'\nll x; e y\necho ll"), 0);
        assert_eq!(sh.system.out, "long x\nE y\nll\n", "only a command's first word");
        // From the next command on, even on the same line; and in a
        // function defined after it, and after `then`.
        let (out, _) = ran_out("alias e='echo E'; e 1; f() { e 2; }; f; if true; then e 3; fi");
        assert_eq!(out, "E 1\nE 2\nE 3\n");
        // An alias is not read inside its own text; one ending in a
        // blank has the next word read too.
        let (out, _) = ran_out("alias echo='echo X'\necho y\nalias say='echo ' hi='there'\nsay hi");
        assert_eq!(out, "X y\nX there\n");
        // An alias of nothing: the next word is the command.
        let (out, _) = ran_out("alias e=''\ne echo hi\ne e echo twice");
        assert_eq!(out, "hi\ntwice\n");
        // Said, and taken away.
        let mut sh = shell();
        assert_eq!(sh.run("alias ll='ls -l' q=\"it's\"; alias; alias ll; unalias ll; alias; unalias -a; alias"), 0);
        assert_eq!(sh.system.out, "alias ll='ls -l'\nalias q='it'\\''s'\nalias ll='ls -l'\nalias q='it'\\''s'\n");
        assert_eq!(sh.run("ll"), 0);
        assert_eq!(words(sh.system.ran.last().unwrap()), ["ll"], "gone: the program ran");
        // Refused: a reserved word's name, one not there.
        let mut sh = shell();
        assert_eq!(sh.run("alias if=x; echo $?; alias nope; echo $?; unalias nope; echo $?"), 0);
        assert_eq!(sh.system.out, "1\n1\n1\n");
        // A copy of the shell (a function in a pipeline) is given them.
        let mut sh = shell();
        assert_eq!(sh.run("alias ll='echo long'\nf() { ll; }\nf | cat"), 0);
        let copy = sh.system.ran[0].shell.as_ref().expect("a copy");
        assert!(copy.functions.contains("alias ll='echo long'\n"), "{}", copy.functions);
        // ... and the functions' text there is read with them.
        assert!(copy.functions.find("alias ll").unwrap() < copy.functions.find("f()").unwrap(), "{}", copy.functions);
        // A here-document in an alias's text is not read.
        let mut sh = shell();
        assert_eq!(sh.run("alias h='cat <<E'\nh"), 2);
        assert_eq!(sh.system.err, "sh: syntax error: in the alias h: a here-document with no lines: nothing after the line with << E\n");
        let mut sh = shell();
        assert_eq!(sh.run("alias h='cat <<E\nx\nE'\nh"), 2);
        assert_eq!(sh.system.err, "sh: a here-document in an alias is not in this shell yet\n");
    }

    #[test]
    fn exit_traps_run_when_a_scripts_shell_ends() {
        let (out, status) = ran_out("trap 'echo bye $?' EXIT; echo hi; exit 3");
        assert_eq!((out.as_str(), status), ("hi\nbye 3\n", 3));
        let (out, status) = ran_out("trap 'echo bye; exit 5' 0; true");
        assert_eq!((out.as_str(), status), ("bye\n", 5));
        let (out, _) = ran_out("trap 'echo bye' EXIT; trap - EXIT; echo hi");
        assert_eq!(out, "hi\n");
        let (out, _) = ran_out("set -e; trap 'echo cleaned' EXIT; false; echo not reached");
        assert_eq!(out, "cleaned\n", "set -e's end runs it too");
        // Inside `eval` the shell has not ended.
        let (out, _) = ran_out("eval \"trap 'echo end' EXIT\"; echo before");
        assert_eq!(out, "before\nend\n");
        // At the keyboard: when the caller ends the shell.
        let mut sh = shell();
        sh.set_interactive(true);
        assert_eq!(sh.run("trap 'echo bye' EXIT; echo hi"), 0);
        assert_eq!(sh.system.out, "hi\n");
        assert_eq!(sh.finish(), 0);
        assert_eq!(sh.system.out, "hi\nbye\n");
        assert_eq!(sh.finish(), 0, "once");
        assert_eq!(sh.system.out, "hi\nbye\n");
    }

    #[test]
    fn signal_traps_run_between_commands() {
        let mut sh = shell();
        sh.system.arriving = vec![2];
        assert_eq!(sh.run("trap 'echo got INT' INT; trap '' TERM; trap; false; echo $?"), 0);
        assert_eq!(sh.system.out, "got INT\ntrap -- 'echo got INT' INT\ntrap -- '' TERM\n1\n", "$? as it was");
        assert_eq!(sh.system.trapped, [(2, Disposition::Catch), (15, Disposition::Ignore)]);
        // Reset by name or number; a first operand that is a number
        // resets them all.
        sh.system.out.clear();
        assert_eq!(sh.run("trap -p TERM"), 0);
        assert_eq!(sh.system.out, "trap -- '' TERM\n", "only those named");
        assert_eq!(sh.run("trap - SIGINT; trap 15; trap -p"), 0);
        assert_eq!(sh.system.trapped[2..], [(2, Disposition::Default), (15, Disposition::Default)]);
        // A trap's command that exits ends the shell.
        let mut sh = shell();
        // (It comes as the first command, `trap`, ends.)
        sh.system.arriving = vec![15];
        assert_eq!(sh.run("trap 'echo stopping; exit 9' TERM; echo one; echo two"), 9);
        assert_eq!(sh.system.out, "stopping\n");
        // Refused: no such signal; KILL; a system that cannot catch.
        let mut sh = shell();
        assert_eq!(sh.run("trap x NOPE; trap x KILL; trap -p"), 0);
        assert_eq!(sh.system.err, "sh: trap: NOPE: not a signal\nsh: trap: KILL: cannot be caught or ignored\n");
        assert_eq!(sh.system.out, "");
        let mut sh = shell();
        sh.system.no_signals = true;
        assert_eq!(sh.run("trap x INT; echo $?; trap 'echo e' EXIT"), 0);
        assert_eq!(sh.system.err, "sh: trap: INT: this system cannot catch signals here\n");
        assert_eq!(sh.system.out, "1\ne\n", "EXIT is the shell's own");
    }

    #[test]
    fn getopts_reads_options_as_posix_has_it() {
        let script = "while getopts ab:c opt -a -b val -c -bX -ac rest; do echo \"$opt ${OPTARG-none}\"; done; echo $? $OPTIND";
        let (out, _) = ran_out(script);
        // ($? is the loop's: its last command's.)
        assert_eq!(out, "a none\nb val\nc none\nb X\na none\nc none\n0 7\n");
        // From $@; `--` ends them; OPTIND=1 starts again.
        let (out, _) = ran_out("set -- -x -- -y; while getopts xy o; do echo $o; done; echo $OPTIND; OPTIND=1; getopts xy o; echo $o");
        assert_eq!(out, "x\n3\nx\n");
        // A wrong option, a missing value: said, or - with ':' first -
        // told through NAME and OPTARG.
        let mut sh = shell();
        assert_eq!(sh.run("getopts a o -z; echo \"$o ${OPTARG-none}\"; OPTIND=1; getopts b: o -b; echo \"$o ${OPTARG-none}\""), 0);
        assert_eq!(sh.system.out, "? none\n? none\n");
        assert_eq!(sh.system.err, "sh: getopts: -z: not an option\nsh: getopts: -b: needs a value\n");
        let (out, _) = ran_out("getopts :a o -z; echo \"$o $OPTARG\"; OPTIND=1; getopts :b: o -b; echo \"$o $OPTARG\"");
        assert_eq!(out, "? z\n: b\n");
        // No options: 1 at once; a bare '-' is an operand.
        let (out, _) = ran_out("getopts a o file; echo $? $OPTIND; getopts a o -; echo $?");
        assert_eq!(out, "1 1\n1\n");
    }

    #[test]
    fn command_type_and_hash_say_what_a_name_runs() {
        let mut sh = shell();
        sh.system.programs = vec![String::from("ls")];
        assert_eq!(sh.run("alias l='ls -F'; f() { :; }; command -v ls echo f l if cd; echo $?; command -v nope; echo $?"), 0);
        assert_eq!(sh.system.out, "/bin/ls\necho\nf\nalias l='ls -F'\nif\ncd\n0\n1\n");
        sh.system.out.clear();
        assert_eq!(sh.run("type ls echo f l if cd nope; echo $?"), 0);
        assert_eq!(
            sh.system.out,
            "ls is /bin/ls\necho is a shell builtin\nf is a function\nl is an alias for ls -F\nif is a shell keyword\ncd is a special shell builtin\n1\n"
        );
        assert_eq!(sh.system.err, "sh: type: nope: not found\n");
        // `command NAME` passes over a function of the name.
        let mut sh = shell();
        assert_eq!(sh.run("ls() { echo function; }; ls; command ls -l; command -V ls"), 0);
        assert_eq!(sh.system.out, "function\nls is a function\n");
        assert_eq!(words(&sh.system.ran[0]), ["ls", "-l"]);
        // `-p` (the default PATH: TheTaaJ has one) is passed over.
        let mut sh = shell();
        sh.system.programs = vec![String::from("ls")];
        assert_eq!(sh.run("command -p -v ls; command -p -- ls x"), 0);
        assert_eq!(sh.system.out, "/bin/ls\n");
        assert_eq!(words(&sh.system.ran[0]), ["ls", "x"]);
        // hash keeps no table: it says what would not be found.
        let mut sh = shell();
        sh.system.programs = vec![String::from("ls")];
        assert_eq!(sh.run("hash; hash -r; hash ls echo; echo $?; hash nope; echo $?"), 0);
        assert_eq!(sh.system.out, "0\n1\n");
    }

    #[test]
    fn umask_ulimit_and_times_ask_the_system() {
        let mut sh = shell();
        assert_eq!(sh.run("umask; umask 077; umask; umask -S; umask g+rx; umask; umask u=rwx,g=rx,o=; umask; umask a-w; umask"), 0);
        assert_eq!(sh.system.out, "0022\n0077\nu=rwx,g=,o=\n0027\n0027\n0227\n");
        assert_eq!(sh.system.umask_set, Some(0o227));
        assert_eq!(sh.run("umask 8; echo $?; umask u=q; echo $?"), 0);
        assert_eq!(sh.system.err, "sh: umask: 8: not a mask\nsh: umask: u=q: not a mask\n");
        let mut sh = shell();
        sh.system.limits.insert(7, (32, 32));
        sh.system.limits.insert(9, (1 << 30, 1 << 30));
        assert_eq!(sh.run("ulimit; ulimit -n; ulimit -v; ulimit -n 16; ulimit -Sn; ulimit -Hn; ulimit -n 64; echo $?"), 0);
        assert_eq!(sh.system.out, "unlimited\n32\n1048576\n16\n16\n1\n");
        assert_eq!(sh.system.err, "sh: ulimit: a limit can only be lowered\n");
        sh.system.out.clear();
        assert_eq!(sh.run("ulimit -a"), 0);
        assert!(sh.system.out.contains("-n: open files                16\n"), "{}", sh.system.out);
        assert!(sh.system.out.contains("-f: file size (blocks)        unlimited\n"), "{}", sh.system.out);
        assert_eq!(sh.run("ulimit -x"), 2);
        assert_eq!(sh.run("ulimit -n many"), 2);
        let mut sh = shell();
        sh.system.times = (Some(61_500_000_000), None);
        assert_eq!(sh.run("times"), 0);
        assert_eq!(sh.system.out, "1m1.500s 0m0.000s\n0m0.000s 0m0.000s\n");
    }

    /// J122's rest: the shell starts with the mask it was given, not a
    /// 022 of its own; `times` says the children's time the system
    /// counted on the second line.
    #[test]
    fn the_mask_given_and_the_childrens_time() {
        let system = Pretend { umask_given: Some(0o077), ..Pretend::default() };
        let mut sh = Shell::new(system, &[], String::from("sh"), Vec::new());
        assert_eq!(sh.run("umask; umask -S; umask g+r; umask"), 0);
        assert_eq!(sh.system.out, "0077\nu=rwx,g=,o=\n0037\n");
        assert_eq!(sh.system.umask_set, Some(0o037), "the system is told the new one");
        let system = Pretend { umask_given: Some(0o7027), ..Pretend::default() };
        let mut sh = Shell::new(system, &[], String::from("sh"), Vec::new());
        assert_eq!(sh.run("umask"), 0);
        assert_eq!(sh.system.out, "0027\n", "the permission bits only");
        let mut sh = shell();
        assert_eq!(sh.run("umask"), 0);
        assert_eq!(sh.system.out, "0022\n", "none given: 022");
        let mut sh = shell();
        sh.system.times = (Some(2_250_000_000), Some(125_042_000_000));
        assert_eq!(sh.run("times"), 0);
        assert_eq!(sh.system.out, "0m2.250s 0m0.000s\n2m5.042s 0m0.000s\n");
    }

    #[test]
    fn the_new_builtins_are_builtins() {
        for name in ["trap", "alias", "unalias", "readonly", "local", "getopts", "command", "type", "umask", "ulimit", "times", "hash"] {
            assert!(is_builtin(name), "{name}");
            assert!(builtins().any(|b| b == name), "{name}");
        }
    }
}
