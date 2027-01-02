//! The `window` protocol, version 1. The window protocol (gui::protocol): how programs open and use windows. OPEN and NOTIFY go on the window server's channel ("windows"); after OPEN, a window's own channel carries the program's requests one way and the server's events the other. Numbers little-endian. The three sets reuse the same first bytes, and the IDL allows a byte once, so only the program's requests on a window's channel are requests here; OPEN, NOTIFY and the events are replies whose first field, `kind`, is their first byte.
//!
//! Written by tools/idl from idl/window.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "window";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_DAMAGE: u8 = 1;
pub const OP_TITLE: u8 = 2;
pub const OP_WROTE: u8 = 3;
pub const OP_COPIED: u8 = 4;
pub const OP_RESIZED: u8 = 5;
pub const OP_ATTENTION: u8 = 6;
pub const OP_SETTING: u8 = 7;
pub const OP_SAY: u8 = 8;
pub const OP_INPUT_METHOD: u8 = 9;
pub const OP_COMMIT: u8 = 10;
pub const OP_CARET: u8 = 11;
pub const OP_MOTION: u8 = 12;
pub const OP_WALLPAPER: u8 = 13;
pub const OP_DRAG: u8 = 14;
pub const OP_OPACITY: u8 = 15;
pub const OP_CHOOSE: u8 = 16;
pub const OP_DONE: u8 = 17;
pub const OP_FRAME: u8 = 18;
pub const OP_SCALED: u8 = 19;
pub const OP_DRAG_FILE: u8 = 20;
pub const OP_DROPS: u8 = 21;
pub const OP_BUFFER: u8 = 22;
pub const OP_FULLSCREEN: u8 = 23;
pub const OP_CHOOSE_KINDS: u8 = 30;
pub const OP_OPEN_PATH: u8 = 31;
pub const OP_POPUP: u8 = 24;

/// The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub version: u16,
}

impl Version {
    pub const OP: u8 = 0;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.version)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let version = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Version { version })
    }
}

/// Program to server: this part of the window has new pixels. Each 0 to SIZE_MAX.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damage {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Damage {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.x)?;
        put_u16(out, &mut at, self.y)?;
        put_u16(out, &mut at, self.width)?;
        put_u16(out, &mut at, self.height)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let x = get_u16(message, &mut at)?;
        let y = get_u16(message, &mut at)?;
        let width = get_u16(message, &mut at)?;
        let height = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Damage { x, y, width, height })
    }
}

/// Program to server: a new title, at most TITLE_MAX bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Title<'a> {
    pub title: &'a [u8],
}

impl<'a> Title<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.title)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let title = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Title { title })
    }
}

/// Program to server: the next damage shows this many new characters (K44, K114).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wrote {
    pub count: u32,
}

impl Wrote {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.count)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let count = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Wrote { count })
    }
}

/// Program to server: the answer to Copy, `length` bytes of text in the memory object.
///
/// Its handles, in order: memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Copied {
    pub length: u32,
}

impl Copied {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.length)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let length = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Copied { length })
    }
}

/// Program to server: the answer to Resize, the window now this size (1 to SIZE_MAX each), its pixels in the memory object.
///
/// Its handles, in order: memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resized {
    pub width: u32,
    pub height: u32,
}

impl Resized {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.width)?;
        put_u32(out, &mut at, self.height)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let width = get_u32(message, &mut at)?;
        let height = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Resized { width, height })
    }
}

/// Program to server: the window asks for the user's attention. Nothing follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attention;

impl Attention {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Attention)
    }
}

/// Program to server: one of the user's settings; `kind` is the display's message for it (ACCEL, CONTRAST, ZOOM, LAYOUT, READER).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub kind: u8,
    pub value: u8,
}

impl Setting {
    pub const OP: u8 = 7;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.value)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let kind = get_u8(message, &mut at)?;
        let value = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Setting { kind, value })
    }
}

/// Program to server: text for the screen reader to say (K127), 1 to SAY_MAX bytes - said only while the reader is on and the window has the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Say<'a> {
    pub text: &'a [u8],
}

impl<'a> Say<'a> {
    pub const OP: u8 = 8;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let text = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Say { text })
    }
}

/// Program to server: this window is an input method's (K234) - never focused; while on, the keys meant for the focused window come to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputMethod;

impl InputMethod {
    pub const OP: u8 = 9;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(InputMethod)
    }
}

/// Program to server, from the input method's window: text, 1 to TITLE_MAX bytes of UTF-8, typed into the window the keys were meant for (K234).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Commit<'a> {
    pub text: &'a [u8],
}

impl<'a> Commit<'a> {
    pub const OP: u8 = 10;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let text = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Commit { text })
    }
}

/// Program to server: where the window's caret is, in its pixels - an input method's window goes under it (K234).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caret {
    pub x: u16,
    pub y: u16,
    pub height: u16,
}

impl Caret {
    pub const OP: u8 = 11;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.x)?;
        put_u16(out, &mut at, self.y)?;
        put_u16(out, &mut at, self.height)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let x = get_u16(message, &mut at)?;
        let y = get_u16(message, &mut at)?;
        let height = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Caret { x, y, height })
    }
}

/// Program to server: `on` 1 - send this window every move of the pointer over its content as a Pointer event (buttons 0 when none are held), at most one a frame; 0 - only the moves from a press to its release, as every window starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Motion {
    pub on: u8,
}

impl Motion {
    pub const OP: u8 = 12;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.on)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let on = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Motion { on })
    }
}

/// Program to server: the desktop's picture (K231), width x height pixels in the screen's pixel format in the memory object (at least width x height x 4 bytes, sealed: one that is not sealed and cannot be sealed by the server is refused), stretched to cover the desk below the panel's band; 0 x 0: none, the theme's own background again (the memory object then any). Each 0 to SIZE_MAX, both 0 or neither.
///
/// Its handles, in order: memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wallpaper {
    pub width: u32,
    pub height: u32,
}

impl Wallpaper {
    pub const OP: u8 = 13;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.width)?;
        put_u32(out, &mut at, self.height)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let width = get_u32(message, &mut at)?;
        let height = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Wallpaper { width, height })
    }
}

