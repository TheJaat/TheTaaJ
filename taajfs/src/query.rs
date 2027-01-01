//! Queries (J112): which files have attributes with these values.
//!
//!   MAIL:from == "alice" && rating > 3
//!   (kind == "photo" || kind == "scan") && !(year < 2020)
//!   title == "Report*"
//!
//! A term is an attribute's name, a comparison - `==`, `!=`, `<`, `<=`,
//! `>`, `>=` - and a value: text in double quotes, a number, `true` or
//! `false`. Terms join with `&&` and `||` (`&&` first), `!` turns one
//! round, and brackets group. Text with `*` (any run of characters) or
//! `?` (any one) in it is a pattern, for `==` and `!=` only; `\*`,
//! `\?`, `\"` and `\\` are those characters themselves.
//!
//! A file without the attribute, or with one of a type the value is
//! not - text against a number - fails the term, `!=` too; `!` of such
//! a term holds. Numbers compare as numbers whatever their width; an
//! attribute of type RAW matches nothing.
//!
//! Three names are the file's own, not attributes: `name` (the last
//! part of its path), `size` (bytes) and `modified` (seconds since
//! 1970). They are not indexed: a query needs a term on an indexed
//! attribute besides (see `Query::plan`).
//!
//! This module parses and evaluates, and plans which part of which
//! indexes a query reads (`Plan`); the volume reads them
//! (`Volume::query`). No I/O here.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::format::{attribute_type, double_key, index_key, Attribute, INDEX_KEY_MAX};

/// The names that are a file's own, not attributes.
pub const BUILT_IN: [&str; 3] = ["name", "size", "modified"];

/// The type an index of a file's own field holds: `name` text, `size`
/// an int64, `modified` a time (seconds, as a query compares it). None
/// for an attribute's name.
pub fn built_in_kind(name: &str) -> Option<u32> {
    match name {
        "name" => Some(attribute_type::STRING),
        "size" => Some(attribute_type::INT64),
        "modified" => Some(attribute_type::TIME),
        _ => None,
    }
}

/// A file as an index sees it: its attributes, and - a regular file's
/// only - its size, the time it changed (nanoseconds, as the inode has
/// it) and the last part of each of its names.
pub struct Indexed<'a> {
    pub attributes: &'a [Attribute],
    pub own: Option<(u64, u64, &'a [&'a str])>,
}

impl Indexed<'_> {
    /// The keys an index of `name` and `kind` holds this file by: the
    /// attribute's (one, or none), or its own field's - one for each of
    /// its names, for `name`.
    pub fn keys(&self, name: &str, kind: u32) -> Vec<Vec<u8>> {
        let Some(built_in) = built_in_kind(name) else {
            return self.attributes.iter().find(|a| a.name == name && a.kind == kind).and_then(|a| index_key(a.kind, &a.value)).into_iter().collect();
        };
        let Some((size, time, leaves)) = self.own else { return Vec::new() };
        if kind != built_in {
            return Vec::new();
        }
        let int = |n: i64| index_key(attribute_type::INT64, &n.to_le_bytes());
        match name {
            "size" => int(size.min(i64::MAX as u64) as i64).into_iter().collect(),
            "modified" => int((time / 1_000_000_000) as i64).into_iter().collect(),
            _ => {
                let mut keys: Vec<Vec<u8>> = leaves.iter().filter_map(|leaf| index_key(attribute_type::STRING, leaf.as_bytes())).collect();
                keys.sort();
                keys.dedup();
                keys
            }
        }
    }
}

/// How deeply brackets and `!` may nest: a query comes from anyone the
/// file service serves, and the parser must not run out of stack.
pub const MAX_NESTING: usize = 32;

/// One character of a pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece {
    Char(char),
    /// `*`: any run of characters, none too.
    Any,
    /// `?`: any one character.
    One,
}

