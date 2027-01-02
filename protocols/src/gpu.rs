//! The `gpu` protocol, version 1. The gpu protocol: the private channel from the display to the driver of a virtio GPU (`gpu`, K123), both MaK-WSL's (k229-1, K229's step 1, agreed in mail 321 as a description of the channel as it is). init makes the channel, gives the driver its receiving end and the display a sending end with Info (idl/display.idl); the driver never answers on it. A message is one byte (Power), or one or more records of 16 bytes, each four u32s; a record's first u32 says what it is: a value below Report is a rectangle's x (Flush). Shape takes the rest of its message after its record. A driver started again (desktop-8) reads on from where the last stopped. No first byte of its own, so every message here is a reply; request 0, Version, is every protocol's and is not served on this channel.
//!
//! Written by tools/idl from idl/gpu.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "gpu";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;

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

/// Display to driver: this rectangle of the screen's resource was drawn - copy it to the host's resource and show it (TRANSFER_TO_HOST_2D and RESOURCE_FLUSH). x below 0xFFFFFFF3 (every mark is above); cut to the resource. Up to BATCH_MAX in a message, each kept apart (gpu-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flush {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Flush {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        put_u32(out, &mut at, self.width)?;
        put_u32(out, &mut at, self.height)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        let width = get_u32(message, &mut at)?;
        let height = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Flush { x, y, width, height })
    }
}

/// Display to driver (`display bench`): print what the flushes since the last report cost, `part` naming the part it closes (0: what came before the bench). mark is 0xFFFFFFFF; the rest 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub mark: u32,
    pub part: u32,
    pub unused: u32,
    pub unused2: u32,
}

impl Report {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.part)?;
        put_u32(out, &mut at, self.unused)?;
        put_u32(out, &mut at, self.unused2)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let part = get_u32(message, &mut at)?;
        let unused = get_u32(message, &mut at)?;
        let unused2 = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Report { mark, part, unused, unused2 })
    }
}

/// Display to driver (K232): the monitors laid out again - `count` (1 to 4) Flush-shaped records follow, each a monitor's rectangle of the new resource, side by side. mark is 0xFFFFFFFE; the rest 0. What was waiting is dropped: the display draws everything again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub mark: u32,
    pub count: u32,
    pub unused: u32,
    pub unused2: u32,
}

impl Layout {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.count)?;
        put_u32(out, &mut at, self.unused)?;
        put_u32(out, &mut at, self.unused2)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let count = get_u32(message, &mut at)?;
        let unused = get_u32(message, &mut at)?;
        let unused2 = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Layout { mark, count, unused, unused2 })
    }
}

/// Display to driver (K244): the screen off (0) or on (1), on every scanout showing it. The whole message is this one byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Power {
    pub on: u8,
}

impl Power {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.on)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let on = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Power { on })
    }
}

/// Display to driver (k229-1): the pointer's hot spot (look-2: the arrow's tip, or a shape's middle) at (x, y) of the screen's resource on the cursor plane, the shape last sent; `shown` 0 hides it. mark is 0xFFFFFFFD. The driver shows it on the scanout whose rectangle holds (x, y), at (x, y) less that rectangle's corner; before any Shape, or without a cursor plane, it is only remembered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub mark: u32,
    pub x: u32,
    pub y: u32,
    pub shown: u32,
}

impl Cursor {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        put_u32(out, &mut at, self.shown)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        let shown = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Cursor { mark, x, y, shown })
    }
}

/// Display to driver (k229-1): does this driver have a cursor plane? mark is 0xFFFFFFFC, sent alone, with the sending end of a channel the driver answers on: one byte, 1 (the cursor queue and a 64x64 cursor resource are set up: the display stops drawing the arrow) or 0 (not: it goes on drawing it). The driver keeps that end while it runs: the display sees it closed when the driver ends, draws the arrow again, and asks the next. The cursor is hidden until the next Cursor.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hello {
    pub mark: u32,
    pub unused: u32,
    pub unused2: u32,
    pub unused3: u32,
}

impl Hello {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.unused)?;
        put_u32(out, &mut at, self.unused2)?;
        put_u32(out, &mut at, self.unused3)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let unused = get_u32(message, &mut at)?;
        let unused2 = get_u32(message, &mut at)?;
        let unused3 = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Hello { mark, unused, unused2, unused3 })
    }
}

