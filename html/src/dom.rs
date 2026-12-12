//! The tree builder: tokens into a document, as the HTML standard's
//! builds it for the pages people write - `html`, `head` and `body` made
//! if they are missing, the head's elements kept in the head, the
//! elements with no content (`br`, `img`) never left open, and the end
//! tags people leave out implied: a `p` ends where a block begins, an
//! `li` where the next `li` does, a table's rows and cells the same.
//! An end tag with nothing open by its name is ignored; one that closes
//! an element under others closes those too. Not here: the standard's
//! "adoption agency" for misnested formatting (`<b><i></b></i>`, read
//! here as the nesting it closes), tables' foster parenting, forms.

use crate::token::{tokenize, Token};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

pub type Id = usize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Document,
    Element { name: String, attributes: Vec<(String, String)> },
    Text(String),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: Kind,
    pub parent: Option<Id>,
    pub children: Vec<Id>,
}

pub struct Document {
    pub nodes: Vec<Node>,
    pub html: Id,
    pub head: Id,
    pub body: Id,
}

/// Elements with no content and no end tag.
pub fn void(name: &str) -> bool {
    matches!(name, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "source" | "track" | "wbr")
}

/// What may be in the head; anything else begins the body.
fn head_element(name: &str) -> bool {
    matches!(name, "title" | "meta" | "link" | "style" | "script" | "base" | "noscript" | "template")
}

/// The blocks a `p` ends at (the standard's list).
fn closes_p(name: &str) -> bool {
    matches!(
        name,
        "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog" | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hgroup" | "hr" | "main" | "menu" | "nav" | "ol" | "p" | "pre" | "section" | "summary" | "table" | "ul" | "li" | "dt" | "dd"
    )
}

impl Document {
    pub fn parse(input: &str) -> Document {
        let element = |name: &str| Node { kind: Kind::Element { name: String::from(name), attributes: Vec::new() }, parent: None, children: Vec::new() };
        let mut document = Document { nodes: vec![Node { kind: Kind::Document, parent: None, children: Vec::new() }], html: 1, head: 2, body: 3 };
        document.nodes.push(element("html"));
        document.nodes.push(element("head"));
        document.nodes.push(element("body"));
        document.adopt(0, 1);
        document.adopt(1, 2);
        document.adopt(1, 3);
        // The open elements, the innermost last; the body's at the bottom
        // once it has begun.
        let mut open: Vec<Id> = vec![2];
        let mut in_head = true;
        for token in tokenize(input) {
            match token {
                Token::Doctype | Token::Comment(_) => {}
                Token::Start { name, attributes, .. } if matches!(name.as_str(), "html" | "body" | "head") => {
                    // Their attributes kept (lang, ...); the elements are
                    // made already.
                    let id = match name.as_str() {
                        "html" => 1,
                        "head" => 2,
                        _ => 3,
                    };
                    if let Kind::Element { attributes: there, .. } = &mut document.nodes[id].kind {
                        for (k, v) in attributes {
                            if !there.iter().any(|(t, _)| *t == k) {
                                there.push((k, v));
                            }
                        }
                    }
                    if name == "body" && in_head {
                        in_head = false;
                        open = vec![3];
                    }
                }
                Token::End(name) if matches!(name.as_str(), "head" | "html" | "body") => {
                    if name == "head" && in_head {
                        in_head = false;
                        open = vec![3];
                    }
                }
                Token::Start { name, attributes, closed } => {
                    if in_head && !head_element(&name) {
                        in_head = false;
                        open = vec![3];
                    }
                    if closes_p(&name) || matches!(name.as_str(), "tr" | "td" | "th") {
                        document.close_implied(&mut open, &name);
                    }
                    let parent = *open.last().expect("the head or the body is always open");
                    let id = document.nodes.len();
                    let is_void = void(&name);
                    document.nodes.push(Node { kind: Kind::Element { name, attributes }, parent: None, children: Vec::new() });
                    document.adopt(parent, id);
                    if !is_void && !closed {
                        open.push(id);
                    }
                }
                Token::End(name) => {
                    if name == "br" {
                        // </br> is read as <br>, as browsers do.
                        let parent = *open.last().expect("open");
                        let id = document.nodes.len();
                        document.nodes.push(Node { kind: Kind::Element { name, attributes: Vec::new() }, parent: None, children: Vec::new() });
                        document.adopt(parent, id);
                        continue;
                    }
                    // The innermost open element by that name, and every
                    // one inside it, closed - never the head or the body.
                    if let Some(at) = open.iter().rposition(|&id| document.name(id) == Some(name.as_str())) {
                        if at > 0 {
                            open.truncate(at);
                        }
                    }
                }
                Token::Text(text) => {
                    if in_head && text.chars().all(char::is_whitespace) {
                        continue;
                    }
                    if in_head && open.last() == Some(&2) {
                        in_head = false;
                        open = vec![3];
                    }
                    let parent = *open.last().expect("open");
                    // Joined to the text before it, if that is the last
                    // child: one run of text, one node.
                    if let Some(&last) = document.nodes[parent].children.last() {
                        if let Kind::Text(there) = &mut document.nodes[last].kind {
                            there.push_str(&text);
                            continue;
                        }
                    }
                    let id = document.nodes.len();
                    document.nodes.push(Node { kind: Kind::Text(text), parent: None, children: Vec::new() });
                    document.adopt(parent, id);
                }
            }
        }
        document
    }