/// A value a term compares with.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    Pattern(Vec<Piece>),
    Int(i64),
    Float(f64),
    Bool(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A query, parsed.
#[derive(Debug, Clone, PartialEq)]
pub enum Query {
    Term { name: String, op: Op, value: Value },
    And(Box<Query>, Box<Query>),
    Or(Box<Query>, Box<Query>),
    Not(Box<Query>),
}

/// What a file has under a name a term asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Text(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

impl Field {
    /// An attribute as a term sees it: None for RAW, and for a value
    /// its type cannot have.
    pub fn of(attribute: &Attribute) -> Option<Field> {
        use attribute_type::*;
        let v = &attribute.value;
        match attribute.kind {
            STRING => core::str::from_utf8(v).ok().map(|s| Field::Text(String::from(s))),
            INT32 => Some(Field::Int(i32::from_le_bytes(v.as_slice().try_into().ok()?).into())),
            INT64 | TIME => Some(Field::Int(i64::from_le_bytes(v.as_slice().try_into().ok()?))),
            DOUBLE => Some(Field::Float(f64::from_le_bytes(v.as_slice().try_into().ok()?))),
            BOOL if v.len() == 1 => Some(Field::Bool(v[0] != 0)),
            _ => None,
        }
    }
}

/// Which records of which indexes hold every file a query can find.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// The records of the index of attribute `index` whose keys are
    /// from `from` to `to`, both included; None is no bound.
    Range { index: String, from: Option<Vec<u8>>, to: Option<Vec<u8>> },
    /// Files both find.
    Both(Box<Plan>, Box<Plan>),
    /// Files either finds.
    Either(Box<Plan>, Box<Plan>),
}

impl Plan {
    /// Whether a file whose keys in each index are `keys(index)` is
    /// among the records the plan reads: what `run_plan` finds, said of
    /// one file (J113) - a key of it from `from` to `to`, both included,
    /// compared as the index orders them; none in an index it has no
    /// key in.
    pub fn holds(&self, keys: &mut dyn FnMut(&str) -> Vec<Vec<u8>>) -> bool {
        match self {
            Plan::Range { index, from, to } => keys(index).iter().any(|key| from.as_ref().is_none_or(|f| key >= f) && to.as_ref().is_none_or(|t| key <= t)),
            Plan::Both(a, b) => a.holds(keys) && b.holds(keys),
            Plan::Either(a, b) => a.holds(keys) || b.holds(keys),
        }
    }
}

// ---- parsing --------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Text(Value),
    Op(Op),
    And,
    Or,
    Not,
    Open,
    Close,
}

