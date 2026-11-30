//! OpenType layout (K117): the tables a font uses to shape text - GDEF
//! (what each glyph is: a base, a ligature, a mark), GSUB (glyphs put in
//! place of others: a conjunct for a consonant, a virama and another; a
//! vowel sign's form after a consonant) and GPOS (where they go: a mark
//! on its base's anchor; pairs moved closer).
//!
//! Read where they lie, every read checked, as the rest of `ttf`: a
//! broken table is a lookup that does nothing. The lookups this applies:
//! GSUB 1 (single), 2 (multiple), 3 (alternate: the first), 4
//! (ligature), 5 and 6 (contextual, chained - all three formats), 7
//! (extension); GPOS 1 (single), 2 (pair), 4 (mark to base), 5 (mark to
//! ligature), 6 (mark to mark), 7 and 8 (contextual), 9 (extension).
//! Not: GSUB 8 (reverse chaining, for Arabic's Nastaliq) and GPOS 3
//! (cursive attachment) - the fonts TheTaaJ carries do not use them.

use alloc::vec;
use alloc::vec::Vec;

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]))
}

fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    u16_at(data, at).map(|v| v as i16)
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*data.get(at)?, *data.get(at + 1)?, *data.get(at + 2)?, *data.get(at + 3)?]))
}

/// An offset from `base`; None for a null one.
fn offset16(data: &[u8], base: usize, at: usize) -> Option<usize> {
    match u16_at(data, at)? {
        0 => None,
        o => Some(base + o as usize),
    }
}

/// How deep contextual lookups may call others (a font that loops is
/// stopped there).
const NESTING_MAX: u32 = 6;
/// How long a buffer may grow by multiple substitutions.
const GLYPHS_MAX: usize = 256;

/// GDEF's glyph classes.
pub const BASE: u8 = 1;
pub const LIGATURE: u8 = 2;
pub const MARK: u8 = 3;

/// One glyph being shaped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub glyph: u16,
    /// The character it came from: its place in the text.
    pub cluster: usize,
    /// The features that apply to it, a bit each (`Plan`).
    pub mask: u32,
    /// GDEF's class (0 none, BASE, LIGATURE, MARK) and mark attachment
    /// class.
    pub class: u8,
    pub mark_class: u16,
    /// A ligature's components; for a mark after one, which it is on.
    pub components: u8,
    /// The shaper's own: the character's Indic category and position.
    pub category: u8,
    pub position: u8,
    /// A substitution replaced it (`would_substitute`, Indic's half forms).
    pub substituted: bool,
    /// The shaper's own marks on it (Indic: made by `pref`).
    pub flags: u8,
}

/// Where one glyph goes, in font units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    pub x_advance: i32,
    pub y_advance: i32,
    pub x_offset: i32,
    pub y_offset: i32,
    /// A mark put on another glyph's anchor: that glyph's place, and the
    /// offset from it (propagated when the run is finished).
    pub attached: Option<usize>,
}

/// The layout tables of one font.
#[derive(Clone, Copy)]
pub struct Layout<'a> {
    data: &'a [u8],
    gdef: Option<usize>,
    gsub: Option<usize>,
    gpos: Option<usize>,
}

/// Which table a lookup is in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Table {
    Gsub,
    Gpos,
}

/// A lookup of the plan, and the mask of the features that asked for it.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub lookup: u16,
    pub mask: u32,
}

/// Coverage: the glyph's index in it, if it is covered.
fn coverage(data: &[u8], at: usize, glyph: u16) -> Option<usize> {
    match u16_at(data, at)? {
        1 => {
            let count = u16_at(data, at + 2)? as usize;
            // Sorted glyphs: a binary search.
            let (mut lo, mut hi) = (0usize, count);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let g = u16_at(data, at + 4 + 2 * mid)?;
                match g.cmp(&glyph) {
                    core::cmp::Ordering::Equal => return Some(mid),
                    core::cmp::Ordering::Less => lo = mid + 1,
                    core::cmp::Ordering::Greater => hi = mid,
                }
            }
            None
        }
        2 => {
            let count = u16_at(data, at + 2)? as usize;
            let (mut lo, mut hi) = (0usize, count);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let record = at + 4 + 6 * mid;
                let (start, end) = (u16_at(data, record)?, u16_at(data, record + 2)?);
                if glyph < start {
                    hi = mid;
                } else if glyph > end {
                    lo = mid + 1;
                } else {
                    return Some(u16_at(data, record + 4)? as usize + (glyph - start) as usize);
                }
            }
            None
        }
        _ => None,
    }
}

/// ClassDef: the glyph's class (0 if it is in none).
fn class_of(data: &[u8], at: Option<usize>, glyph: u16) -> u16 {
    let Some(at) = at else { return 0 };
    let class = || -> Option<u16> {
        match u16_at(data, at)? {
            1 => {
                let start = u16_at(data, at + 2)?;
                let count = u16_at(data, at + 4)?;
                if glyph >= start && glyph - start < count {
                    u16_at(data, at + 6 + 2 * (glyph - start) as usize)
                } else {
                    Some(0)
                }
            }
            2 => {
                let count = u16_at(data, at + 2)? as usize;
                let (mut lo, mut hi) = (0usize, count);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let record = at + 4 + 6 * mid;
                    let (start, end) = (u16_at(data, record)?, u16_at(data, record + 2)?);
                    if glyph < start {
                        hi = mid;
                    } else if glyph > end {
                        lo = mid + 1;
                    } else {
                        return u16_at(data, record + 4);
                    }
                }
                Some(0)
            }
            _ => Some(0),
        }
    };
    class().unwrap_or(0)
}