/// Display to driver (k229-1): the pointer's picture, `width` x `height` (1 to 64 each; the display sends at most 60, as 64x64 and the record pass a message's 16 KiB) pixels of 32-bit ARGB, alpha in the top byte - straight, not premultiplied (look-2: smooth edges, alpha the pixel's cover) - row after row; (hot_x, hot_y) its hot spot (the arrow's tip, a shape's middle), inside it. mark is 0xFFFFFFFB. Sent when the shape, its look or its size changes (look-2; a monitor of another scale), and again after each Hello answered 1. Shown at the last Cursor's place, if it was shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape<'a> {
    pub mark: u32,
    pub width: u16,
    pub height: u16,
    pub hot_x: u16,
    pub hot_y: u16,
    pub unused: u32,
    pub pixels: &'a [u8],
}

impl<'a> Shape<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u16(out, &mut at, self.width)?;
        put_u16(out, &mut at, self.height)?;
        put_u16(out, &mut at, self.hot_x)?;
        put_u16(out, &mut at, self.hot_y)?;
        put_u32(out, &mut at, self.unused)?;
        put_bytes(out, &mut at, self.pixels)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let width = get_u16(message, &mut at)?;
        let height = get_u16(message, &mut at)?;
        let hot_x = get_u16(message, &mut at)?;
        let hot_y = get_u16(message, &mut at)?;
        let unused = get_u32(message, &mut at)?;
        let pixels = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Shape { mark, width, height, hot_x, hot_y, unused, pixels })
    }
}

/// Display to driver (k229-compose-1, K229 steps 3-5): window `window` (the display's number for it) is to show the program's GPU resource shared as `share` (gpu3d.idl's Share), with the share's proof - the handle the program gave the display with it (window.idl's Buffer). mark is 0xFFFFFFFA. The driver checks the proof is the share's, that the share is bound to no other window, and attaches the resource to its compositor's context, the display's own on the host; it answers Bound on the Hello's channel either way. A window had another share bound: that one is unbound first.
///
/// Its handles, in order: proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bind {
    pub mark: u32,
    pub window: u32,
    pub share: u32,
    pub unused: u32,
}

impl Bind {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.window)?;
        put_u32(out, &mut at, self.share)?;
        put_u32(out, &mut at, self.unused)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let window = get_u32(message, &mut at)?;
        let share = get_u32(message, &mut at)?;
        let unused = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Bind { mark, window, share, unused })
    }
}

/// Display to driver (k229-compose-1): window `window` shows no share any more (it closed, or went back to its memory): its resource taken out of the compositor's context. mark is 0xFFFFFFF9.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unbind {
    pub mark: u32,
    pub window: u32,
    pub unused: u32,
    pub unused2: u32,
}

impl Unbind {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.window)?;
        put_u32(out, &mut at, self.unused)?;
        put_u32(out, &mut at, self.unused2)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let window = get_u32(message, &mut at)?;
        let unused = get_u32(message, &mut at)?;
        let unused2 = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Unbind { mark, window, unused, unused2 })
    }
}

/// Display to driver (k229-compose-1), two records: window `window`'s pixels from (src_x, src_y), `size`'s low 16 bits wide and high 16 bits tall, drawn at (x, y) of the screen's resource, each a `scale` x `scale` square (`scale`'s low 8 bits, 1 to 9: a monitor's scale times the magnifier's, k229-blend-1), and (k229-blend-2) its bits 8-15 `clear`, 255 less the window's opacity: 0 an opaque window, its pixels BLITted as they are; more, laid over what is below with blending (a textured quad, each texel times the opacity, premultiplied; the display composed what is below on the CPU or the GPU blits it) - bits from 16 refused. Opaque: a virgl BLIT in the compositor's context, after the batch's copies and before its flushes, cut to the shared resource and to the screen. mark is 0xFFFFFFF8. For a window with no share bound - and (k229-blend-2) no memory adopted - nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blit {
    pub mark: u32,
    pub window: u32,
    pub x: u32,
    pub y: u32,
    pub src_x: u32,
    pub src_y: u32,
    pub size: u32,
    pub scale: u32,
}