/// Characters that end a word.
fn special(c: char) -> bool {
    c.is_whitespace() || "=!<>&|()\"".contains(c)
}

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|&(_, c)| c);
        let mut two = |token: Token| {
            chars.next();
            token
        };
        let token = match (c, next) {
            (c, _) if c.is_whitespace() => continue,
            ('=', Some('=')) => two(Token::Op(Op::Eq)),
            ('!', Some('=')) => two(Token::Op(Op::Ne)),
            ('<', Some('=')) => two(Token::Op(Op::Le)),
            ('>', Some('=')) => two(Token::Op(Op::Ge)),
            ('&', Some('&')) => two(Token::And),
            ('|', Some('|')) => two(Token::Or),
            ('<', _) => Token::Op(Op::Lt),
            ('>', _) => Token::Op(Op::Gt),
            ('!', _) => Token::Not,
            ('(', _) => Token::Open,
            (')', _) => Token::Close,
            ('"', _) => {
                let mut pieces = Vec::new();
                let mut closed = false;
                while let Some((_, c)) = chars.next() {
                    match c {
                        '"' => {
                            closed = true;
                            break;
                        }
                        '\\' => match chars.next() {
                            Some((_, c @ ('"' | '\\' | '*' | '?'))) => pieces.push(Piece::Char(c)),
                            Some((_, c)) => return Err(format!("\"\\{c}\" in text: only \\\", \\\\, \\* and \\? are")),
                            None => break,
                        },
                        '*' => pieces.push(Piece::Any),
                        '?' => pieces.push(Piece::One),
                        c => pieces.push(Piece::Char(c)),
                    }
                }
                if !closed {
                    return Err(format!("text from character {} has no closing \"", at + 1));
                }
                if pieces.iter().all(|p| matches!(p, Piece::Char(_))) {
                    Token::Text(Value::Text(pieces.iter().map(|p| if let Piece::Char(c) = p { *c } else { ' ' }).collect()))
                } else {
                    Token::Text(Value::Pattern(pieces))
                }
            }
            (c, _) if special(c) => return Err(format!("{c:?} at character {}: \"{c}{c}\"?", at + 1)),
            (c, _) => {
                let mut word = String::from(c);
                while let Some(&(_, c)) = chars.peek() {
                    if special(c) {
                        break;
                    }
                    word.push(c);
                    chars.next();
                }
                Token::Word(word)
            }
        };
        out.push(token);
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    nesting: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn deeper(&mut self) -> Result<(), String> {
        self.nesting += 1;
        if self.nesting > MAX_NESTING {
            return Err(format!("nested more than {MAX_NESTING} deep"));
        }
        Ok(())
    }

    fn or(&mut self) -> Result<Query, String> {
        let mut left = self.and()?;
        while self.peek() == Some(&Token::Or) {
            self.next();
            left = Query::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Query, String> {
        let mut left = self.not()?;
        while self.peek() == Some(&Token::And) {
            self.next();
            left = Query::And(Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Query, String> {
        match self.next() {
            Some(Token::Not) => {
                self.deeper()?;
                let inner = self.not()?;
                self.nesting -= 1;
                Ok(Query::Not(Box::new(inner)))
            }
            Some(Token::Open) => {
                self.deeper()?;
                let inner = self.or()?;
                self.nesting -= 1;
                match self.next() {
                    Some(Token::Close) => Ok(inner),
                    _ => Err("a \"(\" with no \")\"".into()),
                }
            }
            Some(Token::Word(name)) => self.term(name),
            Some(other) => Err(format!("{} where an attribute's name goes", said(&other))),
            None => Err("it ends where an attribute's name goes".into()),
        }
    }

    fn term(&mut self, name: String) -> Result<Query, String> {
        let op = match self.next() {
            Some(Token::Op(op)) => op,
            Some(other) => return Err(format!("{} after {name}, where ==, !=, <, <=, > or >= goes", said(&other))),
            None => return Err(format!("it ends after {name}, where ==, !=, <, <=, > or >= goes")),
        };
        let value = match self.next() {
            Some(Token::Text(value)) => value,
            Some(Token::Word(word)) => match word.as_str() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => number(&word).ok_or_else(|| format!("{word} is not a number, true or false (text goes in double quotes)"))?,
            },
            Some(other) => return Err(format!("{} after {name}, where a value goes", said(&other))),
            None => return Err(format!("it ends after {name}, where a value goes")),
        };
        if matches!(value, Value::Pattern(_)) && !matches!(op, Op::Eq | Op::Ne) {
            return Err(format!("a pattern after {name}: only == and != take one"));
        }
        Ok(Query::Term { name, op, value })
    }
}

fn said(token: &Token) -> String {
    match token {
        Token::Word(word) => format!("\"{word}\""),
        Token::Text(_) => "text".into(),
        Token::Op(_) => "a comparison".into(),
        Token::And => "&&".into(),
        Token::Or => "||".into(),
        Token::Not => "!".into(),
        Token::Open => "(".into(),
        Token::Close => ")".into(),
    }
}

/// A number as a query writes one: whole, or with a point or an
/// exponent.
fn number(word: &str) -> Option<Value> {
    if let Ok(whole) = word.parse::<i64>() {
        return Some(Value::Int(whole));
    }
    let digits = word.trim_start_matches(['-', '+']);
    if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None; // not "inf" or "nan"
    }
    word.parse::<f64>().ok().map(Value::Float)
}

impl Query {
    /// A query from its text; or why it is not one.
    pub fn parse(text: &str) -> Result<Query, String> {
        let mut parser = Parser { tokens: tokens(text)?, at: 0, nesting: 0 };
        if parser.tokens.is_empty() {
            return Err("an empty query".into());
        }
        let query = parser.or()?;
        match parser.next() {
            None => Ok(query),
            Some(Token::Close) => Err("a \")\" with no \"(\"".into()),
            Some(other) => Err(format!("{} where && or || goes", said(&other))),
        }
    }

    /// Whether a file matches: `field` says what it has under a name.
    pub fn matches(&self, field: &mut dyn FnMut(&str) -> Option<Field>) -> bool {
        match self {
            Query::Term { name, op, value } => field(name).is_some_and(|have| compare(&have, *op, value)),
            Query::And(a, b) => a.matches(field) && b.matches(field),
            Query::Or(a, b) => a.matches(field) || b.matches(field),
            Query::Not(a) => !a.matches(field),
        }
    }

    /// Which index records hold every file the query can find, given
    /// the type of the index of each attribute that has one (`kind_of`).
    /// None if it cannot be answered from indexes: no term on an
    /// indexed attribute where every file it finds must match one (a
    /// term of an `||` whose other side has none, or under `!`).
    pub fn plan(&self, kind_of: &dyn Fn(&str) -> Option<u32>) -> Option<Plan> {
        match self {
            Query::Term { name, op, value } => {
                // (A file's own field too, if an index of it is kept.)
                let kind = kind_of(name)?;
                let (from, to) = bounds(kind, *op, value)?;
                Some(Plan::Range { index: name.clone(), from, to })
            }
            Query::And(a, b) => match (a.plan(kind_of), b.plan(kind_of)) {
                (Some(a), Some(b)) => Some(Plan::Both(Box::new(a), Box::new(b))),
                (Some(one), None) | (None, Some(one)) => Some(one),
                (None, None) => None,
            },
            Query::Or(a, b) => Some(Plan::Either(Box::new(a.plan(kind_of)?), Box::new(b.plan(kind_of)?))),
            Query::Not(_) => None,
        }
    }
}

/// `have op value`.
fn compare(have: &Field, op: Op, value: &Value) -> bool {
    let order = match (have, value) {
        (Field::Text(have), Value::Pattern(pattern)) => {
            let matched = glob(pattern, &have.chars().collect::<Vec<_>>());
            return if op == Op::Eq { matched } else { !matched };
        }
        (Field::Text(have), Value::Text(value)) => Some(have.as_str().cmp(value.as_str())),
        (Field::Int(have), Value::Int(value)) => Some(have.cmp(value)),
        (Field::Int(have), Value::Float(value)) => (*have as f64).partial_cmp(value),
        (Field::Float(have), Value::Int(value)) => have.partial_cmp(&(*value as f64)),
        (Field::Float(have), Value::Float(value)) => have.partial_cmp(value),
        (Field::Bool(have), Value::Bool(value)) => Some(have.cmp(value)),
        _ => return false,
    };
    // Unordered (NaN): only != holds.
    let Some(order) = order else { return op == Op::Ne };
    match op {
        Op::Eq => order == Ordering::Equal,
        Op::Ne => order != Ordering::Equal,
        Op::Lt => order == Ordering::Less,
        Op::Le => order != Ordering::Greater,
        Op::Gt => order == Ordering::Greater,
        Op::Ge => order != Ordering::Less,
    }
}

/// Whether `text` matches `pattern` whole. Each `*` remembers where it
/// was; on a mismatch the last one takes one more character - linear
/// enough, and no recursion for a hostile pattern to exhaust.
fn glob(pattern: &[Piece], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(Piece::Any) => {
                star = Some((p, t));
                p += 1;
            }
            Some(Piece::One) => {
                p += 1;
                t += 1;
            }
            Some(Piece::Char(c)) if *c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((sp, st)) => {
                    p = sp + 1;
                    t = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|piece| *piece == Piece::Any)
}

/// The keys an index of `kind` holds for the files `op value` may
/// match, from and to, both included; None if such an index cannot
/// say (a value of another type). Wide rather than exact: every file
/// found is checked against the whole query after.
fn bounds(kind: u32, op: Op, value: &Value) -> Option<(Option<Vec<u8>>, Option<Vec<u8>>)> {
    use attribute_type::*;
    // The key of the lowest value at or above (`up`) or the highest at
    // or below the one given; None for no bound (all on that side).
    let key = |up: bool| -> Option<Option<Vec<u8>>> {
        Some(match (kind, value) {
            (STRING, Value::Text(text)) => Some(text.as_bytes()[..text.len().min(INDEX_KEY_MAX)].to_vec()),
            (INT32 | INT64 | TIME, Value::Int(n)) => int_key(kind, *n),
            (INT32 | INT64 | TIME, Value::Float(f)) if f.is_nan() => None,
            (INT32 | INT64 | TIME, Value::Float(f)) => int_key(kind, if up { floor(*f) } else { ceil(*f) }),
            (DOUBLE, Value::Int(n)) if n.unsigned_abs() <= 1 << 53 => Some(double_key(*n as f64).to_vec()),
            (DOUBLE, Value::Int(_)) => None, // rounded as a double: no bound
            (DOUBLE, Value::Float(f)) if f.is_nan() => None,
            (DOUBLE, Value::Float(f)) => Some(double_key(*f).to_vec()),
            (BOOL, Value::Bool(b)) => Some(alloc::vec![u8::from(*b)]),
            _ => return None,
        })
    };
    match (op, value) {
        (_, Value::Pattern(pattern)) => {
            if kind != STRING {
                return None;
            }
            // Every text that matches starts with what comes before the
            // first wildcard; no text holds the byte 0xFF.
            let prefix: String = pattern.iter().map_while(|p| if let Piece::Char(c) = p { Some(*c) } else { None }).collect();
            if op == Op::Ne || prefix.is_empty() {
                return Some((None, None));
            }
            let from = prefix.as_bytes()[..prefix.len().min(INDEX_KEY_MAX)].to_vec();
            let mut to = from.clone();
            to.push(0xFF);
            Some((Some(from), Some(to)))
        }
        (Op::Eq, _) => Some((key(true)?, key(false)?)),
        (Op::Ne, _) => key(true).map(|_| (None, None)),
        (Op::Lt | Op::Le, _) => Some((None, key(false)?)),
        (Op::Gt | Op::Ge, _) => Some((key(true)?, None)),
    }
}

/// The key of a whole number in an index of `kind` (INT32, INT64 or
/// TIME), held to what the type holds.
fn int_key(kind: u32, n: i64) -> Option<Vec<u8>> {
    if kind == attribute_type::INT32 {
        let n = n.clamp(i32::MIN.into(), i32::MAX.into()) as i32;
        return index_key(kind, &n.to_le_bytes());
    }
    index_key(kind, &n.to_le_bytes())
}

/// The whole number at or below `f` - and at or above, `ceil` - held to
/// an i64 (`as` saturates, and cuts toward zero). `core` has no
/// `f64::floor`.
fn floor(f: f64) -> i64 {
    let cut = f as i64;
    if (cut as f64) > f { cut.saturating_sub(1) } else { cut }
}

fn ceil(f: f64) -> i64 {
    let cut = f as i64;
    if (cut as f64) < f { cut.saturating_add(1) } else { cut }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn text(s: &str) -> Value {
        Value::Text(s.into())
    }

    fn term(name: &str, op: Op, value: Value) -> Query {
        Query::Term { name: name.into(), op, value }
    }

    #[test]
    fn a_query_parses_with_and_before_or() {
        let q = Query::parse(r#"MAIL:from == "alice" && rating > 3 || draft == true"#).unwrap();
        let want = Query::Or(
            Box::new(Query::And(Box::new(term("MAIL:from", Op::Eq, text("alice"))), Box::new(term("rating", Op::Gt, Value::Int(3))))),
            Box::new(term("draft", Op::Eq, Value::Bool(true))),
        );
        assert_eq!(q, want);
        let q = Query::parse("!(a<=-2.5)").unwrap();
        assert_eq!(q, Query::Not(Box::new(term("a", Op::Le, Value::Float(-2.5)))));
    }

    #[test]
    fn text_with_wildcards_is_a_pattern_unless_they_are_escaped() {
        assert_eq!(Query::parse(r#"t == "a*b?""#).unwrap(), term("t", Op::Eq, Value::Pattern(vec![Piece::Char('a'), Piece::Any, Piece::Char('b'), Piece::One])));
        assert_eq!(Query::parse(r#"t == "a\*\"\\""#).unwrap(), term("t", Op::Eq, text("a*\"\\")));
    }

    #[test]
    fn what_is_not_a_query_says_why() {
        for (bad, why) in [
            ("", "empty"),
            ("a ==", "ends after a"),
            ("a == b", "not a number"),
            ("a 3", "after a"),
            ("(a == 1", "no \")\""),
            ("a == 1)", "no \"(\""),
            ("a == 1 b == 2", "where && or ||"),
            (r#"a == "x"#, "no closing"),
            (r#"a < "x*""#, "pattern"),
            ("a = 1", "\"==\""),
            ("a == inf", "not a number"),
        ] {
            let error = Query::parse(bad).unwrap_err();
            assert!(error.contains(why), "{bad:?}: {error}");
        }
        let deep = format!("{}a == 1{}", "(".repeat(40), ")".repeat(40));
        assert!(Query::parse(&deep).unwrap_err().contains("nested"));
        assert!(Query::parse(&"!".repeat(10_000)).unwrap_err().contains("nested"));
    }

    fn fields(name: &str) -> Option<Field> {
        match name {
            "from" => Some(Field::Text("alice".into())),
            "rating" => Some(Field::Int(4)),
            "score" => Some(Field::Float(2.5)),
            "nan" => Some(Field::Float(f64::NAN)),
            "seen" => Some(Field::Bool(true)),
            _ => None,
        }
    }

    fn holds(query: &str) -> bool {
        Query::parse(query).unwrap().matches(&mut fields)
    }

    #[test]
    fn terms_compare_as_their_types_do() {
        assert!(holds(r#"from == "alice" && rating > 3 && rating <= 4"#));
        assert!(holds("rating == 4.0 && score > 2 && score < 2.6 && seen == true"));
        assert!(holds(r#"from == "al*" && from == "?lic?" && from != "b*" && from < "bob""#));
        assert!(!holds(r#"from == "a?""#));
        // Missing, or another type: the term fails, != too; ! holds.
        assert!(!holds("missing == 1") && !holds("missing != 1") && holds("!(missing == 1)"));
        assert!(!holds(r#"rating == "4""#) && !holds(r#"rating != "4""#));
        assert!(!holds("nan == 1") && !holds("nan < 1") && holds("nan != 1"));
    }

    #[test]
    fn a_pattern_matches_without_running_away() {
        let pieces = |s: &str| -> Vec<Piece> { s.chars().map(|c| match c { '*' => Piece::Any, '?' => Piece::One, c => Piece::Char(c) }).collect() };
        let chars = |s: &str| -> Vec<char> { s.chars().collect() };
        assert!(glob(&pieces("*"), &chars("")));
        assert!(glob(&pieces("a*c"), &chars("abbbc")));
        assert!(!glob(&pieces("a*c"), &chars("abbbd")));
        assert!(glob(&pieces("*a*a*a*b"), &chars(&("a".repeat(5000) + "b"))));
        assert!(!glob(&pieces("*a*a*a*b"), &chars(&"a".repeat(5000))));
    }

    fn kinds(name: &str) -> Option<u32> {
        match name {
            "from" => Some(attribute_type::STRING),
            "rating" => Some(attribute_type::INT32),
            "score" => Some(attribute_type::DOUBLE),
            _ => None,
        }
    }

    #[test]
    fn a_plan_needs_an_indexed_term_every_match_has() {
        let plan = |q: &str| Query::parse(q).unwrap().plan(&kinds);
        assert!(plan("other == 1").is_none());
        assert!(plan("rating > 1 || other == 1").is_none());
        assert!(plan("!(rating > 1)").is_none());
        assert!(plan(r#"name == "x""#).is_none());
        assert!(plan(r#"rating == "x""#).is_none(), "text against a number index");
        assert!(matches!(plan("rating > 1 && other == 1"), Some(Plan::Range { .. })));
        assert!(matches!(plan("rating > 1 || score < 2"), Some(Plan::Either(..))));
        assert!(matches!(plan(r#"rating > 1 && from == "a""#), Some(Plan::Both(..))));
        let Some(Plan::Range { from, to, .. }) = plan(r#"from == "ab*""#) else { panic!() };
        assert_eq!((from.unwrap(), to.unwrap()), (b"ab".to_vec(), b"ab\xff".to_vec()));
        let Some(Plan::Range { from, to, .. }) = plan("rating == 2.5") else { panic!() };
        assert_eq!((from, to), (index_key(attribute_type::INT32, &2i32.to_le_bytes()), index_key(attribute_type::INT32, &3i32.to_le_bytes())));
        let Some(Plan::Range { from, to, .. }) = plan("rating < 99999999999") else { panic!() };
        assert_eq!((from, to), (None, index_key(attribute_type::INT32, &i32::MAX.to_le_bytes())));
    }

    #[test]
    fn keys_order_as_their_values() {
        use crate::format::index_key;
        use attribute_type::*;
        let ints = [i64::MIN, -5, -1, 0, 1, 7, i64::MAX];
        let keys: Vec<_> = ints.iter().map(|n| index_key(INT64, &n.to_le_bytes()).unwrap()).collect();
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        let ints = [i32::MIN, -5, 0, 9, i32::MAX];
        let keys: Vec<_> = ints.iter().map(|n| index_key(INT32, &n.to_le_bytes()).unwrap()).collect();
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        let doubles = [f64::NEG_INFINITY, -1e300, -2.5, -0.0, 0.0, 1e-300, 3.0, f64::INFINITY];
        let keys: Vec<_> = doubles.iter().map(|f| index_key(DOUBLE, &f.to_le_bytes()).unwrap()).collect();
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        assert!(index_key(RAW, b"x").is_none());
        assert_eq!(index_key(STRING, &[b'x'; 300]).unwrap().len(), INDEX_KEY_MAX);
    }

    #[test]
    fn each_token_out_of_place_is_named() {
        for (bad, why) in [
            (r#"a == "\x""#, "in text"),
            ("== 1", "a comparison where an attribute's name goes"),
            (r#""t" == 1"#, "text where"),
            ("&& a == 1", "&& where"),
            ("|| a == 1", "|| where"),
            (") a == 1", ") where"),
            ("!", "it ends where an attribute's name goes"),
            ("a", "it ends after a"),
            ("a == !", "! after a"),
            ("a == (", "( after a"),
        ] {
            let error = Query::parse(bad).unwrap_err();
            assert!(error.contains(why), "{bad:?}: {error}");
        }
        assert!(Query::parse("a == false").is_ok());
    }

    #[test]
    fn an_attribute_is_a_field_of_its_type() {
        use crate::format::Attribute;
        use attribute_type::*;
        let field = |kind, value: &[u8]| Field::of(&Attribute { name: "a".into(), kind, value: value.to_vec() });
        assert_eq!(field(STRING, b"hi"), Some(Field::Text("hi".into())));
        assert_eq!(field(STRING, b"\xff"), None);
        assert_eq!(field(INT32, &(-3i32).to_le_bytes()), Some(Field::Int(-3)));
        assert_eq!(field(INT64, &7i64.to_le_bytes()), Some(Field::Int(7)));
        assert_eq!(field(TIME, &9i64.to_le_bytes()), Some(Field::Int(9)));
        assert_eq!(field(DOUBLE, &2.5f64.to_le_bytes()), Some(Field::Float(2.5)));
        assert_eq!(field(BOOL, &[1]), Some(Field::Bool(true)));
        assert_eq!(field(BOOL, &[1, 0]), None);
        assert_eq!(field(INT32, &[1]), None);
        assert_eq!(field(RAW, b"x"), None);
    }

    #[test]
    fn doubles_and_booleans_are_planned_too() {
        let kinds = |name: &str| match name {
            "score" => Some(attribute_type::DOUBLE),
            "seen" => Some(attribute_type::BOOL),
            "rating" => Some(attribute_type::INT32),
            _ => None,
        };
        let plan = |q: &str| Query::parse(q).unwrap().plan(&kinds);
        let Some(Plan::Range { from, to, .. }) = plan("score == 2") else { panic!() };
        assert_eq!((from.clone(), to), (Some(double_key(2.0).to_vec()), from));
        let Some(Plan::Range { from, to, .. }) = plan("score <= 1.5") else { panic!() };
        assert_eq!((from, to), (None, Some(double_key(1.5).to_vec())));
        // Too big to be a double exactly: no bound on that side.
        let Some(Plan::Range { from, to, .. }) = plan("score >= 9007199254740993") else { panic!() };
        assert_eq!((from, to), (None, None));
        let Some(Plan::Range { from, to, .. }) = plan("seen == true") else { panic!() };
        assert_eq!((from, to), (Some(alloc::vec![1]), Some(alloc::vec![1])));
        assert!(plan("seen == 1").is_none(), "a number against a boolean index");
        assert!(plan(r#"rating == "a*""#).is_none(), "a pattern against a number index");
        assert!(plan("other == 1 && another == 2").is_none());
    }
}
