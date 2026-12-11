//! Regular expressions, matched in linear time (edit-8).
//!
//! The editor's find and replace (gui/src/text.rs) with a pattern. A
//! pattern from a person is untrusted input as much as a file is: a
//! backtracking matcher - the usual kind - can take years on
//! `(a*)*b` against a line of a's. This one cannot. A pattern is parsed,
//! compiled to a small program, and run by a Pike VM (Thompson's
//! construction, with Pike's capture groups): every possible match is
//! followed at once, one step per character of the text, so a search is
//! at most (text length) x (program length) steps, whatever the pattern.
//!
//! Why a new engine: TheTaaJ's only other one is musl's (TRE, in libc's
//! C part, libc/c/musl/regcomp.c), for C programs: the editor is a Rust
//! program that does not link libc, and TRE backtracks once a pattern has
//! a back-reference. The shell's wildcards (libc/src/sh.rs `glob`) are
//! not regular expressions.
//!
//! What it takes (POSIX's extended syntax, with Perl's escapes):
//!
//! - `.` any character; `[abc]`, `[a-z]`, `[^...]`, `[[:alpha:]]` (and
//!   alnum, digit, lower, upper, space, punct, xdigit, blank, cntrl,
//!   print, graph, word: ASCII, as POSIX's C locale, Rust's regex crate
//!   and RE2 have them); `\d \w \s` and `\D \W \S`, also inside `[...]`,
//!   Unicode's (edit-9, UTS #18: digits, word characters and White_Space
//!   of every script);
//! - `\p{..}` and `\P{..}` (or `\pL`), also inside `[...]` (edit-9): a
//!   general category (`Lu`), a group of them (`L`, `Letter`, `LC`), a
//!   script (`Greek`, `Devanagari`, `Han`; any case, `_` optional), or
//!   `Alphabetic`, `White_Space`, `Any` - from the script crate's tables
//!   (`script::properties`, Unicode 16.0), looked up, never expanded;
//! - `^` and `$` (the line's start and end), `\b` and `\B` (a word's
//!   edge, or not: a word of `\w`'s characters);
//! - `(...)` a group, captured (`\1`..`\9` in the replacement); `(?:...)`
//!   not captured; `a|b`;
//! - `*`, `+`, `?`, `{m}`, `{m,}`, `{m,n}`, each greedy, or lazy with a
//!   `?` after it;
//! - `\` before any punctuation: that character; `\t`, `\n`.
//!
//! What it refuses, with a reason: a back-reference in the pattern
//! (`\1`: no linear-time matcher can have them), a program over
//! `PROGRAM_MAX` instructions (`a{1000}{1000}`), more than `GROUPS_MAX`
//! captured groups, nesting deeper than `DEPTH_MAX`, a pattern longer
//! than `PATTERN_MAX`.
//!
//! The text is a slice of characters - one line, as the editor keeps it.
//! A match may be limited to "boundaries" (`find_at`'s `boundary`): the
//! editor's whole grapheme clusters - never "e" inside "e\u{301}".

#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

/// The most instructions a pattern may compile to: what bounds a
/// search's work per character, and its memory.
pub const PROGRAM_MAX: usize = 4096;
/// The most captured groups (`\1`..`\9` name them in a replacement).
pub const GROUPS_MAX: usize = 9;
/// The deepest nesting of groups: the parser and compiler recurse.
pub const DEPTH_MAX: usize = 64;
/// The longest pattern, in characters.
pub const PATTERN_MAX: usize = 1024;
/// The largest count in `{m,n}`.
pub const REPEAT_MAX: u32 = 1000;
/// A replace-all's (or a search's) work, in thread steps, before it gives
/// up with `Error::TooSlow` - what the editor gives one Replace All or
/// one Find (edit-9's first commit, the coordinator's review). Each
/// search is bounded by (text x program), but leftmost-first iteration
/// may cover text again (`a.*b|a` on a long line of a's: each match's
/// higher-priority thread runs to the line's end), so a whole
/// replace-all is not: this keeps the editor from freezing. Measured:
/// 100 million steps took 1.5 s optimised on the host (MaK-WSL, KVM)
/// and 52 s unoptimised, so 30 million is about half a second for a
/// built editor; ordinary patterns on a 1 MB line use a few million.
pub const STEPS_DEFAULT: u64 = 30_000_000;