impl Blit {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.window)?;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        put_u32(out, &mut at, self.src_x)?;
        put_u32(out, &mut at, self.src_y)?;
        put_u32(out, &mut at, self.size)?;
        put_u32(out, &mut at, self.scale)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let window = get_u32(message, &mut at)?;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        let src_x = get_u32(message, &mut at)?;
        let src_y = get_u32(message, &mut at)?;
        let size = get_u32(message, &mut at)?;
        let scale = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Blit { mark, window, x, y, src_x, src_y, size, scale })
    }
}

/// Display to driver (k229-compose-1): this rectangle of the screen's resource is drawn by blits alone - show it (RESOURCE_FLUSH) without copying the guest's memory to the host. `size` as Blit's. mark is 0xFFFFFFF7.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Show {
    pub mark: u32,
    pub x: u32,
    pub y: u32,
    pub size: u32,
}

impl Show {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        put_u32(out, &mut at, self.size)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        let size = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Show { mark, x, y, size })
    }
}

/// Display to driver (k229-compose-1, K229 step 6): when this batch is on the screen - its last command's fence answered by the host, its GL done - answer Presented with `serial`. mark is 0xFFFFFFF6.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Present {
    pub mark: u32,
    pub serial: u32,
    pub unused: u32,
    pub unused2: u32,
}

impl Present {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.serial)?;
        put_u32(out, &mut at, self.unused)?;
        put_u32(out, &mut at, self.unused2)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let serial = get_u32(message, &mut at)?;
        let unused = get_u32(message, &mut at)?;
        let unused2 = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Present { mark, serial, unused, unused2 })
    }
}

/// Display to driver (k229-blend-1): lay one premultiplied colour `colour` (0xAARRGGBB: its red, green and blue already times its alpha - a shadow black with its alpha, a grip's line opaque) over the rectangle at (`place`'s low 16 bits, high 16 bits) of the screen's resource, `size` as Blit's: the screen's pixel becomes colour + pixel * (1 - alpha). Drawn in the compositor's context after every Blit of the batch - the shadows of windows above a GPU window and its grip, over its blitted picture - cut to the screen. At most 512 a batch. mark is 0xFFFFFFF5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shade {
    pub mark: u32,
    pub place: u32,
    pub size: u32,
    pub colour: u32,
}

impl Shade {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.place)?;
        put_u32(out, &mut at, self.size)?;
        put_u32(out, &mut at, self.colour)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let place = get_u32(message, &mut at)?;
        let size = get_u32(message, &mut at)?;
        let colour = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Shade { mark, place, size, colour })
    }
}

/// Display to driver (k229-blend-2, K229 part 4): window `window`'s own memory - the handle sent with the record, READ (and TRANSFER) only - is to be its texture: `size`'s low 16 bits wide, high 16 tall (1 to 8192 each), rows `stride` bytes apart (a multiple of 4, at least the width's), 0x00RRGGBB pixels. mark is 0xFFFFFFF4. The driver makes a texture of the screen's format; with an IOMMU the device reads the memory itself (mapped read-only, nothing copied), without one the driver copies the rows each Upload names into its own memory (the screen's budget). It answers Bound for the window on the Hello's channel, its status with bit 8 (0x100) set - an Adopt's answer, not a Bind's - and `size` the size asked (so an answer to an older Adopt of the same window is told apart): 0, or 4, 5 (also when the driver has no 3D side at all), 6 the memory too small for the size, 7 no room (16 textures at most), 8 not plain memory (a pager's or a device's: a copy would wait on its pager). Blit and Show then draw the window from it; Unbind lets it go (a resize, or the program's share bound instead).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Adopt {
    pub mark: u32,
    pub window: u32,
    pub size: u32,
    pub stride: u32,
}

impl Adopt {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.window)?;
        put_u32(out, &mut at, self.size)?;
        put_u32(out, &mut at, self.stride)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let window = get_u32(message, &mut at)?;
        let size = get_u32(message, &mut at)?;
        let stride = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Adopt { mark, window, size, stride })
    }
}

/// Display to driver (k229-blend-2): window `window`'s program drew the rectangle at (`place`'s low 16 bits, high 16 bits) of its memory, `size` as Blit's - copied (without an IOMMU) and sent to its texture (TRANSFER_TO_HOST_3D) before the batch's blits; cut to the window. mark is 0xFFFFFFF3. A batch keeps one rectangle a window, the union of its uploads; past 32 windows they are dropped (and said once).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Upload {
    pub mark: u32,
    pub window: u32,
    pub place: u32,
    pub size: u32,
}

