//! The `display` protocol, version 1. The display protocol (abi::display): what init, the drivers of keyboards and pointing devices, and the shell send to the display, and to the terminal behind it (term, or the serial port's driver where there is no screen). One message each, its first byte saying what it is; numbers little-endian.
//!
//! Written by tools/idl from idl/display.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "display";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_INFO: u8 = 1;
pub const OP_TEXT: u8 = 2;
pub const OP_STALL: u8 = 3;
pub const OP_POINTER: u8 = 4;
pub const OP_BENCH: u8 = 5;
pub const OP_KEYS: u8 = 6;
pub const OP_KEY: u8 = 7;
pub const OP_LAYOUT: u8 = 8;
pub const OP_CRASH_TERMINAL: u8 = 9;
pub const OP_SIZE: u8 = 10;
pub const OP_DEAF: u8 = 11;
pub const OP_MODE: u8 = 12;
pub const OP_READ: u8 = 13;
pub const OP_CRASH_WM: u8 = 14;
pub const OP_ACCEL: u8 = 15;
pub const OP_CONTRAST: u8 = 16;
pub const OP_ZOOM: u8 = 17;
pub const OP_READER: u8 = 18;
pub const OP_BLANK: u8 = 20;
pub const OP_THEME: u8 = 21;
pub const OP_PANE: u8 = 22;
pub const OP_MONITORS: u8 = 23;
pub const OP_REDUCE_MOTION: u8 = 24;
pub const OP_DIRECTORY: u8 = 25;
pub const OP_TOUCH: u8 = 26;
pub const OP_CHOSEN: u8 = 27;
pub const OP_SCALE: u8 = 32;
pub const OP_ACCENT: u8 = 36;
pub const OP_SHAPE: u8 = 37;
pub const OP_TRANSPARENCY: u8 = 38;
pub const OP_THEMES: u8 = 39;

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

/// From init, first: what to draw on, an abi::FramebufferInfo of 19 bytes. To the display it may bring one handle, the channel of a virtio GPU's flushes (K123), when there is one; the IDL has no optional handle, so it is not listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub bpp: u8,
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
}

impl Info {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.width)?;
        put_u32(out, &mut at, self.height)?;
        put_u32(out, &mut at, self.pitch)?;
        put_u8(out, &mut at, self.bpp)?;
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
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let width = get_u32(message, &mut at)?;
        let height = get_u32(message, &mut at)?;
        let pitch = get_u32(message, &mut at)?;
        let bpp = get_u8(message, &mut at)?;
        let red_size = get_u8(message, &mut at)?;
        let red_shift = get_u8(message, &mut at)?;
        let green_size = get_u8(message, &mut at)?;
        let green_shift = get_u8(message, &mut at)?;
        let blue_size = get_u8(message, &mut at)?;
        let blue_shift = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Info { width, height, pitch, bpp, red_size, red_shift, green_size, green_shift, blue_size, blue_shift })
    }
}

/// Terminal bytes to show, passed on in order to the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Text<'a> {
    pub bytes: &'a [u8],
}

impl<'a> Text<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.bytes)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let bytes = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Text { bytes })
    }
}

/// A test: the display does nothing for this many ticks (at most STALL_MAX).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stall {
    pub ticks: u64,
}

impl Stall {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.ticks)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ticks = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Stall { ticks })
    }
}

/// From a pointing device's driver: absolute 0 (moved by x, y) or 1 (at x, y, each 0 to 0x7FFF); x and y are i32, here u32 of the same bits; buttons a bit each (1 left, 2 right, 4 middle); wheel an i8, here u8 of the same bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointer {
    pub absolute: u8,
    pub x: u32,
    pub y: u32,
    pub buttons: u8,
    pub wheel: u8,
}

impl Pointer {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.absolute)?;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        put_u8(out, &mut at, self.buttons)?;
        put_u8(out, &mut at, self.wheel)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let absolute = get_u8(message, &mut at)?;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        let buttons = get_u8(message, &mut at)?;
        let wheel = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Pointer { absolute, x, y, buttons, wheel })
    }
}

/// The desktop benchmark: one composition and a drag, timed. Nothing follows - but `display bench compose` sends one byte more, 1 (BENCH_COMPOSE): the composition benchmark instead (k229-measure-1), each frame timed at this screen's size; the IDL has no optional field, so it is not listed. Or (k229-blend-2) 2 (BENCH_TEXTURES_OFF) or 3 (BENCH_TEXTURES_ON): windows' memory no longer kept as the GPU's textures, or every window's kept so (by default only translucent windows are) - `display bench textures off|on`. Or (gui-fast-1) 4 (gui::protocol::BENCH_FRAMES): the frames the display draws watched, each timed, and each new window to its first frame; sent again, what was seen said - `display bench frames`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bench;