/// Why a pattern was refused; `at` is the character it was found at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Not a pattern: what is wrong, and where.
    Syntax(&'static str, usize),
    /// `\1` in a pattern: a back-reference, which no linear-time matcher
    /// can have.
    BackReference(usize),
    /// Over one of the caps: what would be too big.
    TooBig(&'static str),
    /// The work budget (`STEPS_DEFAULT`) used up before the search or
    /// replace-all ended: nothing was changed.
    TooSlow,
}

impl Error {
    /// For the person: what is wrong.
    pub fn describe(&self) -> &'static str {
        match self {
            Error::Syntax(what, _) => what,
            Error::BackReference(_) => "back-references (\\1) are not taken: they cannot be matched in linear time",
            Error::TooBig(what) => what,
            Error::TooSlow => "pattern too slow on this text: nothing changed",
        }
    }
}

// ---- the parse ---------------------------------------------------------

#[derive(Debug, Clone)]
struct Class {
    ranges: Vec<(char, char)>,
    /// Unicode properties (`\p{..}`, `\w`, ...), each with whether it is
    /// negated (`\P{..}`, `\W`): looked up in the script crate's tables,
    /// never expanded into ranges - a class stays small whatever it names.
    properties: Vec<(Property, bool)>,
    negated: bool,
}

impl Class {
    fn has(&self, c: char) -> bool {
        self.ranges.iter().any(|&(low, high)| low <= c && c <= high) || self.properties.iter().any(|&(property, negated)| property.has(c) != negated)
    }
}

/// A Unicode property a class may name (edit-9): from the script crate
/// (`script::properties`, generated from Unicode 16.0's own files - the
/// same tables the text's drawing uses).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Property {
    /// General categories, a bit per index (`\p{L}`, `\p{Lu}`).
    Categories(u32),
    /// A script (`\p{Greek}`, `\p{Devanagari}`).
    Script(u8),
    /// `\s`: White_Space.
    WhiteSpace,
    /// `\p{Alphabetic}`.
    Alphabetic,
    /// `\w`: UTS #18's word characters.
    Word,
    /// `\d`: decimal digits of any script (Nd).
    Digit,
    /// `\p{Any}`.
    Any,
}

impl Property {
    fn has(self, c: char) -> bool {
        use script::properties as p;
        match self {
            Property::Categories(mask) => mask & (1 << p::category(c)) != 0,
            Property::Script(script) => p::script(c) == script,
            Property::WhiteSpace => p::is_white_space(c),
            Property::Alphabetic => p::is_alphabetic(c),
            Property::Word => p::is_word(c),
            Property::Digit => c.is_ascii_digit() || (!c.is_ascii() && p::is_digit(c)),
            Property::Any => true,
        }
    }

    /// What `\p{name}` names: a general category or a group of them
    /// (`L`, `Lu`, `Letter`), a script (`Greek`), or `Alphabetic`,
    /// `White_Space`, `Any`.
    fn named(name: &str) -> Option<Property> {
        use script::properties as p;
        if let Some(mask) = p::categories_named(name) {
            return Some(Property::Categories(mask));
        }
        let loose: alloc::string::String = name.chars().filter(|c| !matches!(c, '_' | '-' | ' ')).map(|c| c.to_ascii_lowercase()).collect();
        match loose.as_str() {
            "alphabetic" | "alpha" => return Some(Property::Alphabetic),
            "whitespace" | "space" => return Some(Property::WhiteSpace),
            "any" => return Some(Property::Any),
            _ => {}
        }
        p::script_named(name).map(Property::Script)
    }
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Box<Class>),
    Start,
    End,
    /// `\b` (true) or `\B` (false).
    WordEdge(bool),
    /// A group: its number if captured.
    Group(Option<usize>, Box<Node>),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: u32, max: Option<u32>, greedy: bool },
}

struct Parser<'a> {
    pattern: &'a [char],
    at: usize,
    groups: usize,
    depth: usize,
}

