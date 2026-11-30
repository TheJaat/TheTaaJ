//! Shaping (K117): a run of characters to the glyphs that draw it, and
//! where each goes - with the font's own layout tables (`layout`).
//!
//! - **The Indic scripts** (Devanagari, Bengali, Gurmukhi, Gujarati,
//!   Oriya, Tamil, Telugu, Kannada, Malayalam), as Microsoft's
//!   specification for them, and HarfBuzz, do it: each syllable's base
//!   consonant found; a vowel sign written before its consonant moved
//!   there (Devanagari's i), a split one split (Bengali's o); an initial
//!   ra and virama made a repha and moved after the base; the font's
//!   features applied in their order - nukta forms, conjuncts, the
//!   repha, below-base and half forms, ... - each only where it belongs;
//!   then the marks put on their anchors.
//! - **Thai**: sara am in its two parts; the font's ligatures and mark
//!   positions.
//! - **Everything else**: the font's common features (`ccmp`, `liga`,
//!   `kern`, `mark`) where it has them, else its glyphs one after
//!   another. Arabic is joined before it gets here (`script::arabic`).
//!
//! The result is checked against HarfBuzz's for words of every script
//! (tests/shaping.txt, written by tools/shaping-reference.py).

use crate::layout::{Buffer, Info, Layout, Position, Step, Table};
use crate::Font;
use alloc::vec::Vec;
use script::{indic, indic_script, indic_split, Position as Place, Syllabic};

/// One glyph of a shaped run: drawn with its origin at (x, y), in font
/// units from the run's start on the baseline (y up); from character
/// `cluster` of the text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Placed {
    pub glyph: u16,
    pub x: i32,
    pub y: i32,
    pub cluster: usize,
}

/// A shaped run: its glyphs, and how far it moves the pen.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Shaped {
    pub glyphs: Vec<Placed>,
    pub advance: i32,
}

