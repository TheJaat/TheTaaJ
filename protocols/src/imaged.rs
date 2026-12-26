//! The `imaged` protocol, version 4. Prepared images (K216, docs/shared-libraries.md): imaged links a dynamic program ahead of time with its libraries, all from the package store's sealed objects, into a sealed image init can start as it starts any program. Asked for on "imaged", only by libc's posix_spawn and only for a program with PT_DYNAMIC: a static program never asks. The request as TheJat-WSL decided it (mailbox, TheJat-WSL 7).
//!
//! Written by tools/idl from idl/imaged.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "imaged";
pub const VERSION: u16 = 4;

pub const OP_VERSION: u8 = 0;
pub const OP_PREPARE: u8 = 1;
pub const OP_LOAD: u8 = 2;
pub const OP_IMAGE: u8 = 3;
pub const OP_RESERVE: u8 = 4;
pub const OP_LOAD_FILE: u8 = 5;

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

/// Prepare the program in `file`, its sealed file object (read-only). `version` is 1 and `flags` 0 (reserved, refused otherwise). `path` is the program's resolved path, `length` bytes and at most PATH_MAX, said only in messages: what is prepared is keyed by the object's contents, never by the path. Answered Prepared on `answer`: the channel imaged is asked on is every asker's, as every service's here is, so the answer needs one of its own (written so on shlib-1, MaK-WSL's mailbox; TheJat-WSL 7 said one handle).
///
/// Its handles, in order: file, answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prepare<'a> {
    pub version: u16,
    pub flags: u16,
    pub length: u16,
    pub path: &'a str,
}

impl<'a> Prepare<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.version)?;
        put_u16(out, &mut at, self.flags)?;
        put_u16(out, &mut at, self.length)?;
        put_text(out, &mut at, self.path)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let version = get_u16(message, &mut at)?;
        let flags = get_u16(message, &mut at)?;
        let length = get_u16(message, &mut at)?;
        let path = get_text(message, &mut at)?;
        (at == message.len()).then_some(Prepare { version, flags, length, path })
    }
}

/// What Prepare is answered: 0 IMAGE, with the image (a sealed object, started from as a file is); 1 NOT_DYNAMIC; 2 REFUSED, and why; 3 NOT_NOW (busy, or a version it does not know), and why. A reason is UTF-8 and at most 256 bytes. On 1, 3 or no answer within 200 ms, libc starts the program as it always has.
///
/// Its handles, in order: image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prepared<'a> {
    pub status: u32,
    pub reason: &'a str,
}

impl<'a> Prepared<'a> {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.status)?;
        put_text(out, &mut at, self.reason)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u32(message, &mut at)?;
        let reason = get_text(message, &mut at)?;
        (at == message.len()).then_some(Prepared { status, reason })
    }
}

/// Version 2 (shlib-8): a library loaded later, for libc's dlopen. Link the library `name` (`length` bytes; a name in /system/lib, never a path) for the asking process, against the images it already has: they come on `images`, a channel of the asker's own, as `count` Image messages, before this request is sent. `flags` bit 0 is RTLD_GLOBAL (the new library's; kept by libc - imaged only says it back), the rest 0. Answered Prepared on `answer`: 0 IMAGE, with the late image - sealed, and marked with the kernel's linker handle, so that PROCESS_MAP_IMAGE maps it; 2 REFUSED, and why (not in /system/lib, a symbol nobody has, thread-locals, already loaded); 3 NOT_NOW (no linker handle, busy). Nothing in the process changes until the asker maps the image.
///
/// Its handles, in order: answer, images.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load<'a> {
    pub version: u16,
    pub flags: u16,
    pub count: u8,
    pub length: u16,
    pub name: &'a str,
}

impl<'a> Load<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.version)?;
        put_u16(out, &mut at, self.flags)?;
        put_u8(out, &mut at, self.count)?;
        put_u16(out, &mut at, self.length)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let version = get_u16(message, &mut at)?;
        let flags = get_u16(message, &mut at)?;
        let count = get_u8(message, &mut at)?;
        let length = get_u16(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Load { version, flags, count, length, name })
    }
}

