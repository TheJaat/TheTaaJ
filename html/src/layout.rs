//! Block and inline layout (K235's first step): a document's body as
//! lines of words, at a width - what CSS's normal flow does with a
//! browser's default style sheet, for the elements pages are made of.
//! Blocks stack down the page with their margins (collapsed: the larger
//! of two that meet); inside one, words are set on lines and wrapped at
//! the width; `pre` keeps its lines; lists are indented, with bullets
//! or numbers; headings are bigger; links are coloured, underlined and
//! kept, with where they are, to be clicked or chosen by keys. Over
//! those defaults, the page's own CSS (browse-2, `css`): colours, a
//! block's background, font sizes and weights, margins and padding,
//! display and width. Pictures (`img`) are set inline at their size -
//! the caller says what a picture's natural size is (`Pictures`). The
//! text is measured by the caller (`Measure`): the layout has no font
//! in it.

use crate::css::{self, Computed, Sheet};
use crate::dom::{Document, Id, Kind};
use alloc::string::String;
use alloc::vec::Vec;

/// How the text is drawn: what a style sheet's colours would choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Text,
    Heading,
    Link,
    Code,
    /// A list's bullet or number.
    Marker,
}

/// What is to be drawn, where (y down from the page's top).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// A run of text on one line: its left, its line's top, its scale
    /// (the font's pixels: 2 for the body's text), its ink, and the link
    /// it is part of (an index in `Layout::links`).
    /// `color`: the page's CSS colour (0xRRGGBB), if it gave one -
    /// over the ink's; `bold`: drawn bold.
    Text { x: i32, y: i32, text: String, scale: u32, ink: Ink, link: Option<usize>, color: Option<u32>, bold: bool },
    /// A horizontal rule (`hr`), or a link's underline.
    Rule { x: i32, y: i32, width: u32 },
    /// A block's background (CSS), under what is in it: before it in
    /// the items.
    Box { x: i32, y: i32, width: u32, height: u32, color: u32 },
    /// A picture (`img`), `width` x `height` at its place; `src` as the
    /// page wrote it.
    Image { x: i32, y: i32, width: u32, height: u32, src: String, link: Option<usize> },
    /// A form's field (browse-3): its box; what it shows is the
    /// reader's (`Layout::fields[field]`, its value as typed).
    Field { x: i32, y: i32, width: u32, height: u32, field: usize },
}

/// A form (browse-3): where its answers go, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    /// As the page wrote it; empty is the page itself.
    pub action: String,
    /// `method="post"`: a body to send, which this reader does not yet
    /// do (GET only: docs/browser.md).
    pub post: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// A line of text (`text`, `search`, `email`, `url`, `tel`, `number`).
    Text,
    /// Text shown as stars.
    Password,
    /// Sent, never shown.
    Hidden,
    /// A button that sends its form.
    Submit,
}

/// An `<input>`: what it is, its name and first value, its form, and
/// where it is drawn (for a click).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub kind: FieldKind,
    pub name: String,
    pub value: String,
    pub form: Option<usize>,
    pub boxes: Vec<(i32, i32, u32, u32)>,
}

/// What Tab goes to next, in the page's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Link(usize),
    Field(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub href: String,
    /// Where its text is: x, y, width, height - for a click.
    pub boxes: Vec<(i32, i32, u32, u32)>,
}

pub struct Layout {
    pub items: Vec<Item>,
    pub links: Vec<Link>,
    /// Its forms and their fields (browse-3), and the links and fields
    /// in the page's order, for Tab.
    pub forms: Vec<Form>,
    pub fields: Vec<Field>,
    pub order: Vec<Target>,
    /// The page's height, to scroll by.
    pub height: u32,
    pub title: Option<String>,
    /// Words set, for the log.
    pub words: usize,
}

/// The text's width in pixels at a scale: the caller's font's.
pub type Measure<'m> = &'m dyn Fn(&str, u32) -> u32;