impl Bench {
    pub const OP: u8 = 5;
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
        (at == message.len()).then_some(Bench)
    }
}

/// Time the next `count` keys to the screen (at most KEYS_MAX).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    pub count: u32,
}

impl Keys {
    pub const OP: u8 = 6;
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
        (at == message.len()).then_some(Keys { count })
    }
}

/// From a keyboard's driver: a key code (Linux's numbering), and 1 down or 0 up - or code 0 and 2 (KEYS_UP, K285): the driver has just started, every key it said was down is up. 4 bytes, or 5 (small-display-1): then a last byte, the driver's number (abi::display::KEY_FROM_PS2 1, KEY_FROM_VIRTIO 2, KEY_FROM_USB 3, KEY_FROM_BLUETOOTH 4; below KEY_SOURCES), so that a driver's start lets go of its own keys only. The drivers send the 5-byte form; the display takes both, reading KEY's bytes itself (`key_of`). The layout below is the 4-byte form: the IDL has no optional last field, and `Key::decode` refuses the 5th byte - growing the layout would change display's released version 1, for no reader (nothing decodes KEY through it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub code: u16,
    pub down: u8,
}

impl Key {
    pub const OP: u8 = 7;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.code)?;
        put_u8(out, &mut at, self.down)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let code = get_u16(message, &mut at)?;
        let down = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Key { code, down })
    }
}

/// The keyboard layout's name, ASCII, 1 to LAYOUT_NAME_MAX bytes ("us", "dvorak").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout<'a> {
    pub name: &'a str,
}

impl<'a> Layout<'a> {
    pub const OP: u8 = 8;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Layout { name })
    }
}

/// A test: passed on to the terminal, which crashes on it. Nothing follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrashTerminal;

impl CrashTerminal {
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
        (at == message.len()).then_some(CrashTerminal)
    }
}

/// To the terminal: its size, answered SizeAnswer on the handle.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size;

impl Size {
    pub const OP: u8 = 10;
    pub const HANDLES: usize = 1;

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
        (at == message.len()).then_some(Size)
    }
}

/// A test: the display reads no messages for this many ticks (at most STALL_MAX), but answers init's pings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deaf {
    pub ticks: u64,
}

impl Deaf {
    pub const OP: u8 = 11;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.ticks)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ticks = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Deaf { ticks })
    }
}

/// To the terminal: the mode flags, 1 CANONICAL, 2 ECHO, 4 SIGNALS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub flags: u8,
}

impl Mode {
    pub const OP: u8 = 12;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.flags)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let flags = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Mode { flags })
    }
}

/// To the terminal: the reader waits for the next line, or key in a raw mode. Nothing follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read;

impl Read {
    pub const OP: u8 = 13;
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
        (at == message.len()).then_some(Read)
    }
}

/// A test: passed on to the window manager, which crashes on it. Nothing follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrashWm;

impl CrashWm {
    pub const OP: u8 = 14;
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
        (at == message.len()).then_some(CrashWm)
    }
}

/// The pointer's acceleration, 0 (off) to ACCEL_MAX.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accel {
    pub level: u8,
}

impl Accel {
    pub const OP: u8 = 15;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.level)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let level = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Accel { level })
    }
}

/// High contrast: 1 on, 0 off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contrast {
    pub on: u8,
}

impl Contrast {
    pub const OP: u8 = 16;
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
        (at == message.len()).then_some(Contrast { on })
    }
}

/// The magnifier, 1 (none) to 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zoom {
    pub zoom: u8,
}

impl Zoom {
    pub const OP: u8 = 17;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.zoom)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let zoom = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Zoom { zoom })
    }
}

/// The screen reader (K127): 1 on, 0 off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader {
    pub on: u8,
}

impl Reader {
    pub const OP: u8 = 18;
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
        (at == message.len()).then_some(Reader { on })
    }
}

/// The screen off after this many minutes without a key or the pointer (K244): 0 never, at most 240.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blank {
    pub minutes: u8,
}

impl Blank {
    pub const OP: u8 = 20;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.minutes)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let minutes = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Blank { minutes })
    }
}

/// The theme (K231): 0 dark, 1 light. High contrast, when on, wins over both. (19 is desktop-3's display crash test, 20 power-1's Blank.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub look: u8,
}

impl Theme {
    pub const OP: u8 = 21;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.look)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let look = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Theme { look })
    }
}