// POSIX's bracket classes (`[[:alpha:]]`) stay ASCII, as in Rust's
// regex crate and RE2; `\w \d \s` and `\p{..}` are Unicode (edit-9).
const WORD: &[(char, char)] = &[('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')];
const DIGIT: &[(char, char)] = &[('0', '9')];
const SPACE: &[(char, char)] = &[('\t', '\r'), (' ', ' ')];
/// The longest name in `\p{..}` (the longest script's is 22).
const PROPERTY_NAME_MAX: usize = 40;

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.pattern.get(self.at).copied()
    }

    fn syntax<T>(&self, what: &'static str) -> Result<T, Error> {
        Err(Error::Syntax(what, self.at))
    }

    fn alternation(&mut self) -> Result<Node, Error> {
        let mut choices = vec![self.concatenation()?];
        while self.peek() == Some('|') {
            self.at += 1;
            choices.push(self.concatenation()?);
        }
        Ok(if choices.len() == 1 { choices.pop().unwrap_or(Node::Empty) } else { Node::Alt(choices) })
    }

    fn concatenation(&mut self) -> Result<Node, Error> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            items.push(self.quantified(atom)?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap_or(Node::Empty),
            _ => Node::Concat(items),
        })
    }

    fn quantified(&mut self, mut node: Node) -> Result<Node, Error> {
        loop {
            let start = self.at;
            let (min, max) = match self.peek() {
                Some('*') => (0, None),
                Some('+') => (1, None),
                Some('?') => (0, Some(1)),
                Some('{') => match self.counts()? {
                    Some(counts) => counts,
                    None => return Ok(node), // a '{' that is no count: a literal, next
                },
                _ => return Ok(node),
            };
            if start == self.at {
                self.at += 1;
            }
            if matches!(node, Node::Start | Node::End | Node::WordEdge(_)) {
                return Err(Error::Syntax("nothing to repeat", start));
            }
            let greedy = if self.peek() == Some('?') {
                self.at += 1;
                false
            } else {
                true
            };
            node = Node::Repeat { node: Box::new(node), min, max, greedy };
        }
    }

    /// `{m}`, `{m,}`, `{m,n}` at the '{': the counts, past it; None (and
    /// nothing read) if it is not one.
    fn counts(&mut self) -> Result<Option<(u32, Option<u32>)>, Error> {
        let start = self.at;
        let mut at = start + 1;
        let number = |at: &mut usize| -> Option<u32> {
            let begin = *at;
            let mut value: u32 = 0;
            while let Some(d) = self.pattern.get(*at).and_then(|c| c.to_digit(10)) {
                value = value.saturating_mul(10).saturating_add(d);
                *at += 1;
            }
            (*at > begin).then_some(value)
        };
        let Some(min) = number(&mut at) else { return Ok(None) };
        let max = match self.pattern.get(at) {
            Some('}') => Some(min),
            Some(',') => {
                at += 1;
                let max = number(&mut at);
                if self.pattern.get(at) != Some(&'}') {
                    return Ok(None);
                }
                max
            }
            _ => return Ok(None),
        };
        if max.is_some_and(|max| max < min) {
            return Err(Error::Syntax("a count's maximum is below its minimum", start));
        }
        if min > REPEAT_MAX || max.is_some_and(|max| max > REPEAT_MAX) {
            return Err(Error::TooBig("a count over 1000"));
        }
        self.at = at + 1;
        Ok(Some((min, max)))
    }

    fn atom(&mut self) -> Result<Node, Error> {
        let Some(c) = self.peek() else { return self.syntax("the pattern ends too soon") };
        self.at += 1;
        Ok(match c {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '*' | '+' | '?' => return Err(Error::Syntax("nothing to repeat", self.at - 1)),
            '(' => {
                self.depth += 1;
                if self.depth > DEPTH_MAX {
                    return Err(Error::TooBig("groups nested too deep"));
                }
                let number = if self.pattern[self.at..].starts_with(&['?', ':']) {
                    self.at += 2;
                    None
                } else {
                    self.groups += 1;
                    if self.groups > GROUPS_MAX {
                        return Err(Error::TooBig("more than 9 captured groups (use (?:...))"));
                    }
                    Some(self.groups)
                };
                let inside = self.alternation()?;
                if self.peek() != Some(')') {
                    return self.syntax("a '(' with no ')'");
                }
                self.at += 1;
                self.depth -= 1;
                Node::Group(number, Box::new(inside))
            }
            ')' => return Err(Error::Syntax("a ')' with no '('", self.at - 1)),
            '[' => Node::Class(Box::new(self.class()?)),
            '\\' => self.escape()?,
            c => Node::Char(c),
        })
    }

    /// After a '\' outside a class.
    fn escape(&mut self) -> Result<Node, Error> {
        let Some(c) = self.peek() else { return self.syntax("a '\\' at the end") };
        self.at += 1;
        Ok(match c {
            'b' => Node::WordEdge(true),
            'B' => Node::WordEdge(false),
            '1'..='9' => return Err(Error::BackReference(self.at - 2)),
            _ => match self.escaped(c)? {
                Escaped::Char(c) => Node::Char(c),
                Escaped::Property(property, negated) => Node::Class(Box::new(Class { ranges: Vec::new(), properties: vec![(property, negated)], negated: false })),
            },
        })
    }

    /// What `\c` means, inside a class or out.
    /// `\p` and `\P` read their name after it: `\pL` or `\p{Greek}`.
    fn escaped(&mut self, c: char) -> Result<Escaped, Error> {
        Ok(match c {
            'd' => Escaped::Property(Property::Digit, false),
            'D' => Escaped::Property(Property::Digit, true),
            'w' => Escaped::Property(Property::Word, false),
            'W' => Escaped::Property(Property::Word, true),
            's' => Escaped::Property(Property::WhiteSpace, false),
            'S' => Escaped::Property(Property::WhiteSpace, true),
            'p' | 'P' => {
                let start = self.at - 2;
                let name: alloc::string::String = match self.peek() {
                    Some('{') => {
                        let Some(length) = self.pattern[self.at + 1..].iter().take(PROPERTY_NAME_MAX + 1).position(|&c| c == '}') else {
                            return Err(Error::Syntax("a '\\p{' with no '}' (or a name too long)", start));
                        };
                        let name = self.pattern[self.at + 1..self.at + 1 + length].iter().collect();
                        self.at += length + 2;
                        name
                    }
                    Some(letter) if letter.is_ascii_alphabetic() => {
                        self.at += 1;
                        letter.into()
                    }
                    _ => return Err(Error::Syntax("'\\p' needs a name: \\pL or \\p{Greek}", start)),
                };
                let Some(property) = Property::named(&name) else {
                    return Err(Error::Syntax("an unknown Unicode property (a category like L or Lu, a script like Greek)", start));
                };
                Escaped::Property(property, c == 'P')
            }
            't' => Escaped::Char('\t'),
            'n' => Escaped::Char('\n'),
            c if !c.is_alphanumeric() => Escaped::Char(c),
            _ => return Err(Error::Syntax("an unknown escape", self.at - 2)),
        })
    }

    /// After a '['.
    fn class(&mut self) -> Result<Class, Error> {
        let start = self.at - 1;
        let mut class = Class { ranges: Vec::new(), properties: Vec::new(), negated: false };
        if self.peek() == Some('^') {
            class.negated = true;
            self.at += 1;
        }
        let mut first = true;
        loop {
            let Some(c) = self.peek() else { return Err(Error::Syntax("a '[' with no ']'", start)) };
            self.at += 1;
            if c == ']' && !first {
                break;
            }
            first = false;
            let low = match c {
                '[' if self.peek() == Some(':') => {
                    let name_start = self.at + 1;
                    let Some(length) = self.pattern[name_start..].windows(2).position(|w| w == [':', ']']) else {
                        return Err(Error::Syntax("a '[:' with no ':]'", self.at - 1));
                    };
                    let name: Vec<char> = self.pattern[name_start..name_start + length].to_vec();
                    let Some(ranges) = named_class(&name) else {
                        return Err(Error::Syntax("an unknown class name", name_start));
                    };
                    class.ranges.extend_from_slice(ranges);
                    self.at = name_start + length + 2;
                    continue;
                }
                '\\' => {
                    let Some(e) = self.peek() else { return self.syntax("a '\\' at the end") };
                    self.at += 1;
                    match self.escaped(e)? {
                        Escaped::Char(c) => c,
                        Escaped::Property(property, negated) => {
                            class.properties.push((property, negated));
                            continue;
                        }
                    }
                }
                c => c,
            };
            // A range: low-high, unless the '-' is last.
            if self.peek() == Some('-') && self.pattern.get(self.at + 1).is_some_and(|&c| c != ']') {
                self.at += 1;
                let high = match self.peek() {
                    Some('\\') => {
                        self.at += 1;
                        let Some(e) = self.peek() else { return self.syntax("a range must end in one character") };
                        self.at += 1;
                        match self.escaped(e) {
                            Ok(Escaped::Char(c)) => c,
                            _ => return self.syntax("a range must end in one character"),
                        }
                    }
                    Some(c) => {
                        self.at += 1;
                        c
                    }
                    None => return Err(Error::Syntax("a '[' with no ']'", start)),
                };
                if high < low {
                    return Err(Error::Syntax("a range backwards", self.at - 1));
                }
                class.ranges.push((low, high));
            } else {
                class.ranges.push((low, low));
            }
        }
        Ok(class)
    }
}

