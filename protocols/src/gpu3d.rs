//! The `gpu3d` protocol, version 1. The gpu3d protocol (K229, k229-virgl-1): a program's own 3D context on a virtio GPU with VIRGL (the host's OpenGL through QEMU's virglrenderer), served by the GPU's driver (`gpu`). A program given "gpu3d" sends Open on it, with a channel: that channel is then its connection, one context of its own. On it the program asks, and the driver answers each request with one reply, in order. Every resource it makes is its own: it is attached to its context alone, its memory is a piece of the program's own arena, and no request or command naming another's is carried out. Statuses: 0 OK, 1 REFUSED (a command stream or a request naming what is not the program's, or malformed: the driver's log says what and where), 2 NO_ROOM (its arena or its resources are full), 3 DEVICE (the host refused the command), 4 BAD_REQUEST, 5 NO_3D (the device has no VIRGL).
//!
//! Written by tools/idl from idl/gpu3d.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "gpu3d";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_OPEN: u8 = 1;
pub const OP_CAPS: u8 = 2;
pub const OP_CREATE: u8 = 3;
pub const OP_DESTROY: u8 = 4;
pub const OP_SUBMIT: u8 = 5;
pub const OP_TRANSFER: u8 = 6;
pub const OP_SHARE: u8 = 7;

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

/// On "gpu3d": a context of the program's own, with an arena of `pages` pages (0: the default, 2048 - 8 MiB; at most 4096) for its resources' memory. Answered Opened on `connection`, which is then the program's: closing it ends the context and frees everything it made.
///
/// Its handles, in order: connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open {
    pub pages: u32,
}

impl Open {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.pages)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let pages = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Open { pages })
    }
}

/// The context's capability set, as the host gave it: answered Capset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps;

impl Caps {
    pub const OP: u8 = 2;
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
        (at == message.len()).then_some(Caps)
    }
}

/// A resource of the host's (RESOURCE_CREATE_3D), its fields as virgl's (Mesa's struct virgl_winsys resource_create), and `size` bytes of the arena for its memory (0: none - a resource only the host holds, never transferred). Answered Created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Create {
    pub target: u32,
    pub format: u32,
    pub bind: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub array_size: u32,
    pub last_level: u32,
    pub nr_samples: u32,
    pub flags: u32,
    pub size: u32,
}

impl Create {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.target)?;
        put_u32(out, &mut at, self.format)?;
        put_u32(out, &mut at, self.bind)?;
        put_u32(out, &mut at, self.width)?;
        put_u32(out, &mut at, self.height)?;
        put_u32(out, &mut at, self.depth)?;
        put_u32(out, &mut at, self.array_size)?;
        put_u32(out, &mut at, self.last_level)?;
        put_u32(out, &mut at, self.nr_samples)?;
        put_u32(out, &mut at, self.flags)?;
        put_u32(out, &mut at, self.size)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let target = get_u32(message, &mut at)?;
        let format = get_u32(message, &mut at)?;
        let bind = get_u32(message, &mut at)?;
        let width = get_u32(message, &mut at)?;
        let height = get_u32(message, &mut at)?;
        let depth = get_u32(message, &mut at)?;
        let array_size = get_u32(message, &mut at)?;
        let last_level = get_u32(message, &mut at)?;
        let nr_samples = get_u32(message, &mut at)?;
        let flags = get_u32(message, &mut at)?;
        let size = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Create { target, format, bind, width, height, depth, array_size, last_level, nr_samples, flags, size })
    }
}

/// The program's resource gone: its piece of the arena free again. Answered Done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Destroy {
    pub resource: u32,
}

impl Destroy {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.resource)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let resource = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Destroy { resource })
    }
}

/// `length` bytes of virgl commands at `offset` of the arena, for the host to run in the program's context (SUBMIT_3D). The driver copies them out of the arena first and checks the copy: a multiple of 4 bytes, at most 266240 (Mesa's VIRGL_MAX_CMDBUF_DWORDS), every command one it knows, every resource named the program's. Answered Done once the host has taken them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Submit {
    pub offset: u64,
    pub length: u32,
}

