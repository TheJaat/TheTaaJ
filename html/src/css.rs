//! A CSS subset (browse-2, K235's next step): the style sheets of a page
//! - its `<style>` elements, and each element's `style` attribute - read
//! and applied to its elements, as CSS's cascade does for the parts a
//! small reader needs. Selectors: a type (`p`), a class (`.note`), an id
//! (`#top`), compounds of them (`p.note#top`), lists (`h1, h2`) and the
//! descendant combinator (`nav a`). Properties: `color`,
//! `background`/`background-color`, `font-size`, `font-weight`,
//! `margin` and `padding` (and their sides), `display` (block, inline,
//! none) and `width`. The rest is read past: an unknown property, a
//! value that is not understood, an at-rule (`@media { ... }`) - as a
//! browser ignores what it does not know. Which rule wins: the higher
//! specificity (ids, then classes, then types), then the later; an
//! element's own `style` over every sheet. `!important` is not read.

use crate::dom::{Document, Id, Kind};
use alloc::string::String;
use alloc::vec::Vec;

/// A length as written: pixels, ems (hundredths: 150 is 1.5em), a
/// percentage (of the containing block's width, or the parent's font
/// size), or auto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
    Px(i32),
    /// Hundredths of the element's font size (of the parent's, for
    /// `font-size` itself).
    Em(i32),
    Percent(i32),
    Auto,
}

impl Length {
    /// In pixels, for a font of `font` pixels and a containing block
    /// `width` wide; auto is None.
    pub fn px(self, font: i32, width: i32) -> Option<i32> {
        match self {
            Length::Px(px) => Some(px),
            Length::Em(hundredths) => Some(font * hundredths / 100),
            Length::Percent(p) => Some(width * p / 100),
            Length::Auto => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    None,
}

/// What the cascade gave one element: None where nothing said.
/// Colours are 0xRRGGBB. The sides are top, right, bottom, left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Computed {
    pub color: Option<u32>,
    pub background: Option<u32>,
    pub font_size: Option<Length>,
    pub bold: Option<bool>,
    pub margin: [Option<Length>; 4],
    pub padding: [Option<Length>; 4],
    pub display: Option<Display>,
    pub width: Option<Length>,
}

/// One part of a selector: what one element must be.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Compound {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    /// Outermost first; the last is the element the rule styles.
    selector: Vec<Compound>,
    /// (ids, classes, types).
    specificity: (u32, u32, u32),
    declarations: Vec<(String, String)>,
}

/// A page's style sheets, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sheet {
    rules: Vec<Rule>,
}

impl Sheet {
    /// The rules of `text`, added after those already read.
    pub fn add(&mut self, text: &str) {
        let text = without_comments(text);
        let mut rest = text.as_str();
        while let Some(open) = rest.find('{') {
            let prelude = rest[..open].trim();
            let Some((body, after)) = block(&rest[open..]) else { break };
            rest = after;
            if prelude.starts_with('@') {
                continue; // @media, @font-face ...: read past
            }
            let declarations = declarations(body);
            for one in prelude.split(',') {
                if let Some(selector) = selector(one) {
                    let specificity = selector.iter().fold((0, 0, 0), |(a, b, c), s| (a + u32::from(s.id.is_some()), b + s.classes.len() as u32, c + u32::from(s.tag.is_some())));
                    self.rules.push(Rule { selector, specificity, declarations: declarations.clone() });
                }
            }
        }
    }

    /// The sheets of a document: every `<style>` element's text, in order.
    pub fn of(document: &Document) -> Sheet {
        let mut sheet = Sheet::default();
        sheet.add_styles(document);
        sheet
    }

    /// Every `<style>` element's text, after what is already read (the
    /// linked sheets, which the caller reads: `linked`).
    pub fn add_styles(&mut self, document: &Document) {
        for (id, node) in document.nodes.iter().enumerate() {
            if matches!(&node.kind, Kind::Element { name, .. } if name == "style") {
                self.add(&document.text(id));
            }
        }
    }

