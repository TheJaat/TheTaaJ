//! The fonts on the disk (K117): `/fonts`, read through a program's file
//! service for `gui::glyphs` - which looks in it the first time it meets
//! a character the built-in fonts have not (Chinese, Japanese, Korean,
//! the Indian scripts, Thai), reads each font's character map, and loads
//! the one that has it. A program with no file service draws those as
//! boxes, as before.

use crate::files::{Files, Kind};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use gui::glyphs::Glyphs;

/// The toolkit's fonts (K121), able to read the disk's through `files`
/// (its own copy, names from the root): for a program with a file
/// service and a window, made before the first text is drawn.
pub fn toolkit_glyphs(files: &Files, who: &'static str) -> Option<Glyphs> {
    let mut glyphs = Glyphs::new(gui::toolkit::TEXT_SCALE as usize)?;
    glyphs.set_files(Box::new(DiskFonts::new(files.moved_to("/"), who)));
    Some(glyphs)
}

/// Where the fonts are, from the root of the disk.
pub const DIRECTORY: &str = "/fonts";

/// A program's fonts, through its file service.
pub struct DiskFonts {
    files: Files,
    /// Who is drawing, for the log: "term", "edit", ...
    who: &'static str,
}

impl DiskFonts {
    pub fn new(files: Files, who: &'static str) -> DiskFonts {
        DiskFonts { files, who }
    }

    fn path(name: &str) -> String {
        alloc::format!("{DIRECTORY}/{name}")
    }
}

impl gui::glyphs::FontFiles for DiskFonts {
    fn names(&mut self) -> Option<Vec<String>> {
        let mut names = Vec::new();
        match self.files.list(DIRECTORY, |name, kind, _| {
            if kind == Kind::File {
                names.push(String::from(name));
            }
        }) {
            Ok(_) => Some(names),
            // No /fonts: a disk without them; nothing to find.
            Err(crate::files::FileError::Refused(_)) => Some(Vec::new()),
            // The file service did not answer: asked again later.
            Err(_) => None,
        }
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Option<usize> {
        let mut got = 0;
        self.files
            .read_from(&Self::path(name), offset, |piece| {
                got = piece.len().min(out.len());
                out[..got].copy_from_slice(&piece[..got]);
            })
            .ok()?;
        Some(got)
    }

    fn size(&mut self, name: &str) -> Option<u64> {
        self.files.size(&Self::path(name)).ok()
    }

    /// Into the kernel's log, where the tests read it.
    fn note(&mut self, line: &str) {
        let line = alloc::format!("[{}] {}\n", self.who, line.trim_start_matches("[fonts] "));
        let _ = crate::debug_write(line.as_bytes());
    }
}