enum Escaped {
    Char(char),
    Property(Property, bool),
}

fn named_class(name: &[char]) -> Option<&'static [(char, char)]> {
    const ALPHA: &[(char, char)] = &[('A', 'Z'), ('a', 'z')];
    const ALNUM: &[(char, char)] = &[('0', '9'), ('A', 'Z'), ('a', 'z')];
    const LOWER: &[(char, char)] = &[('a', 'z')];
    const UPPER: &[(char, char)] = &[('A', 'Z')];
    const PUNCT: &[(char, char)] = &[('!', '/'), (':', '@'), ('[', '`'), ('{', '~')];
    const XDIGIT: &[(char, char)] = &[('0', '9'), ('A', 'F'), ('a', 'f')];
    const BLANK: &[(char, char)] = &[('\t', '\t'), (' ', ' ')];
    const CNTRL: &[(char, char)] = &[('\0', '\x1f'), ('\x7f', '\x7f')];
    const PRINT: &[(char, char)] = &[(' ', '~')];
    const GRAPH: &[(char, char)] = &[('!', '~')];
    let name: alloc::string::String = name.iter().collect();
    Some(match name.as_str() {
        "alpha" => ALPHA,
        "alnum" => ALNUM,
        "digit" => DIGIT,
        "lower" => LOWER,
        "upper" => UPPER,
        "space" => SPACE,
        "punct" => PUNCT,
        "xdigit" => XDIGIT,
        "blank" => BLANK,
        "cntrl" => CNTRL,
        "print" => PRINT,
        "graph" => GRAPH,
        "word" => WORD,
        _ => return None,
    })
}

