//! Names in the ACPI namespace.
//!
//! A path is written as the specification prints it: `\` for the root,
//! then 4-character segments joined by dots - `\_SB_.PCI0.LPCB`. Names
//! shorter than four characters are padded with `_` in AML itself
//! (`_SB` is `_SB_`), so every segment here is four.

use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec::Vec;

/// A name as AML writes it: from the root (`\`), or so many scopes up
/// (`^`), then its segments. No segments: the null name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameString {
    pub root: bool,
    pub up: u8,
    pub segs: Vec<[u8; 4]>,
}

impl NameString {
    /// A single segment with no prefix: the one kind of name that is
    /// searched for up the scopes (ACPI 6.5, 5.3).
    pub fn is_simple(&self) -> bool {
        !self.root && self.up == 0 && self.segs.len() == 1
    }
}

impl core::fmt::Display for NameString {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        if self.root {
            f.write_str("\\")?;
        }
        for _ in 0..self.up {
            f.write_str("^")?;
        }
        for (n, seg) in self.segs.iter().enumerate() {
            if n > 0 {
                f.write_str(".")?;
            }
            f.write_str(seg_str(seg))?;
        }
        Ok(())
    }
}

/// A segment's text (its bytes were checked when it was read: capital
/// letters, digits and `_`).
pub fn seg_str(seg: &[u8; 4]) -> &str {
    core::str::from_utf8(seg).unwrap_or("????")
}

pub fn is_lead(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_uppercase()
}

pub fn is_name_char(byte: u8) -> bool {
    is_lead(byte) || byte.is_ascii_digit()
}

/// `seg` inside `scope`.
pub fn join(scope: &str, seg: &str) -> String {
    if scope == "\\" {
        alloc::format!("\\{seg}")
    } else {
        alloc::format!("{scope}.{seg}")
    }
}

/// The scope a path is in: None for the root.
pub fn parent(path: &str) -> Option<String> {
    if path == "\\" {
        return None;
    }
    match path.rfind('.') {
        Some(at) => Some(path[..at].to_owned()),
        None => Some("\\".to_owned()),
    }
}

/// A path's last segment.
pub fn last(path: &str) -> &str {
    path.rsplit(['.', '\\']).next().unwrap_or(path)
}

/// The path `name` means from `scope`, without searching: what a
/// definition creates.
pub fn exact(scope: &str, name: &NameString) -> Option<String> {
    let mut base = if name.root { "\\".to_owned() } else { scope.to_owned() };
    for _ in 0..name.up {
        base = parent(&base)?;
    }
    for seg in &name.segs {
        base = join(&base, seg_str(seg));
    }
    Some(base)
}

/// Whether `path` is directly inside `scope`.
pub fn is_child(scope: &str, path: &str) -> bool {
    parent(path).as_deref() == Some(scope)
}