/// Program to server, while the user's press in its window is held: a drag (K233) of `length` bytes of text (1 to CLIPBOARD_MAX) in the memory object. Let go over another window's content, that window is sent the text as a Paste; let go elsewhere, or Escape, and nothing is dropped.
///
/// Its handles, in order: memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drag {
    pub length: u32,
}

impl Drag {
    pub const OP: u8 = 14;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.length)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let length = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Drag { length })
    }
}

/// Program to server: how opaque the window's content is (K231), 255 solid (as every window starts); less, what is behind shows through. The server takes the nearest step of 8 below 255, never below 135; the title bar and border stay solid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opacity {
    pub opacity: u8,
}

impl Opacity {
    pub const OP: u8 = 15;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.opacity)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let opacity = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Opacity { opacity })
    }
}

/// Program to server: a file asked of the file chooser (K279) - `save` 1 for a save, 0 an open; a title of at most 48 bytes (gui::chooser::TITLE_MAX) shown in the chooser's window; a suggested name, for a save, a plain name (no '/', not . or .., at most NAME_MAX 64 bytes, not ending .saving) - never a path: where the chooser starts is its own choice. One at a time per window: a second while one is open is answered Chosen (Refused). The answer is the event Chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choose<'a> {
    pub save: u8,
    pub title: &'a str,
    pub name: &'a str,
}

impl<'a> Choose<'a> {
    pub const OP: u8 = 16;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.save)?;
        put_text8(out, &mut at, self.title)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let save = get_u8(message, &mut at)?;
        let title = get_text8(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Choose { save, title, name })
    }
}

/// Program to server: the file a save was given is written (`kept` 1), and the chooser may put it in place of the old one in one step; 0, given up - the chooser removes it, and the old file stays as it was. A window that closes first has given up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Done {
    pub kept: u8,
}

impl Done {
    pub const OP: u8 = 17;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.kept)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let kept = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Done { kept })
    }
}

/// Program to server (window-frames-1): tell me when what this window has damaged so far is on the screen - answered by the event Shown with this `serial`, once: after the frame that composes it is drawn and flushed; with no damage waiting, at the display's next tick; a window minimised, or the screen off, at most one a second (throttled, never not at all). One waits a window: a second before the first is answered answers the first at once, discarded (its pixels were drawn over before they were shown). A display that does not know it ignores it - the program then paces itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub serial: u32,
}

impl Frame {
    pub const OP: u8 = 18;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.serial)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let serial = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Frame { serial })
    }
}

/// Program to server (desktop-k232-1): the window's pixels are drawn at this scale from the next Resized on, 1 to 3 of its pixels to each of the desktop's. The first says the program can draw at any scale it is told (the event Scale); until then the window is drawn at 1 and enlarged by the display, as every window was. Each Scale is answered with this, then the Resized that answers the Resize after it. Everything the program says stays in its own pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scaled {
    pub scale: u8,
}

impl Scaled {
    pub const OP: u8 = 19;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.scale)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let scale = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Scaled { scale })
    }
}

/// Program to server, while the user's press in its window is held (desktop-k232-1, K233): a file joins the drag under way from this window, or starts one - its plain name (no '/', not . or .., at most 64 bytes), `writable` 1 if the window it is dropped on may write it. The one handle is the file, opened by this program: read-only unless `writable`. Let go over a window that takes drops (Drops), that window is sent Dropped with the file; over one that does not, the drag's text, if any, is pasted as before and the file given to no one; Escape, nothing.
///
/// Its handles, in order: file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragFile<'a> {
    pub writable: u8,
    pub name: &'a str,
}

impl<'a> DragFile<'a> {
    pub const OP: u8 = 20;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.writable)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let writable = get_u8(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(DragFile { writable, name })
    }
}

/// Program to server (desktop-k232-1): files may (1) or may not (0) be dropped on this window; every window starts not taking them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drops {
    pub on: u8,
}

impl Drops {
    pub const OP: u8 = 21;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.on)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let on = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Drops { on })
    }
}

/// Program to server (k229-compose-1, K229 step 3; request 22, after desktop-k232-1's 19-21): this window's pixels are a GPU resource the program draws into with virgl, shared by the GPU's driver (gpu3d.idl's Share) - its number and its proof. The display composes it on the GPU in place of the window's memory, until the window closes, it is resized, or Buffer comes with share 0 (no handle): the memory again. Answered by the event Buffered. Damage, Frame and the rest work as ever; Frame's Shown comes once the host's GPU has drawn the frame.
///
/// Its handles, in order: proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Buffer {
    pub share: u32,
}

impl Buffer {
    pub const OP: u8 = 22;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.share)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let share = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Buffer { share })
    }
}

/// Program to server: cover the whole screen, panel and all (`on` 1), or not any more (0) - K125, k125-lock-1. Allowed only to a program whose manifest says `fullscreen` (its door's permission, Program below), and only while its window has the focus; else answered Fullscreen with 2 (refused). The user's Super+F does it for any window. Leaving is always allowed; Super+F and Ctrl+Alt+Delete always leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fullscreen {
    pub on: u8,
}

impl Fullscreen {
    pub const OP: u8 = 23;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.on)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let on = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Fullscreen { on })
    }
}

/// Program to server (K279's extension rules, small-power-1; 30, leaving 24-29 for K233's popups): Choose, taking only files of `kinds` - extensions without their dot, comma-separated, each 1 to 8 lower-case ASCII letters and digits, at most 8 (gui::chooser::kinds_valid), never empty (that is Choose). The chooser lists only files of those kinds, and a save's name gets the first kind's extension when it has none of them. As Choose otherwise; answered by Chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChooseKinds<'a> {
    pub save: u8,
    pub title: &'a str,
    pub name: &'a str,
    pub kinds: &'a str,
}

impl<'a> ChooseKinds<'a> {
    pub const OP: u8 = 30;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.save)?;
        put_text8(out, &mut at, self.title)?;
        put_text8(out, &mut at, self.name)?;
        put_text(out, &mut at, self.kinds)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let save = get_u8(message, &mut at)?;
        let title = get_text8(message, &mut at)?;
        let name = get_text8(message, &mut at)?;
        let kinds = get_text(message, &mut at)?;
        (at == message.len()).then_some(ChooseKinds { save, title, name, kinds })
    }
}