    /// The `href`s of a document's linked style sheets
    /// (`<link rel="stylesheet" href=...>`), in order: for the caller to
    /// read, `add`, then `add_styles`.
    pub fn linked(document: &Document) -> Vec<String> {
        (0..document.nodes.len())
            .filter(|&id| document.name(id) == Some("link") && document.attribute(id, "rel").is_some_and(|rel| rel.split_ascii_whitespace().any(|r| r.eq_ignore_ascii_case("stylesheet"))))
            .filter_map(|id| document.attribute(id, "href").map(String::from))
            .collect()
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Every element's computed style, by node id (text nodes: empty).
    pub fn compute(&self, document: &Document) -> Vec<Computed> {
        let mut out = Vec::with_capacity(document.nodes.len());
        let mut matched: Vec<(u32, u32, u32, usize)> = Vec::new();
        for id in 0..document.nodes.len() {
            let mut computed = Computed::default();
            if document.name(id).is_some() {
                matched.clear();
                for (order, rule) in self.rules.iter().enumerate() {
                    if matches(document, id, &rule.selector) {
                        let (a, b, c) = rule.specificity;
                        matched.push((a, b, c, order));
                    }
                }
                matched.sort_unstable();
                for &(_, _, _, order) in &matched {
                    for (property, value) in &self.rules[order].declarations {
                        apply(&mut computed, property, value);
                    }
                }
                if let Some(own) = document.attribute(id, "style") {
                    for (property, value) in declarations(own) {
                        apply(&mut computed, &property, &value);
                    }
                }
            }
            out.push(computed);
        }
        out
    }
}

fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..].find("*/").map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    out.push_str(rest);
    out
}

/// `text` starts with "{": what is inside its matching "}", and what is
/// after it. None if it is not closed (the rest is dropped, as CSS does
/// at the end of a sheet - here, not applied).
fn block(text: &str) -> Option<(&str, &str)> {
    let mut depth = 0;
    for (at, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[1..at], &text[at + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// "a: b; c: d" as (name, value) pairs, names lower case.
fn declarations(body: &str) -> Vec<(String, String)> {
    body.split(';')
        .filter_map(|one| {
            let (name, value) = one.split_once(':')?;
            let (name, value) = (name.trim(), value.trim());
            (!name.is_empty() && !value.is_empty()).then(|| (name.to_ascii_lowercase(), String::from(value)))
        })
        .collect()
}

/// A selector of compounds and spaces; None for anything else (`>`, `+`,
/// `~`, attributes, pseudo-classes): such a rule applies to nothing.
fn selector(text: &str) -> Option<Vec<Compound>> {
    let mut parts = Vec::new();
    for word in text.split_ascii_whitespace() {
        let mut compound = Compound::default();
        let mut rest = word;
        let name_end = |s: &str| s.find(['.', '#']).unwrap_or(s.len());
        let end = name_end(rest);
        if end > 0 {
            let tag = &rest[..end];
            if tag != "*" {
                if !tag.chars().all(|c| c.is_ascii_alphanumeric()) {
                    return None;
                }
                compound.tag = Some(tag.to_ascii_lowercase());
            }
            rest = &rest[end..];
        }
        while let Some(kind) = rest.chars().next() {
            let end = name_end(&rest[1..]) + 1;
            let name = &rest[1..end];
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return None;
            }
            match kind {
                '.' => compound.classes.push(String::from(name)),
                _ => compound.id = Some(String::from(name)),
            }
            rest = &rest[end..];
        }
        parts.push(compound);
    }
    (!parts.is_empty()).then_some(parts)
}

fn is(document: &Document, id: Id, compound: &Compound) -> bool {
    let Some(name) = document.name(id) else { return false };
    if compound.tag.as_deref().is_some_and(|tag| tag != name) {
        return false;
    }
    if compound.id.as_deref().is_some_and(|want| document.attribute(id, "id") != Some(want)) {
        return false;
    }
    let classes = document.attribute(id, "class").unwrap_or("");
    compound.classes.iter().all(|want| classes.split_ascii_whitespace().any(|c| c == want))
}

/// The last compound is the element; each one before it some ancestor,
/// outward in order.
fn matches(document: &Document, id: Id, selector: &[Compound]) -> bool {
    let Some((last, before)) = selector.split_last() else { return false };
    if !is(document, id, last) {
        return false;
    }
    let mut at = document.nodes[id].parent;
    for compound in before.iter().rev() {
        loop {
            let Some(ancestor) = at else { return false };
            at = document.nodes[ancestor].parent;
            if is(document, ancestor, compound) {
                break;
            }
        }
    }
    true
}

/// A length; None if it is not one.
pub fn length(value: &str) -> Option<Length> {
    let value = value.trim().to_ascii_lowercase();
    if value == "auto" {
        return Some(Length::Auto);
    }
    let (number, unit) = value.split_at(value.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(value.len()));
    let hundredths = hundredths(number)?;
    match unit {
        "px" => Some(Length::Px(hundredths / 100)),
        "em" | "rem" => Some(Length::Em(hundredths)),
        "%" => Some(Length::Percent(hundredths / 100)),
        "pt" => Some(Length::Px(hundredths * 4 / 300)),
        "" if hundredths == 0 => Some(Length::Px(0)),
        _ => None,
    }
}

/// "1.5" as 150; None if not a number.
fn hundredths(number: &str) -> Option<i32> {
    let (negative, number) = number.strip_prefix('-').map_or((false, number), |n| (true, n));
    let (whole, part) = number.split_once('.').unwrap_or((number, ""));
    if whole.is_empty() && part.is_empty() {
        return None;
    }
    let whole: i32 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let mut part_digits = part.bytes();
    let mut fraction = 0;
    for scale in [10, 1] {
        match part_digits.next() {
            Some(d @ b'0'..=b'9') => fraction += i32::from(d - b'0') * scale,
            Some(_) => return None,
            None => {}
        }
    }
    let value = whole.checked_mul(100)?.checked_add(fraction)?;
    Some(if negative { -value } else { value })
}

/// A colour: #rgb, #rrggbb, rgb(r, g, b), or one of the basic names.
pub fn colour(value: &str) -> Option<u32> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(hex) = value.strip_prefix('#') {
        let digits = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            3 => Some(((digits >> 8) & 0xF) * 0x110000 + ((digits >> 4) & 0xF) * 0x1100 + (digits & 0xF) * 0x11),
            6 => Some(digits),
            _ => None,
        };
    }
    if let Some(inside) = value.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
        let mut rgb = 0u32;
        let mut parts = inside.split(',');
        for _ in 0..3 {
            let part: u32 = parts.next()?.trim().parse().ok()?;
            rgb = (rgb << 8) | part.min(255);
        }
        return parts.next().is_none().then_some(rgb);
    }
    Some(match value.as_str() {
        "black" => 0x000000,
        "white" => 0xFFFFFF,
        "red" => 0xFF0000,
        "green" => 0x008000,
        "lime" => 0x00FF00,
        "blue" => 0x0000FF,
        "navy" => 0x000080,
        "yellow" => 0xFFFF00,
        "orange" => 0xFFA500,
        "purple" => 0x800080,
        "maroon" => 0x800000,
        "teal" => 0x008080,
        "olive" => 0x808000,
        "aqua" | "cyan" => 0x00FFFF,
        "fuchsia" | "magenta" => 0xFF00FF,
        "silver" => 0xC0C0C0,
        "gray" | "grey" => 0x808080,
        _ => return None,
    })
}