impl Upload {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.mark)?;
        put_u32(out, &mut at, self.window)?;
        put_u32(out, &mut at, self.place)?;
        put_u32(out, &mut at, self.size)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mark = get_u32(message, &mut at)?;
        let window = get_u32(message, &mut at)?;
        let place = get_u32(message, &mut at)?;
        let size = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Upload { mark, window, place, size })
    }
}

/// Driver to display, on the Hello's channel (k229-compose-1): a record after its one-byte answer. `kind` 1: Bind's answer for `window` - `status` 0 bound (the resource `size`'s low 16 bits wide, high 16 tall), 1 no such share, 2 the handle is not its proof, 3 bound to another window, 4 the compositor's context could not be made or the resource attached, 5 the device has no 3D; to an Adopt (k229-blend-2) also 6 the memory does not hold the size, 7 no room for another texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bound {
    pub kind: u32,
    pub window: u32,
    pub status: u32,
    pub size: u32,
}

impl Bound {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.window)?;
        put_u32(out, &mut at, self.status)?;
        put_u32(out, &mut at, self.size)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u32(message, &mut at)?;
        let window = get_u32(message, &mut at)?;
        let status = get_u32(message, &mut at)?;
        let size = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Bound { kind, window, status, size })
    }
}

/// Driver to display (k229-compose-1): `kind` 2, window `window`'s share `share` is gone - `why` 1 its resource destroyed, 2 its program's connection closed: the display shows the window's memory again, unless the window has another share by now (a resized window's program shares its new picture, and the old one is destroyed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unbound {
    pub kind: u32,
    pub window: u32,
    pub why: u32,
    pub share: u32,
}

impl Unbound {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.window)?;
        put_u32(out, &mut at, self.why)?;
        put_u32(out, &mut at, self.share)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u32(message, &mut at)?;
        let window = get_u32(message, &mut at)?;
        let why = get_u32(message, &mut at)?;
        let share = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Unbound { kind, window, why, share })
    }
}

/// Driver to display (k229-compose-1): `kind` 3, the batch that asked Present with `serial` is on the screen: its last command's fence answered (the host's GL done with it) at `time`, the monotonic clock's nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presented {
    pub kind: u32,
    pub serial: u32,
    pub time: u64,
}

impl Presented {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.serial)?;
        put_u64(out, &mut at, self.time)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u32(message, &mut at)?;
        let serial = get_u32(message, &mut at)?;
        let time = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Presented { kind, serial, time })
    }
}

/// Driver to display, on the channel Hello gave it (desktop-k232-1, hot-plug): which outputs have a monitor now, their sizes and (desktop-k232-2) their monitors' sizes in mm from their EDIDs. `kind` is 2 (gui::screen::OUTPUTS) when the device says its display changed (virtio-gpu's DISPLAY event): the display lays the desktop out again on the enabled ones, in order, with a Layout. `kind` 3 (OUTPUTS_NOW) is sent once after the answer to Hello: only the sizes in mm are taken, each monitor's default scale its dpi's. (The plane's answer is one byte, 0 or 1.) `outputs`: a count, then 13 bytes each - 1 enabled or 0, width and height as u32s, width and height in mm as u16s, 0 x 0 for none (gui::screen::outputs_to_bytes). Told apart from k229-compose-1's records on the same channel (Bound, Unbound, Presented: RECORD, 16 bytes, whose u32 kinds 2 and 3 begin as OUTPUTS and OUTPUTS_NOW do) by its length: 2 + 13 x count is never 16.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outputs<'a> {
    pub kind: u8,
    pub outputs: &'a [u8],
}

impl<'a> Outputs<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_bytes(out, &mut at, self.outputs)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let outputs = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Outputs { kind, outputs })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Version(Version),
}