/// Program to server (files-launch-1; 31, after ChooseKinds's 30 - 25-29 still K233's): open this file or folder as the desk opens one, if the program's manifest says `opens` (Program's permits bit 2). The display asks the terminal's shell, which starts the program that opens its kind (gui::launcher::opener) with the path as its one argument and that program's own manifest's rights - never the asking program's. Only while the window has the focus. The path: absolute, not the root alone, at most LAUNCH_MAX (56) bytes, printable ASCII with no blank, quote or backslash (gui::protocol::open_path_valid, abi::stream::launched_path's rule); any other is dropped. Nothing answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenPath<'a> {
    pub path: &'a [u8],
}

impl<'a> OpenPath<'a> {
    pub const OP: u8 = 31;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.path)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let path = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(OpenPath { path })
    }
}

/// Program to server (k233-popup-1, K233, mail 543): a popup or dialog of this window - asked on its own channel, so only its owner can. `kind` 1 MENU (takes the keys and the pointer while open; a press outside its chain ends it), 2 TOOLTIP (takes nothing; any press ends it and goes on where it was aimed - only a menu's ending press is swallowed), 3 DIALOG (a framed window kept above this one, centred on it); `edge` 0 below the anchor (flipped above if it fits only there), 1 right of it (flipped left), a DIALOG's 0; the anchor (x and y are i32, here u32 of the same bits) in this window's pixels from its content's top-left, its sides 0 to SIZE_MAX, cut to the content (wholly outside: refused); the new window's size in this window's pixels, 1 to SIZE_MAX each; a title of at most TITLE_MAX bytes. A MENU or TOOLTIP only while this window (or the window under its menus) has the focus, at most 8 menus deep, one tool tip. The handles, as OPEN's: the new window's channel and its memory of width x height x 4 bytes; the answer, Opened or Refused, comes on the new channel. Ended with its parent.
///
/// Its handles, in order: channel, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Popup<'a> {
    pub kind: u8,
    pub edge: u8,
    pub x: u32,
    pub y: u32,
    pub anchor_width: u16,
    pub anchor_height: u16,
    pub width: u16,
    pub height: u16,
    pub title: &'a [u8],
}

impl<'a> Popup<'a> {
    pub const OP: u8 = 24;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.edge)?;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        put_u16(out, &mut at, self.anchor_width)?;
        put_u16(out, &mut at, self.anchor_height)?;
        put_u16(out, &mut at, self.width)?;
        put_u16(out, &mut at, self.height)?;
        put_bytes(out, &mut at, self.title)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let kind = get_u8(message, &mut at)?;
        let edge = get_u8(message, &mut at)?;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        let anchor_width = get_u16(message, &mut at)?;
        let anchor_height = get_u16(message, &mut at)?;
        let width = get_u16(message, &mut at)?;
        let height = get_u16(message, &mut at)?;
        let title = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Popup { kind, edge, x, y, anchor_width, anchor_height, width, height, title })
    }
}

/// Program to server, on "windows": kind 1 (OPEN), a window of this size (1 to SIZE_MAX each) and title (at most TITLE_MAX bytes). The handles: the window's channel, and its memory of width x height x 4 bytes.
///
/// Its handles, in order: channel, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open<'a> {
    pub kind: u8,
    pub width: u16,
    pub height: u16,
    pub title: &'a [u8],
}

impl<'a> Open<'a> {
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u16(out, &mut at, self.width)?;
        put_u16(out, &mut at, self.height)?;
        put_bytes(out, &mut at, self.title)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let width = get_u16(message, &mut at)?;
        let height = get_u16(message, &mut at)?;
        let title = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Open { kind, width, height, title })
    }
}

/// Program to server, on "windows": kind 2 (NOTIFY), a notification of 1 to NOTICE_MAX bytes of UTF-8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notify<'a> {
    pub kind: u8,
    pub text: &'a str,
}

impl<'a> Notify<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_text(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let text = get_text(message, &mut at)?;
        (at == message.len()).then_some(Notify { kind, text })
    }
}

/// Log-in to server, on "windows.sessions" - the display's session door, which only the log-in is given (K279, chooser-session-2; its own door since k279-door-1): kind 3 (SESSION), nothing after it, and exactly three handles: the session's door (a channel's receiving end; its programs' "windows"), its own file chooser's requests (a channel's sending end), its hold (one end of a channel; the log-in keeps the other and closes it when the session ends). On the machine's "windows" (refused, 5), on a session's door (refused, 1), or with other handles, all three are closed and nothing is registered. Answered on the hold: SessionRegistered or SessionRefused. A window opened through a session's door has its choices passed to that session's chooser only.
///
/// Its handles, in order: channel, channel, channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    pub kind: u8,
}

impl Session {
    pub const HANDLES: usize = 3;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Session { kind })
    }
}

/// Log-in to server, on a session's hold (K279, k279-restart-1): kind 4 (SESSION_CHOOSER), nothing after it, and exactly one handle: the requests (a channel's sending end) of the session's file chooser, started again after the one before ended. Put in its place: a choice the old one had open is answered Cancelled, and the session's windows choose through the new one. Answered on the hold: SessionRegistered (the session's own number) or SessionRefused (3 the handle is the display's already, 4 the session is not live). Anything else on the hold is dropped, its handles closed.
///
/// Its handles, in order: channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionChooser {
    pub kind: u8,
}

impl SessionChooser {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        (at == message.len()).then_some(SessionChooser { kind })
    }
}

/// Program to server, on "windows" or any door a window may be opened through (desktop-basics-1): kind 7 (DESK_PICTURE), the desktop's picture without a window - `wallpaper`'s - of width x height pixels (both 1 to SIZE_MAX, or both 0 for none: the drawn wallpaper again), laid as `fit` says (0 fill, 1 fit, 2 centre), in XRGB8888. Exactly one handle: a sealed memory object of at least width x height x 4 bytes (one not sealed, or that cannot be sealed, is refused, as Wallpaper's is). Not answered; refused: the handle closed, and why logged.
///
/// Its handles, in order: memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeskPicture {
    pub kind: u8,
    pub width: u32,
    pub height: u32,
    pub fit: u8,
}