/// The four sides of `margin: 1px 2px` and its kin, as CSS spreads one
/// to four values: top, right, bottom, left.
fn sides(value: &str) -> Option<[Length; 4]> {
    let values: Option<Vec<Length>> = value.split_ascii_whitespace().map(length).collect();
    match values?.as_slice() {
        &[a] => Some([a, a, a, a]),
        &[a, b] => Some([a, b, a, b]),
        &[a, b, c] => Some([a, b, c, b]),
        &[a, b, c, d] => Some([a, b, c, d]),
        _ => None,
    }
}

fn apply(computed: &mut Computed, property: &str, value: &str) {
    const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
    match property {
        "color" => computed.color = colour(value).or(computed.color),
        // The shorthand's first colour (an image or a position is read
        // past).
        "background" | "background-color" => {
            if let Some(c) = value.split_ascii_whitespace().find_map(colour) {
                computed.background = Some(c);
            }
        }
        "font-size" => {
            let size = match value.trim() {
                "small" => Some(Length::Px(13)),
                "medium" => Some(Length::Px(16)),
                "large" => Some(Length::Px(18)),
                "x-large" => Some(Length::Px(24)),
                "xx-large" => Some(Length::Px(32)),
                other => length(other),
            };
            computed.font_size = size.or(computed.font_size);
        }
        "font-weight" => {
            computed.bold = match value.trim() {
                "bold" | "bolder" => Some(true),
                "normal" | "lighter" => Some(false),
                number => number.parse::<u32>().ok().map(|w| w >= 600).or(computed.bold),
            }
        }
        "margin" => {
            if let Some(all) = sides(value) {
                computed.margin = all.map(Some);
            }
        }
        "padding" => {
            if let Some(all) = sides(value) {
                computed.padding = all.map(Some);
            }
        }
        "display" => {
            computed.display = match value.trim() {
                "block" | "list-item" | "flex" | "grid" => Some(Display::Block),
                "inline" | "inline-block" => Some(Display::Inline),
                "none" => Some(Display::None),
                _ => computed.display,
            }
        }
        "width" => computed.width = length(value).or(computed.width),
        _ => {
            for (n, side) in SIDES.iter().enumerate() {
                if property.strip_prefix("margin-") == Some(side) {
                    computed.margin[n] = length(value).or(computed.margin[n]);
                }
                if property.strip_prefix("padding-") == Some(side) {
                    computed.padding[n] = length(value).or(computed.padding[n]);
                }
            }
        }
    }
}