// ---- the program ------------------------------------------------------

#[derive(Debug, Clone)]
enum Inst {
    Char(char),
    Any,
    Class(Box<Class>),
    /// Both, the first preferred.
    Split(usize, usize),
    Jump(usize),
    Save(usize),
    Start,
    End,
    WordEdge(bool),
    Match,
}

struct Compiler {
    program: Vec<Inst>,
}

impl Compiler {
    fn push(&mut self, inst: Inst) -> Result<usize, Error> {
        if self.program.len() >= PROGRAM_MAX {
            return Err(Error::TooBig("the pattern is too big"));
        }
        self.program.push(inst);
        Ok(self.program.len() - 1)
    }

    fn node(&mut self, node: &Node) -> Result<(), Error> {
        match node {
            Node::Empty => {}
            Node::Char(c) => {
                self.push(Inst::Char(*c))?;
            }
            Node::Any => {
                self.push(Inst::Any)?;
            }
            Node::Class(class) => {
                self.push(Inst::Class(class.clone()))?;
            }
            Node::Start => {
                self.push(Inst::Start)?;
            }
            Node::End => {
                self.push(Inst::End)?;
            }
            Node::WordEdge(edge) => {
                self.push(Inst::WordEdge(*edge))?;
            }
            Node::Group(number, inside) => {
                if let Some(n) = number {
                    self.push(Inst::Save(2 * n))?;
                }
                self.node(inside)?;
                if let Some(n) = number {
                    self.push(Inst::Save(2 * n + 1))?;
                }
            }
            Node::Concat(items) => {
                for item in items {
                    self.node(item)?;
                }
            }
            Node::Alt(choices) => {
                // split L1, next; L1: a; jump end; next: split L2, ...
                let mut jumps = Vec::new();
                for (n, choice) in choices.iter().enumerate() {
                    if n + 1 < choices.len() {
                        let split = self.push(Inst::Split(0, 0))?;
                        self.node(choice)?;
                        jumps.push(self.push(Inst::Jump(0))?);
                        let next = self.program.len();
                        self.program[split] = Inst::Split(split + 1, next);
                    } else {
                        self.node(choice)?;
                    }
                }
                let end = self.program.len();
                for jump in jumps {
                    self.program[jump] = Inst::Jump(end);
                }
            }
            Node::Repeat { node, min, max, greedy } => {
                for _ in 0..*min {
                    self.node(node)?;
                }
                match max {
                    None => {
                        // L: split body, out; body; jump L
                        let split = self.push(Inst::Split(0, 0))?;
                        self.node(node)?;
                        self.push(Inst::Jump(split))?;
                        let out = self.program.len();
                        self.program[split] = if *greedy { Inst::Split(split + 1, out) } else { Inst::Split(out, split + 1) };
                    }
                    Some(max) => {
                        // Each optional copy: split body, end.
                        let mut splits = Vec::new();
                        for _ in *min..*max {
                            splits.push(self.push(Inst::Split(0, 0))?);
                            self.node(node)?;
                        }
                        let end = self.program.len();
                        for split in splits {
                            self.program[split] = if *greedy { Inst::Split(split + 1, end) } else { Inst::Split(end, split + 1) };
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// A compiled pattern.
#[derive(Debug, Clone)]
pub struct Regex {
    program: Vec<Inst>,
    /// Slots: the whole match's start and end, then each group's.
    slots: usize,
    /// Letters matched in any case (`Regex::new`'s smart case).
    any_case: bool,
}

/// Where a match and its groups are: character positions in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captures {
    slots: Vec<Option<usize>>,
}

impl Captures {
    /// The whole match (0) or group `n`'s range, if it took part.
    pub fn get(&self, n: usize) -> Option<(usize, usize)> {
        match (self.slots.get(2 * n).copied().flatten(), self.slots.get(2 * n + 1).copied().flatten()) {
            (Some(start), Some(end)) => Some((start, end)),
            _ => None,
        }
    }

    /// The whole match's range.
    pub fn whole(&self) -> (usize, usize) {
        self.get(0).unwrap_or((0, 0))
    }
}

/// Whether `pattern` has a capital letter of its own - not one in an
/// escape (`\W`, `\D`) or a class's name (`[:upper:]`): the editor's
/// smart case (edit-2), a pattern with none matching any case.
pub fn has_capitals(pattern: &[char]) -> bool {
    let mut at = 0;
    while let Some(&c) = pattern.get(at) {
        if c == '\\' {
            // `\p{Greek}`: a name, not a capital (edit-9).
            if matches!(pattern.get(at + 1), Some('p' | 'P')) && pattern.get(at + 2) == Some(&'{') {
                if let Some(length) = pattern[at..].iter().position(|&c| c == '}') {
                    at += length + 1;
                    continue;
                }
            }
            at += 2;
            if matches!(pattern.get(at - 1), Some('p' | 'P')) {
                at += 1; // \pL
            }
            continue;
        }
        if c == '[' && pattern.get(at + 1) == Some(&':') {
            if let Some(length) = pattern[at..].windows(2).position(|w| w == [':', ']']) {
                at += length + 2;
                continue;
            }
        }
        if c.is_uppercase() {
            return true;
        }
        at += 1;
    }
    false
}

impl Regex {
    /// `pattern` compiled; letters in any case if `any_case`.
    pub fn new(pattern: &[char], any_case: bool) -> Result<Regex, Error> {
        if pattern.len() > PATTERN_MAX {
            return Err(Error::TooBig("the pattern is too long"));
        }
        let mut parser = Parser { pattern, at: 0, groups: 0, depth: 0 };
        let node = parser.alternation()?;
        if parser.at < pattern.len() {
            // Only a ')' stops the top level early.
            return Err(Error::Syntax("a ')' with no '('", parser.at));
        }
        let mut compiler = Compiler { program: Vec::new() };
        compiler.push(Inst::Save(0))?;
        compiler.node(&node)?;
        compiler.push(Inst::Save(1))?;
        compiler.push(Inst::Match)?;
        Ok(Regex { program: compiler.program, slots: 2 * (parser.groups + 1), any_case })
    }

    /// How many instructions it compiled to.
    pub fn size(&self) -> usize {
        self.program.len()
    }

    /// The leftmost match in `text` starting at or after `from`, and
    /// starting and ending only where `boundary` says (a cluster's
    /// edge); the first of the alternatives, the greedy or lazy length,
    /// as Perl prefers. At most (text length - from + 1) x program
    /// length steps.
    pub fn find_at(&self, text: &[char], from: usize, boundary: impl Fn(usize) -> bool) -> Option<Captures> {
        self.search(&mut Searcher::new(self, u64::MAX), text, from, &boundary).ok().flatten()
    }

    /// `find_at` within a work budget, in thread steps (`STEPS_DEFAULT`
    /// for the editor): `Err(TooSlow)` when it is used up first. What is
    /// left of `budget` is written back, so one budget can cover many
    /// searches (a Find over every line).
    pub fn find_within(&self, text: &[char], from: usize, boundary: impl Fn(usize) -> bool, budget: &mut u64) -> Result<Option<Captures>, Error> {
        let mut searcher = Searcher::new(self, *budget);
        let found = self.search(&mut searcher, text, from, &boundary);
        *budget = searcher.budget;
        found
    }

    /// Every match in `text`, left to right, each replaced by
    /// `replacement` with its groups put in (`expand`); empty matches
    /// passed over. The new text and how many were replaced.
    ///
    /// One pass (the coordinator's review of edit-8): the new text is
    /// built while the text is scanned, the search going on from each
    /// match's end with the same thread lists - nothing allocated per
    /// match but the match itself, nothing before a match's end looked
    /// at again.
    ///
    /// Leftmost-first, as Perl (not POSIX's leftmost-longest: a person's
    /// `a|ab` means "a first", and it is what makes lazy `*?` mean
    /// anything): when a thread matches, every lower-priority thread is
    /// dropped, so `a|a.*b` never scans past its match. The one way back
    /// over text is a *higher*-priority thread still running when a
    /// lower one matched (`a.*b|a` on a's): it may yet win, so it runs
    /// until it fails, and the next search covers that text again. That
    /// is in leftmost-first iteration itself (Rust's regex crate states
    /// the same worst case for its iterators); each search is still
    /// bounded by (text x program).
    ///
    /// Within `budget` thread steps (what is left is written back, so a
    /// whole file's lines can share one): `Err(TooSlow)` if it runs out,
    /// and then nothing is to be changed.
    pub fn replace_all(&self, text: &[char], boundary: impl Fn(usize) -> bool, replacement: &[char], budget: &mut u64) -> Result<(Vec<char>, usize), Error> {
        let mut searcher = Searcher::new(self, *budget);
        let result = self.replace_with(&mut searcher, text, &boundary, replacement);
        *budget = searcher.budget;
        result
    }

    fn replace_with(&self, searcher: &mut Searcher, text: &[char], boundary: &dyn Fn(usize) -> bool, replacement: &[char]) -> Result<(Vec<char>, usize), Error> {
        let mut out = Vec::with_capacity(text.len());
        let (mut copied, mut from, mut count) = (0, 0, 0);
        while from <= text.len() {
            let Some(found) = self.search(searcher, text, from, boundary)? else { break };
            let (start, end) = found.whole();
            if start == end {
                from = start + 1;
                continue;
            }
            out.extend_from_slice(&text[copied..start]);
            out.extend(expand(replacement, &found, text));
            copied = end;
            from = end;
            count += 1;
        }
        out.extend_from_slice(&text[copied..]);
        Ok((out, count))
    }

    fn search(&self, searcher: &mut Searcher, text: &[char], from: usize, boundary: &dyn Fn(usize) -> bool) -> Result<Option<Captures>, Error> {
        if from > text.len() {
            return Ok(None);
        }
        let Searcher { current, next, stack, scratch, budget } = searcher;
        current.clear();
        next.clear();
        stack.clear();
        let mut matched: Option<Vec<Option<usize>>> = None;
        for at in from..=text.len() {
            // A new start, after every thread already running: lower in
            // priority, so the leftmost match wins.
            if matched.is_none() && boundary(at) {
                scratch.iter_mut().for_each(|s| *s = None);
                self.add(current, stack, scratch, 0, at, text);
            }
            // The work here: each thread, and the position itself.
            let cost = current.dense.len() as u64 + 1;
            if *budget < cost {
                return Err(Error::TooSlow);
            }
            *budget -= cost;
            if current.dense.is_empty() {
                if matched.is_some() {
                    break;
                }
                // Nothing at this position: the next starts afresh (what
                // was visited here must not hide the next start's way).
                current.clear();
                continue;
            }
            for index in 0..current.dense.len() {
                let pc = current.dense[index];
                match &self.program[pc] {
                    Inst::Match => {
                        if boundary(at) {
                            matched = Some(current.slots(pc).to_vec());
                            // Lower-priority threads are cut off.
                            break;
                        }
                    }
                    inst => {
                        let Some(&c) = text.get(at) else { continue };
                        if self.step(inst, c) {
                            scratch.copy_from_slice(current.slots(pc));
                            self.add(next, stack, scratch, pc + 1, at + 1, text);
                        }
                    }
                }
            }
            core::mem::swap(current, next);
            next.clear();
        }
        Ok(matched.map(|slots| Captures { slots }))
    }

    fn step(&self, inst: &Inst, c: char) -> bool {
        match inst {
            Inst::Char(want) => *want == c || (self.any_case && same_letter(*want, c)),
            Inst::Any => true,
            Inst::Class(class) => {
                let inside = |c: char| class.has(c);
                let found = inside(c) || (self.any_case && one_letter_cases(c).into_iter().flatten().any(inside));
                found != class.negated
            }
            _ => false,
        }
    }

    /// Follows `pc` and every instruction it leads to without reading a
    /// character, adding each that reads one (or Match) to `list` with
    /// its slots - once per position: the first, highest-priority way
    /// there wins, and loops of empty steps (`(a*)*`) end.
    fn add(&self, list: &mut List, stack: &mut Vec<Job>, slots: &mut [Option<usize>], pc: usize, at: usize, text: &[char]) {
        stack.push(Job::Visit(pc));
        while let Some(job) = stack.pop() {
            let pc = match job {
                Job::Restore(slot, value) => {
                    slots[slot] = value;
                    continue;
                }
                Job::Visit(pc) => pc,
            };
            if list.contains(pc) {
                continue;
            }
            list.insert(pc);
            match &self.program[pc] {
                Inst::Jump(to) => stack.push(Job::Visit(*to)),
                Inst::Split(first, second) => {
                    stack.push(Job::Visit(*second));
                    stack.push(Job::Visit(*first));
                }
                Inst::Save(slot) => {
                    if *slot < slots.len() {
                        stack.push(Job::Restore(*slot, slots[*slot]));
                        slots[*slot] = Some(at);
                    }
                    stack.push(Job::Visit(pc + 1));
                }
                Inst::Start => {
                    if at == 0 {
                        stack.push(Job::Visit(pc + 1));
                    }
                }
                Inst::End => {
                    if at == text.len() {
                        stack.push(Job::Visit(pc + 1));
                    }
                }
                Inst::WordEdge(edge) => {
                    let before = at > 0 && is_word(text[at - 1]);
                    let after = text.get(at).is_some_and(|&c| is_word(c));
                    if (before != after) == *edge {
                        stack.push(Job::Visit(pc + 1));
                    }
                }
                Inst::Char(_) | Inst::Any | Inst::Class(_) | Inst::Match => {
                    list.keep(pc, slots);
                }
            }
        }
    }
}

/// A search's working memory, kept from one search to the next
/// (`replace_all`).
struct Searcher {
    current: List,
    next: List,
    stack: Vec<Job>,
    scratch: Vec<Option<usize>>,
    /// Thread steps left (`STEPS_DEFAULT`).
    budget: u64,
}

impl Searcher {
    fn new(regex: &Regex, budget: u64) -> Searcher {
        let (n, k) = (regex.program.len(), regex.slots);
        Searcher { current: List::new(n, k), next: List::new(n, k), stack: Vec::new(), scratch: vec![None; k], budget }
    }
}

enum Job {
    Visit(usize),
    Restore(usize, Option<usize>),
}

/// The threads at one position: a sparse set of instructions (each once),
/// in priority order, those that read a character or match holding their
/// slots.
struct List {
    dense: Vec<usize>,
    sparse: Vec<usize>,
    /// Every instruction visited this step (the sparse set's members).
    visited: Vec<usize>,
    k: usize,
    slots: Vec<Option<usize>>,
}

impl List {
    fn new(n: usize, k: usize) -> List {
        List { dense: Vec::new(), sparse: vec![0; n], visited: Vec::new(), k, slots: vec![None; n * k] }
    }

    fn contains(&self, pc: usize) -> bool {
        let i = self.sparse[pc];
        i < self.visited.len() && self.visited[i] == pc
    }

    fn insert(&mut self, pc: usize) {
        self.sparse[pc] = self.visited.len();
        self.visited.push(pc);
    }

    fn keep(&mut self, pc: usize, slots: &[Option<usize>]) {
        self.dense.push(pc);
        self.slots[pc * self.k..(pc + 1) * self.k].copy_from_slice(slots);
    }

    fn slots(&self, pc: usize) -> &[Option<usize>] {
        &self.slots[pc * self.k..(pc + 1) * self.k]
    }

    fn clear(&mut self) {
        self.dense.clear();
        self.visited.clear();
    }
}

/// `\b`'s word: the same as `\w` (edit-9; edit-8's was core's
/// alphanumeric, which left out marks, so a Devanagari word ended at
/// its vowel signs).
fn is_word(c: char) -> bool {
    script::properties::is_word(c)
}

/// The editor's smart case (edit-2): letter for letter, as core's
/// Unicode lowercase has them - one letter is never two.
fn same_letter(a: char, b: char) -> bool {
    a.to_lowercase().eq(b.to_lowercase())
}

/// `c`'s lowercase and uppercase, where each is one letter.
fn one_letter_cases(c: char) -> [Option<char>; 2] {
    let one = |mut it: core::iter::Peekable<alloc::vec::IntoIter<char>>| -> Option<char> {
        let first = it.next()?;
        it.peek().is_none().then_some(first)
    };
    [
        one(c.to_lowercase().collect::<Vec<char>>().into_iter().peekable()),
        one(c.to_uppercase().collect::<Vec<char>>().into_iter().peekable()),
    ]
}

/// A replacement with its groups put in: `\0`..`\9` the match and its
/// groups (empty if a group took no part), `\\` a backslash; any other
/// character as it is.
pub fn expand(replacement: &[char], captures: &Captures, text: &[char]) -> Vec<char> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&c) = replacement.get(at) {
        at += 1;
        if c != '\\' {
            out.push(c);
            continue;
        }
        match replacement.get(at) {
            Some(&d) if d.is_ascii_digit() => {
                at += 1;
                if let Some((start, end)) = captures.get(d as usize - '0' as usize) {
                    out.extend_from_slice(&text[start..end]);
                }
            }
            Some('\\') => {
                at += 1;
                out.push('\\');
            }
            _ => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests;