impl DeskPicture {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.width)?;
        put_u32(out, &mut at, self.height)?;
        put_u8(out, &mut at, self.fit)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let width = get_u32(message, &mut at)?;
        let height = get_u32(message, &mut at)?;
        let fit = get_u8(message, &mut at)?;
        (at == message.len()).then_some(DeskPicture { kind, width, height, fit })
    }
}

/// Init's shell to server, on "windows.sessions" (K125, k125-lock-1): kind 5 (PROGRAM), a program's own door - `permits` a bit each: 1 if its windows may cover the screen when it asks (its manifest's `fullscreen`), 2 if they may ask the desk to open a file or folder (OpenPath; its manifest's `opens`, files-launch-1), 4 if it is a publisher's app, a third party's, whose windows may not be the input method (InputMethod; publishers-1) - a display before that bit refuses the door; no other bit - and exactly one handle: the receiving end of a channel whose sending end the shell gives the program as its "windows". Windows opened through it count against one program's limit (the setting desktop.window-limit). Not answered: refused (other bytes, other handles, the display's table of doors full), the handle is closed.
///
/// Its handles, in order: channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Program {
    pub kind: u8,
    pub permits: u8,
}

impl Program {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.permits)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let permits = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Program { kind, permits })
    }
}

/// Log-in to server, on "windows.sessions" (K125, k125-lock-1): kind 6 (CHECKER), nothing after it, and exactly one handle: one end of a channel the log-in keeps the other end of for its session's life. The screen lock then opens only with the session's user's password: the display sends CheckAsk on it, the log-in answers CheckRight or CheckWrong. Closed, the session ended.
///
/// Its handles, in order: channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checker {
    pub kind: u8,
}

impl Checker {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Checker { kind })
    }
}

/// Server to log-in, on the checker: kind 1, is this (1 to 64 bytes) the session's user's password? Wiped by both sides once used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckAsk<'a> {
    pub kind: u8,
    pub password: &'a [u8],
}

impl<'a> CheckAsk<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_bytes(out, &mut at, self.password)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let password = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(CheckAsk { kind, password })
    }
}

/// Server to log-in, on the checker (keyd-lock-1): kind 2, the screen is locked - nothing after it, not answered. The log-in locks the session's user's key ring (keyd's Lock on its copy of the session's ring channel) and opens it again (keyd's Session) with the password that next opens the lock, once it found it right. Sent at each lock, and again by a display started again locked; one for a ring locked already changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckLocked {
    pub kind: u8,
}

impl CheckLocked {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        (at == message.len()).then_some(CheckLocked { kind })
    }
}

/// Log-in to server, on the checker: kind 1, it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckRight {
    pub kind: u8,
}

impl CheckRight {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        (at == message.len()).then_some(CheckRight { kind })
    }
}

/// Log-in to server, on the checker: kind 2, it is not - and the log-in checks again for that name only after `wait_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckWrong {
    pub kind: u8,
    pub wait_ms: u32,
}

impl CheckWrong {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.wait_ms)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let wait_ms = get_u32(message, &mut at)?;
        (at == message.len()).then_some(CheckWrong { kind, wait_ms })
    }
}

/// Server to log-in, on a session's hold: kind 1, registered as this session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionRegistered {
    pub kind: u8,
    pub id: u32,
}

impl SessionRegistered {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.id)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let id = get_u32(message, &mut at)?;
        (at == message.len()).then_some(SessionRegistered { kind, id })
    }
}

/// Server to log-in, on a session's hold: kind 2, refused - 1 it came through a session's door, 2 SESSIONS_MAX are registered, 3 a handle of it is another session's already, 4 (to SessionChooser) its session is not live, 5 it came on the machine's "windows", not the session door.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionRefused {
    pub kind: u8,
    pub why: u8,
}

impl SessionRefused {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.why)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let why = get_u8(message, &mut at)?;
        (at == message.len()).then_some(SessionRefused { kind, why })
    }
}

/// Server to program: kind 1 (OPENED), the window's number and the screen's pixel format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opened {
    pub kind: u8,
    pub id: u32,
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
}

impl Opened {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.id)?;
        put_u8(out, &mut at, self.red_size)?;
        put_u8(out, &mut at, self.red_shift)?;
        put_u8(out, &mut at, self.green_size)?;
        put_u8(out, &mut at, self.green_shift)?;
        put_u8(out, &mut at, self.blue_size)?;
        put_u8(out, &mut at, self.blue_shift)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let id = get_u32(message, &mut at)?;
        let red_size = get_u8(message, &mut at)?;
        let red_shift = get_u8(message, &mut at)?;
        let green_size = get_u8(message, &mut at)?;
        let green_shift = get_u8(message, &mut at)?;
        let blue_size = get_u8(message, &mut at)?;
        let blue_shift = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Opened { kind, id, red_size, red_shift, green_size, green_shift, blue_size, blue_shift })
    }
}

/// Server to program: kind 2 (REFUSED), why, in words for a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused<'a> {
    pub kind: u8,
    pub why: &'a [u8],
}

impl<'a> Refused<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_bytes(out, &mut at, self.why)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let why = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Refused { kind, why })
    }
}

/// Server to program: kind 3 (KEY), the bytes a terminal sends for the keys typed; at least one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key<'a> {
    pub kind: u8,
    pub bytes: &'a [u8],
}

impl<'a> Key<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_bytes(out, &mut at, self.bytes)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let bytes = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Key { kind, bytes })
    }
}

/// Server to program: kind 4 (POINTER), where (x and y are i32, here u32 of the same bits) and the buttons held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointer {
    pub kind: u8,
    pub x: u32,
    pub y: u32,
    pub buttons: u8,
}

impl Pointer {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        put_u8(out, &mut at, self.buttons)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        let buttons = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Pointer { kind, x, y, buttons })
    }
}

/// Server to program: kind 5 (FOCUS), 1 got the focus, 0 lost it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Focus {
    pub kind: u8,
    pub focused: u8,
}

impl Focus {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.focused)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let focused = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Focus { kind, focused })
    }
}

/// Server to program: kind 6 (CLOSE), its close box was clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Close {
    pub kind: u8,
}

impl Close {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Close { kind })
    }
}