/// A picture's natural size, by its `src` as written; None if there is
/// none to show (then its `alt` text is set in its place).
pub type Pictures<'p> = &'p dyn Fn(&str) -> Option<(u32, u32)>;

/// Pixels of font per step of scale: the body's 2 is CSS's 16px.
pub const FONT_PX: u32 = 8;

/// The body's scale; headings' are bigger.
pub const BODY: u32 = 2;
/// The page's margin, and a list's or a quote's indent.
pub const MARGIN: i32 = 12;
pub const INDENT: i32 = 28;

/// The height of a line of text at a scale.
pub fn line_height(scale: u32) -> u32 {
    10 * scale + 2
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Display {
    None,
    Block,
    Inline,
    ListItem,
}

fn display(name: &str) -> Display {
    match name {
        "head" | "title" | "script" | "style" | "meta" | "link" | "template" | "noscript" | "base" => Display::None,
        "li" => Display::ListItem,
        "html" | "body" | "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog" | "dir" | "div" | "dl" | "dt" | "dd" | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hgroup" | "hr" | "main" | "menu" | "nav" | "ol" | "p" | "pre" | "section" | "summary" | "table" | "thead" | "tbody" | "tfoot" | "tr" | "ul" | "caption" => Display::Block,
        _ => Display::Inline,
    }
}

/// The margin above and below a block, in lines of its text.
fn margin(name: &str) -> u32 {
    match name {
        "p" | "ul" | "ol" | "dl" | "pre" | "blockquote" | "table" | "figure" | "hr" => line_height(BODY) / 2,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => line_height(BODY) * 2 / 3,
        _ => 0,
    }
}

fn heading_scale(name: &str) -> Option<u32> {
    match name {
        "h1" => Some(4),
        "h2" => Some(3),
        "h3" | "h4" | "h5" | "h6" => Some(BODY),
        _ => None,
    }
}

/// The style inherited down the tree.
#[derive(Clone, Copy)]
struct Style {
    scale: u32,
    ink: Ink,
    link: Option<usize>,
    pre: bool,
    left: i32,
    /// Where lines wrap: the containing block's right edge, less its
    /// padding.
    right: i32,
    color: Option<u32>,
    bold: bool,
}

/// One line being set: its words so far.
struct Line {
    items: Vec<Item>,
    x: i32,
    height: u32,
    /// A space is owed before the next word (white space seen).
    space: bool,
}

struct Flow<'m> {
    measure: Measure<'m>,
    pictures: Pictures<'m>,
    /// Each node's CSS (by id).
    styles: Vec<Computed>,
    y: i32,
    /// The margin owed below the last block, collapsed with the next.
    margin: u32,
    line: Line,
    items: Vec<Item>,
    links: Vec<Link>,
    forms: Vec<Form>,
    fields: Vec<Field>,
    order: Vec<Target>,
    /// The form being walked through, if any.
    form: Option<usize>,
    words: usize,
}

