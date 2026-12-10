//! HTML, read and laid out (K235's first step, browser-1): what the
//! `browse` program shows a local page with. `token` reads the text into
//! tags and text, `dom` builds the tree as the HTML standard does for
//! the common cases, `layout` sets it in blocks and lines at a width.
//! `css` (browse-2) reads a CSS subset and gives each element its
//! style; pictures are sized by the caller. No scripts: docs/browser.md
//! says where the rest comes from - NetSurf's engine, ported, is the step after this, and
//! this crate stays as the system's own small reader (its help pages,
//! the tests) and as the measure a port is compared against.
//! No machine in it: tested on the host with the site's own pages.

#![no_std]

extern crate alloc;

pub mod css;
pub mod dom;
pub mod layout;
pub mod token;
pub mod url;

pub use dom::Document;
pub use layout::{layout, layout_with, Field, FieldKind, Form, Item, Layout, Link, Target};

/// Where a link goes from a page: `href` against the page's path
/// (`/www/about/index.html`), within a site whose root is `root`
/// (`/www`): an absolute href from the site's root, a relative one from
/// the page's directory, "." and ".." taken (never above the root), a
/// directory's page its index.html. None for a link off the machine
/// (`http:`, `https:`, `mailto:`): `browse` says it cannot follow it.
pub fn resolve(root: &str, page: &str, href: &str) -> Option<alloc::string::String> {
    let href = href.split(['#', '?']).next().unwrap_or("");
    if href.contains(':') {
        return None;
    }
    let root = root.trim_end_matches('/');
    let base = if href.starts_with('/') { root } else { page.rsplit_once('/').map_or(root, |(dir, _)| dir) };
    let mut parts: alloc::vec::Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    let floor = root.split('/').filter(|p| !p.is_empty()).count();
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.len() > floor {
                    parts.pop();
                }
            }
            _ => parts.push(part),
        }
    }
    let mut out = alloc::string::String::new();
    for part in &parts {
        out.push('/');
        out.push_str(part);
    }
    if href.is_empty() {
        return Some(alloc::string::String::from(page));
    }
    if href.ends_with('/') || out.is_empty() || parts.len() == floor {
        out.push_str("/index.html");
    }
    Some(out)
}
