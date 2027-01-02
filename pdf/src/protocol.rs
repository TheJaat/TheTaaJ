//! What pdfview and pdfrender say to each other (pdf-1): fixed-size
//! messages, little-endian fields.
//!
//! pdfview -> pdfrender, on the renderer's standard input (it may only
//! receive there):
//! - HELLO, first, with two handles: a channel to answer on (SEND), the
//!   PDF's bytes (a sealed memory object, READ);
//! - FONTS, with up to `FACES` handles: the stand-in faces pdfview read
//!   from /fonts (sealed, READ), which ones in a mask - no answer;
//! - SIZE, RENDER (with a canvas pdfview made: READ and WRITE, exactly
//!   width x height x 4 bytes), TEXT (with a buffer of `TEXT_BYTES`).
//!
//! pdfrender -> pdfview, on the answer channel: one ANSWER per request
//! but FONTS, exactly `MESSAGE` bytes and no handle. **pdfview trusts
//! none of it**: `Answer::decode` refuses any other length, any handle,
//! another request's id, a status or a number out of range; the text's
//! records are checked one by one (`decode_text`). Anything refused
//! ends the renderer.

use alloc::vec::Vec;

use crate::content::TextChar;

pub const MESSAGE: usize = 64;
const MAGIC: [u8; 4] = *b"PDF1";

pub const HELLO: u32 = 1;
pub const FONTS: u32 = 2;
pub const SIZE: u32 = 3;
pub const RENDER: u32 = 4;
pub const TEXT: u32 = 5;
/// The escape test's (pdfview --probe): the renderer tries every way
/// out it knows and answers with what it found (`a` escapes, `b` tries).
pub const PROBE: u32 = 6;

/// The answer's status.
pub const OK: u32 = 0;
pub const BROKEN: u32 = 1;
pub const TOO_BIG: u32 = 2;
pub const TOO_MUCH_WORK: u32 = 3;
pub const ENCRYPTED: u32 = 4;
pub const NO_PAGE: u32 = 5;
pub const BAD_REQUEST: u32 = 6;

/// The most pages, a page's size in points (PDF's own bound, 14400 at
/// UserUnit 1), a canvas's side - what an answer may say.
pub const PAGES_MAX: u32 = 100_000;
pub const POINTS_MAX: f32 = 14_400.0;
pub const SIDE_MAX: u32 = 8192;
/// The text buffer pdfview hands: 20,000 characters.
pub const TEXT_BYTES: usize = 240_000;
pub const RECORD: usize = 12;

/// What the status says, in words pdfview shows (the renderer sends no
/// text of its own).
pub fn status_words(status: u32) -> &'static str {
    match status {
        OK => "done",
        BROKEN => "the file is damaged or not a PDF",
        TOO_BIG => "the file is too big to read",
        TOO_MUCH_WORK => "the page takes too long to draw",
        ENCRYPTED => "the file is encrypted",
        NO_PAGE => "no such page",
        _ => "the renderer did not understand",
    }
}

pub fn status_of(error: &crate::Error) -> u32 {
    match error {
        crate::Error::Broken(_) => BROKEN,
        crate::Error::TooBig(_) => TOO_BIG,
        crate::Error::TooMuchWork => TOO_MUCH_WORK,
        crate::Error::Encrypted => ENCRYPTED,
        crate::Error::NoPage => NO_PAGE,
    }
}

/// A request: `op`, its `id` (pdfview's count), and its numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    pub op: u32,
    pub id: u32,
    pub page: u32,
    pub width: u32,
    pub height: u32,
    /// HELLO: the PDF's size; FONTS: the faces' mask.
    pub size: u64,
}

impl Request {
    pub fn encode(&self) -> [u8; MESSAGE] {
        let mut out = [0u8; MESSAGE];
        out[..4].copy_from_slice(&MAGIC);
        out[4..8].copy_from_slice(&self.op.to_le_bytes());
        out[8..12].copy_from_slice(&self.id.to_le_bytes());
        out[12..16].copy_from_slice(&self.page.to_le_bytes());
        out[16..20].copy_from_slice(&self.width.to_le_bytes());
        out[20..24].copy_from_slice(&self.height.to_le_bytes());
        out[24..32].copy_from_slice(&self.size.to_le_bytes());
        out
    }