impl Flow<'_> {
    fn new_line(&mut self, left: i32) {
        self.line = Line { items: Vec::new(), x: left, height: 0, space: false };
    }

    /// The line set, if it has anything: its words moved to the page,
    /// all on one baseline - their tops put so that each's bottom is the
    /// line's.
    fn finish_line(&mut self, left: i32) {
        if self.line.items.is_empty() {
            self.line.x = left;
            self.line.space = false;
            return;
        }
        if self.margin > 0 {
            self.y += self.margin as i32;
            self.margin = 0;
        }
        let height = self.line.height;
        for mut item in core::mem::take(&mut self.line.items) {
            if let Item::Text { y, scale, link, x, ref text, .. } = &mut item {
                let own = line_height(*scale);
                *y = self.y + (height - own) as i32;
                if let Some(link) = *link {
                    let width = (self.measure)(text, *scale);
                    self.links[link].boxes.push((*x, *y, width, own));
                    self.items.push(Item::Rule { x: *x, y: *y + own as i32 - 2, width });
                }
            }
            if let Item::Image { x, y, width, height: own, link, .. } = &mut item {
                *y = self.y + (height - *own) as i32;
                if let Some(link) = *link {
                    self.links[link].boxes.push((*x, *y, *width, *own));
                }
            }
            if let Item::Field { x, y, width, height: own, field } = &mut item {
                *y = self.y + (height - *own) as i32;
                self.fields[*field].boxes.push((*x, *y, *width, *own));
            }
            self.items.push(item);
        }
        self.y += height as i32;
        self.new_line(left);
    }

    /// A block begins or ends: the line before it ended, and its margin
    /// owed (the larger of two that meet).
    fn block_edge(&mut self, left: i32, margin: u32) {
        self.finish_line(left);
        self.margin = self.margin.max(margin);
    }

    /// Words onto the line, wrapping at the width.
    fn text(&mut self, text: &str, style: Style) {
        if style.pre {
            // Kept as written: each line its own, never wrapped.
            let mut first = true;
            for line in text.split('\n') {
                if !first {
                    self.line.height = self.line.height.max(line_height(style.scale));
                    self.finish_line(style.left);
                    // An empty line still takes its height.
                    if self.line.items.is_empty() && line.is_empty() {
                        self.y += line_height(style.scale) as i32;
                    }
                }
                first = false;
                if !line.is_empty() {
                    let line = line.replace('\t', "        ");
                    self.place(&line, style);
                    self.words += 1;
                }
            }
            return;
        }
        if text.starts_with(|c: char| c.is_ascii_whitespace()) {
            self.line.space = true;
        }
        let mut words = text.split_ascii_whitespace().peekable();
        while let Some(word) = words.next() {
            let space = if self.line.space && !self.line.items.is_empty() { (self.measure)(" ", style.scale) as i32 } else { 0 };
            let width = (self.measure)(word, style.scale) as i32;
            if !self.line.items.is_empty() && self.line.x + space + width > style.right {
                self.finish_line(style.left);
                self.place(word, style);
            } else {
                self.line.x += space;
                self.place(word, style);
            }
            self.words += 1;
            self.line.space = words.peek().is_some() || text.ends_with(|c: char| c.is_ascii_whitespace());
        }
    }

    fn place(&mut self, text: &str, style: Style) {
        let width = (self.measure)(text, style.scale) as i32;
        self.line.items.push(Item::Text { x: self.line.x, y: 0, text: String::from(text), scale: style.scale, ink: style.ink, link: style.link, color: style.color, bold: style.bold });
        self.line.x += width;
        self.line.height = self.line.height.max(line_height(style.scale));
        self.line.space = false;
    }

    /// A picture on the line, wrapped as a word is.
    fn picture(&mut self, src: &str, (width, height): (u32, u32), style: Style) {
        let space = if self.line.space && !self.line.items.is_empty() { (self.measure)(" ", style.scale) as i32 } else { 0 };
        if !self.line.items.is_empty() && self.line.x + space + width as i32 > style.right {
            self.finish_line(style.left);
        } else {
            self.line.x += space;
        }
        self.line.items.push(Item::Image { x: self.line.x, y: 0, width, height, src: String::from(src), link: style.link });
        self.line.x += width as i32;
        self.line.height = self.line.height.max(height);
        self.line.space = false;
    }

    /// A form's field on the line, as a picture is placed: a box.
    fn field(&mut self, field: usize, (width, height): (u32, u32), style: Style) {
        let space = if self.line.space && !self.line.items.is_empty() { (self.measure)(" ", style.scale) as i32 } else { 0 };
        if !self.line.items.is_empty() && self.line.x + space + width as i32 > style.right {
            self.finish_line(style.left);
        } else {
            self.line.x += space;
        }
        self.line.items.push(Item::Field { x: self.line.x, y: 0, width, height, field });
        self.line.x += width as i32;
        self.line.height = self.line.height.max(height);
        // A space after it, as after a word: fields side by side apart.
        self.line.space = true;
    }
}

