//! A PDF file's structure (ISO 32000-1, 7.5 and 7.7): where each object
//! is (the cross-reference - tables, streams, object streams, updates),
//! the objects themselves, and the pages.
//!
//! A file's own table is tried first; if it is missing, does not parse,
//! or leaves the catalog unreachable, the table is rebuilt by scanning
//! the file for `N G obj` - damaged files are common, and every reader
//! does the same. Cycles (a `/Prev` chain, an object stream holding
//! itself, a page tree with a loop, a `/Length` that is its own object)
//! are cut by what was visited, not only by depth.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::filter;
use crate::object::{is_white, Dict, Lexer, Object, Stream, Token};
use crate::{Budget, Error, Limits, Result};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Entry {
    Free,
    At(usize),
    /// In object stream `.0`, its `.1`th object.
    InStream(u32, u32),
}

/// A page: its dictionary, and what it inherits.
#[derive(Clone, Debug)]
pub struct Page {
    pub dict: Rc<Dict>,
    pub resources: Option<Object>,
    /// The visible box, in default user space (the crop box within the
    /// media box), as x0, y0, x1, y1 with x0 < x1, y0 < y1.
    pub bounds: [f32; 4],
    /// 0, 90, 180 or 270: turned clockwise when shown.
    pub rotate: u32,
}

impl Page {
    /// Its size as shown, in points (after `rotate`).
    pub fn size(&self) -> (f32, f32) {
        let (w, h) = (self.bounds[2] - self.bounds[0], self.bounds[3] - self.bounds[1]);
        if self.rotate % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }
}

/// A PDF file, read.
pub struct Document<'a> {
    pub data: &'a [u8],
    pub limits: Limits,
    pub budget: Budget,
    entries: Vec<Entry>,
    trailer: Dict,
    pages: Vec<Page>,
    /// Objects already read (bounded: emptied when full).
    cache: RefCell<BTreeMap<u32, Object>>,
    /// Object streams decoded, by number (bounded).
    streams: RefCell<BTreeMap<u32, Rc<(Vec<u8>, Vec<(u32, usize)>)>>>,
    /// How deep `resolve` is, across object streams and lengths.
    depth: core::cell::Cell<u32>,
    /// What `cache` and `streams` hold, in bytes (about).
    cache_bytes: core::cell::Cell<usize>,
    streams_bytes: core::cell::Cell<usize>,
    /// Streams (where their data is, and how long) that failed to decode.
    failed: RefCell<alloc::collections::BTreeSet<(usize, usize, u64)>>,
    /// The last search for `endstream`: from where, and where it is.
    endstream: core::cell::Cell<(usize, usize)>,
}

/// The objects kept read, by count and by bytes; the object streams kept
/// decoded, by count and by bytes (pdf-1's review: by count alone, 32
/// streams of 64 MiB each could be kept).
const CACHE_MAX: usize = 50_000;
/// The failed streams remembered, at most (emptied when full).
const FAILED_MAX: usize = 4096;
/// Bytes of the file read or searched a unit of work costs: the budget's
/// 10,000,000 then allow ~640 MB of lexing in one call, however the file
/// makes it read the same bytes again.
const SCAN_UNIT: usize = 64;
const CACHE_BYTES: usize = 32 << 20;
const STREAMS_MAX: usize = 32;
const STREAMS_BYTES: usize = 32 << 20;

/// About how many bytes `object` holds (a stream's data is the file's).
/// Walks it, in proportion to what parsing it cost.
fn weight(object: &Object) -> usize {
    const ONE: usize = core::mem::size_of::<Object>();
    match object {
        Object::Name(b) | Object::Str(b) => ONE + b.len(),
        Object::Array(a) => ONE + a.iter().map(weight).sum::<usize>(),
        Object::Dict(d) => ONE + d.0.iter().map(|(k, v)| k.len() + weight(v)).sum::<usize>(),
        Object::Stream(s) => ONE + s.dict.0.iter().map(|(k, v)| k.len() + weight(v)).sum::<usize>(),
        _ => ONE,
    }
}