/// One of the asking process's images, for Load, on its `images` channel: `index` its number (k: 0 the start image, then the late ones in the order they were mapped - the kernel's numbering, PROCESS_IMAGE's), `global` 1 if it is in the global scope (the start image always is), and the image itself, read-only (PROCESS_IMAGE's handle).
///
/// Its handles, in order: image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Image {
    pub index: u8,
    pub global: u8,
}

impl Image {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.index)?;
        put_u8(out, &mut at, self.global)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let index = get_u8(message, &mut at)?;
        let global = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Image { index, global })
    }
}

/// Version 3 (shlib-9): thread-locals in a library loaded later. With a Load of version 3, after its `count` Image messages, one Reserve on the same `images` channel: the free part of the static reserve libc keeps in every thread's area, from the thread pointer (signed, `low` to `high`). imaged places each new library's thread-locals in it (x86_64 from the top down, AArch64 from the bottom up, at most 64-byte aligned), writes their offsets as constants, and says where each went in a PT_TAAJ_LATE_TLS header of the image. A Load of version 2 has no Reserve: a library with thread-locals is refused for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reserve {
    pub low: i64,
    pub high: i64,
}

impl Reserve {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_i64(out, &mut at, self.low)?;
        put_i64(out, &mut at, self.high)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let low = get_i64(message, &mut at)?;
        let high = get_i64(message, &mut at)?;
        (at == message.len()).then_some(Reserve { low, high })
    }
}

/// Version 4 (k261-macros-2, the user's option A for Rust proc-macros): a library that is not in /system/lib - a file the asker hands over, unsigned (a proc-macro cargo has just built in target/) - linked into the asker as Load links one. Asked only on "build-code", imaged's second channel, which init alone holds and hands - as a startup handle (abi::startup::CODE, k261-cargo-2), never through the registry - to the signed, dynamic /bin/rustc only: on "imaged" it is REFUSED. `name` is the file's last part (`length` bytes, a name, never a path): what dlopen and later loads know it by; it may not be the name of a library in /system/lib, nor of one the process has. `library` is the file's image (read-only; imaged copies it before it reads it). The rest as Load of version 3: `count` Image messages and a Reserve on `images` first; what the library needs comes from /system/lib only, signed. Answered Prepared on `answer`.
///
/// Its handles, in order: answer, images, library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadFile<'a> {
    pub version: u16,
    pub flags: u16,
    pub count: u8,
    pub length: u16,
    pub name: &'a str,
}

impl<'a> LoadFile<'a> {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 3;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.version)?;
        put_u16(out, &mut at, self.flags)?;
        put_u8(out, &mut at, self.count)?;
        put_u16(out, &mut at, self.length)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let version = get_u16(message, &mut at)?;
        let flags = get_u16(message, &mut at)?;
        let count = get_u8(message, &mut at)?;
        let length = get_u16(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(LoadFile { version, flags, count, length, name })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Prepare(Prepare<'a>),
    Load(Load<'a>),
    Image(Image),
    Reserve(Reserve),
    LoadFile(LoadFile<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Prepare::OP => Prepare::decode(message).map(Request::Prepare),
            Load::OP => Load::decode(message).map(Request::Load),
            Image::OP => Image::decode(message).map(Request::Image),
            Reserve::OP => Reserve::decode(message).map(Request::Reserve),
            LoadFile::OP => LoadFile::decode(message).map(Request::LoadFile),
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
        let sent = Prepare { version: 0x1234, flags: 0x1234, length: 0x1234, path: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Prepare::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Prepare(sent)));
        let sent = Prepared { status: 0x1234_5678, reason: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Prepared::decode(&out[..n]), Some(sent));
        let sent = Load { version: 0x1234, flags: 0x1234, count: 7, length: 0x1234, name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Load::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Load(sent)));
        let sent = Image { index: 7, global: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Image::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Image(sent)));
        assert_eq!(Image::decode(&out[..n + 1]), None);
        let sent = Reserve { low: -3, high: -3 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Reserve::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Reserve(sent)));
        assert_eq!(Reserve::decode(&out[..n + 1]), None);
        let sent = LoadFile { version: 0x1234, flags: 0x1234, count: 7, length: 0x1234, name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(LoadFile::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::LoadFile(sent)));
    }
}