/// The document laid out `width` pixels wide, with its own `<style>`s
/// and no pictures.
pub fn layout(document: &Document, width: u32, measure: Measure) -> Layout {
    layout_with(document, width, measure, &|_| None, &Sheet::of(document))
}

/// The document laid out `width` pixels wide in the style `sheet` says
/// (its linked sheets and its own, `Sheet::linked`/`add_styles`), its
/// pictures at the sizes `pictures` gives (browse-2).
pub fn layout_with(document: &Document, width: u32, measure: Measure, pictures: Pictures, sheet: &Sheet) -> Layout {
    let styles = sheet.compute(document);
    let mut flow = Flow { measure, pictures, styles, y: MARGIN, margin: 0, line: Line { items: Vec::new(), x: MARGIN, height: 0, space: false }, items: Vec::new(), links: Vec::new(), forms: Vec::new(), fields: Vec::new(), order: Vec::new(), form: None, words: 0 };
    let style = Style { scale: BODY, ink: Ink::Text, link: None, pre: false, left: MARGIN, right: width as i32 - MARGIN, color: None, bold: false };
    walk(document, document.body, style, &mut flow, &mut 0);
    flow.finish_line(MARGIN);
    let height = (flow.y + flow.margin as i32 + MARGIN) as u32;
    Layout { items: flow.items, links: flow.links, forms: flow.forms, fields: flow.fields, order: flow.order, height, title: document.title(), words: flow.words }
}

