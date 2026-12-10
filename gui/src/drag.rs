//! Drag and drop (K233): what a program and the display decide, apart
//! from their channels - tested on the host.
//!
//! A drag is the user's: a program asks for one (`Request::Drag`) only
//! while the user's press in its window is held, once the pointer has
//! moved `THRESHOLD` pixels from where it was pressed (so that a click
//! that shakes a little stays a click). The display then shows a label
//! by the pointer, and where the press is let go - over another
//! window's content - that window gets the text as a paste.

use alloc::vec::Vec;
use gfx::Rect;

/// How far, in pixels either way, a held press moves before it is a drag.
pub const THRESHOLD: i32 = 8;

/// The most characters of the dragged text the label shows.
pub const LABEL_CHARS: usize = 28;

/// Whether a press at `from`, held, has become a drag at `to`.
pub fn far_enough(from: (i32, i32), to: (i32, i32)) -> bool {
    (to.0 - from.0).abs() >= THRESHOLD || (to.1 - from.1).abs() >= THRESHOLD
}

/// The label for dragged `text`: its first line, at most LABEL_CHARS
/// characters - "..." at the end if cut - and what the display's
/// built-in font has no glyph for (a control, a byte past ASCII) as '?'.
pub fn label(text: &[u8]) -> Vec<u8> {
    let line = text.split(|&byte| byte == b'\n').next().unwrap_or(&[]);
    let cut = line.len() > LABEL_CHARS;
    let mut out: Vec<u8> = line.iter().take(if cut { LABEL_CHARS - 3 } else { LABEL_CHARS }).map(|&byte| if byte.is_ascii_graphic() || byte == b' ' { byte } else { b'?' }).collect();
    if cut {
        out.extend_from_slice(b"...");
    }
    out
}

/// Where the label goes for the pointer at `pointer`: below and right of
/// the arrow, `chars` characters of `cell` pixels and `height` high -
/// moved left or up to stay on `screen` near its right or foot.
pub fn label_rect(pointer: (i32, i32), chars: usize, cell: u32, height: u32, screen: Rect) -> Rect {
    let width = chars as u32 * cell + 16;
    let mut x = pointer.0 + 16;
    let mut y = pointer.1 + 20;
    let (right, foot) = (screen.x + screen.width as i32, screen.y + screen.height as i32);
    if x + width as i32 > right {
        x = (pointer.0 - 8 - width as i32).max(screen.x);
    }
    if y + height as i32 > foot {
        y = (pointer.1 - 8 - height as i32).max(screen.y);
    }
    Rect::new(x, y, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shaky_click_stays_a_click() {
        assert!(!far_enough((100, 100), (100, 100)));
        assert!(!far_enough((100, 100), (107, 93)));
        assert!(far_enough((100, 100), (108, 100)));
        assert!(far_enough((100, 100), (100, 92)));
    }

    #[test]
    fn the_label_is_the_first_line_cut_and_drawable() {
        assert_eq!(label(b"/docs/a.txt"), b"/docs/a.txt");
        assert_eq!(label(b"one\ntwo"), b"one");
        assert_eq!(label(b""), b"");
        let long = label(b"/a/very/long/path/to/some/file/deep/down.txt");
        assert_eq!(long.len(), LABEL_CHARS);
        assert!(long.ends_with(b"..."));
        assert_eq!(label("tab\there é".as_bytes()), b"tab?here ??");
    }

    #[test]
    fn the_label_stays_on_the_screen() {
        let screen = Rect::new(0, 0, 1024, 768);
        assert_eq!(label_rect((100, 100), 10, 8, 20, screen), Rect::new(116, 120, 96, 20));
        // At the right edge: left of the arrow.
        let r = label_rect((1000, 100), 10, 8, 20, screen);
        assert_eq!((r.x, r.y), (1000 - 8 - 96, 120));
        // At the foot: above it.
        let r = label_rect((100, 760), 10, 8, 20, screen);
        assert_eq!(r.y, 760 - 8 - 20);
        // Wider than the screen: from its left edge.
        assert_eq!(label_rect((10, 10), 200, 8, 20, screen).x, 0);
    }
}