impl Submit {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.offset)?;
        put_u32(out, &mut at, self.length)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let offset = get_u64(message, &mut at)?;
        let length = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Submit { offset, length })
    }
}

/// A box of the program's resource copied between its memory (at `offset` of the resource's piece, rows `stride` bytes apart, layers `layer_stride`) and the host's copy of it: `direction` 1 to the host (TRANSFER_TO_HOST_3D), 2 from it (TRANSFER_FROM_HOST_3D, done when answered). Answered Done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transfer {
    pub resource: u32,
    pub direction: u8,
    pub level: u32,
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub offset: u64,
    pub stride: u32,
    pub layer_stride: u32,
}

impl Transfer {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.resource)?;
        put_u8(out, &mut at, self.direction)?;
        put_u32(out, &mut at, self.level)?;
        put_u32(out, &mut at, self.x)?;
        put_u32(out, &mut at, self.y)?;
        put_u32(out, &mut at, self.z)?;
        put_u32(out, &mut at, self.width)?;
        put_u32(out, &mut at, self.height)?;
        put_u32(out, &mut at, self.depth)?;
        put_u64(out, &mut at, self.offset)?;
        put_u32(out, &mut at, self.stride)?;
        put_u32(out, &mut at, self.layer_stride)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let resource = get_u32(message, &mut at)?;
        let direction = get_u8(message, &mut at)?;
        let level = get_u32(message, &mut at)?;
        let x = get_u32(message, &mut at)?;
        let y = get_u32(message, &mut at)?;
        let z = get_u32(message, &mut at)?;
        let width = get_u32(message, &mut at)?;
        let height = get_u32(message, &mut at)?;
        let depth = get_u32(message, &mut at)?;
        let offset = get_u64(message, &mut at)?;
        let stride = get_u32(message, &mut at)?;
        let layer_stride = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Transfer { resource, direction, level, x, y, z, width, height, depth, offset, stride, layer_stride })
    }
}

/// The program's resource `resource` offered to the display as a window's pixels (k229-compose-1, K229 step 3): answered Shared. Only a texture made to be drawn into (a render target, 2D, at most 32768 a side) may be shared. Pass the share's number and its proof to the display with the window (window.idl's Buffer): the display hands both to the driver, which checks the proof and only then lets its own compositor's context read the resource - nothing else ever reaches it, and no other program's context. Shared again: the same number, another proof. Destroyed, or the connection closed, the share is gone and the window shows its memory again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Share {
    pub resource: u32,
}

impl Share {
    pub const OP: u8 = 7;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.resource)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let resource = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Share { resource })
    }
}

/// Open's answer: the context's number, the arena's size in bytes, and - if OK - the arena itself, a memory object to map READ and WRITE; the capset the context speaks (2 VIRGL2, or 1 VIRGL) and its version.
///
/// Its handles, in order: arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opened {
    pub status: u8,
    pub context: u32,
    pub bytes: u64,
    pub capset: u32,
    pub capset_version: u32,
}

impl Opened {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u32(out, &mut at, self.context)?;
        put_u64(out, &mut at, self.bytes)?;
        put_u32(out, &mut at, self.capset)?;
        put_u32(out, &mut at, self.capset_version)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let context = get_u32(message, &mut at)?;
        let bytes = get_u64(message, &mut at)?;
        let capset = get_u32(message, &mut at)?;
        let capset_version = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Opened { status, context, bytes, capset, capset_version })
    }
}

/// Caps' answer: the capability set's bytes (virgl's union virgl_caps, as the host wrote it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capset<'a> {
    pub status: u8,
    pub data: &'a [u8],
}

impl<'a> Capset<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Capset { status, data })
    }
}

/// Create's answer: the resource's number, to name it in commands, and where its piece of the arena starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Created {
    pub status: u8,
    pub resource: u32,
    pub offset: u64,
}