/// A lookup's flags and subtables.
struct Lookup {
    kind: u16,
    flags: u16,
    filter: Option<usize>,
    subtables: Vec<usize>,
}

/// Lookup flags.
const IGNORE_BASE: u16 = 0x2;
const IGNORE_LIGATURES: u16 = 0x4;
const IGNORE_MARKS: u16 = 0x8;
const USE_FILTER: u16 = 0x10;

/// The glyphs a lookup works on, and how far it may look.
pub struct Buffer {
    pub info: Vec<Info>,
    pub pos: Vec<Position>,
}

impl<'a> Layout<'a> {
    pub(crate) fn new(data: &'a [u8], gdef: Option<usize>, gsub: Option<usize>, gpos: Option<usize>) -> Layout<'a> {
        Layout { data, gdef, gsub, gpos }
    }

    /// Whether the font has shaping tables of `table`'s kind at all.
    pub fn has(&self, table: Table) -> bool {
        match table {
            Table::Gsub => self.gsub.is_some(),
            Table::Gpos => self.gpos.is_some(),
        }
    }

    /// GDEF's class and mark attachment class of `glyph`.
    pub fn glyph_class(&self, glyph: u16) -> (u8, u16) {
        let Some(gdef) = self.gdef else { return (0, 0) };
        let classes = offset16(self.data, gdef, gdef + 4);
        let marks = offset16(self.data, gdef, gdef + 10);
        (class_of(self.data, classes, glyph) as u8, class_of(self.data, marks, glyph))
    }

    fn table(&self, table: Table) -> Option<usize> {
        match table {
            Table::Gsub => self.gsub,
            Table::Gpos => self.gpos,
        }
    }

    /// The lookups `feature` asks for in `script` (the first of the tags
    /// the font has; its default language), or none.
    pub fn feature_lookups(&self, table: Table, scripts: &[&[u8; 4]], feature: &[u8; 4]) -> Vec<u16> {
        self.lookups_of(table, scripts, feature).unwrap_or_default()
    }

    /// The first of `scripts` the font has a table for.
    pub fn script(&self, table: Table, scripts: &[&[u8; 4]]) -> Option<[u8; 4]> {
        let d = self.data;
        let base = self.table(table)?;
        let list = offset16(d, base, base + 4)?;
        let count = u16_at(d, list)? as usize;
        for &tag in scripts {
            for n in 0..count {
                let record = list + 2 + 6 * n;
                if d.get(record..record + 4)? == tag {
                    return Some(*tag);
                }
            }
        }
        None
    }

    fn lookups_of(&self, table: Table, scripts: &[&[u8; 4]], feature: &[u8; 4]) -> Option<Vec<u16>> {
        let d = self.data;
        let base = self.table(table)?;
        let script_list = offset16(d, base, base + 4)?;
        let feature_list = offset16(d, base, base + 6)?;
        let script_count = u16_at(d, script_list)? as usize;
        let script = scripts.iter().find_map(|&tag| {
            (0..script_count).find_map(|n| {
                let record = script_list + 2 + 6 * n;
                (d.get(record..record + 4)? == tag).then(|| offset16(d, script_list, record + 4)).flatten()
            })
        })?;
        // The default language system.
        let lang = offset16(d, script, script)?;
        let mut indices = Vec::new();
        let required = u16_at(d, lang + 2)?;
        if required != 0xFFFF {
            indices.push(required);
        }
        let count = u16_at(d, lang + 4)? as usize;
        for n in 0..count {
            indices.push(u16_at(d, lang + 6 + 2 * n)?);
        }
        let features = u16_at(d, feature_list)? as usize;
        let mut lookups = Vec::new();
        for index in indices {
            let index = index as usize;
            if index >= features {
                continue;
            }
            let record = feature_list + 2 + 6 * index;
            if d.get(record..record + 4)? != feature {
                continue;
            }
            let at = offset16(d, feature_list, record + 4)?;
            let n = u16_at(d, at + 2)? as usize;
            for k in 0..n {
                lookups.push(u16_at(d, at + 4 + 2 * k)?);
            }
        }
        lookups.sort_unstable();
        lookups.dedup();
        Some(lookups)
    }

    fn lookup(&self, table: Table, index: u16) -> Option<Lookup> {
        let d = self.data;
        let base = self.table(table)?;
        let list = offset16(d, base, base + 8)?;
        if index >= u16_at(d, list)? {
            return None;
        }
        let at = offset16(d, list, list + 2 + 2 * index as usize)?;
        let mut kind = u16_at(d, at)?;
        let flags = u16_at(d, at + 2)?;
        let count = u16_at(d, at + 4)? as usize;
        let mut subtables = Vec::with_capacity(count);
        for n in 0..count {
            let Some(mut sub) = offset16(d, at, at + 6 + 2 * n) else { continue };
            // An extension: the real subtable, of the type it says.
            let extension = if table == Table::Gsub { 7 } else { 9 };
            if kind == extension {
                if u16_at(d, sub)? != 1 {
                    continue;
                }
                let real = u16_at(d, sub + 2)?;
                let offset = u32_at(d, sub + 4)? as usize;
                sub += offset;
                if subtables.is_empty() {
                    kind = real;
                } else if real != kind {
                    continue;
                }
            }
            subtables.push(sub);
        }
        let filter = if flags & USE_FILTER != 0 { u16_at(d, at + 6 + 2 * count).map(|v| v as usize) } else { None };
        Some(Lookup { kind, flags, filter, subtables })
    }

    /// Whether a mark is in GDEF's mark glyph set `set`.
    fn in_mark_set(&self, set: usize, glyph: u16) -> bool {
        let check = || -> Option<bool> {
            let gdef = self.gdef?;
            if u16_at(self.data, gdef + 2)? < 2 {
                return Some(false);
            }
            let sets = offset16(self.data, gdef, gdef + 12)?;
            if set >= u16_at(self.data, sets + 2)? as usize {
                return Some(false);
            }
            let at = sets + u32_at(self.data, sets + 4 + 4 * set)? as usize;
            Some(coverage(self.data, at, glyph).is_some())
        };
        check().unwrap_or(false)
    }

    /// Whether the lookup looks past `info` (its flags ignore its kind).
    fn skips(&self, lookup: &Lookup, info: &Info) -> bool {
        match info.class {
            BASE => lookup.flags & IGNORE_BASE != 0,
            LIGATURE => lookup.flags & IGNORE_LIGATURES != 0,
            MARK => {
                if lookup.flags & IGNORE_MARKS != 0 {
                    return true;
                }
                if let Some(set) = lookup.filter {
                    return !self.in_mark_set(set, info.glyph);
                }
                let kind = lookup.flags >> 8;
                kind != 0 && info.mark_class != kind
            }
            _ => false,
        }
    }

    /// Applies the lookups of `steps`, in order, to the whole buffer:
    /// each where the glyph's mask has the step's.
    pub fn apply(&self, table: Table, steps: &[Step], buffer: &mut Buffer) {
        for step in steps {
            let Some(lookup) = self.lookup(table, step.lookup) else { continue };
            let mut i = 0;
            while i < buffer.info.len() {
                if buffer.info[i].mask & step.mask != 0 && !self.skips(&lookup, &buffer.info[i]) {
                    if let Some(next) = self.apply_at(table, &lookup, buffer, i, 0) {
                        i = next.max(i + 1);
                        continue;
                    }
                }
                i += 1;
            }
        }
    }

    /// Whether `lookups` would change `glyphs` at their start (Indic's
    /// test of a consonant's below-base or post-base form).
    pub fn would_substitute(&self, lookups: &[u16], glyphs: &[u16]) -> bool {
        lookups.iter().any(|&index| {
            let Some(lookup) = self.lookup(Table::Gsub, index) else { return false };
            let mut buffer = Buffer {
                info: glyphs.iter().map(|&glyph| { let (class, mark_class) = self.glyph_class(glyph); Info { glyph, class, mark_class, mask: 1, ..Info::default() } }).collect(),
                pos: vec![Position::default(); glyphs.len()],
            };
            let before = buffer.info.clone();
            self.apply_at(Table::Gsub, &lookup, &mut buffer, 0, 0).is_some() && buffer.info != before
        })
    }

    /// One lookup at glyph `i`: the first subtable that applies. Where to
    /// go on from, if one did.
    fn apply_at(&self, table: Table, lookup: &Lookup, buffer: &mut Buffer, i: usize, depth: u32) -> Option<usize> {
        if depth > NESTING_MAX {
            return None;
        }
        for &sub in &lookup.subtables {
            let applied = match (table, lookup.kind) {
                (Table::Gsub, 1) => self.single(sub, buffer, i),
                (Table::Gsub, 2) => self.multiple(sub, buffer, i),
                (Table::Gsub, 3) => self.alternate(sub, buffer, i),
                (Table::Gsub, 4) => self.ligature(lookup, sub, buffer, i),
                (Table::Gsub, 5) | (Table::Gpos, 7) => self.context(table, lookup, sub, buffer, i, depth),
                (Table::Gsub, 6) | (Table::Gpos, 8) => self.chained(table, lookup, sub, buffer, i, depth),
                (Table::Gpos, 1) => self.single_position(sub, buffer, i),
                (Table::Gpos, 2) => self.pair(lookup, sub, buffer, i),
                (Table::Gpos, 4) => self.mark_to(lookup, sub, buffer, i, Attach::Base),
                (Table::Gpos, 5) => self.mark_to(lookup, sub, buffer, i, Attach::Ligature),
                (Table::Gpos, 6) => self.mark_to(lookup, sub, buffer, i, Attach::Mark),
                _ => None,
            };
            if applied.is_some() {
                return applied;
            }
        }
        None
    }

    fn replace(&self, buffer: &mut Buffer, i: usize, glyph: u16) {
        let (class, mark_class) = self.glyph_class(glyph);
        let info = &mut buffer.info[i];
        info.glyph = glyph;
        info.substituted = true;
        if self.gdef.is_some() {
            info.class = class;
            info.mark_class = mark_class;
        }
    }

    // ---- GSUB --------------------------------------------------------

    fn single(&self, sub: usize, buffer: &mut Buffer, i: usize) -> Option<usize> {
        let d = self.data;
        let glyph = buffer.info[i].glyph;
        let index = coverage(d, offset16(d, sub, sub + 2)?, glyph)?;
        let new = match u16_at(d, sub)? {
            1 => glyph.wrapping_add(u16_at(d, sub + 4)?),
            2 => {
                if index >= u16_at(d, sub + 4)? as usize {
                    return None;
                }
                u16_at(d, sub + 6 + 2 * index)?
            }
            _ => return None,
        };
        self.replace(buffer, i, new);
        Some(i + 1)
    }

    fn multiple(&self, sub: usize, buffer: &mut Buffer, i: usize) -> Option<usize> {
        let d = self.data;
        if u16_at(d, sub)? != 1 {
            return None;
        }
        let index = coverage(d, offset16(d, sub, sub + 2)?, buffer.info[i].glyph)?;
        if index >= u16_at(d, sub + 4)? as usize {
            return None;
        }
        let sequence = offset16(d, sub, sub + 6 + 2 * index)?;
        let count = u16_at(d, sequence)? as usize;
        if count == 0 || buffer.info.len() + count > GLYPHS_MAX {
            return None;
        }
        let mut glyphs = Vec::with_capacity(count);
        for n in 0..count {
            glyphs.push(u16_at(d, sequence + 2 + 2 * n)?);
        }
        let template = buffer.info[i];
        self.replace(buffer, i, glyphs[0]);
        for (n, &glyph) in glyphs.iter().enumerate().skip(1) {
            buffer.info.insert(i + n, template);
            buffer.pos.insert(i + n, Position::default());
            self.replace(buffer, i + n, glyph);
        }
        Some(i + count)
    }

    fn alternate(&self, sub: usize, buffer: &mut Buffer, i: usize) -> Option<usize> {
        let d = self.data;
        if u16_at(d, sub)? != 1 {
            return None;
        }
        let index = coverage(d, offset16(d, sub, sub + 2)?, buffer.info[i].glyph)?;
        if index >= u16_at(d, sub + 4)? as usize {
            return None;
        }
        let set = offset16(d, sub, sub + 6 + 2 * index)?;
        if u16_at(d, set)? == 0 {
            return None;
        }
        let glyph = u16_at(d, set + 2)?;
        self.replace(buffer, i, glyph);
        Some(i + 1)
    }

    /// The next glyph after `from` the lookup does not skip.
    fn next(&self, lookup: &Lookup, buffer: &Buffer, from: usize) -> Option<usize> {
        (from + 1..buffer.info.len()).find(|&j| !self.skips(lookup, &buffer.info[j]))
    }

    fn previous(&self, lookup: &Lookup, buffer: &Buffer, from: usize) -> Option<usize> {
        (0..from).rev().find(|&j| !self.skips(lookup, &buffer.info[j]))
    }

    fn ligature(&self, lookup: &Lookup, sub: usize, buffer: &mut Buffer, i: usize) -> Option<usize> {
        let d = self.data;
        if u16_at(d, sub)? != 1 {
            return None;
        }
        let index = coverage(d, offset16(d, sub, sub + 2)?, buffer.info[i].glyph)?;
        if index >= u16_at(d, sub + 4)? as usize {
            return None;
        }
        let set = offset16(d, sub, sub + 6 + 2 * index)?;
        let count = u16_at(d, set)? as usize;
        'ligatures: for n in 0..count {
            let Some(lig) = offset16(d, set, set + 2 + 2 * n) else { continue };
            let glyph = u16_at(d, lig)?;
            let components = u16_at(d, lig + 2)? as usize;
            if components == 0 {
                continue;
            }
            let mut places = vec![i];
            let mut at = i;
            for k in 1..components {
                let Some(j) = self.next(lookup, buffer, at) else { continue 'ligatures };
                if buffer.info[j].glyph != u16_at(d, lig + 4 + 2 * (k - 1))? {
                    continue 'ligatures;
                }
                places.push(j);
                at = j;
            }
            // The ligature where the first was; the others go (marks the
            // lookup skipped stay, after it).
            self.replace(buffer, i, glyph);
            buffer.info[i].components = components as u8;
            for &j in places.iter().skip(1).rev() {
                buffer.info.remove(j);
                buffer.pos.remove(j);
            }
            return Some(i + 1);
        }
        None
    }

    // ---- contexts ----------------------------------------------------

    /// Runs the nested lookups of a matched rule: (sequence index,
    /// lookup index) records at `records`, `count` of them, on the
    /// glyphs at `places`. Where to go on from: after the input.
    #[allow(clippy::too_many_arguments)]
    fn nested(&self, table: Table, buffer: &mut Buffer, places: &mut [usize], records: usize, count: usize, depth: u32) -> Option<usize> {
        let d = self.data;
        let end_before = *places.last()?;
        let length_before = buffer.info.len();
        for n in 0..count {
            let sequence = u16_at(d, records + 4 * n)? as usize;
            let index = u16_at(d, records + 4 * n + 2)?;
            let Some(&at) = places.get(sequence) else { continue };
            if at >= buffer.info.len() {
                continue;
            }
            let Some(nested) = self.lookup(table, index) else { continue };
            let before = buffer.info.len();
            if self.apply_at(table, &nested, buffer, at, depth + 1).is_some() {
                // A ligature or a multiple substitution moved what is
                // after it.
                let delta = buffer.info.len() as isize - before as isize;
                if delta != 0 {
                    for p in places.iter_mut().filter(|p| **p > at) {
                        *p = (*p as isize + delta).max(at as isize) as usize;
                    }
                }
            }
        }
        let end = end_before as isize + (buffer.info.len() as isize - length_before as isize);
        Some((end.max(0) as usize) + 1)
    }

    /// Matches `count` glyphs forward from `i` (the first is `i` itself)
    /// with `matches(k, glyph)` for each after the first; their places.
    fn match_input(&self, lookup: &Lookup, buffer: &Buffer, i: usize, count: usize, matches: impl Fn(usize, u16) -> bool) -> Option<Vec<usize>> {
        let mut places = vec![i];
        let mut at = i;
        for k in 1..count {
            let j = self.next(lookup, buffer, at)?;
            if !matches(k, buffer.info[j].glyph) {
                return None;
            }
            places.push(j);
            at = j;
        }
        Some(places)
    }

    fn match_backtrack(&self, lookup: &Lookup, buffer: &Buffer, i: usize, count: usize, matches: impl Fn(usize, u16) -> bool) -> bool {
        let mut at = i;
        for k in 0..count {
            let Some(j) = self.previous(lookup, buffer, at) else { return false };
            if !matches(k, buffer.info[j].glyph) {
                return false;
            }
            at = j;
        }
        true
    }

    fn match_lookahead(&self, lookup: &Lookup, buffer: &Buffer, last: usize, count: usize, matches: impl Fn(usize, u16) -> bool) -> bool {
        let mut at = last;
        for k in 0..count {
            let Some(j) = self.next(lookup, buffer, at) else { return false };
            if !matches(k, buffer.info[j].glyph) {
                return false;
            }
            at = j;
        }
        true
    }

    fn context(&self, table: Table, lookup: &Lookup, sub: usize, buffer: &mut Buffer, i: usize, depth: u32) -> Option<usize> {
        let d = self.data;
        let glyph = buffer.info[i].glyph;
        match u16_at(d, sub)? {
            1 | 2 => {
                let format = u16_at(d, sub)?;
                let index = coverage(d, offset16(d, sub, sub + 2)?, glyph)?;
                let classes = if format == 2 { offset16(d, sub, sub + 4) } else { None };
                let (sets_at, set_index) = if format == 2 { (sub + 6, class_of(d, classes, glyph) as usize) } else { (sub + 4, index) };
                if set_index >= u16_at(d, sets_at)? as usize {
                    return None;
                }
                let set = offset16(d, sub, sets_at + 2 + 2 * set_index)?;
                let rules = u16_at(d, set)? as usize;
                for r in 0..rules {
                    let Some(rule) = offset16(d, set, set + 2 + 2 * r) else { continue };
                    let count = u16_at(d, rule)? as usize;
                    let records = u16_at(d, rule + 2)? as usize;
                    if count == 0 {
                        continue;
                    }
                    let input = rule + 4;
                    let matches = |k: usize, g: u16| match u16_at(d, input + 2 * (k - 1)) {
                        Some(want) if format == 1 => g == want,
                        Some(want) => class_of(d, classes, g) == want,
                        None => false,
                    };
                    if let Some(mut places) = self.match_input(lookup, buffer, i, count, matches) {
                        return self.nested(table, buffer, &mut places, input + 2 * (count - 1), records, depth);
                    }
                }
                None
            }
            3 => {
                let count = u16_at(d, sub + 2)? as usize;
                let records = u16_at(d, sub + 4)? as usize;
                if count == 0 || coverage(d, offset16(d, sub, sub + 6)?, glyph).is_none() {
                    return None;
                }
                let matches = |k: usize, g: u16| offset16(d, sub, sub + 6 + 2 * k).and_then(|c| coverage(d, c, g)).is_some();
                let mut places = self.match_input(lookup, buffer, i, count, matches)?;
                self.nested(table, buffer, &mut places, sub + 6 + 2 * count, records, depth)
            }
            _ => None,
        }
    }

    fn chained(&self, table: Table, lookup: &Lookup, sub: usize, buffer: &mut Buffer, i: usize, depth: u32) -> Option<usize> {
        let d = self.data;
        let glyph = buffer.info[i].glyph;
        match u16_at(d, sub)? {
            format @ (1 | 2) => {
                let index = coverage(d, offset16(d, sub, sub + 2)?, glyph)?;
                let (back_classes, input_classes, ahead_classes, sets_at) = if format == 2 {
                    (offset16(d, sub, sub + 4), offset16(d, sub, sub + 6), offset16(d, sub, sub + 8), sub + 10)
                } else {
                    (None, None, None, sub + 4)
                };
                let set_index = if format == 2 { class_of(d, input_classes, glyph) as usize } else { index };
                if set_index >= u16_at(d, sets_at)? as usize {
                    return None;
                }
                let set = offset16(d, sub, sets_at + 2 + 2 * set_index)?;
                let rules = u16_at(d, set)? as usize;
                for r in 0..rules {
                    let Some(rule) = offset16(d, set, set + 2 + 2 * r) else { continue };
                    let back = u16_at(d, rule)? as usize;
                    let back_at = rule + 2;
                    let input_count_at = back_at + 2 * back;
                    let count = u16_at(d, input_count_at)? as usize;
                    if count == 0 {
                        continue;
                    }
                    let input_at = input_count_at + 2;
                    let ahead_count_at = input_at + 2 * (count - 1);
                    let ahead = u16_at(d, ahead_count_at)? as usize;
                    let ahead_at = ahead_count_at + 2;
                    let records_count_at = ahead_at + 2 * ahead;
                    let records = u16_at(d, records_count_at)? as usize;
                    let test = |classes: Option<usize>, want: Option<u16>, g: u16| match want {
                        Some(want) if format == 1 => g == want,
                        Some(want) => class_of(d, classes, g) == want,
                        None => false,
                    };
                    if !self.match_backtrack(lookup, buffer, i, back, |k, g| test(back_classes, u16_at(d, back_at + 2 * k), g)) {
                        continue;
                    }
                    let Some(mut places) = self.match_input(lookup, buffer, i, count, |k, g| test(input_classes, u16_at(d, input_at + 2 * (k - 1)), g)) else { continue };
                    if !self.match_lookahead(lookup, buffer, *places.last()?, ahead, |k, g| test(ahead_classes, u16_at(d, ahead_at + 2 * k), g)) {
                        continue;
                    }
                    return self.nested(table, buffer, &mut places, records_count_at + 2, records, depth);
                }
                None
            }
            3 => {
                let back = u16_at(d, sub + 2)? as usize;
                let back_at = sub + 4;
                let count_at = back_at + 2 * back;
                let count = u16_at(d, count_at)? as usize;
                let input_at = count_at + 2;
                let ahead_count_at = input_at + 2 * count;
                let ahead = u16_at(d, ahead_count_at)? as usize;
                let ahead_at = ahead_count_at + 2;
                let records_count_at = ahead_at + 2 * ahead;
                let records = u16_at(d, records_count_at)? as usize;
                let covered = |at: usize, g: u16| offset16(d, sub, at).and_then(|c| coverage(d, c, g)).is_some();
                if count == 0 || !covered(input_at, glyph) {
                    return None;
                }
                if !self.match_backtrack(lookup, buffer, i, back, |k, g| covered(back_at + 2 * k, g)) {
                    return None;
                }
                let mut places = self.match_input(lookup, buffer, i, count, |k, g| covered(input_at + 2 * k, g))?;
                if !self.match_lookahead(lookup, buffer, *places.last()?, ahead, |k, g| covered(ahead_at + 2 * k, g)) {
                    return None;
                }
                self.nested(table, buffer, &mut places, records_count_at + 2, records, depth)
            }
            _ => None,
        }
    }

    // ---- GPOS --------------------------------------------------------

    /// A ValueRecord of `format` at `at`: (x placement, y placement, x
    /// advance, y advance) and its size. Device tables are not read.
    fn value(&self, format: u16, at: usize) -> Option<([i32; 4], usize)> {
        let mut values = [0i32; 4];
        let mut size = 0;
        for bit in 0..8 {
            if format & (1 << bit) != 0 {
                if bit < 4 {
                    values[bit] = i32::from(i16_at(self.data, at + size)?);
                }
                size += 2;
            }
        }
        Some((values, size))
    }

    fn adjust(position: &mut Position, values: [i32; 4]) {
        position.x_offset += values[0];
        position.y_offset += values[1];
        position.x_advance += values[2];
        position.y_advance += values[3];
    }

    fn single_position(&self, sub: usize, buffer: &mut Buffer, i: usize) -> Option<usize> {
        let d = self.data;
        let index = coverage(d, offset16(d, sub, sub + 2)?, buffer.info[i].glyph)?;
        let format = u16_at(d, sub + 4)?;
        let size = value_size(format);
        let at = match u16_at(d, sub)? {
            1 => sub + 6,
            2 => {
                if index >= u16_at(d, sub + 6)? as usize {
                    return None;
                }
                sub + 8 + size * index
            }
            _ => return None,
        };
        let (values, _) = self.value(format, at)?;
        Self::adjust(&mut buffer.pos[i], values);
        Some(i + 1)
    }

    fn pair(&self, lookup: &Lookup, sub: usize, buffer: &mut Buffer, i: usize) -> Option<usize> {
        let d = self.data;
        let first = buffer.info[i].glyph;
        let index = coverage(d, offset16(d, sub, sub + 2)?, first)?;
        let j = self.next(lookup, buffer, i)?;
        let second = buffer.info[j].glyph;
        let (format1, format2) = (u16_at(d, sub + 4)?, u16_at(d, sub + 6)?);
        let (size1, size2) = (value_size(format1), value_size(format2));
        let record_at = match u16_at(d, sub)? {
            1 => {
                if index >= u16_at(d, sub + 8)? as usize {
                    return None;
                }
                let set = offset16(d, sub, sub + 10 + 2 * index)?;
                let count = u16_at(d, set)? as usize;
                let record = 2 + size1 + size2;
                (0..count).find_map(|n| {
                    let at = set + 2 + record * n;
                    (u16_at(d, at)? == second).then_some(at + 2)
                })?
            }
            2 => {
                let class1 = class_of(d, offset16(d, sub, sub + 8), first) as usize;
                let class2 = class_of(d, offset16(d, sub, sub + 10), second) as usize;
                let (count1, count2) = (u16_at(d, sub + 12)? as usize, u16_at(d, sub + 14)? as usize);
                if class1 >= count1 || class2 >= count2 {
                    return None;
                }
                sub + 16 + (class1 * count2 + class2) * (size1 + size2)
            }
            _ => return None,
        };
        let (values1, _) = self.value(format1, record_at)?;
        let (values2, _) = self.value(format2, record_at + size1)?;
        Self::adjust(&mut buffer.pos[i], values1);
        Self::adjust(&mut buffer.pos[j], values2);
        Some(if format2 == 0 { j } else { j + 1 })
    }

    /// An anchor's (x, y).
    fn anchor(&self, at: usize) -> Option<(i32, i32)> {
        Some((i32::from(i16_at(self.data, at + 2)?), i32::from(i16_at(self.data, at + 4)?)))
    }

    fn mark_to(&self, lookup: &Lookup, sub: usize, buffer: &mut Buffer, i: usize, kind: Attach) -> Option<usize> {
        let d = self.data;
        if u16_at(d, sub)? != 1 || buffer.info[i].class != MARK {
            return None;
        }
        let mark_index = coverage(d, offset16(d, sub, sub + 2)?, buffer.info[i].glyph)?;
        // What it goes on: the glyph before it - for a mark on a base or
        // a ligature, the first before it that is not a mark.
        let target = match kind {
            Attach::Mark => self.previous(lookup, buffer, i)?,
            _ => (0..i).rev().find(|&j| buffer.info[j].class != MARK)?,
        };
        if kind == Attach::Mark && buffer.info[target].class != MARK {
            return None;
        }
        let target_index = coverage(d, offset16(d, sub, sub + 4)?, buffer.info[target].glyph)?;
        let classes = u16_at(d, sub + 6)? as usize;
        let marks = offset16(d, sub, sub + 8)?;
        let targets = offset16(d, sub, sub + 10)?;
        if mark_index >= u16_at(d, marks)? as usize {
            return None;
        }
        let record = marks + 2 + 4 * mark_index;
        let class = u16_at(d, record)? as usize;
        if class >= classes {
            return None;
        }
        let mark_anchor = self.anchor(offset16(d, marks, record + 2)?)?;
        let target_anchor = match kind {
            Attach::Ligature => {
                if target_index >= u16_at(d, targets)? as usize {
                    return None;
                }
                let attach = offset16(d, targets, targets + 2 + 2 * target_index)?;
                let components = u16_at(d, attach)? as usize;
                if components == 0 {
                    return None;
                }
                // On the last component (a mark after the ligature).
                let component = components - 1;
                self.anchor(offset16(d, attach, attach + 2 + 2 * (component * classes + class))?)?
            }
            _ => {
                if target_index >= u16_at(d, targets)? as usize {
                    return None;
                }
                self.anchor(offset16(d, targets, targets + 2 + 2 * (target_index * classes + class))?)?
            }
        };
        let position = &mut buffer.pos[i];
        position.x_offset = target_anchor.0 - mark_anchor.0;
        position.y_offset = target_anchor.1 - mark_anchor.1;
        position.attached = Some(target);
        Some(i + 1)
    }
}

/// A ValueRecord's size: two bytes for each bit of its format.
fn value_size(format: u16) -> usize {
    (format & 0xFF).count_ones() as usize * 2
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attach {
    Base,
    Ligature,
    Mark,
}

impl Buffer {
    /// The run finished: marks take no room (GDEF says which glyphs are
    /// marks), and each attached mark's offset is made relative to its
    /// own pen position - its target's offset, less the advances
    /// between them.
    pub fn finish(&mut self, zero_marks: bool) {
        if zero_marks {
            for (info, pos) in self.info.iter().zip(self.pos.iter_mut()) {
                if info.class == MARK {
                    pos.x_advance = 0;
                    pos.y_advance = 0;
                }
            }
        }
        for i in 0..self.pos.len() {
            let Some(target) = self.pos[i].attached else { continue };
            if target >= i {
                continue;
            }
            let between: i32 = self.pos[target..i].iter().map(|p| p.x_advance).sum();
            let (tx, ty) = (self.pos[target].x_offset, self.pos[target].y_offset);
            let pos = &mut self.pos[i];
            pos.x_offset += tx - between;
            pos.y_offset += ty;
        }
    }
}

#[cfg(test)]
mod tests {
    //! The lookups the fonts TheTaaJ carries do not use (the shaping test,
    //! `shape::tests`, covers the rest): each in a table made here, as
    //! the OpenType specification lays it out.
    use super::*;

    fn be(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    fn coverage1(glyphs: &[u16]) -> Vec<u8> {
        let mut v = be(&[1, glyphs.len() as u16]);
        v.extend(be(glyphs));
        v
    }

    /// Subtables laid one after another behind a header of `fields`, each
    /// field `None` taking the offset of the next part.
    fn parts(fields: &[Option<u16>], parts: &[Vec<u8>]) -> Vec<u8> {
        let mut at = 2 * fields.len();
        let mut offsets = parts.iter().map(|p| {
            let here = at;
            at += p.len();
            here as u16
        });
        let mut out = be(&fields.iter().map(|f| f.unwrap_or_else(|| offsets.next().expect("a part for each offset"))).collect::<Vec<_>>());
        for p in parts {
            out.extend(p);
        }
        out
    }

    /// A GSUB or GPOS table: script `latn` (its default language), one
    /// feature `test` with every lookup; each lookup (kind, flags, its
    /// subtables).
    fn table(lookups: &[(u16, u16, Vec<Vec<u8>>)]) -> Vec<u8> {
        let n = lookups.len() as u16;
        let mut scripts = be(&[1]);
        scripts.extend(b"latn");
        scripts.extend(be(&[8, 4, 0, 0, 0xFFFF, 1, 0]));
        let mut features = be(&[1]);
        features.extend(b"test");
        features.extend(be(&[8, 0, n]));
        features.extend(be(&(0..n).collect::<Vec<_>>()));
        let tables: Vec<Vec<u8>> = lookups
            .iter()
            .map(|(kind, flags, subtables)| {
                let mut fields = vec![Some(*kind), Some(*flags), Some(subtables.len() as u16)];
                fields.extend(subtables.iter().map(|_| None));
                parts(&fields, subtables)
            })
            .collect();
        let mut fields = vec![Some(n)];
        fields.extend(tables.iter().map(|_| None));
        let list = parts(&fields, &tables);
        parts(&[Some(1), Some(0), None, None, None], &[scripts, features, list])
    }

    fn buffer(glyphs: &[(u16, u8)]) -> Buffer {
        Buffer {
            info: glyphs.iter().map(|&(glyph, class)| Info { glyph, class, mask: 1, ..Info::default() }).collect(),
            pos: vec![Position::default(); glyphs.len()],
        }
    }

    fn glyphs(buffer: &Buffer) -> Vec<u16> {
        buffer.info.iter().map(|i| i.glyph).collect()
    }

    fn all(n: u16) -> Vec<Step> {
        (0..n).map(|lookup| Step { lookup, mask: 1 }).collect()
    }

    /// Single, format 1: `from` + `delta`.
    fn single(from: u16, delta: u16) -> Vec<u8> {
        parts(&[Some(1), None, Some(delta)], &[coverage1(&[from])])
    }

    #[test]
    fn multiple_alternate_extension_and_context_format_3() {
        let gsub = table(&[
            // 0: multiple - 10 becomes 11 12.
            (2, 0, vec![parts(&[Some(1), None, Some(1), None], &[coverage1(&[10]), be(&[2, 11, 12])])]),
            // 1: alternate - 20's first alternate, 21.
            (3, 0, vec![parts(&[Some(1), None, Some(1), None], &[coverage1(&[20]), be(&[2, 21, 22])])]),
            // 2: an extension holding a single substitution, 30 to 31.
            (7, 0, vec![[be(&[1, 1, 0, 8]), single(30, 1)].concat()]),
            // 3: (only from 4) 41 to 42.
            (1, 0, vec![single(41, 1)]),
            // 4: context, format 3: 40 then 41 - the second by lookup 3.
            // (Its record, sequence 1 by lookup 3, follows the two
            // coverage offsets: they point past it, to 14 and 20.)
            (5, 0, vec![[be(&[3, 2, 1, 14, 20, 1, 3]), coverage1(&[40]), coverage1(&[41])].concat()]),
        ]);
        let layout = Layout::new(&gsub, None, Some(0), None);
        let mut b = buffer(&[(10, 0), (5, 0), (20, 0), (30, 0)]);
        layout.apply(Table::Gsub, &all(3), &mut b);
        assert_eq!(glyphs(&b), [11, 12, 5, 21, 31]);
        assert_eq!(b.pos.len(), 5);
        let mut b = buffer(&[(40, 0), (41, 0), (41, 0)]);
        layout.apply(Table::Gsub, &[Step { lookup: 4, mask: 1 }], &mut b);
        assert_eq!(glyphs(&b), [40, 42, 41], "only the 41 after a 40");
        assert!(layout.would_substitute(&[0], &[10]) && !layout.would_substitute(&[0], &[11]));
        // The script and the feature.
        assert_eq!(layout.script(Table::Gsub, &[b"deva", b"latn"]), Some(*b"latn"));
        assert_eq!(layout.script(Table::Gsub, &[b"deva"]), None);
        assert_eq!(layout.feature_lookups(Table::Gsub, &[b"latn"], b"test"), [0, 1, 2, 3, 4]);
        assert!(layout.feature_lookups(Table::Gsub, &[b"latn"], b"none").is_empty());
        assert!(layout.has(Table::Gsub) && !layout.has(Table::Gpos));
    }

    #[test]
    fn single_positions_an_extension_and_a_mark_on_a_ligature() {
        // Single, format 1: x placement 10, x advance 20 for 50.
        let one = parts(&[Some(1), None, Some(0b101), Some(10), Some(20)], &[coverage1(&[50])]);
        // Single, format 2: x advance 7 for 51, 9 for 52.
        let two = parts(&[Some(2), None, Some(0b100), Some(2), Some(7), Some(9)], &[coverage1(&[51, 52])]);
        // Mark to ligature: mark 60 (anchor 5, 5) on ligature 61, whose
        // two components' anchors are (100, 200) and (300, 400): a mark
        // after the ligature goes on its last.
        let marks = parts(&[Some(1), Some(0), None], &[be(&[1, 5, 5])]);
        let attach = parts(&[Some(2), None, None], &[be(&[1, 100, 200]), be(&[1, 300, 400])]);
        let ligatures = parts(&[Some(1), None], &[attach]);
        let to_ligature = parts(&[Some(1), None, None, Some(1), None, None], &[coverage1(&[60]), coverage1(&[61]), marks, ligatures]);
        let gpos = table(&[
            (1, 0, vec![one]),
            (1, 0, vec![two]),
            (5, 0, vec![to_ligature]),
            // An extension holding a single positioning: y advance 3 for 70.
            (9, 0, vec![[be(&[1, 1, 0, 8]), parts(&[Some(1), None, Some(0b1000), Some(3)], &[coverage1(&[70])])].concat()]),
        ]);
        let layout = Layout::new(&gpos, None, None, Some(0));
        let mut b = buffer(&[(50, BASE), (51, BASE), (52, BASE), (61, LIGATURE), (60, MARK), (70, BASE)]);
        layout.apply(Table::Gpos, &all(4), &mut b);
        assert_eq!((b.pos[0].x_offset, b.pos[0].x_advance), (10, 20));
        assert_eq!((b.pos[1].x_advance, b.pos[2].x_advance), (7, 9));
        assert_eq!((b.pos[4].x_offset, b.pos[4].y_offset, b.pos[4].attached), (295, 395, Some(3)));
        assert_eq!(b.pos[5].y_advance, 3);
        // A mark with no ligature before it: not placed.
        let mut b = buffer(&[(60, MARK)]);
        layout.apply(Table::Gpos, &all(4), &mut b);
        assert_eq!(b.pos[0].attached, None);
    }
}