/// One node and what is in it. `number`: the place of the next list
/// item in its list.
fn walk(document: &Document, id: Id, style: Style, flow: &mut Flow, number: &mut u32) {
    match &document.nodes[id].kind {
        Kind::Text(text) => flow.text(text, style),
        Kind::Document => {}
        Kind::Element { name, .. } => {
            let name = name.as_str();
            let own = flow.styles.get(id).copied().unwrap_or_default();
            // The page's `display` over the default (a list item stays
            // one unless the page says otherwise).
            let kind = match (own.display, display(name)) {
                (Some(css::Display::None), _) => Display::None,
                (Some(css::Display::Block), Display::ListItem) => Display::ListItem,
                (Some(css::Display::Block), _) => Display::Block,
                (Some(css::Display::Inline), _) => Display::Inline,
                (None, default) => default,
            };
            if kind == Display::None {
                return;
            }
            let mut inner = style;
            match name {
                "a" => {
                    if let Some(href) = document.attribute(id, "href") {
                        flow.links.push(Link { href: String::from(href), boxes: Vec::new() });
                        inner.link = Some(flow.links.len() - 1);
                        flow.order.push(Target::Link(flow.links.len() - 1));
                        inner.ink = Ink::Link;
                    }
                }
                "form" => {
                    let action = String::from(document.attribute(id, "action").unwrap_or("").trim());
                    let post = document.attribute(id, "method").is_some_and(|m| m.trim().eq_ignore_ascii_case("post"));
                    flow.forms.push(Form { action, post });
                    flow.form = Some(flow.forms.len() - 1);
                }
                "input" => {
                    let kind = match document.attribute(id, "type").unwrap_or("text").trim().to_ascii_lowercase().as_str() {
                        "text" | "search" | "email" | "url" | "tel" | "number" => FieldKind::Text,
                        "password" => FieldKind::Password,
                        "hidden" => FieldKind::Hidden,
                        "submit" => FieldKind::Submit,
                        // Check boxes, radio buttons, files, ...: not yet
                        // (docs/browser.md), and not sent.
                        _ => return,
                    };
                    let name = String::from(document.attribute(id, "name").unwrap_or(""));
                    let given = document.attribute(id, "value").map(String::from);
                    let value = given.clone().unwrap_or_default();
                    flow.fields.push(Field { kind, name, value, form: flow.form, boxes: Vec::new() });
                    let n = flow.fields.len() - 1;
                    if kind == FieldKind::Hidden {
                        return;
                    }
                    flow.order.push(Target::Field(n));
                    // A text field as wide as its `size` in digits (20 if
                    // not said, as browsers have it); a button its label's
                    // width; both a line and a border tall.
                    let cell = (flow.measure)("0", style.scale).max(1);
                    let tall = line_height(style.scale) + 6;
                    let width = if kind == FieldKind::Submit {
                        let label = given.unwrap_or_else(|| String::from("Submit"));
                        let width = (flow.measure)(&label, style.scale) + 2 * cell;
                        flow.fields[n].value = label;
                        width
                    } else {
                        let size = document.attribute(id, "size").and_then(|s| s.trim().parse::<u32>().ok()).filter(|&s| s > 0).unwrap_or(20).min(80);
                        size * cell + 8
                    };
                    let room = (style.right - style.left).max(1) as u32;
                    flow.field(n, (width.min(room), tall), style);
                    flow.words += 1;
                    return;
                }
                "code" | "kbd" | "samp" | "tt" | "var" => inner.ink = Ink::Code,
                "pre" => {
                    inner.pre = true;
                    inner.ink = Ink::Code;
                }
                "b" | "strong" => {
                    if inner.ink == Ink::Text {
                        inner.ink = Ink::Heading;
                    }
                    inner.bold = true;
                }
                "ul" | "ol" | "blockquote" | "dd" | "menu" | "dir" => inner.left += INDENT,
                "br" => {
                    let height = flow.line.height.max(line_height(style.scale));
                    flow.line.height = height;
                    if flow.line.items.is_empty() {
                        flow.y += height as i32;
                    }
                    flow.finish_line(style.left);
                    return;
                }
                "hr" => {
                    flow.block_edge(style.left, margin(name));
                    flow.y += flow.margin as i32;
                    flow.margin = 0;
                    flow.items.push(Item::Rule { x: style.left, y: flow.y, width: (style.right - style.left).max(0) as u32 });
                    flow.y += 2;
                    flow.margin = margin(name);
                    return;
                }
                "img" => {
                    // At its size: the page's (width and height, or CSS's
                    // width) or the picture's own, the other side in
                    // proportion; never wider than the line.
                    let font = (style.scale * FONT_PX) as i32;
                    let room = (style.right - style.left).max(1) as u32;
                    let natural = document.attribute(id, "src").and_then(|src| (flow.pictures)(src).map(|size| (src, size)));
                    if let Some((src, (nw, nh))) = natural.filter(|(_, (w, h))| *w > 0 && *h > 0) {
                        let given = |key: &str| document.attribute(id, key).and_then(|v| v.trim().trim_end_matches("px").parse::<u32>().ok()).filter(|&v| v > 0);
                        let css_width = own.width.and_then(|w| w.px(font, room as i32)).filter(|&w| w > 0).map(|w| w as u32);
                        let (mut w, mut h) = match (css_width.or(given("width")), given("height")) {
                            (Some(w), Some(h)) => (w, h),
                            (Some(w), None) => (w, (u64::from(nh) * u64::from(w) / u64::from(nw)).max(1) as u32),
                            (None, Some(h)) => ((u64::from(nw) * u64::from(h) / u64::from(nh)).max(1) as u32, h),
                            (None, None) => (nw, nh),
                        };
                        if w > room {
                            h = (u64::from(h) * u64::from(room) / u64::from(w)).max(1) as u32;
                            w = room;
                        }
                        flow.picture(src, (w, h), inner);
                        flow.words += 1;
                        return;
                    }
                    // No picture: its alternative text, in brackets.
                    if let Some(alt) = document.attribute(id, "alt").filter(|a| !a.is_empty()) {
                        let mut text = String::from("[");
                        text.push_str(alt);
                        text.push(']');
                        flow.text(&text, inner);
                    }
                    return;
                }
                "td" | "th" => {
                    if name == "th" {
                        if inner.ink == Ink::Text {
                            inner.ink = Ink::Heading;
                        }
                        inner.bold = true;
                    }
                    // Cells side by side on their row's line, apart.
                    if !flow.line.items.is_empty() {
                        flow.line.x += (flow.measure)("   ", style.scale) as i32;
                    }
                }
                _ => {}
            }
            if let Some(scale) = heading_scale(name) {
                inner.scale = scale;
                inner.ink = Ink::Heading;
                inner.bold = true;
            }
            // The page's CSS over the defaults: the font, the colour.
            let parent_font = (style.scale * FONT_PX) as i32;
            if let Some(px) = own.font_size.and_then(|size| size.px(parent_font, parent_font)) {
                inner.scale = ((px.max(1) as u32 + FONT_PX / 2) / FONT_PX).clamp(1, 6);
            }
            if let Some(bold) = own.bold {
                inner.bold = bold;
            }
            if own.color.is_some() {
                inner.color = own.color;
            }
            // A block's box (CSS): its margins and padding, its width,
            // its background - the sides top, right, bottom, left.
            let font = (inner.scale * FONT_PX) as i32;
            let room = (style.right - style.left).max(0);
            let px = |length: Option<css::Length>| length.and_then(|l| l.px(font, room)).unwrap_or(0);
            let (margin_top, margin_bottom) = (own.margin[0].map_or(margin(name), |m| m.px(font, room).unwrap_or(0).max(0) as u32), own.margin[2].map_or(margin(name), |m| m.px(font, room).unwrap_or(0).max(0) as u32));
            let [pad_top, pad_right, pad_bottom, pad_left] = own.padding.map(|side| px(side).max(0));
            let (margin_left, margin_right) = (px(own.margin[3]), px(own.margin[1]));
            let blockish = matches!(kind, Display::Block | Display::ListItem);
            let mut boxed = None;
            if blockish {
                let outer_left = style.left + margin_left;
                inner.left += margin_left + pad_left;
                inner.right = style.right - margin_right - pad_right;
                if let Some(width) = own.width.and_then(|w| w.px(font, room)) {
                    inner.right = inner.right.min(inner.left + width.max(0));
                }
                if own.background.is_some() || pad_top > 0 || pad_bottom > 0 {
                    // The margin owed is taken now: the box starts below it.
                    flow.block_edge(style.left, margin_top);
                    flow.y += flow.margin as i32;
                    flow.margin = 0;
                    boxed = Some((flow.items.len(), flow.y, outer_left, inner.right + pad_right));
                    flow.y += pad_top;
                }
            }
            match kind {
                Display::Block | Display::ListItem => {
                    flow.block_edge(style.left, margin_top);
                    flow.new_line(inner.left);
                    if kind == Display::ListItem {
                        // The marker in the indent, left of the text.
                        *number += 1;
                        let ordered = document.nodes[id].parent.and_then(|p| document.name(p)) == Some("ol");
                        let marker = if ordered { alloc::format!("{number}.") } else { String::from("*") };
                        let width = (flow.measure)(&marker, inner.scale) as i32;
                        flow.line.x = inner.left - width - (flow.measure)(" ", inner.scale) as i32;
                        flow.place(&marker, Style { ink: Ink::Marker, link: None, ..inner });
                        flow.line.x = inner.left;
                    }
                }
                _ => {}
            }
            let mut items = 0;
            for &child in &document.nodes[id].children {
                walk(document, child, inner, flow, &mut items);
            }
            // A form's fields are the ones inside it: none after its end
            // (forms do not nest in HTML).
            if name == "form" {
                flow.form = None;
            }
            if blockish {
                if let Some((at, top, left, right)) = boxed {
                    // What is in it ends inside it: its last margin too.
                    flow.finish_line(inner.left);
                    flow.y += flow.margin as i32 + pad_bottom;
                    flow.margin = 0;
                    if let Some(color) = own.background {
                        let width = (right - left).max(0) as u32;
                        flow.items.insert(at, Item::Box { x: left, y: top, width, height: (flow.y - top).max(0) as u32, color });
                    }
                }
                flow.block_edge(style.left, margin_bottom);
            }
        }
    }
}