    /// The renderer's side: None for anything not a request.
    pub fn decode(bytes: &[u8]) -> Option<Request> {
        if bytes.len() != MESSAGE || bytes[..4] != MAGIC {
            return None;
        }
        let u = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let r = Request { op: u(4), id: u(8), page: u(12), width: u(16), height: u(20), size: u64::from_le_bytes(bytes[24..32].try_into().ok()?) };
        (HELLO..=PROBE).contains(&r.op).then_some(r)
    }
}

/// An answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Answer {
    pub op: u32,
    pub id: u32,
    pub status: u32,
    /// HELLO: pages; TEXT: records; PROBE: escapes.
    pub count: u32,
    /// SIZE: the page's size in points; PROBE: `a` the tries.
    pub a: f32,
    pub b: f32,
}

impl Answer {
    pub fn encode(&self) -> [u8; MESSAGE] {
        let mut out = [0u8; MESSAGE];
        out[..4].copy_from_slice(&MAGIC);
        out[4..8].copy_from_slice(&self.op.to_le_bytes());
        out[8..12].copy_from_slice(&self.id.to_le_bytes());
        out[12..16].copy_from_slice(&self.status.to_le_bytes());
        out[16..20].copy_from_slice(&self.count.to_le_bytes());
        out[20..24].copy_from_slice(&self.a.to_le_bytes());
        out[24..28].copy_from_slice(&self.b.to_le_bytes());
        out
    }

    /// pdfview's side: the answer to request (`op`, `id`), checked -
    /// `handles` is how many came with it (any is a refusal).
    pub fn decode(bytes: &[u8], handles: usize, op: u32, id: u32) -> Result<Answer, &'static str> {
        if bytes.len() != MESSAGE || handles != 0 {
            return Err("an answer of the wrong shape");
        }
        if bytes[..4] != MAGIC {
            return Err("an answer without the mark");
        }
        let u = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let f = |at: usize| f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let answer = Answer { op: u(4), id: u(8), status: u(12), count: u(16), a: f(20), b: f(24) };
        if answer.op != op || answer.id != id {
            return Err("an answer to another request");
        }
        if answer.status > BAD_REQUEST {
            return Err("an answer with an unknown status");
        }
        if answer.status == OK {
            let ok = match op {
                HELLO => (1..=PAGES_MAX).contains(&answer.count),
                SIZE => [answer.a, answer.b].iter().all(|v| v.is_finite() && (1.0..=POINTS_MAX).contains(v)),
                TEXT => answer.count as usize <= TEXT_BYTES / RECORD,
                _ => true,
            };
            if !ok {
                return Err("an answer with a number out of range");
            }
        }
        Ok(answer)
    }
}

/// Characters that must not reach the screen reader, the clipboard or
/// the search: controls (but line ends and tabs), and the bidirectional
/// overrides and isolates (a page could reorder what is read out).
pub fn is_unsafe(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t') || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{FEFF}')
}

/// Text as the renderer writes it: 12 bytes a character.
pub fn encode_text(text: &[TextChar], out: &mut [u8]) -> usize {
    let q = |v: f32| ((v.clamp(0.0, 1.0) * 65535.0) as u16).to_le_bytes();
    let mut n = 0;
    for (i, t) in text.iter().enumerate() {
        let at = i * RECORD;
        let Some(slot) = out.get_mut(at..at + RECORD) else { break };
        slot[..4].copy_from_slice(&(t.c as u32).to_le_bytes());
        slot[4..6].copy_from_slice(&q(t.x0));
        slot[6..8].copy_from_slice(&q(t.y0));
        slot[8..10].copy_from_slice(&q(t.x1));
        slot[10..12].copy_from_slice(&q(t.y1));
        n += 1;
    }
    n
}

