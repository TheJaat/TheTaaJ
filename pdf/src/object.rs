//! PDF's objects (ISO 32000-1, 7.3) and the lexer that reads them, from
//! a file or a content stream.
//!
//! Untrusted: every read is bounds-checked; nesting is bounded by the
//! caller's depth; a number too large is a real, never an overflow; a
//! token that is not one is skipped by the caller, not a panic.

use alloc::rc::Rc;
use alloc::vec::Vec;

use crate::{Error, Result};

#[derive(Clone, Debug, PartialEq)]
pub enum Object {
    Null,
    Bool(bool),
    Int(i64),
    Real(f32),
    Name(Rc<[u8]>),
    Str(Rc<[u8]>),
    Array(Rc<Vec<Object>>),
    Dict(Rc<Dict>),
    Stream(Rc<Stream>),
    Ref(u32, u16),
}

/// A dictionary: its keys (names, without the slash) in file order. A
/// key given twice: the first wins, as most readers do.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Dict(pub Vec<(Rc<[u8]>, Object)>);

impl Dict {
    pub fn get(&self, key: &[u8]) -> Option<&Object> {
        self.0.iter().find(|(k, _)| &k[..] == key).map(|(_, v)| v)
    }
}

/// A stream: its dictionary, and where its bytes lie in the file (as
/// found: `Length` checked against `endstream`).
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub dict: Dict,
    pub start: usize,
    pub end: usize,
}

impl Object {
    pub fn as_int(&self) -> Option<i64> {
        match *self {
            Object::Int(i) => Some(i),
            Object::Real(r) if r.is_finite() && crate::math::abs(r) < 9.0e15 => Some(r as i64),
            _ => None,
        }
    }

    /// A number as f32: an integer or a real, finite.
    pub fn as_f32(&self) -> Option<f32> {
        match *self {
            Object::Int(i) => Some(i as f32),
            Object::Real(r) if r.is_finite() => Some(r),
            _ => None,
        }
    }

    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            Object::Name(n) => Some(n),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&[u8]> {
        match self {
            Object::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Object]> {
        match self {
            Object::Array(a) => Some(a),
            _ => None,
        }
    }

    /// A dictionary, or a stream's dictionary.
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Object::Dict(d) => Some(d),
            Object::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }

    pub fn is_name(&self, name: &[u8]) -> bool {
        self.as_name() == Some(name)
    }
}

/// One token of the syntax.
#[derive(Clone, Debug, PartialEq)]
pub enum Token<'a> {
    Int(i64),
    Real(f32),
    Name(Rc<[u8]>),
    Str(Rc<[u8]>),
    ArrayOpen,
    ArrayClose,
    DictOpen,
    DictClose,
    /// `{` and `}` (PostScript calculator functions): passed over.
    Brace,
    /// Anything else: `obj`, `R`, `true`, an operator.
    Keyword(&'a [u8]),
}