/// To the terminal, from one of its shells (K271): a new tab's or pane's shell - the channel its screen comes on and the one its keys go to. Asked for by the terminal on the shell's keys (abi::stream::PANE). (19 is CRASH, 20 BLANK, 21 THEME.)
///
/// Its handles, in order: screen, keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pane;

impl Pane {
    pub const OP: u8 = 22;
    pub const HANDLES: usize = 2;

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
        (at == message.len()).then_some(Pane)
    }
}

/// The monitors (K232): the desktop on 1 to 4 of a virtio GPU's outputs, side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Monitors {
    pub count: u8,
}

impl Monitors {
    pub const OP: u8 = 23;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.count)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let count = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Monitors { count })
    }
}

/// Reduce motion (K231): 1 the windows' animations off, 0 on again. High contrast turns them off too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReduceMotion {
    pub on: u8,
}

impl ReduceMotion {
    pub const OP: u8 = 24;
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
        (at == message.len()).then_some(ReduceMotion { on })
    }
}

/// To the terminal, from its shell (term-18): the shell's directory, told at a prompt when it changed - absolute, at most 240 bytes, UTF-8 with no control character (abi::stream::directory_of); empty when the shell's cannot be told, and the terminal forgets the one it had. The terminal keeps each pane's for the next start. (24 is desktop-18's ReduceMotion.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Directory<'a> {
    pub path: &'a [u8],
}

impl<'a> Directory<'a> {
    pub const OP: u8 = 25;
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
        (at == message.len()).then_some(Directory { path })
    }
}

/// From a touchscreen's driver (K232): every finger on the screen now, five bytes each - its number (the same while it is down), x and y as u16 on 0 to 0x7FFF - at most TOUCH_MAX (10); none, the touch has ended. What the fingers mean is the display's (gui::gesture).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touch<'a> {
    pub contacts: &'a [u8],
}

impl<'a> Touch<'a> {
    pub const OP: u8 = 26;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.contacts)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let contacts = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Touch { contacts })
    }
}

/// From the file chooser, on a choice's own channel only (K279) - the channel the display made for one window's Choose, never "display": the user's answer, `status` as the window protocol's Chosen, the plain name picked, and when picked the one file, passed on to the window that asked. On that channel the chooser also opens its window (window protocol OPEN), which the display then keeps for the user's own keys and clicks.
///
/// Its handles, in order: file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chosen<'a> {
    pub status: u8,
    pub name: &'a str,
}

impl<'a> Chosen<'a> {
    pub const OP: u8 = 27;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.status)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let status = get_u8(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Chosen { status, name })
    }
}

/// A monitor's scale (K232, desktop-k232-1): `output` 0 to 3 (the GPU's scanout order; 0 the one monitor of any other screen), `scale` 1 to 3 chosen by hand or 0 automatic (the one its size calls for). The desktop is laid out again; each window that draws at its monitor's scale is told the new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale {
    pub output: u8,
    pub scale: u8,
}

impl Scale {
    pub const OP: u8 = 32;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.output)?;
        put_u8(out, &mut at, self.scale)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let output = get_u8(message, &mut at)?;
        let scale = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Scale { output, scale })
    }
}

/// The accent colour (look-1): red, green and blue - the focused window's title bar and edge, the start button, every window's focus ring and selection (each program told, window event Accent). Any colour; high contrast, when on, wins. Kept by settingsd as desktop.accent. (35 is login-screen-1's Forget; provisional.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accent {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Accent {
    pub const OP: u8 = 36;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.red)?;
        put_u8(out, &mut at, self.green)?;
        put_u8(out, &mut at, self.blue)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let red = get_u8(message, &mut at)?;
        let green = get_u8(message, &mut at)?;
        let blue = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Accent { red, green, blue })
    }
}

/// The corners and the shadows (look-1's theme packs): the radius 0 to 8, the shadows' strength 0 to 3 (2 as before). Kept by settingsd as desktop.shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub corners: u8,
    pub shadow: u8,
}

impl Shape {
    pub const OP: u8 = 37;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.corners)?;
        put_u8(out, &mut at, self.shadow)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let corners = get_u8(message, &mut at)?;
        let shadow = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Shape { corners, shadow })
    }
}

/// Transparency (look-1): 1 on, 0 off - the panel and the start menu frosted glass, windows' own opacity shown; off, all solid. High contrast turns it off whatever it says. Kept by settingsd as desktop.transparency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transparency {
    pub on: u8,
}

