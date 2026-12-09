//! Block and inline layout (K235's first step): a document's body as
//! lines of words, at a width - what CSS's normal flow does with a
//! browser's default style sheet, for the elements pages are made of.
//! Blocks stack down the page with their margins (collapsed: the larger
//! of two that meet); inside one, words are set on lines and wrapped at
//! the width; `pre` keeps its lines; lists are indented, with bullets
//! or numbers; headings are bigger; links are coloured, underlined and
//! kept, with where they are, to be clicked or chosen by keys. No CSS
//! is read: the style is the defaults (docs/browser.md: NetSurf's
//! engine is the step that reads it). The text is measured by the
//! caller (`Measure`): the layout has no font in it.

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
    Text { x: i32, y: i32, text: String, scale: u32, ink: Ink, link: Option<usize> },
    /// A horizontal rule (`hr`), or a link's underline.
    Rule { x: i32, y: i32, width: u32 },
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
    /// The page's height, to scroll by.
    pub height: u32,
    pub title: Option<String>,
    /// Words set, for the log.
    pub words: usize,
}

/// The text's width in pixels at a scale: the caller's font's.
pub type Measure<'m> = &'m dyn Fn(&str, u32) -> u32;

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
    width: i32,
    y: i32,
    /// The margin owed below the last block, collapsed with the next.
    margin: u32,
    line: Line,
    items: Vec<Item>,
    links: Vec<Link>,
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
            if !self.line.items.is_empty() && self.line.x + space + width > self.width - MARGIN {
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
        self.line.items.push(Item::Text { x: self.line.x, y: 0, text: String::from(text), scale: style.scale, ink: style.ink, link: style.link });
        self.line.x += width;
        self.line.height = self.line.height.max(line_height(style.scale));
        self.line.space = false;
    }
}

/// The document laid out `width` pixels wide.
pub fn layout(document: &Document, width: u32, measure: Measure) -> Layout {
    let mut flow = Flow { measure, width: width as i32, y: MARGIN, margin: 0, line: Line { items: Vec::new(), x: MARGIN, height: 0, space: false }, items: Vec::new(), links: Vec::new(), words: 0 };
    let style = Style { scale: BODY, ink: Ink::Text, link: None, pre: false, left: MARGIN };
    walk(document, document.body, style, &mut flow, &mut 0);
    flow.finish_line(MARGIN);
    let height = (flow.y + flow.margin as i32 + MARGIN) as u32;
    Layout { items: flow.items, links: flow.links, height, title: document.title(), words: flow.words }
}

/// One node and what is in it. `number`: the place of the next list
/// item in its list.
fn walk(document: &Document, id: Id, style: Style, flow: &mut Flow, number: &mut u32) {
    match &document.nodes[id].kind {
        Kind::Text(text) => flow.text(text, style),
        Kind::Document => {}
        Kind::Element { name, .. } => {
            let name = name.as_str();
            let kind = display(name);
            if kind == Display::None {
                return;
            }
            let mut inner = style;
            match name {
                "a" => {
                    if let Some(href) = document.attribute(id, "href") {
                        flow.links.push(Link { href: String::from(href), boxes: Vec::new() });
                        inner.link = Some(flow.links.len() - 1);
                        inner.ink = Ink::Link;
                    }
                }
                "code" | "kbd" | "samp" | "tt" | "var" => inner.ink = Ink::Code,
                "pre" => {
                    inner.pre = true;
                    inner.ink = Ink::Code;
                }
                "th" | "b" | "strong" if inner.ink == Ink::Text => inner.ink = Ink::Heading,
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
                    flow.items.push(Item::Rule { x: style.left, y: flow.y, width: (flow.width - MARGIN - style.left).max(0) as u32 });
                    flow.y += 2;
                    flow.margin = margin(name);
                    return;
                }
                "img" => {
                    // No pictures yet (step 3 brings `image`): its
                    // alternative text, in brackets.
                    if let Some(alt) = document.attribute(id, "alt").filter(|a| !a.is_empty()) {
                        let mut text = String::from("[");
                        text.push_str(alt);
                        text.push(']');
                        flow.text(&text, inner);
                    }
                    return;
                }
                "td" | "th" => {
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
            }
            match kind {
                Display::Block | Display::ListItem => {
                    flow.block_edge(style.left, margin(name));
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
            if matches!(kind, Display::Block | Display::ListItem) {
                flow.block_edge(style.left, margin(name));
            }
        }
    }
}
