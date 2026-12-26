//! TrueType fonts (ttf/, K117): a font file is anyone's - a user may
//! install any font from the disk or the network. The file read, and
//! then what the desktop does with one: characters looked up in its
//! character map, glyphs outlined and drawn at a few sizes and in each
//! way `Render` has, text shaped with its layout tables (GSUB, GPOS,
//! GDEF; Latin, Indic and Thai shaping), the fallback list's cache - and
//! the character map alone, as a program keeps it of a font not loaded.
#![no_main]
use ttf::layout::Table;
use ttf::{Font, Fonts, Render};

/// Characters of each kind the shapers treat apart: Latin (kerning,
/// ligatures), Hebrew, Devanagari and Tamil (Indic reordering), Thai,
/// CJK, a mark alone, the dotted circle, and one past the first plane.
const CHARACTERS: [char; 14] = ['A', 'V', 'f', 'x', 'o', 'H', 'ש', 'क', '्', 'ि', 'த', 'ก', '中', '\u{1F600}'];

const TEXTS: [&str; 6] = ["office AVAV fi", "क्षि र्क कि", "த்தி கொ", "กำ ก่ำ", "\u{0301}a\u{0301}\u{25CC}", "ਕਿ ਸ੍ਰ ੴ"];

fn draw(font: &Font, glyph: u16) {
    let _ = font.advance(glyph);
    let _ = font.outline(glyph);
    for size in [7, 13, 40] {
        let _ = ttf::rasterise(font, glyph, size);
    }
    let _ = ttf::rasterise_with(font, glyph, 11, Render::DEFAULT);
    let _ = ttf::rasterise_with(font, glyph, 9, Render { hinting: true, darken: true, subpixel: true, bgr: glyph % 2 == 1 });
}

fuzz::fuzz_target!(|data: &[u8]| {
    // The character map alone (CharMap), and the table directory's
    // readers: what a program reads of a font on the disk.
    if let Some(size) = ttf::directory_size(data) {
        let head = &data[..size.min(data.len())];
        if let Some((at, length)) = ttf::table_in(head, b"cmap") {
            if let Some(table) = data.get(at..at.saturating_add(length).min(data.len())) {
                if let Some(map) = ttf::CharMap::new(table.to_vec()) {
                    for c in CHARACTERS {
                        let _ = map.has(c);
                    }
                }
            }
        }
    }
    let Some(font) = Font::parse(data) else { return 0 };
    let glyphs = font.glyph_count();
    for c in CHARACTERS {
        if let Some(glyph) = font.glyph(c) {
            draw(&font, glyph);
        }
    }
    // Glyphs no character names: the missing box, the last, and one
    // the file's length picks (composite glyphs are often unmapped).
    for glyph in [0, glyphs.saturating_sub(1), (data.len() % usize::from(glyphs.max(1))) as u16, glyphs] {
        draw(&font, glyph);
    }
    // Layout: classes, features, scripts, and shaping.
    let layout = font.layout();
    let _ = layout.glyph_class(1);
    for table in [Table::Gsub, Table::Gpos] {
        let _ = layout.has(table);
        let _ = layout.script(table, &[b"dev2", b"deva", b"latn", b"DFLT"]);
        for feature in [b"liga", b"kern", b"akhn", b"blwf", b"mark", b"abvs"] {
            let lookups = layout.feature_lookups(table, &[b"dev2", b"latn", b"DFLT"], feature);
            if table == Table::Gsub {
                let _ = layout.would_substitute(&lookups, &[1, 2, 3]);
            }
        }
    }
    for text in TEXTS {
        let text: Vec<char> = text.chars().collect();
        let _ = ttf::shape::shape(&font, &text);
    }
    // The fallback list, and its cache (two kept: some go).
    let mut fonts = Fonts::new(vec![font], 2);
    for c in ['A', 'x', 'A', 'क', '中'] {
        let _ = fonts.glyph(c, 12);
    }
    let _ = fonts.ascent(16);
});