/// pdfview's side: `count` records of `bytes` (the copy it made once),
/// each checked - a character that is no Unicode scalar value, or an
/// unsafe one, is left out; a box the wrong way round is made right.
pub fn decode_text(bytes: &[u8], count: u32) -> Vec<TextChar> {
    let mut out = Vec::new();
    for record in bytes.chunks_exact(RECORD).take(count as usize) {
        let u = u32::from_le_bytes([record[0], record[1], record[2], record[3]]);
        let Some(c) = char::from_u32(u).filter(|&c| !is_unsafe(c)) else { continue };
        let v = |at: usize| f32::from(u16::from_le_bytes([record[at], record[at + 1]])) / 65535.0;
        let (x0, y0, x1, y1) = (v(4), v(6), v(8), v(10));
        out.push(TextChar { c, x0: x0.min(x1), y0: y0.min(y1), x1: x0.max(x1), y1: y0.max(y1) });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_and_junk_is_refused() {
        let r = Request { op: RENDER, id: 7, page: 3, width: 800, height: 1000, size: 0 };
        assert_eq!(Request::decode(&r.encode()), Some(r));
        assert_eq!(Request::decode(&r.encode()[..63]), None);
        let mut bad = r.encode();
        bad[4] = 99;
        assert_eq!(Request::decode(&bad), None);
    }

    #[test]
    fn answers_are_checked() {
        let a = Answer { op: SIZE, id: 4, status: OK, count: 0, a: 612.0, b: 792.0 };
        assert_eq!(Answer::decode(&a.encode(), 0, SIZE, 4), Ok(a));
        assert!(Answer::decode(&a.encode(), 1, SIZE, 4).is_err(), "a handle");
        assert!(Answer::decode(&a.encode(), 0, SIZE, 5).is_err(), "another id");
        assert!(Answer::decode(&a.encode(), 0, RENDER, 4).is_err(), "another request");
        assert!(Answer::decode(&a.encode()[..60], 0, SIZE, 4).is_err());
        for (x, y) in [(f32::NAN, 1.0), (0.5, 10.0), (1e9, 10.0), (f32::INFINITY, 2.0)] {
            let bad = Answer { a: x, b: y, ..a };
            assert!(Answer::decode(&bad.encode(), 0, SIZE, 4).is_err(), "{x}");
        }
        let pages = Answer { op: HELLO, id: 1, status: OK, count: PAGES_MAX + 1, a: 0.0, b: 0.0 };
        assert!(Answer::decode(&pages.encode(), 0, HELLO, 1).is_err());
        let failed = Answer { status: BROKEN, count: 0, ..pages };
        assert!(Answer::decode(&failed.encode(), 0, HELLO, 1).is_ok(), "a failure need not give pages");
        let unknown = Answer { status: 77, ..failed };
        assert!(Answer::decode(&unknown.encode(), 0, HELLO, 1).is_err());
    }

    #[test]
    fn text_records_are_checked() {
        let text = [
            TextChar { c: 'A', x0: 0.1, y0: 0.2, x1: 0.3, y1: 0.4 },
            TextChar { c: '\u{202E}', x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 },
            TextChar { c: 'é', x0: 0.5, y0: 0.5, x1: 0.6, y1: 0.6 },
        ];
        let mut buf = alloc::vec![0u8; 100];
        assert_eq!(encode_text(&text, &mut buf), 3);
        let back = decode_text(&buf, 3);
        assert_eq!(back.iter().map(|t| t.c).collect::<alloc::string::String>(), "Aé", "the override left out");
        assert!((back[0].x1 - 0.3).abs() < 1e-4);
        // A surrogate, a box backwards, a count past the bytes.
        let mut raw = alloc::vec![0u8; 24];
        raw[..4].copy_from_slice(&0xD800u32.to_le_bytes());
        raw[12..16].copy_from_slice(&('x' as u32).to_le_bytes());
        raw[16..18].copy_from_slice(&60000u16.to_le_bytes());
        let back = decode_text(&raw, 1000);
        assert_eq!(back.len(), 1);
        assert!(back[0].x0 <= back[0].x1);
    }
}
