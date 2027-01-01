//! The `mnt_release` protocol, version 1. mnt's release (installer-gui-1, the design review's B1 and round 2's S-a): a disk besides the system's let go by mnt before an installer writes it. Served by mnt on "mnt.release", a name of its own - in taaj::session::ADMIN_ONLY, given only to `install` and `installer` by their manifests - not a files request, which any program that may write through /mnt could send. Statuses: 0 OK, 1 BAD (a disk not 1 to 3).
//!
//! Written by tools/idl from idl/mnt_release.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "mnt_release";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_RELEASE: u8 = 1;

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

/// Disk `disk` (1 install.disk, 2 install.disk.2, 3 install.disk.3, as init names them) let go: mnt writes the changes of every volume it mounted from it - /mnt itself if it is that disk's, /mnt/disk.N - errors passed over, drops them, and while it runs mounts nothing from it again but, once its installation is over (an EFI system partition in its table, the installer's last write), its TaajFS to be read. Answered Answer OK once nothing of mnt's will write the disk; OK too for a disk mnt never mounted. Asked again at will: the same answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Release {
    pub disk: u8,
}

impl Release {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.disk)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let disk = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Release { disk })
    }
}

/// What a request is answered: a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    pub status: u8,
}

impl Answer {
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
        (at == message.len()).then_some(Answer { status })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Version(Version),
    Release(Release),
}

impl Request {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &[u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Release::OP => Release::decode(message).map(Request::Release),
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
        let sent = Release { disk: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Release::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Release(sent)));
        assert_eq!(Release::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
        assert_eq!(Answer::decode(&out[..n + 1]), None);
    }
}