/// Server to program: kind 7 (KEY_CODE), a key code (Linux's), 1 down or 0 up, and the modifiers held (1 SHIFT, 2 CONTROL, 4 ALT, 8 SUPER).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCode {
    pub kind: u8,
    pub code: u16,
    pub down: u8,
    pub modifiers: u8,
}

impl KeyCode {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u16(out, &mut at, self.code)?;
        put_u8(out, &mut at, self.down)?;
        put_u8(out, &mut at, self.modifiers)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let code = get_u16(message, &mut at)?;
        let down = get_u8(message, &mut at)?;
        let modifiers = get_u8(message, &mut at)?;
        (at == message.len()).then_some(KeyCode { kind, code, down, modifiers })
    }
}

/// Server to program: kind 8 (WHEEL), where (i32s, here u32 of the same bits) and the clicks (an i8, here u8 of the same bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wheel {
    pub kind: u8,
    pub x: u32,
    pub y: u32,
    pub clicks: u8,
}

impl Wheel {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        put_u8(out, &mut at, self.clicks)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        let clicks = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Wheel { kind, x, y, clicks })
    }
}

/// Server to program: kind 9 (COPY), the user asked to copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Copy {
    pub kind: u8,
}

impl Copy {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Copy { kind })
    }
}

/// Server to program: kind 10 (PASTE), `length` bytes of text in the read-only memory object.
///
/// Its handles, in order: memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paste {
    pub kind: u8,
    pub length: u32,
}

impl Paste {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.length)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let length = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Paste { kind, length })
    }
}

/// Server to program: kind 11 (RESIZE), draw at this size and answer Resized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resize {
    pub kind: u8,
    pub width: u32,
    pub height: u32,
}

impl Resize {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.width)?;
        put_u32(out, &mut at, self.height)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let width = get_u32(message, &mut at)?;
        let height = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Resize { kind, width, height })
    }
}

/// Server to program: kind 12 (CUT), as Copy, and the program takes the selection out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cut {
    pub kind: u8,
}

impl Cut {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Cut { kind })
    }
}

/// Server to program, to the terminal only: kind 13 (LAUNCH), the name of a program to start, or (desktop-basics-1) a path to open or a desktop command, 1 to LAUNCH_MAX (56) bytes - what fits a 64-byte stream message after abi::stream::LAUNCH's 8 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Launch<'a> {
    pub kind: u8,
    pub name: &'a [u8],
}

impl<'a> Launch<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_bytes(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let name = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Launch { kind, name })
    }
}

/// Server to program: kind 14 (CONTRAST), high contrast 1 on, 0 off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contrast {
    pub kind: u8,
    pub on: u8,
}

impl Contrast {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.on)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let on = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Contrast { kind, on })
    }
}

/// Server to program: kind 15 (READER), the screen reader 1 on, 0 off (K127).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader {
    pub kind: u8,
    pub on: u8,
}

impl Reader {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.on)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let on = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Reader { kind, on })
    }
}

/// Server to program, to the terminal only: kind 16 (SPEAK), what the screen reader's voice says, 0 to SAY_MAX bytes - none to stop (K127).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speak<'a> {
    pub kind: u8,
    pub text: &'a [u8],
}

impl<'a> Speak<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_bytes(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let text = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Speak { kind, text })
    }
}

/// Server to program: kind 17 (LIGHT), the light theme 1 on, 0 off (K231) - high contrast, when on, still wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Light {
    pub kind: u8,
    pub on: u8,
}

impl Light {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.on)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let on = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Light { kind, on })
    }
}

/// Server to program, to the input method's window only: kind 18, the input method 1 on, 0 off (K234).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputMethodOn {
    pub kind: u8,
    pub on: u8,
}

impl InputMethodOn {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.on)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let on = get_u8(message, &mut at)?;
        (at == message.len()).then_some(InputMethodOn { kind, on })
    }
}

/// Server to program, to the terminal only: kind 19 (SPEAK_AFTER), the focused window's own text for the screen reader's voice, 1 to SAY_MAX bytes - said once the display's words (Speak) are said, never cutting them off (K127).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeakAfter<'a> {
    pub kind: u8,
    pub text: &'a [u8],
}

impl<'a> SpeakAfter<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_bytes(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let text = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(SpeakAfter { kind, text })
    }
}

/// Server to program: kind 20 (REDRAW, K204's rest, desktop-19), draw the whole window again and send its damage - a display started again showed it from what it kept. Nothing follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Redraw {
    pub kind: u8,
}

impl Redraw {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Redraw { kind })
    }
}

/// Server to program: kind 25 (SUBPIXEL, m8-small-1, K231), draw text 0 in grey, 1 for an LCD's RGB stripes, 2 for BGR (gui::subpixel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subpixel {
    pub kind: u8,
    pub way: u8,
}

impl Subpixel {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.way)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let way = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Subpixel { kind, way })
    }
}

/// Server to program: kind 30 (ACCENT, look-1), the accent colour - red, green, blue: the colour of a focus ring, a selection, anything the program marks as the system's (toolkit::Role::Accent, Focus, Selection; Theme::accented). Sent to every window when it changes, and to a new one after Opened while it is not the default amber (E8A838); to every kept window, amber too, after the display restarts. High contrast, when on, still wins. A program that does not know it stays amber. (29 is PLACED; provisional.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accent {
    pub kind: u8,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Accent {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.red)?;
        put_u8(out, &mut at, self.green)?;
        put_u8(out, &mut at, self.blue)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let red = get_u8(message, &mut at)?;
        let green = get_u8(message, &mut at)?;
        let blue = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Accent { kind, red, green, blue })
    }
}

/// Server to program: kind 31 (REDUCE_MOTION, widgets-1, K231), reduce motion 1 on, 0 off: while on, the program moves nothing by itself (a busy progress bar stands still, striped). Sent as Accent is: to every window when it changes, and to a new one after Opened while it is on; to every kept window after the display restarts. A program that does not know it moves as before. (30 is ACCENT; provisional.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReduceMotion {
    pub kind: u8,
    pub on: u8,
}

impl ReduceMotion {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.on)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let on = get_u8(message, &mut at)?;
        (at == message.len()).then_some(ReduceMotion { kind, on })
    }
}

