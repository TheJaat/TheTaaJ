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

/// Display to driver: this rectangle of the screen's resource was drawn - copy it to the host's resource and show it (TRANSFER_TO_HOST_2D and RESOURCE_FLUSH). x below 0xFFFFFFFB; cut to the resource. Up to BATCH_MAX in a message, each kept apart (gpu-2).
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

/// Display to driver (k229-1): the arrow's tip at (x, y) of the screen's resource on the cursor plane, the shape last sent; `shown` 0 hides it. mark is 0xFFFFFFFD. The driver shows it on the scanout whose rectangle holds (x, y), at (x, y) less that rectangle's corner; before any Shape, or without a cursor plane, it is only remembered.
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

/// Display to driver (k229-1): the arrow's picture, `width` x `height` (1 to 64 each) pixels of 32-bit ARGB, alpha in the top byte (0 clear, 255 solid), row after row; (hot_x, hot_y) its tip, inside it. mark is 0xFFFFFFFB. Sent when the shape changes (a monitor of another scale), and again after each Hello answered 1. Shown at the last Cursor's place, if it was shown.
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

/// Driver to display, on the channel Hello gave it (desktop-k232-1, hot-plug): which outputs have a monitor now, their sizes and (desktop-k232-2) their monitors' sizes in mm from their EDIDs. `kind` is 2 (gui::screen::OUTPUTS) when the device says its display changed (virtio-gpu's DISPLAY event): the display lays the desktop out again on the enabled ones, in order, with a Layout. `kind` 3 (OUTPUTS_NOW) is sent once after the answer to Hello: only the sizes in mm are taken, each monitor's default scale its dpi's. (The plane's answer is one byte, 0 or 1.) `outputs`: a count, then 13 bytes each - 1 enabled or 0, width and height as u32s, width and height in mm as u16s, 0 x 0 for none (gui::screen::outputs_to_bytes).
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
        let sent = Outputs { kind: 7, outputs: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Outputs::decode(&out[..n]), Some(sent));
    }
}