    fn adopt(&mut self, parent: Id, child: Id) {
        self.nodes[child].parent = Some(parent);
        self.nodes[parent].children.push(child);
    }

    /// The end tags a start tag implies: a `p` open (in the blocks above
    /// it), the `li` before an `li`, the `dt`/`dd` before one, a row's
    /// cells and the row before a row, a cell before a cell.
    fn close_implied(&self, open: &mut Vec<Id>, name: &str) {
        let close_to = |open: &mut Vec<Id>, wanted: &[&str], boundary: &[&str]| {
            for at in (1..open.len()).rev() {
                let here = self.name(open[at]).unwrap_or("");
                if wanted.contains(&here) {
                    open.truncate(at);
                    return;
                }
                if boundary.contains(&here) {
                    return;
                }
            }
        };
        match name {
            "li" => close_to(open, &["li"], &["ul", "ol", "menu", "div", "section", "article", "main", "body"]),
            "dt" | "dd" => close_to(open, &["dt", "dd"], &["dl", "div", "body"]),
            "tr" => close_to(open, &["tr"], &["table", "tbody", "thead", "tfoot"]),
            "td" | "th" => close_to(open, &["td", "th"], &["tr", "table"]),
            _ => {}
        }
        // And a p, from any block (a cell or a row is not one).
        if !closes_p(name) {
            return;
        }
        close_to(open, &["p"], &["div", "section", "article", "main", "body", "li", "td", "th", "blockquote", "header", "footer", "nav", "aside", "table", "button"]);
    }

    pub fn name(&self, id: Id) -> Option<&str> {
        match &self.nodes[id].kind {
            Kind::Element { name, .. } => Some(name),
            _ => None,
        }
    }

    pub fn attribute(&self, id: Id, key: &str) -> Option<&str> {
        match &self.nodes[id].kind {
            Kind::Element { attributes, .. } => attributes.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()),
            _ => None,
        }
    }

    /// The text inside a node, all of it, in order.
    pub fn text(&self, id: Id) -> String {
        let mut out = String::new();
        self.gather(id, &mut out);
        out
    }

    fn gather(&self, id: Id, out: &mut String) {
        match &self.nodes[id].kind {
            Kind::Text(text) => out.push_str(text),
            _ => {
                for &child in &self.nodes[id].children {
                    self.gather(child, out);
                }
            }
        }
    }

    /// The first element by that name, in document order.
    pub fn find(&self, name: &str) -> Option<Id> {
        (0..self.nodes.len()).find(|&id| self.name(id) == Some(name))
    }

    /// The page's title, its spaces collapsed.
    pub fn title(&self) -> Option<String> {
        let id = self.find("title")?;
        Some(collapse(&self.text(id)))
    }

    /// The tree as text, one node a line, indented: for tests.
    pub fn outline(&self) -> String {
        let mut out = String::new();
        self.outline_of(0, 0, &mut out);
        out
    }

    fn outline_of(&self, id: Id, depth: usize, out: &mut String) {
        for _ in 0..depth {
            out.push_str("  ");
        }
        match &self.nodes[id].kind {
            Kind::Document => out.push_str("#document"),
            Kind::Element { name, .. } => out.push_str(name),
            Kind::Text(text) => {
                out.push('"');
                out.push_str(&collapse(text));
                out.push('"');
            }
        }
        out.push('\n');
        for &child in &self.nodes[id].children {
            self.outline_of(child, depth + 1, out);
        }
    }
}

/// Runs of white space as one space, and none at the ends.
pub fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in s.split_ascii_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}