pub fn is_white(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

pub fn is_delimiter(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn is_regular(b: u8) -> bool {
    !is_white(b) && !is_delimiter(b)
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The most bytes a string or a name may have (a font's whole program
/// is a stream, never a string).
const STRING_MAX: usize = 1 << 20;

/// Reads tokens and objects from `data`, from `pos`.
#[derive(Clone)]
pub struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
    /// Items put in arrays and dictionaries since `object` began (or the
    /// caller set it to 0 - content.rs, at each operator): at most
    /// ITEMS_MAX, so that nesting cannot hold a whole stream's worth of
    /// objects (a byte each in the file, 24 in memory).
    pub items: usize,
}

/// The most items `Lexer::items` counts to: 24 MiB of objects.
pub const ITEMS_MAX: usize = 1 << 20;

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Lexer<'a> {
        Lexer { data, pos: pos.min(data.len()), items: 0 }
    }

    pub fn at_end(&mut self) -> bool {
        self.skip_white();
        self.pos >= self.data.len()
    }

    /// Past white space and comments.
    pub fn skip_white(&mut self) {
        while let Some(&b) = self.data.get(self.pos) {
            if is_white(b) {
                self.pos += 1;
            } else if b == b'%' {
                while let Some(&c) = self.data.get(self.pos) {
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    /// The next token; None at the end. A lone `)` or `>` is a keyword of
    /// its own (the caller passes over it).
    pub fn token(&mut self) -> Option<Token<'a>> {
        self.skip_white();
        let start = self.pos;
        let b = *self.data.get(start)?;
        self.pos += 1;
        Some(match b {
            b'[' => Token::ArrayOpen,
            b']' => Token::ArrayClose,
            b'{' | b'}' => Token::Brace,
            b'<' if self.data.get(self.pos) == Some(&b'<') => {
                self.pos += 1;
                Token::DictOpen
            }
            b'>' if self.data.get(self.pos) == Some(&b'>') => {
                self.pos += 1;
                Token::DictClose
            }
            b'<' => Token::Str(self.hex_string().into()),
            b'(' => Token::Str(self.literal_string().into()),
            b'/' => Token::Name(self.name().into()),
            b'+' | b'-' | b'.' | b'0'..=b'9' => {
                self.pos = start;
                self.number()
            }
            _ => {
                while self.data.get(self.pos).is_some_and(|&c| is_regular(c)) {
                    self.pos += 1;
                }
                Token::Keyword(&self.data[start..self.pos])
            }
        })
    }

    fn hex_string(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut high: Option<u8> = None;
        while let Some(&b) = self.data.get(self.pos) {
            self.pos += 1;
            if b == b'>' {
                break;
            }
            if let Some(v) = hex(b) {
                match high.take() {
                    Some(h) => {
                        if out.len() < STRING_MAX {
                            out.push(h << 4 | v)
                        }
                    }
                    None => high = Some(v),
                }
            }
        }
        if let Some(h) = high {
            out.push(h << 4);
        }
        out
    }

    fn literal_string(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut depth = 1u32;
        while let Some(&b) = self.data.get(self.pos) {
            self.pos += 1;
            let byte = match b {
                b'(' => {
                    depth += 1;
                    b
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    b
                }
                b'\\' => {
                    let Some(&e) = self.data.get(self.pos) else { break };
                    self.pos += 1;
                    match e {
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        b'b' => 8,
                        b'f' => 12,
                        b'0'..=b'7' => {
                            let mut v = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.data.get(self.pos) {
                                    Some(&d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            v as u8
                        }
                        // A line's end after a backslash: no character.
                        b'\r' => {
                            if self.data.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                            continue;
                        }
                        b'\n' => continue,
                        other => other,
                    }
                }
                // A line's end in a string is a \n, whatever it was.
                b'\r' => {
                    if self.data.get(self.pos) == Some(&b'\n') {
                        self.pos += 1;
                    }
                    b'\n'
                }
                other => other,
            };
            if out.len() < STRING_MAX {
                out.push(byte);
            }
        }
        out
    }

    fn name(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(&b) = self.data.get(self.pos) {
            if !is_regular(b) {
                break;
            }
            self.pos += 1;
            let byte = if b == b'#' {
                match (self.data.get(self.pos).and_then(|&c| hex(c)), self.data.get(self.pos + 1).and_then(|&c| hex(c))) {
                    (Some(h), Some(l)) => {
                        self.pos += 2;
                        h << 4 | l
                    }
                    _ => b,
                }
            } else {
                b
            };
            if out.len() < STRING_MAX {
                out.push(byte);
            }
        }
        out
    }

    fn number(&mut self) -> Token<'a> {
        let start = self.pos;
        let mut negative = false;
        match self.data.get(self.pos) {
            Some(b'-') => {
                negative = true;
                self.pos += 1;
            }
            Some(b'+') => self.pos += 1,
            _ => {}
        }
        // Several signs ("--5", as some writers make): the first counts.
        while matches!(self.data.get(self.pos), Some(b'-' | b'+')) {
            self.pos += 1;
        }
        let mut int: i64 = 0;
        let mut whole = 0f64;
        let mut digits = 0u32;
        let mut overflow = false;
        while let Some(&d @ b'0'..=b'9') = self.data.get(self.pos) {
            self.pos += 1;
            digits += 1;
            match int.checked_mul(10).and_then(|v| v.checked_add(i64::from(d - b'0'))) {
                Some(v) => int = v,
                None => overflow = true,
            }
            whole = whole * 10.0 + f64::from(d - b'0');
        }
        let mut real = false;
        let mut fraction = 0f64;
        if self.data.get(self.pos) == Some(&b'.') {
            real = true;
            self.pos += 1;
            let mut scale = 0.1f64;
            while let Some(&d @ b'0'..=b'9') = self.data.get(self.pos) {
                self.pos += 1;
                digits += 1;
                fraction += f64::from(d - b'0') * scale;
                scale *= 0.1;
            }
        }
        // Whatever regular characters follow belong to the token (an
        // exponent PDF does not have; "12abc"): passed over.
        while self.data.get(self.pos).is_some_and(|&c| is_regular(c) && c != b'.') {
            self.pos += 1;
        }
        if digits == 0 {
            // "-", ".", "+": a keyword, no number.
            return Token::Keyword(&self.data[start..self.pos.max(start + 1).min(self.data.len())]);
        }
        if real || overflow {
            let mut v = whole + fraction;
            if negative {
                v = -v;
            }
            let v = v as f32;
            Token::Real(if v.is_finite() { v } else { 0.0 })
        } else {
            Token::Int(if negative { -int } else { int })
        }
    }

    /// One object, whole - an indirect reference (`N G R`) made one; a
    /// stream is not made here (`document` does: its length may be an
    /// object of its own). None at the end or at a keyword that is no
    /// object (the keyword is then the next thing at `pos`... passed: the
    /// caller sees `Err`).
    fn item(&mut self) -> Result<()> {
        self.items += 1;
        if self.items > ITEMS_MAX {
            return Err(Error::TooBig("items in arrays and dictionaries"));
        }
        Ok(())
    }

    pub fn object(&mut self, depth: u32) -> Result<Object> {
        let token = self.token().ok_or(Error::Broken("the file ends inside an object"))?;
        self.items = 0;
        self.object_from(token, depth)
    }

    pub fn object_from(&mut self, token: Token<'a>, depth: u32) -> Result<Object> {
        Ok(match token {
            Token::Int(i) => {
                // A reference? "N G R", G a small non-negative integer.
                let save = self.pos;
                if (0..=i64::from(u32::MAX)).contains(&i) {
                    if let Some(Token::Int(g)) = self.token() {
                        if (0..=65535).contains(&g) && self.token() == Some(Token::Keyword(b"R")) {
                            return Ok(Object::Ref(i as u32, g as u16));
                        }
                    }
                }
                self.pos = save;
                Object::Int(i)
            }
            Token::Real(r) => Object::Real(r),
            Token::Name(n) => Object::Name(n),
            Token::Str(s) => Object::Str(s),
            Token::ArrayOpen => {
                if depth == 0 {
                    return Err(Error::TooBig("arrays and dictionaries nested"));
                }
                let mut items = Vec::new();
                loop {
                    let before = self.pos;
                    match self.token() {
                        None => break,
                        Some(Token::ArrayClose) => break,
                        // Unclosed: the keyword given back.
                        Some(Token::Keyword(b"endobj" | b"stream" | b"endstream")) => {
                            self.pos = before;
                            break;
                        }
                        Some(Token::DictClose | Token::Brace) => continue,
                        Some(Token::Keyword(k)) if !matches!(k, b"true" | b"false" | b"null") => continue,
                        Some(t) => {
                            self.item()?;
                            items.push(self.object_from(t, depth - 1)?)
                        }
                    }
                }
                Object::Array(Rc::new(items))
            }
            Token::DictOpen => {
                if depth == 0 {
                    return Err(Error::TooBig("arrays and dictionaries nested"));
                }
                let mut dict = Dict::default();
                loop {
                    let before = self.pos;
                    let key = match self.token() {
                        None | Some(Token::DictClose) => break,
                        // Unclosed: the keyword given back.
                        Some(Token::Keyword(b"endobj" | b"stream" | b"endstream")) => {
                            self.pos = before;
                            break;
                        }
                        Some(Token::Name(n)) => n,
                        Some(_) => continue,
                    };
                    let value = match self.token() {
                        None => break,
                        Some(Token::DictClose) => {
                            dict.0.push((key, Object::Null));
                            break;
                        }
                        Some(t) => self.object_from(t, depth - 1)?,
                    };
                    // A key given twice: `get` finds the first, as before
                    // (no search here - that was quadratic).
                    self.item()?;
                    dict.0.push((key, value));
                }
                Object::Dict(Rc::new(dict))
            }
            Token::Keyword(b"true") => Object::Bool(true),
            Token::Keyword(b"false") => Object::Bool(false),
            Token::Keyword(b"null") => Object::Null,
            Token::ArrayClose | Token::DictClose | Token::Brace | Token::Keyword(_) => Object::Null,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &[u8]) -> Object {
        Lexer::new(text, 0).object(64).unwrap()
    }

    #[test]
    fn numbers_names_strings() {
        assert_eq!(one(b"42"), Object::Int(42));
        assert_eq!(one(b"-3.5"), Object::Real(-3.5));
        assert_eq!(one(b".5"), Object::Real(0.5));
        assert_eq!(one(b"99999999999999999999999"), Object::Real(1e23));
        assert_eq!(one(b"/A#42c"), Object::Name(Rc::from(&b"ABc"[..])));
        assert_eq!(one(b"(a(b)c\\)\\101\\\nd)"), Object::Str(Rc::from(&b"a(b)c)Ad"[..])));
        assert_eq!(one(b"<48 65 6C6C 6F7>"), Object::Str(Rc::from(&b"Hello\x70"[..])));
        assert_eq!(one(b"12 0 R"), Object::Ref(12, 0));
        assert_eq!(one(b"12 0 obj"), Object::Int(12));
    }

    #[test]
    fn arrays_and_dictionaries() {
        let o = one(b"<< /Type /Page /Kids [1 0 R 2 0 R] /N null /B true /X << /Y 1 >> >>");
        let d = o.as_dict().unwrap();
        assert!(d.get(b"Type").unwrap().is_name(b"Page"));
        assert_eq!(d.get(b"Kids").unwrap().as_array().unwrap(), &[Object::Ref(1, 0), Object::Ref(2, 0)]);
        assert_eq!(d.get(b"B"), Some(&Object::Bool(true)));
        assert_eq!(d.get(b"X").unwrap().as_dict().unwrap().get(b"Y"), Some(&Object::Int(1)));
    }

    #[test]
    fn nesting_is_bounded_and_garbage_is_no_panic() {
        let deep = [b'['; 10_000];
        assert!(Lexer::new(&deep, 0).object(64).is_err());
        for text in [&b"<< /A"[..], b"[1 2", b"(abc", b"<abc", b"<<>>>>", b"-", b"--5", b"/", b"<< 1 2 >>"] {
            let _ = Lexer::new(text, 0).object(64);
        }
        assert_eq!(one(b"--5"), Object::Int(-5));
    }
}