impl Request {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &[u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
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
        let sent = Flush { x: 0x1234_5678, y: 0x1234_5678, width: 0x1234_5678, height: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Flush::decode(&out[..n]), Some(sent));
        assert_eq!(Flush::decode(&out[..n + 1]), None);
        let sent = Report { mark: 0x1234_5678, part: 0x1234_5678, unused: 0x1234_5678, unused2: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Report::decode(&out[..n]), Some(sent));
        assert_eq!(Report::decode(&out[..n + 1]), None);
        let sent = Layout { mark: 0x1234_5678, count: 0x1234_5678, unused: 0x1234_5678, unused2: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Layout::decode(&out[..n]), Some(sent));
        assert_eq!(Layout::decode(&out[..n + 1]), None);
        let sent = Power { on: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Power::decode(&out[..n]), Some(sent));
        assert_eq!(Power::decode(&out[..n + 1]), None);
        let sent = Cursor { mark: 0x1234_5678, x: 0x1234_5678, y: 0x1234_5678, shown: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Cursor::decode(&out[..n]), Some(sent));
        assert_eq!(Cursor::decode(&out[..n + 1]), None);
        let sent = Hello { mark: 0x1234_5678, unused: 0x1234_5678, unused2: 0x1234_5678, unused3: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Hello::decode(&out[..n]), Some(sent));
        assert_eq!(Hello::decode(&out[..n + 1]), None);
        let sent = Shape { mark: 0x1234_5678, width: 0x1234, height: 0x1234, hot_x: 0x1234, hot_y: 0x1234, unused: 0x1234_5678, pixels: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Shape::decode(&out[..n]), Some(sent));
        let sent = Bind { mark: 0x1234_5678, window: 0x1234_5678, share: 0x1234_5678, unused: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Bind::decode(&out[..n]), Some(sent));
        assert_eq!(Bind::decode(&out[..n + 1]), None);
        let sent = Unbind { mark: 0x1234_5678, window: 0x1234_5678, unused: 0x1234_5678, unused2: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Unbind::decode(&out[..n]), Some(sent));
        assert_eq!(Unbind::decode(&out[..n + 1]), None);
        let sent = Blit { mark: 0x1234_5678, window: 0x1234_5678, x: 0x1234_5678, y: 0x1234_5678, src_x: 0x1234_5678, src_y: 0x1234_5678, size: 0x1234_5678, scale: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Blit::decode(&out[..n]), Some(sent));
        assert_eq!(Blit::decode(&out[..n + 1]), None);
        let sent = Show { mark: 0x1234_5678, x: 0x1234_5678, y: 0x1234_5678, size: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Show::decode(&out[..n]), Some(sent));
        assert_eq!(Show::decode(&out[..n + 1]), None);
        let sent = Present { mark: 0x1234_5678, serial: 0x1234_5678, unused: 0x1234_5678, unused2: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Present::decode(&out[..n]), Some(sent));
        assert_eq!(Present::decode(&out[..n + 1]), None);
        let sent = Shade { mark: 0x1234_5678, place: 0x1234_5678, size: 0x1234_5678, colour: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Shade::decode(&out[..n]), Some(sent));
        assert_eq!(Shade::decode(&out[..n + 1]), None);
        let sent = Adopt { mark: 0x1234_5678, window: 0x1234_5678, size: 0x1234_5678, stride: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Adopt::decode(&out[..n]), Some(sent));
        assert_eq!(Adopt::decode(&out[..n + 1]), None);
        let sent = Upload { mark: 0x1234_5678, window: 0x1234_5678, place: 0x1234_5678, size: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Upload::decode(&out[..n]), Some(sent));
        assert_eq!(Upload::decode(&out[..n + 1]), None);
        let sent = Bound { kind: 0x1234_5678, window: 0x1234_5678, status: 0x1234_5678, size: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Bound::decode(&out[..n]), Some(sent));
        assert_eq!(Bound::decode(&out[..n + 1]), None);
        let sent = Unbound { kind: 0x1234_5678, window: 0x1234_5678, why: 0x1234_5678, share: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Unbound::decode(&out[..n]), Some(sent));
        assert_eq!(Unbound::decode(&out[..n + 1]), None);
        let sent = Presented { kind: 0x1234_5678, serial: 0x1234_5678, time: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Presented::decode(&out[..n]), Some(sent));
        assert_eq!(Presented::decode(&out[..n + 1]), None);
        let sent = Outputs { kind: 7, outputs: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Outputs::decode(&out[..n]), Some(sent));
    }
}