impl Transparency {
    pub const OP: u8 = 38;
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
        (at == message.len()).then_some(Transparency { on })
    }
}

/// The cursor's and the icons' themes (look-2): the cursor's theme (0 thetaaj, 1 dark), its size 1 to 4, the icons' theme (0 thetaaj, 1 mono); 255 in any leaves that part as it is. High contrast draws its own cursor and mono icons whatever they say; the lock keeps the thetaaj cursor at the size chosen. Kept by settingsd as desktop.themes. (Provisional: the next free on 2027-01-01.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Themes {
    pub cursor: u8,
    pub size: u8,
    pub icons: u8,
}

impl Themes {
    pub const OP: u8 = 39;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.cursor)?;
        put_u8(out, &mut at, self.size)?;
        put_u8(out, &mut at, self.icons)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let cursor = get_u8(message, &mut at)?;
        let size = get_u8(message, &mut at)?;
        let icons = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Themes { cursor, size, icons })
    }
}

/// The terminal's answer to Size: `kind` is SIZE (10) again, then its columns and rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeAnswer {
    pub kind: u8,
    pub columns: u16,
    pub rows: u16,
}

impl SizeAnswer {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u16(out, &mut at, self.columns)?;
        put_u16(out, &mut at, self.rows)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let columns = get_u16(message, &mut at)?;
        let rows = get_u16(message, &mut at)?;
        (at == message.len()).then_some(SizeAnswer { kind, columns, rows })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Info(Info),
    Text(Text<'a>),
    Stall(Stall),
    Pointer(Pointer),
    Bench(Bench),
    Keys(Keys),
    Key(Key),
    Layout(Layout<'a>),
    CrashTerminal(CrashTerminal),
    Size(Size),
    Deaf(Deaf),
    Mode(Mode),
    Read(Read),
    CrashWm(CrashWm),
    Accel(Accel),
    Contrast(Contrast),
    Zoom(Zoom),
    Reader(Reader),
    Blank(Blank),
    Theme(Theme),
    Pane(Pane),
    Monitors(Monitors),
    ReduceMotion(ReduceMotion),
    Directory(Directory<'a>),
    Touch(Touch<'a>),
    Chosen(Chosen<'a>),
    Scale(Scale),
    Accent(Accent),
    Shape(Shape),
    Transparency(Transparency),
    Themes(Themes),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Info::OP => Info::decode(message).map(Request::Info),
            Text::OP => Text::decode(message).map(Request::Text),
            Stall::OP => Stall::decode(message).map(Request::Stall),
            Pointer::OP => Pointer::decode(message).map(Request::Pointer),
            Bench::OP => Bench::decode(message).map(Request::Bench),
            Keys::OP => Keys::decode(message).map(Request::Keys),
            Key::OP => Key::decode(message).map(Request::Key),
            Layout::OP => Layout::decode(message).map(Request::Layout),
            CrashTerminal::OP => CrashTerminal::decode(message).map(Request::CrashTerminal),
            Size::OP => Size::decode(message).map(Request::Size),
            Deaf::OP => Deaf::decode(message).map(Request::Deaf),
            Mode::OP => Mode::decode(message).map(Request::Mode),
            Read::OP => Read::decode(message).map(Request::Read),
            CrashWm::OP => CrashWm::decode(message).map(Request::CrashWm),
            Accel::OP => Accel::decode(message).map(Request::Accel),
            Contrast::OP => Contrast::decode(message).map(Request::Contrast),
            Zoom::OP => Zoom::decode(message).map(Request::Zoom),
            Reader::OP => Reader::decode(message).map(Request::Reader),
            Blank::OP => Blank::decode(message).map(Request::Blank),
            Theme::OP => Theme::decode(message).map(Request::Theme),
            Pane::OP => Pane::decode(message).map(Request::Pane),
            Monitors::OP => Monitors::decode(message).map(Request::Monitors),
            ReduceMotion::OP => ReduceMotion::decode(message).map(Request::ReduceMotion),
            Directory::OP => Directory::decode(message).map(Request::Directory),
            Touch::OP => Touch::decode(message).map(Request::Touch),
            Chosen::OP => Chosen::decode(message).map(Request::Chosen),
            Scale::OP => Scale::decode(message).map(Request::Scale),
            Accent::OP => Accent::decode(message).map(Request::Accent),
            Shape::OP => Shape::decode(message).map(Request::Shape),
            Transparency::OP => Transparency::decode(message).map(Request::Transparency),
            Themes::OP => Themes::decode(message).map(Request::Themes),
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
        let sent = Info { width: 0x1234_5678, height: 0x1234_5678, pitch: 0x1234_5678, bpp: 7, red_size: 7, red_shift: 7, green_size: 7, green_shift: 7, blue_size: 7, blue_shift: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Info::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Info(sent)));
        assert_eq!(Info::decode(&out[..n + 1]), None);
        let sent = Text { bytes: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Text::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Text(sent)));
        let sent = Stall { ticks: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Stall::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Stall(sent)));
        assert_eq!(Stall::decode(&out[..n + 1]), None);
        let sent = Pointer { absolute: 7, x: 0x1234_5678, y: 0x1234_5678, buttons: 7, wheel: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Pointer::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Pointer(sent)));
        assert_eq!(Pointer::decode(&out[..n + 1]), None);
        let sent = Bench;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Bench::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Bench(sent)));
        assert_eq!(Bench::decode(&out[..n + 1]), None);
        let sent = Keys { count: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Keys::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Keys(sent)));
        assert_eq!(Keys::decode(&out[..n + 1]), None);
        let sent = Key { code: 0x1234, down: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Key::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Key(sent)));
        assert_eq!(Key::decode(&out[..n + 1]), None);
        let sent = Layout { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Layout::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Layout(sent)));
        let sent = CrashTerminal;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(CrashTerminal::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::CrashTerminal(sent)));
        assert_eq!(CrashTerminal::decode(&out[..n + 1]), None);
        let sent = Size;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Size::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Size(sent)));
        assert_eq!(Size::decode(&out[..n + 1]), None);
        let sent = Deaf { ticks: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Deaf::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Deaf(sent)));
        assert_eq!(Deaf::decode(&out[..n + 1]), None);
        let sent = Mode { flags: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Mode::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Mode(sent)));
        assert_eq!(Mode::decode(&out[..n + 1]), None);
        let sent = Read;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Read::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Read(sent)));
        assert_eq!(Read::decode(&out[..n + 1]), None);
        let sent = CrashWm;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(CrashWm::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::CrashWm(sent)));
        assert_eq!(CrashWm::decode(&out[..n + 1]), None);
        let sent = Accel { level: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Accel::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Accel(sent)));
        assert_eq!(Accel::decode(&out[..n + 1]), None);
        let sent = Contrast { on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Contrast::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Contrast(sent)));
        assert_eq!(Contrast::decode(&out[..n + 1]), None);
        let sent = Zoom { zoom: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Zoom::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Zoom(sent)));
        assert_eq!(Zoom::decode(&out[..n + 1]), None);
        let sent = Reader { on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Reader::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Reader(sent)));
        assert_eq!(Reader::decode(&out[..n + 1]), None);
        let sent = Blank { minutes: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Blank::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Blank(sent)));
        assert_eq!(Blank::decode(&out[..n + 1]), None);
        let sent = Theme { look: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Theme::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Theme(sent)));
        assert_eq!(Theme::decode(&out[..n + 1]), None);
        let sent = Pane;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Pane::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Pane(sent)));
        assert_eq!(Pane::decode(&out[..n + 1]), None);
        let sent = Monitors { count: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Monitors::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Monitors(sent)));
        assert_eq!(Monitors::decode(&out[..n + 1]), None);
        let sent = ReduceMotion { on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ReduceMotion::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ReduceMotion(sent)));
        assert_eq!(ReduceMotion::decode(&out[..n + 1]), None);
        let sent = Directory { path: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Directory::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Directory(sent)));
        let sent = Touch { contacts: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Touch::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Touch(sent)));
        let sent = Chosen { status: 7, name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Chosen::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Chosen(sent)));
        let sent = Scale { output: 7, scale: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Scale::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Scale(sent)));
        assert_eq!(Scale::decode(&out[..n + 1]), None);
        let sent = Accent { red: 7, green: 7, blue: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Accent::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Accent(sent)));
        assert_eq!(Accent::decode(&out[..n + 1]), None);
        let sent = Shape { corners: 7, shadow: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Shape::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Shape(sent)));
        assert_eq!(Shape::decode(&out[..n + 1]), None);
        let sent = Transparency { on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Transparency::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Transparency(sent)));
        assert_eq!(Transparency::decode(&out[..n + 1]), None);
        let sent = Themes { cursor: 7, size: 7, icons: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Themes::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Themes(sent)));
        assert_eq!(Themes::decode(&out[..n + 1]), None);
        let sent = SizeAnswer { kind: 7, columns: 0x1234, rows: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SizeAnswer::decode(&out[..n]), Some(sent));
        assert_eq!(SizeAnswer::decode(&out[..n + 1]), None);
    }
}