/// Server to program, on a popup's channel: kind 28 (POPUP_DONE, k233-popup-1) - the popup ended: `why` 1 a press outside its chain, 2 its parent changed (closed, moved, resized, put away, lost the focus; the screens changed, a system screen came up), 3 another took its place. It is off the screen already; the server closes its end of the channel next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupDone {
    pub kind: u8,
    pub why: u8,
}

impl PopupDone {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.why)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let why = get_u8(message, &mut at)?;
        (at == message.len()).then_some(PopupDone { kind, why })
    }
}

/// Server to program, on a menu's or tool tip's channel: kind 29 (PLACED, k233-popup-1), once after Opened - where it went after flipping and sliding to stay on the screen: its content's top-left (i32s, here u32 of the same bits) in its parent's pixels from the parent's content's top-left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub kind: u8,
    pub x: u32,
    pub y: u32,
}

impl Placed {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Placed { kind, x, y })
    }
}

/// Server to program: kind 27 (FULLSCREEN_STATE), K125, k125-lock-1 - `state` 1 the window covers the screen now (a Resize to the screen's size comes too), 0 it no longer does (and a Resize back), 2 its Fullscreen was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FullscreenState {
    pub kind: u8,
    pub state: u8,
}

impl FullscreenState {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.state)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let state = get_u8(message, &mut at)?;
        (at == message.len()).then_some(FullscreenState { kind, state })
    }
}

/// Server to program: kind 21 (CHOSEN), the file chooser's answer to Choose (K279) - `status` 0 picked, 1 cancelled, 2 failed, 3 refused - and, when picked, the plain name the user chose and the one file: open only to read for an open, only to write for a save (an empty file beside the one chosen, put in place on Done). No handle when not picked.
///
/// Its handles, in order: file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chosen<'a> {
    pub kind: u8,
    pub status: u8,
    pub name: &'a str,
}

impl<'a> Chosen<'a> {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.status)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let status = get_u8(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Chosen { kind, status, name })
    }
}

/// Server to program: kind 22 (SHOWN), the answer to Frame (window-frames-1) - its `serial`; `shown` 1 drawn on the screen; 0 not drawn - the window minimised or the screen off, answered throttled; 2 discarded - drawn over by the window's next frame before it was shown; `time` the monotonic clock's nanoseconds (CLOCK_MONOTONIC) when the frame was flushed, or when it was answered if not shown; `refresh` nanoseconds from one of the display's frames to the next (its tick, 10,000,000).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub kind: u8,
    pub serial: u32,
    pub shown: u8,
    pub time: u64,
    pub refresh: u32,
}

impl Shown {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.serial)?;
        put_u8(out, &mut at, self.shown)?;
        put_u64(out, &mut at, self.time)?;
        put_u32(out, &mut at, self.refresh)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let serial = get_u32(message, &mut at)?;
        let shown = get_u8(message, &mut at)?;
        let time = get_u64(message, &mut at)?;
        let refresh = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Shown { kind, serial, shown, time, refresh })
    }
}

/// Server to program, to a window that sent Scaled (desktop-k232-1): kind 23 (SCALE), draw at this scale, 1 to 3 - that of the monitor holding most of the window; sent when it first says Scaled and whenever the scale changes, then a Resize to its size at that scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale {
    pub kind: u8,
    pub scale: u8,
}

impl Scale {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.scale)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let scale = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Scale { kind, scale })
    }
}

/// Server to program, to a window that takes drops (desktop-k232-1, K233): kind 24 (DROPPED), a file the user dragged from another window and let go over this one's content - its plain name, never a path, and `writable` 1 if the source let it be written. The one handle is that file only, read-only unless `writable`.
///
/// Its handles, in order: file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dropped<'a> {
    pub kind: u8,
    pub writable: u8,
    pub name: &'a str,
}

impl<'a> Dropped<'a> {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.writable)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let writable = get_u8(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Dropped { kind, writable, name })
    }
}

/// Server to program: kind 26 (BUFFERED; after 22-24 and TheJat-WSL's 25), the answer to Buffer (k229-compose-1) - and said again when the GPU's pixels stop being shown - `status` 0 the window is composed from the GPU resource; 1 the window's memory is shown: the display composes no GPU resources (no 3D device, or another screen), or Buffer came with share 0; 2 refused - not a share, not its proof, or bound to another window; 3 gone - the resource destroyed, or the GPU's driver started again: the window's memory is shown again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Buffered {
    pub kind: u8,
    pub status: u8,
}

