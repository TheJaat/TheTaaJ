//! What a backup leaves out: `--exclude` patterns, and the default
//! exclusions of caches and build outputs.
//!
//! A pattern without a "/" is matched against every name, at any depth
//! (`*.o`, `node_modules`); one with a "/" is a path from the source's
//! top (`/Downloads`, `/src/*/target`), each name of it matched against
//! the name at that depth. `*` is any run of characters within one
//! name, `?` one character; nothing else is special.

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    /// As given, for the backup's record.
    pub text: String,
    /// A path from the top: its names.
    anchored: Option<Vec<Vec<char>>>,
    /// A name anywhere.
    name: Vec<char>,
}

impl Pattern {
    pub fn new(text: &str) -> Option<Pattern> {
        if text.is_empty() {
            return None;
        }
        if text.contains('/') {
            let parts: Vec<Vec<char>> = text.split('/').filter(|part| !part.is_empty()).map(|part| part.chars().collect()).collect();
            if parts.is_empty() {
                return None;
            }
            Some(Pattern { text: String::from(text), anchored: Some(parts), name: Vec::new() })
        } else {
            Some(Pattern { text: String::from(text), anchored: None, name: text.chars().collect() })
        }
    }

    /// Whether the entry at `path` (its names from the source's top) is
    /// left out.
    pub fn matches(&self, path: &[&str]) -> bool {
        match &self.anchored {
            Some(parts) => parts.len() == path.len() && parts.iter().zip(path).all(|(part, name)| wildcard(part, &name.chars().collect::<Vec<_>>())),
            None => path.last().is_some_and(|name| wildcard(&self.name, &name.chars().collect::<Vec<_>>())),
        }
    }
}

/// `*` and `?` against a name, without backtracking blow-up: the last
/// `*` met is the only place to go back to (the classic linear match).
pub fn wildcard(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// The Cache Directory Tagging Specification's signature: the first 43
/// bytes of a `CACHEDIR.TAG` file that marks its directory as a cache
/// (cargo writes one into every `target/`).
pub const CACHEDIR_SIGNATURE: &[u8; 43] = b"Signature: 8a477f597d28d172789f06886806bc55";
pub const CACHEDIR_TAG: &str = "CACHEDIR.TAG";
/// The XDG cache directory's name.
pub const CACHE_NAME: &str = ".cache";

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pattern: &str, path: &str) -> bool {
        let names: Vec<&str> = path.split('/').filter(|n| !n.is_empty()).collect();
        Pattern::new(pattern).unwrap().matches(&names)
    }

    #[test]
    fn names_anywhere_and_paths_from_the_top() {
        assert!(m("*.o", "/src/a.o"));
        assert!(m("*.o", "/a.o"));
        assert!(!m("*.o", "/a.oo"));
        assert!(m("node_modules", "/x/y/node_modules"));
        assert!(m("/Downloads", "/Downloads"));
        assert!(!m("/Downloads", "/x/Downloads"));
        assert!(m("/src/*/target", "/src/app/target"));
        assert!(!m("/src/*/target", "/src/target"));
        assert!(m("a?c", "/abc"));
        assert!(!m("a?c", "/ac"));
        assert!(m("*", "/anything"));
        assert!(m("a*b*c", "/aXXbYYc"));
        assert!(!m("a*b*c", "/aXXbYY"));
        assert!(Pattern::new("").is_none());
        assert!(Pattern::new("///").is_none());
    }

    #[test]
    fn no_blow_up() {
        let pattern: Vec<char> = "*a*a*a*a*a*a*a*a*a*a*b".chars().collect();
        let text: Vec<char> = core::iter::repeat('a').take(10_000).collect();
        assert!(!wildcard(&pattern, &text));
    }
}