fn find(data: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= data.len() {
        return None;
    }
    data[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// A rebuild's search for a trailer: how many it reads, and how far.
const TRAILERS_TRIED: usize = 64;
const TRAILER_WINDOW: usize = 64 << 10;

fn rfind(data: &[u8], needle: &[u8]) -> Option<usize> {
    data.windows(needle.len()).rposition(|w| w == needle)
}

impl<'a> Document<'a> {
    /// Reads `data`'s structure and its page tree.
    pub fn open(data: &'a [u8], limits: Limits) -> Result<Document<'a>> {
        // A header within the first KiB (some files have junk before it).
        let start = find(&data[..data.len().min(1024)], b"%PDF-", 0).ok_or(Error::Broken("not a PDF (no %PDF- header)"))?;
        let _ = start;
        let mut doc = Document {
            data,
            limits,
            budget: Budget::new(&limits),
            entries: Vec::new(),
            trailer: Dict::default(),
            pages: Vec::new(),
            cache: RefCell::new(BTreeMap::new()),
            streams: RefCell::new(BTreeMap::new()),
            depth: core::cell::Cell::new(0),
            cache_bytes: core::cell::Cell::new(0),
            streams_bytes: core::cell::Cell::new(0),
            endstream: core::cell::Cell::new((usize::MAX, 0)),
            failed: RefCell::new(Default::default()),
        };
        let read = doc.read_table();
        let usable = read.is_ok() && doc.catalog().is_ok_and(|c| c.get(b"Pages").is_some());
        if !usable {
            doc.entries.clear();
            doc.trailer = Dict::default();
            doc.cache.borrow_mut().clear();
            doc.streams.borrow_mut().clear();
            doc.cache_bytes.set(0);
            doc.streams_bytes.set(0);
            // The rebuild has its own budget: the table's reading may have
            // spent it, and damaged files are what the rebuild is for.
            doc.budget.refill(&limits);
            doc.rebuild()?;
        }
        if doc.trailer.get(b"Encrypt").is_some_and(|e| !matches!(e, Object::Null)) {
            return Err(Error::Encrypted);
        }
        doc.read_pages()?;
        doc.budget.refill(&doc.limits);
        Ok(doc)
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn page(&self, n: usize) -> Result<&Page> {
        self.pages.get(n).ok_or(Error::NoPage)
    }

    pub fn trailer(&self) -> &Dict {
        &self.trailer
    }

    fn catalog(&self) -> Result<Rc<Dict>> {
        let root = self.trailer.get(b"Root").ok_or(Error::Broken("no catalog"))?;
        match self.resolve(root)? {
            Object::Dict(d) => Ok(d),
            _ => Err(Error::Broken("the catalog is not a dictionary")),
        }
    }

    // ---- the cross-reference ----

    fn set(&mut self, number: u32, entry: Entry, overwrite: bool) -> Result<()> {
        let n = number as usize;
        if n >= self.limits.objects {
            return Err(Error::TooBig("objects"));
        }
        if n >= self.entries.len() {
            self.entries.resize(n + 1, Entry::Free);
        }
        if overwrite || self.entries[n] == Entry::Free {
            self.entries[n] = entry;
        }
        Ok(())
    }

    /// The file's own table: from `startxref`, then each `/Prev` - the
    /// newest section's entries winning.
    fn read_table(&mut self) -> Result<()> {
        let tail = self.data.len().saturating_sub(2048);
        let at = rfind(&self.data[tail..], b"startxref").ok_or(Error::Broken("no startxref"))? + tail;
        let mut lexer = Lexer::new(self.data, at + 9);
        let Some(Token::Int(mut offset)) = lexer.token() else { return Err(Error::Broken("startxref names no offset")) };
        let mut seen: Vec<i64> = Vec::new();
        let mut first = true;
        loop {
            if offset < 0 || offset as usize >= self.data.len() || seen.contains(&offset) || seen.len() >= 256 {
                break;
            }
            seen.push(offset);
            let trailer = self.read_section(offset as usize)?;
            if first {
                self.trailer = trailer.clone();
                first = false;
            } else {
                for (k, v) in &trailer.0 {
                    if self.trailer.get(k).is_none() && &k[..] != b"Prev" {
                        self.trailer.0.push((k.clone(), v.clone()));
                    }
                }
            }
            // A hybrid file's stream of the newer objects (7.5.8.4).
            if let Some(stm) = trailer.get(b"XRefStm").and_then(Object::as_int) {
                if stm >= 0 && (stm as usize) < self.data.len() && !seen.contains(&stm) {
                    seen.push(stm);
                    let _ = self.read_section(stm as usize);
                }
            }
            match trailer.get(b"Prev").and_then(Object::as_int) {
                Some(prev) => offset = prev,
                None => break,
            }
        }
        if self.trailer.get(b"Root").is_none() {
            return Err(Error::Broken("the trailer names no catalog"));
        }
        Ok(())
    }

    /// One section: an `xref` table and its trailer, or a cross-reference
    /// stream. Entries already set (by a newer section) are kept.
    fn read_section(&mut self, offset: usize) -> Result<Dict> {
        let mut lexer = Lexer::new(self.data, offset);
        match lexer.token() {
            Some(Token::Keyword(b"xref")) => {}
            Some(Token::Int(_)) => return self.read_xref_stream(offset),
            _ => return Err(Error::Broken("startxref points at no table")),
        }
        loop {
            let save = lexer.pos;
            match lexer.token() {
                Some(Token::Int(first)) => {
                    let Some(Token::Int(count)) = lexer.token() else { return Err(Error::Broken("a table's subsection has no count")) };
                    if first < 0 || count < 0 || first.checked_add(count).is_none_or(|end| end as u64 > self.limits.objects as u64) {
                        return Err(Error::TooBig("objects"));
                    }
                    for n in 0..count {
                        let (Some(Token::Int(at)), Some(Token::Int(_gen)), Some(Token::Keyword(kind))) = (lexer.token(), lexer.token(), lexer.token()) else {
                            return Err(Error::Broken("a table's entry does not parse"));
                        };
                        self.budget.spend(1)?;
                        let entry = match kind {
                            b"n" if at > 0 && (at as usize) < self.data.len() => Entry::At(at as usize),
                            _ => Entry::Free,
                        };
                        let number = (first + n) as u32;
                        // Only an entry no newer section set.
                        if entry != Entry::Free {
                            self.set(number, entry, false)?;
                        } else if (number as usize) < self.entries.len() {
                            // A free entry stays whatever a newer one said.
                        } else {
                            self.set(number, Entry::Free, false)?;
                        }
                    }
                }
                Some(Token::Keyword(b"trailer")) => {
                    let trailer = lexer.object(self.limits.depth)?;
                    return trailer.as_dict().cloned().ok_or(Error::Broken("the trailer is not a dictionary"));
                }
                _ => {
                    let _ = save;
                    return Err(Error::Broken("a table with no trailer"));
                }
            }
        }
    }

    fn read_xref_stream(&mut self, offset: usize) -> Result<Dict> {
        let object = self.parse_at(offset, None)?;
        let Object::Stream(stream) = object else { return Err(Error::Broken("startxref points at no stream")) };
        if !stream.dict.get(b"Type").is_some_and(|t| t.is_name(b"XRef")) {
            return Err(Error::Broken("startxref points at no cross-reference stream"));
        }
        let data = self.decode(&stream)?;
        let d = &stream.dict;
        let w: Vec<usize> = d.get(b"W").and_then(Object::as_array).ok_or(Error::Broken("a cross-reference stream with no W"))?.iter().map(|o| o.as_int().unwrap_or(0).clamp(0, 8) as usize).collect();
        if w.len() < 3 {
            return Err(Error::Broken("a cross-reference stream's W is short"));
        }
        let size = d.get(b"Size").and_then(Object::as_int).unwrap_or(0).max(0);
        let index: Vec<i64> = match d.get(b"Index").and_then(Object::as_array) {
            Some(a) => a.iter().filter_map(Object::as_int).collect(),
            None => alloc::vec![0, size],
        };
        let row = w[0] + w[1] + w[2];
        if row == 0 {
            return Err(Error::Broken("a cross-reference stream's rows are empty"));
        }
        let field = |bytes: &[u8]| bytes.iter().fold(0u64, |v, &b| v << 8 | u64::from(b));
        let mut at = 0;
        for pair in index.chunks(2) {
            let [first, count] = pair else { break };
            if *first < 0 || *count < 0 || first.checked_add(*count).is_none_or(|end| end as u64 > self.limits.objects as u64) {
                return Err(Error::TooBig("objects"));
            }
            for n in 0..*count {
                let Some(bytes) = data.get(at..at + row) else { break };
                at += row;
                self.budget.spend(1)?;
                let kind = if w[0] == 0 { 1 } else { field(&bytes[..w[0]]) };
                let a = field(&bytes[w[0]..w[0] + w[1]]);
                let b = field(&bytes[w[0] + w[1]..]);
                let entry = match kind {
                    1 if a > 0 && (a as usize) < self.data.len() => Entry::At(a as usize),
                    2 if a < self.limits.objects as u64 => Entry::InStream(a as u32, b.min(u64::from(u32::MAX)) as u32),
                    _ => Entry::Free,
                };
                let number = (first + n) as u32;
                if entry != Entry::Free {
                    self.set(number, entry, false)?;
                }
            }
        }
        Ok(stream.dict.clone())
    }

    /// The table rebuilt from the objects found in the file, the last of
    /// each number winning (an update's); the trailer from the last
    /// `trailer` or cross-reference stream naming a catalog - or, failing
    /// that, the catalog found among the objects.
    fn rebuild(&mut self) -> Result<()> {
        let data = self.data;
        let mut at = 0;
        let mut found = 0usize;
        let mut streams: Vec<u32> = Vec::new();
        while let Some(p) = find(data, b"obj", at) {
            at = p + 3;
            // "N G obj", with N at a line's start or after white space.
            if data.get(p + 3).is_some_and(|&b| !is_white(b) && !crate::object::is_delimiter(b)) {
                continue;
            }
            let mut q = p;
            let back = |q: &mut usize, digits: bool| -> Option<(usize, usize)> {
                while *q > 0 && is_white(data[*q - 1]) {
                    *q -= 1;
                }
                let end = *q;
                while *q > 0 && (data[*q - 1].is_ascii_digit()) {
                    *q -= 1;
                }
                (digits && end > *q && end - *q <= 10).then_some((*q, end))
            };
            let Some(_) = back(&mut q, true) else { continue };
            let Some((ns, ne)) = back(&mut q, true) else { continue };
            if ns > 0 && !is_white(data[ns - 1]) && !crate::object::is_delimiter(data[ns - 1]) {
                continue;
            }
            let Some(number) = core::str::from_utf8(&data[ns..ne]).ok().and_then(|s| s.parse::<u32>().ok()) else { continue };
            self.budget.spend(1)?;
            if self.set(number, Entry::At(ns), true).is_err() {
                continue;
            }
            found += 1;
            // What the object is: a catalog, a trailer's stand-in, an
            // object stream.
            if let Ok(object) = self.parse_at(ns, Some(number)) {
                if let Some(d) = object.as_dict() {
                    if d.get(b"Type").is_some_and(|t| t.is_name(b"ObjStm")) && matches!(object, Object::Stream(_)) {
                        streams.push(number);
                    }
                    if d.get(b"Type").is_some_and(|t| t.is_name(b"XRef")) && d.get(b"Root").is_some() {
                        self.trailer = d.clone();
                    }
                }
            }
        }
        if found == 0 {
            return Err(Error::Broken("no objects in the file"));
        }
        // The objects in object streams, where no object of the file has
        // their number.
        for stm in streams {
            if let Ok(parsed) = self.object_stream(stm) {
                for (i, &(number, _)) in parsed.1.iter().enumerate() {
                    let _ = self.set(number, Entry::InStream(stm, i as u32), false);
                }
            }
        }
        // The last `trailer` dictionary with a catalog wins: looked for
        // from the end, each read within a window (a trailer is small), at
        // most TRAILERS_TRIED of them.
        let mut end = data.len();
        for _ in 0..TRAILERS_TRIED {
            let Some(p) = rfind(&data[..end], b"trailer") else { break };
            end = p;
            let window = &data[..data.len().min(p + 7 + TRAILER_WINDOW)];
            self.budget.spend((TRAILER_WINDOW / SCAN_UNIT) as u64)?;
            if let Ok(Object::Dict(d)) = Lexer::new(window, p + 7).object(self.limits.depth) {
                if d.get(b"Root").is_some() {
                    self.trailer = (*d).clone();
                    break;
                }
            }
        }
        self.cache.borrow_mut().clear();
        self.cache_bytes.set(0);
        if self.catalog().is_ok_and(|c| c.get(b"Pages").is_some()) {
            return Ok(());
        }
        // No trailer: the catalog itself.
        for n in 0..self.entries.len() {
            if self.entries[n] == Entry::Free {
                continue;
            }
            self.budget.spend(1)?;
            if let Ok(Object::Dict(d)) = self.get(n as u32) {
                if d.get(b"Type").is_some_and(|t| t.is_name(b"Catalog")) && d.get(b"Pages").is_some() {
                    self.trailer = Dict(alloc::vec![(b"Root"[..].into(), Object::Ref(n as u32, 0))]);
                    return Ok(());
                }
            }
        }
        Err(Error::Broken("no catalog in the file"))
    }

    // ---- objects ----

    /// The object at `offset` ("N G obj ..."), checked to be `expect`
    /// if given.
    fn parse_at(&self, offset: usize, expect: Option<u32>) -> Result<Object> {
        let mut lexer = Lexer::new(self.data, offset);
        let (Some(Token::Int(n)), Some(Token::Int(_)), Some(Token::Keyword(b"obj"))) = (lexer.token(), lexer.token(), lexer.token()) else {
            return Err(Error::Broken("an object's header does not parse"));
        };
        if expect.is_some_and(|e| i64::from(e) != n) {
            return Err(Error::Broken("an object is not the one the table says"));
        }
        let object = lexer.object(self.limits.depth);
        // What was read, charged (pdf-1's review: an unclosed dictionary
        // runs to the file's end, and every object inside it found by a
        // rebuild would read it all again).
        self.budget.spend(((lexer.pos - offset) / SCAN_UNIT) as u64)?;
        let object = object?;
        let Object::Dict(dict) = object else { return Ok(object) };
        if lexer.token() != Some(Token::Keyword(b"stream")) {
            return Ok(Object::Dict(dict));
        }
        // The data starts after the keyword's line end (CRLF or LF; a
        // lone CR tolerated).
        let mut start = lexer.pos;
        match self.data.get(start) {
            Some(b'\r') if self.data.get(start + 1) == Some(&b'\n') => start += 2,
            Some(b'\r' | b'\n') => start += 1,
            _ => {}
        }
        let length = match dict.get(b"Length") {
            Some(Object::Ref(n, _)) => self.length_of(*n),
            Some(o) => o.as_int(),
            None => None,
        };
        let fits = |end: usize| {
            let mut l = Lexer::new(self.data, end);
            l.skip_white();
            self.data[l.pos.min(self.data.len())..].starts_with(b"endstream")
        };
        let end = match length {
            Some(length) if length >= 0 && start.checked_add(length as usize).is_some_and(|e| e <= self.data.len() && fits(e)) => start + length as usize,
            // The length is wrong (or indirect and broken): the data ends
            // before the next `endstream`.
            _ => {
                // The last search's answer holds for any start between
                // where it began and what it found: a rebuild asking for
                // object after object in one stream's data (or in a file
                // with none) searches each byte once, not once an object.
                let (from, found) = self.endstream.get();
                let e = if from <= start && start <= found {
                    found
                } else {
                    let e = find(self.data, b"endstream", start).unwrap_or(self.data.len());
                    self.budget.spend(((e - start) / SCAN_UNIT) as u64)?;
                    self.endstream.set((start, e));
                    e
                };
                let mut e2 = e;
                while e2 > start && matches!(self.data[e2 - 1], b'\r' | b'\n') {
                    e2 -= 1;
                }
                e2
            }
        };
        Ok(Object::Stream(Rc::new(Stream { dict: (*dict).clone(), start, end })))
    }

    /// An indirect `/Length`: an integer object, read without reading any
    /// stream (it cannot be one; this is what keeps a length that is its
    /// own stream from looping).
    fn length_of(&self, number: u32) -> Option<i64> {
        match self.entries.get(number as usize)? {
            Entry::At(at) => {
                let mut lexer = Lexer::new(self.data, *at);
                let (Some(Token::Int(_)), Some(Token::Int(_)), Some(Token::Keyword(b"obj")), Some(Token::Int(v))) = (lexer.token(), lexer.token(), lexer.token(), lexer.token()) else { return None };
                Some(v)
            }
            Entry::InStream(..) => match self.get(number).ok()? {
                Object::Int(v) => Some(v),
                _ => None,
            },
            Entry::Free => None,
        }
    }

    /// Object `number`: Null if it is not there.
    pub fn get(&self, number: u32) -> Result<Object> {
        if let Some(o) = self.cache.borrow().get(&number) {
            return Ok(o.clone());
        }
        let depth = self.depth.get();
        if depth > 16 {
            return Err(Error::Broken("objects that lead to each other"));
        }
        self.depth.set(depth + 1);
        let object = match self.entries.get(number as usize).copied().unwrap_or(Entry::Free) {
            Entry::Free => Ok(Object::Null),
            Entry::At(at) => self.parse_at(at, Some(number)),
            Entry::InStream(stm, index) => self.in_stream(stm, index, number),
        };
        self.depth.set(depth);
        let object = object?;
        let size = weight(&object);
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= CACHE_MAX || self.cache_bytes.get() + size > CACHE_BYTES {
            cache.clear();
            self.cache_bytes.set(0);
        }
        if size <= CACHE_BYTES / 4 {
            cache.insert(number, object.clone());
            self.cache_bytes.set(self.cache_bytes.get() + size);
        }
        Ok(object)
    }

    fn in_stream(&self, stm: u32, index: u32, number: u32) -> Result<Object> {
        if stm == number {
            return Err(Error::Broken("an object stream holding itself"));
        }
        let parsed = self.object_stream(stm)?;
        let (data, table) = &*parsed;
        let &(n, offset) = table.get(index as usize).ok_or(Error::Broken("an object past its stream's end"))?;
        let offset = if n == number {
            offset
        } else {
            // Some writers' indexes are off: look for it by number.
            self.budget.spend((table.len() / SCAN_UNIT) as u64)?;
            let Some(&(_, offset)) = table.iter().find(|(m, _)| *m == number) else { return Ok(Object::Null) };
            offset
        };
        // What is lexed charged, as `parse_at` does (pdf-1's review, round
        // 2: an object too big to be cached was read again for nothing).
        let mut lexer = Lexer::new(data, offset);
        let object = lexer.object(self.limits.depth);
        self.budget.spend((lexer.pos.saturating_sub(offset) / SCAN_UNIT) as u64)?;
        object
    }

    /// Object stream `stm`, decoded, with its table of (number, offset).
    fn object_stream(&self, stm: u32) -> Result<Rc<(Vec<u8>, Vec<(u32, usize)>)>> {
        if let Some(p) = self.streams.borrow().get(&stm) {
            return Ok(p.clone());
        }
        let Entry::At(at) = self.entries.get(stm as usize).copied().unwrap_or(Entry::Free) else {
            return Err(Error::Broken("an object stream that is not in the file"));
        };
        let Object::Stream(stream) = self.parse_at(at, Some(stm))? else { return Err(Error::Broken("an object stream that is no stream")) };
        let data = self.decode(&stream)?;
        let count = stream.dict.get(b"N").and_then(Object::as_int).unwrap_or(0).clamp(0, 1_000_000) as usize;
        let first = stream.dict.get(b"First").and_then(Object::as_int).unwrap_or(0).max(0) as usize;
        let mut lexer = Lexer::new(&data, 0);
        let mut table = Vec::new();
        for _ in 0..count {
            let (Some(Token::Int(n)), Some(Token::Int(o))) = (lexer.token(), lexer.token()) else { break };
            if n < 0 || o < 0 || n > i64::from(u32::MAX) {
                break;
            }
            self.budget.spend(1)?;
            table.push((n as u32, first.saturating_add(o as usize)));
        }
        let size = data.len() + table.len() * 16;
        let parsed = Rc::new((data, table));
        let mut streams = self.streams.borrow_mut();
        if streams.len() >= STREAMS_MAX || self.streams_bytes.get() + size > STREAMS_BYTES {
            streams.clear();
            self.streams_bytes.set(0);
        }
        // One bigger than the bound is decoded for each object asked of it
        // (each time charged to the budget), not kept.
        if size <= STREAMS_BYTES {
            streams.insert(stm, parsed.clone());
            self.streams_bytes.set(self.streams_bytes.get() + size);
        }
        Ok(parsed)
    }

    /// `object` with references followed (to a non-reference).
    pub fn resolve(&self, object: &Object) -> Result<Object> {
        let mut object = object.clone();
        for _ in 0..32 {
            match object {
                Object::Ref(n, _) => object = self.get(n)?,
                other => return Ok(other),
            }
        }
        Err(Error::Broken("references that lead to each other"))
    }

    /// A dictionary's entry, resolved; Null if missing or broken.
    pub fn get_in(&self, dict: &Dict, key: &[u8]) -> Object {
        dict.get(key).and_then(|o| self.resolve(o).ok()).unwrap_or(Object::Null)
    }

    /// A stream's raw bytes, as they lie in the file.
    pub fn raw(&self, stream: &Stream) -> &'a [u8] {
        self.data.get(stream.start..stream.end.min(self.data.len())).unwrap_or(&[])
    }

    /// The filters of `dict` (`Filter`, `DecodeParms`; or the inline
    /// image's `F`, `DP`), resolved, in order.
    pub fn filters(&self, dict: &Dict) -> Vec<(Rc<[u8]>, Option<Dict>)> {
        let filter = self.resolve(dict.get(b"Filter").or_else(|| dict.get(b"F")).unwrap_or(&Object::Null)).unwrap_or(Object::Null);
        let parms = self.resolve(dict.get(b"DecodeParms").or_else(|| dict.get(b"DP")).unwrap_or(&Object::Null)).unwrap_or(Object::Null);
        let names: Vec<Rc<[u8]>> = match &filter {
            Object::Name(n) => alloc::vec![n.clone()],
            Object::Array(a) => a.iter().filter_map(|o| self.resolve(o).ok()).filter_map(|o| o.as_name().map(Rc::from)).collect(),
            _ => Vec::new(),
        };
        let parms: Vec<Option<Dict>> = match &parms {
            Object::Dict(d) => alloc::vec![Some((**d).clone())],
            Object::Array(a) => a.iter().map(|o| self.resolve(o).ok().and_then(|o| o.as_dict().cloned())).collect(),
            _ => Vec::new(),
        };
        names.into_iter().take(8).enumerate().map(|(i, n)| (n, parms.get(i).cloned().flatten())).collect()
    }

    /// A stream decoded through all its filters. A picture's own filter
    /// (DCT, JPX...) is an error here: `decode_picture` stops before it.
    pub fn decode(&self, stream: &Stream) -> Result<Vec<u8>> {
        let (data, codec) = self.decode_picture(stream)?;
        match codec {
            None => Ok(data),
            Some(_) => Err(Error::Broken("a picture's filter on a stream that is no picture")),
        }
    }

    /// A stream decoded up to a picture's filter, if it has one: the
    /// bytes for it, and which it is.
    pub fn decode_picture(&self, stream: &Stream) -> Result<(Vec<u8>, Option<filter::PictureCodec>)> {
        self.decode_bytes(self.raw(stream), &stream.dict)
    }

    pub fn decode_bytes(&self, raw: &[u8], dict: &Dict) -> Result<(Vec<u8>, Option<filter::PictureCodec>)> {
        // A stream that failed before fails again at once: a page naming
        // one broken stream a thousand times decodes it once.
        // Only a stream in the file is known by where it is (an inline
        // picture's bytes are in memory that another may have later).
        let inside = self.data.as_ptr_range().contains(&raw.as_ptr());
        // Known by where it is, how long, and its filters' names.
        let names = self.filters(dict).iter().fold(0u64, |h, (name, _)| name.iter().fold(h ^ 0xff, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)));
        let which = (raw.as_ptr() as usize - if inside { self.data.as_ptr() as usize } else { 0 }, raw.len(), names);
        if inside && self.failed.borrow().contains(&which) {
            return Err(Error::Broken("a stream that does not decode"));
        }
        let mut data = raw.to_vec();
        self.budget.decoded(data.len())?;
        for (name, parms) in self.filters(dict) {
            if let Some(codec) = filter::picture_codec(&name) {
                return Ok((data, Some(codec)));
            }
            // No more than the budget has left; and a filter that fails is
            // charged what it could have made first (Flate makes at most
            // ~1032 bytes a byte, tried three ways) - a broken bomb asked
            // for again and again is not free.
            let max = self.limits.stream.min(usize::try_from(self.budget.decoded_left()).unwrap_or(usize::MAX));
            data = match filter::decode_one(&name, &data, parms.as_ref(), max) {
                Ok(out) => out,
                Err(e) => {
                    // Charged as work what it may have made before it
                    // failed (pdf-1's review, round 2: not to the decode
                    // budget, which one damaged stream then used up for
                    // the page): Flate and LZW up to ~1032 bytes a byte
                    // (tried three ways), the others about their input.
                    let expands = matches!(&*name, b"FlateDecode" | b"Fl" | b"LZWDecode" | b"LZW");
                    let could = if expands { data.len().saturating_mul(1032 * 3).min(max) } else { data.len() };
                    // Only a stream broken in itself, or too big for the
                    // bound on any one stream: not one too big only for
                    // what this call's budget had left (pdf-1's review,
                    // round 3), which a later call may draw.
                    let for_good = matches!(e, Error::Broken(_)) || (matches!(e, Error::TooBig(_)) && max == self.limits.stream);
                    if inside && for_good {
                        let mut failed = self.failed.borrow_mut();
                        if failed.len() >= FAILED_MAX {
                            failed.clear();
                        }
                        failed.insert(which);
                    }
                    self.budget.spend((could / 1024) as u64)?;
                    return Err(e);
                }
            };
            self.budget.decoded(data.len())?;
        }
        Ok((data, None))
    }

    // ---- pages ----

    fn read_pages(&mut self) -> Result<()> {
        let catalog = self.catalog()?;
        let root = catalog.get(b"Pages").cloned().ok_or(Error::Broken("the catalog has no page tree"))?;
        let mut pages = Vec::new();
        let mut seen: alloc::collections::BTreeSet<u32> = Default::default();
        let inherited = Inherited { resources: None, media: None, crop: None, rotate: 0 };
        self.walk(&root, &inherited, &mut pages, &mut seen, 0)?;
        if pages.is_empty() {
            return Err(Error::Broken("no pages"));
        }
        self.pages = pages;
        Ok(())
    }

    fn walk(&self, node: &Object, inherited: &Inherited, pages: &mut Vec<Page>, seen: &mut alloc::collections::BTreeSet<u32>, depth: u32) -> Result<()> {
        if depth > self.limits.depth {
            return Err(Error::TooBig("the page tree's depth"));
        }
        if let Object::Ref(n, _) = node {
            if !seen.insert(*n) {
                return Ok(()); // a loop: the page (or branch) once
            }
        }
        self.budget.spend(1)?;
        let Ok(Object::Dict(dict)) = self.resolve(node) else { return Ok(()) };
        let rect = |key: &[u8]| -> Option<[f32; 4]> {
            let a = self.resolve(dict.get(key)?).ok()?;
            let a = a.as_array()?;
            if a.len() < 4 {
                return None;
            }
            let v: Vec<f32> = a.iter().take(4).filter_map(|o| self.resolve(o).ok()?.as_f32()).collect();
            if v.len() < 4 {
                return None;
            }
            let r = [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])];
            (r[2] - r[0] >= 1.0 && r[3] - r[1] >= 1.0 && r.iter().all(|x| x.abs() < 1.0e6)).then_some(r)
        };
        let here = Inherited {
            resources: dict.get(b"Resources").cloned().or_else(|| inherited.resources.clone()),
            media: rect(b"MediaBox").or(inherited.media),
            crop: rect(b"CropBox").or(inherited.crop),
            rotate: dict.get(b"Rotate").and_then(|o| self.resolve(o).ok()?.as_int()).map(|r| (r.rem_euclid(360) / 90 * 90) as u32).unwrap_or(inherited.rotate),
        };
        let is_tree = dict.get(b"Kids").is_some() && !dict.get(b"Type").is_some_and(|t| t.is_name(b"Page"));
        if is_tree {
            let kids = self.resolve(dict.get(b"Kids").unwrap_or(&Object::Null))?;
            for kid in kids.as_array().unwrap_or(&[]) {
                self.walk(kid, &here, pages, seen, depth + 1)?;
            }
            return Ok(());
        }
        if pages.len() >= self.limits.pages {
            return Err(Error::TooBig("pages"));
        }
        // US Letter when no box is given.
        let media = here.media.unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let bounds = match here.crop {
            Some(c) => {
                let b = [c[0].max(media[0]), c[1].max(media[1]), c[2].min(media[2]), c[3].min(media[3])];
                if b[2] - b[0] >= 1.0 && b[3] - b[1] >= 1.0 {
                    b
                } else {
                    media
                }
            }
            None => media,
        };
        pages.push(Page { dict: dict.clone(), resources: here.resources, bounds, rotate: here.rotate });
        Ok(())
    }
}

struct Inherited {
    resources: Option<Object>,
    media: Option<[f32; 4]>,
    crop: Option<[f32; 4]>,
    rotate: u32,
}
