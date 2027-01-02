//! The PDF reader's parts on their own (pdf/, pdf-1), the first byte
//! choosing which: a CFF font program's outlines (0), a CMap (1), a
//! stream through each filter (2), and - pdfview's side, which must
//! trust nothing the renderer says - an answer and the text records it
//! writes (3).
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| { one(data) });

fn one(data: &[u8]) {
    let Some((&which, rest)) = data.split_first() else { return };
    match which % 4 {
        0 => {
            if let Some(cff) = pdf::cff::Cff::parse(rest) {
                for glyph in 0..cff.glyph_count().min(64) as u16 {
                    let _ = cff.outline(glyph, 5_000);
                }
            }
            // As the renderer reads it: outlines only, the charset read
            // when a seac asks for a glyph by name.
            if let Some(cff) = pdf::cff::Cff::parse_outlines(rest) {
                for glyph in 0..cff.glyph_count().min(64) as u16 {
                    let _ = cff.outline(glyph, 5_000);
                }
            }
        }
        1 => {
            let cmap = pdf::font::CMap::parse(rest);
            let _ = cmap.code_length(rest, 4);
            for code in rest.iter().take(64) {
                let _ = (cmap.cid(u32::from(*code)), cmap.chars(u32::from(*code)));
            }
        }
        2 => {
            for name in [&b"FlateDecode"[..], b"LZWDecode", b"ASCIIHexDecode", b"ASCII85Decode", b"RunLengthDecode"] {
                let _ = pdf::filter::decode_one(name, rest, None, 1 << 20);
            }
        }
        _ => {
            let (head, tail) = rest.split_at(rest.len().min(pdf::protocol::MESSAGE));
            for op in 1..=6 {
                let _ = pdf::protocol::Answer::decode(head, 0, op, 1);
            }
            let _ = pdf::protocol::decode_text(tail, u32::MAX);
        }
    }
}