/// An Indic script: its tags (the new specification's first) and where
/// its repha goes.
struct Indic {
    tags: [&'static [u8; 4]; 2],
    ra: char,
    reph: Reph,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reph {
    AfterMain,
    BeforeSub,
    AfterSub,
    BeforePost,
    AfterPost,
}

const INDIC: [Indic; 10] = [
    Indic { tags: [b"dev2", b"deva"], ra: '\u{0930}', reph: Reph::BeforePost },
    Indic { tags: [b"bng2", b"beng"], ra: '\u{09B0}', reph: Reph::AfterSub },
    Indic { tags: [b"gur2", b"guru"], ra: '\u{0A30}', reph: Reph::BeforeSub },
    Indic { tags: [b"gjr2", b"gujr"], ra: '\u{0AB0}', reph: Reph::BeforePost },
    Indic { tags: [b"ory2", b"orya"], ra: '\u{0B30}', reph: Reph::AfterMain },
    Indic { tags: [b"tml2", b"taml"], ra: '\u{0BB0}', reph: Reph::AfterPost },
    Indic { tags: [b"tel2", b"telu"], ra: '\u{0C30}', reph: Reph::AfterPost },
    Indic { tags: [b"knd2", b"knda"], ra: '\u{0CB0}', reph: Reph::AfterPost },
    Indic { tags: [b"mlm2", b"mlym"], ra: '\u{0D30}', reph: Reph::AfterMain },
    Indic { tags: [b"sinh", b"sinh"], ra: '\u{0DBB}', reph: Reph::AfterMain },
];

// A glyph's place in its syllable (HarfBuzz's indic_position): the
// order the shaper keeps them in.
const RA_TO_BECOME_REPH: u8 = 1;
const PRE_M: u8 = 2;
const PRE_C: u8 = 3;
const BASE_C: u8 = 4;
const AFTER_MAIN: u8 = 5;
const BEFORE_SUB: u8 = 7;
const BELOW_C: u8 = 8;
const AFTER_SUB: u8 = 9;
const POST_C: u8 = 11;
const AFTER_POST: u8 = 12;
const SMVD: u8 = 13;
const END: u8 = 14;

/// Info::flags: the glyph was made by the `pref` feature (a pre-base
/// reordering consonant: Malayalam's ra after a virama).
const PREF_FORMED: u8 = 1;
/// Info::flags, for a moment: it had been substituted before pref ran.
const WAS_SUBSTITUTED: u8 = 2;

/// Where a dependent vowel sign goes in its syllable, after the base
/// (HarfBuzz's matra_position_indic): by where it is written, and the
/// script (`script`: its block from U+0900).
fn matra_place(script: usize, c: char, written: Place) -> u8 {
    let code = c as u32;
    let (deva, beng, guru, gujr, orya, taml, telu, knda, mlym) = (0, 1, 2, 3, 4, 5, 6, 7, 8);
    let _ = (beng, gujr, taml, mlym);
    match written {
        Place::Left => PRE_M,
        Place::Right => match script {
            s if s == deva || s == 9 => AFTER_SUB,
            s if s == telu => if code <= 0x0C42 { BEFORE_SUB } else { AFTER_SUB },
            s if s == knda => if !(0x0CC3..=0x0CD6).contains(&code) { BEFORE_SUB } else { AFTER_SUB },
            _ => AFTER_POST,
        },
        Place::Top => match script {
            s if s == guru => AFTER_POST,
            s if s == orya => AFTER_MAIN,
            s if s == telu || s == knda => BEFORE_SUB,
            _ => AFTER_SUB,
        },
        Place::Bottom => match script {
            s if s == guru => AFTER_POST,
            s if s == telu || s == knda => BEFORE_SUB,
            _ => AFTER_SUB,
        },
        _ => AFTER_SUB,
    }
}

// Feature masks: one bit each. GLOBAL is every glyph's.
const GLOBAL: u32 = 1;
const RPHF: u32 = 1 << 1;
const HALF: u32 = 1 << 2;
const BLWF: u32 = 1 << 3;
const PSTF: u32 = 1 << 4;
const PREF: u32 = 1 << 5;
const INIT: u32 = 1 << 6;

const DOTTED_CIRCLE: char = '\u{25CC}';

/// `text` shaped with `font`.
pub fn shape(font: &Font, text: &[char]) -> Shaped {
    let script = text.iter().find_map(|&c| indic_script(c));
    let layout = font.layout();
    let mut buffer = match script {
        Some(n) if layout.has(Table::Gsub) => indic_shape(font, &layout, &INDIC[n], text),
        _ if text.iter().any(|&c| ('\u{0E00}'..='\u{0E7F}').contains(&c)) => thai_shape(font, &layout, text),
        _ => generic(font, &layout, text, &[b"DFLT", b"latn"]),
    };
    // HarfBuzz's Indic shaper leaves marks their widths (the fonts
    // give them what they need); elsewhere GDEF's marks take no room.
    let zero_marks = script.is_none();
    buffer.finish(zero_marks);
    // Characters that shape but are never seen (ZWJ, ZWNJ, ZWSP, the
    // variation selectors, ...): the font's space with no width, as
    // HarfBuzz draws them.
    let space = font.glyph(' ');
    for (info, pos) in buffer.info.iter_mut().zip(buffer.pos.iter_mut()) {
        if text.get(info.cluster).is_some_and(|&c| invisible(c)) && info.glyph == font.glyph(text[info.cluster]).unwrap_or(0) {
            if let Some(space) = space {
                info.glyph = space;
            }
            pos.x_advance = 0;
        }
    }
    let mut glyphs = Vec::with_capacity(buffer.info.len());
    let mut pen = 0;
    for (info, pos) in buffer.info.iter().zip(&buffer.pos) {
        glyphs.push(Placed { glyph: info.glyph, x: pen + pos.x_offset, y: pos.y_offset, cluster: info.cluster });
        pen += pos.x_advance;
    }
    Shaped { glyphs, advance: pen }
}

/// Default ignorable characters (DerivedCoreProperties' list, the ones
/// text has): joiners, marks of direction, variation selectors.
fn invisible(c: char) -> bool {
    matches!(c as u32, 0x00AD | 0x034F | 0x180B..=0x180F | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF | 0xE0000..=0xE0FFF)
}

/// Glyphs for characters, with their advances and GDEF classes.
fn map(font: &Font, layout: &Layout, chars: &[(char, usize)]) -> Buffer {
    let mut buffer = Buffer { info: Vec::with_capacity(chars.len()), pos: Vec::with_capacity(chars.len()) };
    for &(c, cluster) in chars {
        let glyph = font.glyph(c).unwrap_or(0);
        let (class, mark_class) = layout.glyph_class(glyph);
        let (category, position) = indic(c);
        buffer.info.push(Info { glyph, cluster, mask: GLOBAL, class, mark_class, category: category as u8, position: position as u8, ..Info::default() });
        buffer.pos.push(Position::default());
    }
    buffer
}

/// Advances from `hmtx`, before GPOS adjusts them.
fn advances(font: &Font, buffer: &mut Buffer) {
    for (info, pos) in buffer.info.iter().zip(buffer.pos.iter_mut()) {
        *pos = Position { x_advance: i32::from(font.advance(info.glyph)), ..Position::default() };
    }
}

/// The lookups of `features`, each with its mask, in one stage: sorted
/// by lookup, as a font's lookups are meant to run.
fn stage(layout: &Layout, table: Table, scripts: &[&[u8; 4]], features: &[(&[u8; 4], u32)]) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for &(feature, mask) in features {
        for lookup in layout.feature_lookups(table, scripts, feature) {
            match steps.iter_mut().find(|s| s.lookup == lookup) {
                Some(step) => step.mask |= mask,
                None => steps.push(Step { lookup, mask }),
            }
        }
    }
    steps.sort_by_key(|s| s.lookup);
    steps
}

fn positioning(font: &Font, layout: &Layout, scripts: &[&[u8; 4]], buffer: &mut Buffer) {
    advances(font, buffer);
    let features: [(&[u8; 4], u32); 6] = [(b"abvm", GLOBAL), (b"blwm", GLOBAL), (b"dist", GLOBAL), (b"kern", GLOBAL), (b"mark", GLOBAL), (b"mkmk", GLOBAL)];
    let steps = stage(layout, Table::Gpos, scripts, &features);
    layout.apply(Table::Gpos, &steps, buffer);
}

fn generic(font: &Font, layout: &Layout, text: &[char], scripts: &[&[u8; 4]]) -> Buffer {
    let chars: Vec<(char, usize)> = text.iter().enumerate().map(|(n, &c)| (c, n)).collect();
    let mut buffer = map(font, layout, &chars);
    let features: [(&[u8; 4], u32); 6] = [(b"ccmp", GLOBAL), (b"locl", GLOBAL), (b"rlig", GLOBAL), (b"liga", GLOBAL), (b"clig", GLOBAL), (b"calt", GLOBAL)];
    let steps = stage(layout, Table::Gsub, scripts, &features);
    layout.apply(Table::Gsub, &steps, &mut buffer);
    positioning(font, layout, scripts, &mut buffer);
    buffer
}

/// Thai: sara am (U+0E33) is nikhahit and sara aa; the nikhahit goes
/// before the tone marks over the same consonant (HarfBuzz's Thai
/// shaper does the same).
fn thai_shape(font: &Font, layout: &Layout, text: &[char]) -> Buffer {
    let mut chars: Vec<char> = Vec::with_capacity(text.len() + 2);
    let mut clusters: Vec<usize> = Vec::new();
    for (n, &c) in text.iter().enumerate() {
        if c == '\u{0E33}' {
            // Back past the above-marks just before it.
            let mut at = chars.len();
            while at > 0 && matches!(chars[at - 1], '\u{0E31}' | '\u{0E34}'..='\u{0E37}' | '\u{0E47}'..='\u{0E4E}') {
                at -= 1;
            }
            chars.insert(at, '\u{0E4D}');
            clusters.insert(at, n);
            chars.push('\u{0E32}');
            clusters.push(n);
        } else {
            chars.push(c);
            clusters.push(n);
        }
    }
    let pairs: Vec<(char, usize)> = chars.into_iter().zip(clusters).collect();
    let scripts: [&[u8; 4]; 2] = [b"thai", b"DFLT"];
    let mut buffer = map(font, layout, &pairs);
    let features: [(&[u8; 4], u32); 4] = [(b"ccmp", GLOBAL), (b"locl", GLOBAL), (b"liga", GLOBAL), (b"calt", GLOBAL)];
    let steps = stage(layout, Table::Gsub, &scripts, &features);
    layout.apply(Table::Gsub, &steps, &mut buffer);
    positioning(font, layout, &scripts, &mut buffer);
    buffer
}

fn is(info: &Info, which: Syllabic) -> bool {
    info.category == which as u8
}

fn is_consonant(info: &Info) -> bool {
    [Syllabic::Consonant, Syllabic::ConsonantDead, Syllabic::ConsonantSubjoined, Syllabic::Placeholder, Syllabic::Repha].iter().any(|&s| is(info, s))
}

fn is_halant(info: &Info) -> bool {
    is(info, Syllabic::Virama)
}

fn is_joiner(info: &Info) -> bool {
    is(info, Syllabic::Joiner) || is(info, Syllabic::NonJoiner)
}

/// The Indic shaper, on a run of syllables.
fn indic_shape(font: &Font, layout: &Layout, indic_script: &Indic, text: &[char]) -> Buffer {
    let scripts: [&[u8; 4]; 2] = indic_script.tags;
    let scripts = [scripts[0], scripts[1]];
    // Split vowel signs in two; a syllable that starts with a mark gets
    // a dotted circle for its base.
    let mut chars: Vec<(char, usize)> = Vec::with_capacity(text.len() + 4);
    let syllables = script::cluster::clusters(text);
    let mut bounds: Vec<(usize, usize)> = Vec::new();
    for syllable in &syllables {
        let start = chars.len();
        let first = indic(text[syllable.start]).0;
        if matches!(first, Syllabic::VowelDependent | Syllabic::Virama | Syllabic::Nukta | Syllabic::Bindu | Syllabic::Visarga) {
            chars.push((DOTTED_CIRCLE, syllable.start));
        }
        for n in syllable.start..syllable.end {
            match indic_split(text[n]) {
                Some((a, b)) => {
                    chars.push((a, n));
                    chars.push((b, n));
                }
                None => chars.push((text[n], n)),
            }
        }
        bounds.push((start, chars.len()));
    }
    let mut buffer = map(font, layout, &chars);
    let lookups = |feature: &[u8; 4]| layout.feature_lookups(Table::Gsub, &scripts, feature);
    let (rphf, blwf, pstf, pref) = (lookups(b"rphf"), lookups(b"blwf"), lookups(b"pstf"), lookups(b"pref"));
    let halant_glyph = buffer.info.iter().find(|i| is_halant(i)).map(|i| i.glyph).or_else(|| {
        // The script's virama: its block's U+xx4D.
        let virama = char::from_u32(u32::from(indic_script.ra) & !0x7F | 0x4D)?;
        font.glyph(virama)
    });
    let ra = font.glyph(indic_script.ra);
    // Where a consonant goes if it is not the base: below or after it,
    // if the font has such a form of it.
    let position_of = |glyph: u16| -> u8 {
        let Some(h) = halant_glyph else { return BASE_C };
        let test = |lookups: &[u16]| layout.would_substitute(lookups, &[h, glyph]) || layout.would_substitute(lookups, &[glyph, h]);
        if test(&blwf) {
            BELOW_C
        } else if test(&pstf) || test(&pref) {
            POST_C
        } else {
            BASE_C
        }
    };

    // Initial reordering, syllable by syllable.
    let block = indic_script_index(indic_script);
    for &(start, end) in &bounds {
        initial(layout, &rphf, ra, block, &position_of, &mut buffer, start, end, &chars);
    }
    // The basic features, each a stage of its own (they build on each
    // other: a nukta form, then a conjunct of it, ...).
    let basic: [(&[u8; 4], u32); 13] = [
        (b"locl", GLOBAL), (b"ccmp", GLOBAL), (b"nukt", GLOBAL), (b"akhn", GLOBAL), (b"rphf", RPHF), (b"rkrf", GLOBAL), (b"pref", PREF),
        (b"blwf", BLWF), (b"abvf", GLOBAL), (b"half", HALF), (b"pstf", PSTF), (b"vatu", GLOBAL), (b"cjct", GLOBAL),
    ];
    for feature in basic {
        let steps = stage(layout, Table::Gsub, &scripts, &[feature]);
        // What pref makes is told apart by its being substituted now:
        // the flag is cleared first and put back after (a ligature
        // keeps its first glyph's Info, so this survives one).
        let pref = feature.0 == b"pref";
        if pref {
            for info in &mut buffer.info {
                info.flags |= u8::from(info.substituted) * WAS_SUBSTITUTED;
                info.substituted = false;
            }
        }
        layout.apply(Table::Gsub, &steps, &mut buffer);
        if pref {
            for info in &mut buffer.info {
                if info.substituted && info.mask & PREF != 0 {
                    info.flags |= PREF_FORMED;
                }
                info.substituted |= info.flags & WAS_SUBSTITUTED != 0;
            }
        }
    }
    // Final reordering: each syllable's glyphs, found by their clusters.
    for syllable in &syllables {
        let start = buffer.info.iter().position(|i| i.cluster >= syllable.start).unwrap_or(buffer.info.len());
        let end = buffer.info.iter().position(|i| i.cluster >= syllable.end).unwrap_or(buffer.info.len());
        if start < end {
            final_reordering(indic_script.reph, &mut buffer, start, end);
            // Bengali's (and others') init: on a syllable's first glyph,
            // as reordered, at the start of a word.
            if syllable.start == 0 || !text[syllable.start - 1].is_alphabetic() {
                buffer.info[start].mask |= INIT;
            }
        }
    }
    let presentation: [(&[u8; 4], u32); 8] = [
        (b"init", INIT), (b"pres", GLOBAL), (b"abvs", GLOBAL), (b"blws", GLOBAL), (b"psts", GLOBAL), (b"haln", GLOBAL), (b"calt", GLOBAL), (b"clig", GLOBAL),
    ];
    let steps = stage(layout, Table::Gsub, &scripts, &presentation);
    layout.apply(Table::Gsub, &steps, &mut buffer);
    positioning(font, layout, &scripts, &mut buffer);
    buffer
}

/// A syllable's base found, its glyphs given their places and masks, a
/// pre-base vowel sign moved before its consonants.
#[allow(clippy::too_many_arguments)]
fn initial(layout: &Layout, rphf: &[u16], ra: Option<u16>, block: usize, position_of: &impl Fn(u16) -> u8, buffer: &mut Buffer, start: usize, end: usize, chars: &[(char, usize)]) {
    let info = &mut buffer.info;
    // A repha: ra and virama at the start, more after them, and the
    // font makes one of them.
    let mut base_start = start;
    let has_reph = end - start >= 3
        && Some(info[start].glyph) == ra
        && is_halant(&info[start + 1])
        && !is_joiner(&info[start + 2])
        && layout.would_substitute(rphf, &[info[start].glyph, info[start + 1].glyph]);
    if has_reph {
        base_start = start + 2;
    }
    // The base: the last consonant that has no below-base or post-base
    // form; a consonant after a halant and a ZWJ stops the search.
    let mut base = None;
    let mut j = end;
    while j > base_start {
        j -= 1;
        if is_consonant(&info[j]) {
            let place = if j == base_start { BASE_C } else { position_of(info[j].glyph) };
            info[j].position = place;
            if place == BASE_C {
                base = Some(j);
                break;
            }
            base = Some(j);
        } else if j > base_start && is(&info[j], Syllabic::Joiner) && is_halant(&info[j - 1]) {
            break;
        }
    }
    let base = base.unwrap_or(base_start);
    // Places and masks.
    let mut last = PRE_C;
    for k in start..end {
        let i = &mut info[k];
        if has_reph && k < start + 2 {
            i.position = RA_TO_BECOME_REPH;
            i.mask |= RPHF;
            continue;
        }
        if k < base {
            i.position = if i.position == Place::Left as u8 && is(i, Syllabic::VowelDependent) { PRE_M } else { PRE_C };
            if i.position == PRE_C {
                i.mask |= HALF;
            }
        } else if k == base {
            i.position = BASE_C;
            last = BASE_C;
        } else if is_consonant(i) {
            // Its place was found above (below or after the base).
            if i.position < BELOW_C {
                i.position = BELOW_C;
            }
            last = i.position;
            i.mask |= BLWF | PSTF | PREF;
        } else if is(i, Syllabic::VowelDependent) {
            let written = match i.position {
                p if p == Place::Left as u8 => Place::Left,
                p if p == Place::Right as u8 => Place::Right,
                p if p == Place::Top as u8 => Place::Top,
                p if p == Place::Bottom as u8 => Place::Bottom,
                _ => Place::Other,
            };
            i.position = matra_place(block, chars[k].0, written);
        } else if is_halant(i) || is(i, Syllabic::Nukta) || is_joiner(i) {
            // With the consonant before it.
            i.position = last;
            i.mask |= BLWF | PSTF | PREF;
        } else if is(i, Syllabic::Bindu) || is(i, Syllabic::Visarga) || is(i, Syllabic::Modifier) {
            i.position = SMVD;
        } else {
            i.position = END;
        }
    }
    // A consonant after the base owns what is between it and the
    // consonant or vowel sign before it - its virama, a nukta: they move
    // with it (HarfBuzz does the same).
    let mut owner = base;
    for k in base + 1..end {
        if is_consonant(&info[k]) {
            let place = info[k].position;
            for j in owner + 1..k {
                if info[j].position < SMVD && !is(&info[j], Syllabic::VowelDependent) {
                    info[j].position = place;
                }
            }
            owner = k;
        } else if is(&info[k], Syllabic::VowelDependent) {
            owner = k;
        }
    }
    // The syllable in the order its parts are written (stable: what has
    // one place keeps its order) - a vowel sign written before its
    // consonant moves before it, one written above goes next to its
    // base. The repha stays first until the features have made it.
    let mut order: Vec<(Info, Position)> = info[start..end].iter().copied().zip(buffer.pos[start..end].iter().copied()).collect();
    order.sort_by_key(|(i, _)| i.position);
    for (k, (i, p)) in order.into_iter().enumerate() {
        buffer.info[start + k] = i;
        buffer.pos[start + k] = p;
    }
}

/// Which block of U+0900 an Indic script is.
fn indic_script_index(script: &Indic) -> usize {
    indic_script(script.ra).unwrap_or(0)
}

/// After the basic features: the repha to its place, a pre-base vowel
/// sign after any virama left visible.
fn final_reordering(reph: Reph, buffer: &mut Buffer, start: usize, end: usize) {
    let info = &mut buffer.info;
    let base = (start..end).find(|&k| info[k].position >= BASE_C && info[k].position != END).unwrap_or(end);
    // The pre-base vowel sign: if a virama is still there before the
    // base (no half form was made of it), after it.
    if let Some(matra) = (start..end).find(|&k| info[k].position == PRE_M) {
        let mut at = base.min(end).saturating_sub(1);
        while at > matra && !is_halant(&info[at]) {
            at -= 1;
        }
        if at > matra && is_halant(&info[at]) {
            let moved = info.remove(matra);
            info.insert(at, moved);
            let p = buffer.pos.remove(matra);
            buffer.pos.insert(at, p);
        }
    }
    // A pre-base reordering consonant (Malayalam's ra): before the base.
    if let Some(pref) = (base + 1..end).find(|&k| info[k].flags & PREF_FORMED != 0) {
        let to = base.min(pref);
        let moved = info.remove(pref);
        info.insert(to, moved);
        let p = buffer.pos.remove(pref);
        buffer.pos.insert(to, p);
    }
    // The repha, made by rphf: the first glyph, still at the start.
    if info[start].position == RA_TO_BECOME_REPH && info[start].substituted && info[start].mask & RPHF != 0 {
        let base = (start..end).find(|&k| info[k].position >= BASE_C && info[k].position != END).unwrap_or(end);
        let consonant_at = |k: usize, from: u8| is_consonant(&info[k]) && info[k].position >= from && info[k].position <= POST_C;
        // Before the first consonant form of the kind that stops it, else
        // at the end, before the syllable's modifiers.
        let stop = match reph {
            Reph::AfterMain => None,
            Reph::BeforeSub => Some(BELOW_C),
            Reph::AfterSub | Reph::BeforePost => Some(POST_C),
            Reph::AfterPost => None,
        };
        let mut to = None;
        if reph == Reph::AfterMain {
            let mut at = base.min(end - 1);
            while at + 1 < end && info[at + 1].position <= AFTER_MAIN {
                at += 1;
            }
            to = Some(at);
        } else if let Some(from) = stop {
            if let Some(k) = (base + 1..end).find(|&k| consonant_at(k, from)) {
                to = Some(k - 1);
            }
        }
        let to = to.unwrap_or_else(|| {
            let mut at = end - 1;
            while at > start && info[at].position == SMVD {
                at -= 1;
            }
            at
        });
        if to > start {
            let moved = info.remove(start);
            info.insert(to, moved);
            let p = buffer.pos.remove(start);
            buffer.pos.insert(to, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;

    const REFERENCE: &str = include_str!("../tests/shaping.txt");

    fn font_file(name: &str) -> Vec<u8> {
        std::fs::read(std::format!("{}/../fonts/disk/{name}", env!("CARGO_MANIFEST_DIR"))).expect("the disk's fonts (fonts/disk)")
    }

    fn ours(font: &Font, word: &str) -> String {
        let chars: Vec<char> = word.chars().collect();
        let shaped = shape(font, &chars);
        let glyphs: Vec<String> = shaped.glyphs.iter().map(|g| std::format!("{}@{},{}", g.glyph, g.x, g.y)).collect();
        std::format!("{}\t{}", glyphs.join(" "), shaped.advance)
    }

    /// Every word of tests/shaping.txt shaped as HarfBuzz shapes it.
    #[test]
    fn shaping_matches_harfbuzz() {
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let (mut passed, mut total) = (0, 0);
        let mut failures = String::new();
        for line in REFERENCE.lines().filter(|l| !l.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            let (name, word, want) = (fields[0], fields[1], std::format!("{}\t{}", fields[2], fields[3]));
            if !files.iter().any(|(n, _)| n == name) {
                files.push((name.into(), font_file(name)));
            }
            let data = &files.iter().find(|(n, _)| n == name).unwrap().1;
            let font = Font::parse(data).expect(name);
            let got = ours(&font, word);
            total += 1;
            if got == want {
                passed += 1;
            } else {
                failures += &std::format!("{name} {word}\n  want {want}\n  got  {got}\n");
            }
        }
        assert_eq!(passed, total, "{passed} of {total} as HarfBuzz:\n{failures}");
    }
}