impl Created {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u32(out, &mut at, self.resource)?;
        put_u64(out, &mut at, self.offset)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let resource = get_u32(message, &mut at)?;
        let offset = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Created { status, resource, offset })
    }
}

/// The answer to Destroy, Submit and Transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Done {
    pub status: u8,
}

impl Done {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Done { status })
    }
}

/// Share's answer: the share's number and, if OK, its proof - a channel's sending end; the driver keeps the receiving end, and recognises the proof by what arrives there. Statuses: REFUSED (not the program's resource, or not one that can be shared), NO_ROOM (the driver's shares are full).
///
/// Its handles, in order: proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shared {
    pub status: u8,
    pub share: u32,
}

impl Shared {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u32(out, &mut at, self.share)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let share = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Shared { status, share })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Version(Version),
    Open(Open),
    Caps(Caps),
    Create(Create),
    Destroy(Destroy),
    Submit(Submit),
    Transfer(Transfer),
    Share(Share),
}

impl Request {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &[u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Open::OP => Open::decode(message).map(Request::Open),
            Caps::OP => Caps::decode(message).map(Request::Caps),
            Create::OP => Create::decode(message).map(Request::Create),
            Destroy::OP => Destroy::decode(message).map(Request::Destroy),
            Submit::OP => Submit::decode(message).map(Request::Submit),
            Transfer::OP => Transfer::decode(message).map(Request::Transfer),
            Share::OP => Share::decode(message).map(Request::Share),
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
        let sent = Open { pages: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Open::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Open(sent)));
        assert_eq!(Open::decode(&out[..n + 1]), None);
        let sent = Caps;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Caps::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Caps(sent)));
        assert_eq!(Caps::decode(&out[..n + 1]), None);
        let sent = Create { target: 0x1234_5678, format: 0x1234_5678, bind: 0x1234_5678, width: 0x1234_5678, height: 0x1234_5678, depth: 0x1234_5678, array_size: 0x1234_5678, last_level: 0x1234_5678, nr_samples: 0x1234_5678, flags: 0x1234_5678, size: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Create::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Create(sent)));
        assert_eq!(Create::decode(&out[..n + 1]), None);
        let sent = Destroy { resource: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Destroy::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Destroy(sent)));
        assert_eq!(Destroy::decode(&out[..n + 1]), None);
        let sent = Submit { offset: 0x1234_5678_9abc_def0, length: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Submit::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Submit(sent)));
        assert_eq!(Submit::decode(&out[..n + 1]), None);
        let sent = Transfer { resource: 0x1234_5678, direction: 7, level: 0x1234_5678, x: 0x1234_5678, y: 0x1234_5678, z: 0x1234_5678, width: 0x1234_5678, height: 0x1234_5678, depth: 0x1234_5678, offset: 0x1234_5678_9abc_def0, stride: 0x1234_5678, layer_stride: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Transfer::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Transfer(sent)));
        assert_eq!(Transfer::decode(&out[..n + 1]), None);
        let sent = Share { resource: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Share::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Share(sent)));
        assert_eq!(Share::decode(&out[..n + 1]), None);
        let sent = Opened { status: 7, context: 0x1234_5678, bytes: 0x1234_5678_9abc_def0, capset: 0x1234_5678, capset_version: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Opened::decode(&out[..n]), Some(sent));
        assert_eq!(Opened::decode(&out[..n + 1]), None);
        let sent = Capset { status: 7, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Capset::decode(&out[..n]), Some(sent));
        let sent = Created { status: 7, resource: 0x1234_5678, offset: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Created::decode(&out[..n]), Some(sent));
        assert_eq!(Created::decode(&out[..n + 1]), None);
        let sent = Done { status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Done::decode(&out[..n]), Some(sent));
        assert_eq!(Done::decode(&out[..n + 1]), None);
        let sent = Shared { status: 7, share: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Shared::decode(&out[..n]), Some(sent));
        assert_eq!(Shared::decode(&out[..n + 1]), None);
    }
}