impl Buffered {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u8(out, &mut at, self.status)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let status = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Buffered { kind, status })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Damage(Damage),
    Title(Title<'a>),
    Wrote(Wrote),
    Copied(Copied),
    Resized(Resized),
    Attention(Attention),
    Setting(Setting),
    Say(Say<'a>),
    InputMethod(InputMethod),
    Commit(Commit<'a>),
    Caret(Caret),
    Motion(Motion),
    Wallpaper(Wallpaper),
    Drag(Drag),
    Opacity(Opacity),
    Choose(Choose<'a>),
    Done(Done),
    Frame(Frame),
    Scaled(Scaled),
    DragFile(DragFile<'a>),
    Drops(Drops),
    Buffer(Buffer),
    Fullscreen(Fullscreen),
    ChooseKinds(ChooseKinds<'a>),
    OpenPath(OpenPath<'a>),
    Popup(Popup<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Damage::OP => Damage::decode(message).map(Request::Damage),
            Title::OP => Title::decode(message).map(Request::Title),
            Wrote::OP => Wrote::decode(message).map(Request::Wrote),
            Copied::OP => Copied::decode(message).map(Request::Copied),
            Resized::OP => Resized::decode(message).map(Request::Resized),
            Attention::OP => Attention::decode(message).map(Request::Attention),
            Setting::OP => Setting::decode(message).map(Request::Setting),
            Say::OP => Say::decode(message).map(Request::Say),
            InputMethod::OP => InputMethod::decode(message).map(Request::InputMethod),
            Commit::OP => Commit::decode(message).map(Request::Commit),
            Caret::OP => Caret::decode(message).map(Request::Caret),
            Motion::OP => Motion::decode(message).map(Request::Motion),
            Wallpaper::OP => Wallpaper::decode(message).map(Request::Wallpaper),
            Drag::OP => Drag::decode(message).map(Request::Drag),
            Opacity::OP => Opacity::decode(message).map(Request::Opacity),
            Choose::OP => Choose::decode(message).map(Request::Choose),
            Done::OP => Done::decode(message).map(Request::Done),
            Frame::OP => Frame::decode(message).map(Request::Frame),
            Scaled::OP => Scaled::decode(message).map(Request::Scaled),
            DragFile::OP => DragFile::decode(message).map(Request::DragFile),
            Drops::OP => Drops::decode(message).map(Request::Drops),
            Buffer::OP => Buffer::decode(message).map(Request::Buffer),
            Fullscreen::OP => Fullscreen::decode(message).map(Request::Fullscreen),
            ChooseKinds::OP => ChooseKinds::decode(message).map(Request::ChooseKinds),
            OpenPath::OP => OpenPath::decode(message).map(Request::OpenPath),
            Popup::OP => Popup::decode(message).map(Request::Popup),
            _ => None,
        }
    }
}

#[cfg(test)]
mod written_tests {
    use super::*;

    #[test]
    fn every_message_goes_out_and_comes_back() {
        let mut out = [0u8; 512];
        let sent = Version { version: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Version::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Version(sent)));
        assert_eq!(Version::decode(&out[..n + 1]), None);
        let sent = Damage { x: 0x1234, y: 0x1234, width: 0x1234, height: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Damage::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Damage(sent)));
        assert_eq!(Damage::decode(&out[..n + 1]), None);
        let sent = Title { title: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Title::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Title(sent)));
        let sent = Wrote { count: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Wrote::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Wrote(sent)));
        assert_eq!(Wrote::decode(&out[..n + 1]), None);
        let sent = Copied { length: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Copied::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Copied(sent)));
        assert_eq!(Copied::decode(&out[..n + 1]), None);
        let sent = Resized { width: 0x1234_5678, height: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Resized::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Resized(sent)));
        assert_eq!(Resized::decode(&out[..n + 1]), None);
        let sent = Attention;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Attention::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Attention(sent)));
        assert_eq!(Attention::decode(&out[..n + 1]), None);
        let sent = Setting { kind: 7, value: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Setting::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Setting(sent)));
        assert_eq!(Setting::decode(&out[..n + 1]), None);
        let sent = Say { text: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Say::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Say(sent)));
        let sent = InputMethod;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(InputMethod::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::InputMethod(sent)));
        assert_eq!(InputMethod::decode(&out[..n + 1]), None);
        let sent = Commit { text: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Commit::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Commit(sent)));
        let sent = Caret { x: 0x1234, y: 0x1234, height: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Caret::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Caret(sent)));
        assert_eq!(Caret::decode(&out[..n + 1]), None);
        let sent = Motion { on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Motion::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Motion(sent)));
        assert_eq!(Motion::decode(&out[..n + 1]), None);
        let sent = Wallpaper { width: 0x1234_5678, height: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Wallpaper::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Wallpaper(sent)));
        assert_eq!(Wallpaper::decode(&out[..n + 1]), None);
        let sent = Drag { length: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Drag::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Drag(sent)));
        assert_eq!(Drag::decode(&out[..n + 1]), None);
        let sent = Opacity { opacity: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Opacity::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Opacity(sent)));
        assert_eq!(Opacity::decode(&out[..n + 1]), None);
        let sent = Choose { save: 7, title: "x", name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Choose::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Choose(sent)));
        let sent = Done { kept: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Done::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Done(sent)));
        assert_eq!(Done::decode(&out[..n + 1]), None);
        let sent = Frame { serial: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Frame::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Frame(sent)));
        assert_eq!(Frame::decode(&out[..n + 1]), None);
        let sent = Scaled { scale: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Scaled::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Scaled(sent)));
        assert_eq!(Scaled::decode(&out[..n + 1]), None);
        let sent = DragFile { writable: 7, name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(DragFile::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::DragFile(sent)));
        let sent = Drops { on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Drops::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Drops(sent)));
        assert_eq!(Drops::decode(&out[..n + 1]), None);
        let sent = Buffer { share: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Buffer::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Buffer(sent)));
        assert_eq!(Buffer::decode(&out[..n + 1]), None);
        let sent = Fullscreen { on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Fullscreen::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Fullscreen(sent)));
        assert_eq!(Fullscreen::decode(&out[..n + 1]), None);
        let sent = ChooseKinds { save: 7, title: "x", name: "x", kinds: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ChooseKinds::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ChooseKinds(sent)));
        let sent = OpenPath { path: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(OpenPath::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::OpenPath(sent)));
        let sent = Popup { kind: 7, edge: 7, x: 0x1234_5678, y: 0x1234_5678, anchor_width: 0x1234, anchor_height: 0x1234, width: 0x1234, height: 0x1234, title: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Popup::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Popup(sent)));
        let sent = Open { kind: 7, width: 0x1234, height: 0x1234, title: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Open::decode(&out[..n]), Some(sent));
        let sent = Notify { kind: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Notify::decode(&out[..n]), Some(sent));
        let sent = Session { kind: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Session::decode(&out[..n]), Some(sent));
        assert_eq!(Session::decode(&out[..n + 1]), None);
        let sent = SessionChooser { kind: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SessionChooser::decode(&out[..n]), Some(sent));
        assert_eq!(SessionChooser::decode(&out[..n + 1]), None);
        let sent = DeskPicture { kind: 7, width: 0x1234_5678, height: 0x1234_5678, fit: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(DeskPicture::decode(&out[..n]), Some(sent));
        assert_eq!(DeskPicture::decode(&out[..n + 1]), None);
        let sent = Program { kind: 7, permits: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Program::decode(&out[..n]), Some(sent));
        assert_eq!(Program::decode(&out[..n + 1]), None);
        let sent = Checker { kind: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Checker::decode(&out[..n]), Some(sent));
        assert_eq!(Checker::decode(&out[..n + 1]), None);
        let sent = CheckAsk { kind: 7, password: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(CheckAsk::decode(&out[..n]), Some(sent));
        let sent = CheckLocked { kind: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(CheckLocked::decode(&out[..n]), Some(sent));
        assert_eq!(CheckLocked::decode(&out[..n + 1]), None);
        let sent = CheckRight { kind: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(CheckRight::decode(&out[..n]), Some(sent));
        assert_eq!(CheckRight::decode(&out[..n + 1]), None);
        let sent = CheckWrong { kind: 7, wait_ms: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(CheckWrong::decode(&out[..n]), Some(sent));
        assert_eq!(CheckWrong::decode(&out[..n + 1]), None);
        let sent = SessionRegistered { kind: 7, id: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SessionRegistered::decode(&out[..n]), Some(sent));
        assert_eq!(SessionRegistered::decode(&out[..n + 1]), None);
        let sent = SessionRefused { kind: 7, why: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SessionRefused::decode(&out[..n]), Some(sent));
        assert_eq!(SessionRefused::decode(&out[..n + 1]), None);
        let sent = Opened { kind: 7, id: 0x1234_5678, red_size: 7, red_shift: 7, green_size: 7, green_shift: 7, blue_size: 7, blue_shift: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Opened::decode(&out[..n]), Some(sent));
        assert_eq!(Opened::decode(&out[..n + 1]), None);
        let sent = Refused { kind: 7, why: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Refused::decode(&out[..n]), Some(sent));
        let sent = Key { kind: 7, bytes: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Key::decode(&out[..n]), Some(sent));
        let sent = Pointer { kind: 7, x: 0x1234_5678, y: 0x1234_5678, buttons: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Pointer::decode(&out[..n]), Some(sent));
        assert_eq!(Pointer::decode(&out[..n + 1]), None);
        let sent = Focus { kind: 7, focused: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Focus::decode(&out[..n]), Some(sent));
        assert_eq!(Focus::decode(&out[..n + 1]), None);
        let sent = Close { kind: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Close::decode(&out[..n]), Some(sent));
        assert_eq!(Close::decode(&out[..n + 1]), None);
        let sent = KeyCode { kind: 7, code: 0x1234, down: 7, modifiers: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(KeyCode::decode(&out[..n]), Some(sent));
        assert_eq!(KeyCode::decode(&out[..n + 1]), None);
        let sent = Wheel { kind: 7, x: 0x1234_5678, y: 0x1234_5678, clicks: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Wheel::decode(&out[..n]), Some(sent));
        assert_eq!(Wheel::decode(&out[..n + 1]), None);
        let sent = Copy { kind: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Copy::decode(&out[..n]), Some(sent));
        assert_eq!(Copy::decode(&out[..n + 1]), None);
        let sent = Paste { kind: 7, length: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Paste::decode(&out[..n]), Some(sent));
        assert_eq!(Paste::decode(&out[..n + 1]), None);
        let sent = Resize { kind: 7, width: 0x1234_5678, height: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Resize::decode(&out[..n]), Some(sent));
        assert_eq!(Resize::decode(&out[..n + 1]), None);
        let sent = Cut { kind: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Cut::decode(&out[..n]), Some(sent));
        assert_eq!(Cut::decode(&out[..n + 1]), None);
        let sent = Launch { kind: 7, name: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Launch::decode(&out[..n]), Some(sent));
        let sent = Contrast { kind: 7, on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Contrast::decode(&out[..n]), Some(sent));
        assert_eq!(Contrast::decode(&out[..n + 1]), None);
        let sent = Reader { kind: 7, on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Reader::decode(&out[..n]), Some(sent));
        assert_eq!(Reader::decode(&out[..n + 1]), None);
        let sent = Speak { kind: 7, text: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Speak::decode(&out[..n]), Some(sent));
        let sent = Light { kind: 7, on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Light::decode(&out[..n]), Some(sent));
        assert_eq!(Light::decode(&out[..n + 1]), None);
        let sent = InputMethodOn { kind: 7, on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(InputMethodOn::decode(&out[..n]), Some(sent));
        assert_eq!(InputMethodOn::decode(&out[..n + 1]), None);
        let sent = SpeakAfter { kind: 7, text: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SpeakAfter::decode(&out[..n]), Some(sent));
        let sent = Redraw { kind: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Redraw::decode(&out[..n]), Some(sent));
        assert_eq!(Redraw::decode(&out[..n + 1]), None);
        let sent = Subpixel { kind: 7, way: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Subpixel::decode(&out[..n]), Some(sent));
        assert_eq!(Subpixel::decode(&out[..n + 1]), None);
        let sent = Accent { kind: 7, red: 7, green: 7, blue: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Accent::decode(&out[..n]), Some(sent));
        assert_eq!(Accent::decode(&out[..n + 1]), None);
        let sent = ReduceMotion { kind: 7, on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ReduceMotion::decode(&out[..n]), Some(sent));
        assert_eq!(ReduceMotion::decode(&out[..n + 1]), None);
        let sent = PopupDone { kind: 7, why: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(PopupDone::decode(&out[..n]), Some(sent));
        assert_eq!(PopupDone::decode(&out[..n + 1]), None);
        let sent = Placed { kind: 7, x: 0x1234_5678, y: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Placed::decode(&out[..n]), Some(sent));
        assert_eq!(Placed::decode(&out[..n + 1]), None);
        let sent = FullscreenState { kind: 7, state: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(FullscreenState::decode(&out[..n]), Some(sent));
        assert_eq!(FullscreenState::decode(&out[..n + 1]), None);
        let sent = Chosen { kind: 7, status: 7, name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Chosen::decode(&out[..n]), Some(sent));
        let sent = Shown { kind: 7, serial: 0x1234_5678, shown: 7, time: 0x1234_5678_9abc_def0, refresh: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Shown::decode(&out[..n]), Some(sent));
        assert_eq!(Shown::decode(&out[..n + 1]), None);
        let sent = Scale { kind: 7, scale: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Scale::decode(&out[..n]), Some(sent));
        assert_eq!(Scale::decode(&out[..n + 1]), None);
        let sent = Dropped { kind: 7, writable: 7, name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Dropped::decode(&out[..n]), Some(sent));
        let sent = Buffered { kind: 7, status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Buffered::decode(&out[..n]), Some(sent));
        assert_eq!(Buffered::decode(&out[..n + 1]), None);
    }
}
