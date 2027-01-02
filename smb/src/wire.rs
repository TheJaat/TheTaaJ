//! SMB2's messages as bytes (MS-SMB2 2.2): the header, each request this
//! client sends, and each reply it reads - strictly. A reply is read
//! through `Reader`, whose every get is bounds-checked; every offset and
//! length a server gives is checked to lie after the fixed part and
//! inside the frame before anything is taken from it; every
//! StructureSize is the one MS-SMB2 fixes.

use crate::{Error, Result};
use alloc::vec::Vec;

/// The header's ProtocolId: 0xFE 'S' 'M' 'B'.
pub const PROTOCOL: [u8; 4] = [0xfe, b'S', b'M', b'B'];
/// The transform header's: 0xFD 'S' 'M' 'B' (encrypted).
pub const TRANSFORM: [u8; 4] = [0xfd, b'S', b'M', b'B'];
/// SMB1's: refused wherever it is seen.
pub const SMB1: [u8; 4] = [0xff, b'S', b'M', b'B'];
/// The header's length.
pub const HEADER: usize = 64;
/// The transform header's length.
pub const TRANSFORM_HEADER: usize = 52;
/// The longest frame taken from a server (the 4-byte length's value):
/// a 64 KiB read or listing and its headers, with room - and far under
/// the 24 bits the length may say. A longer frame ends the connection.
pub const FRAME_MAX: usize = 256 * 1024;
/// SMB 3.1.1.
pub const DIALECT_311: u16 = 0x0311;

/// Commands.
pub mod command {
    pub const NEGOTIATE: u16 = 0;
    pub const SESSION_SETUP: u16 = 1;
    pub const LOGOFF: u16 = 2;
    pub const TREE_CONNECT: u16 = 3;
    pub const TREE_DISCONNECT: u16 = 4;
    pub const CREATE: u16 = 5;
    pub const CLOSE: u16 = 6;
    pub const FLUSH: u16 = 7;
    pub const READ: u16 = 8;
    pub const WRITE: u16 = 9;
    pub const ECHO: u16 = 13;
    pub const QUERY_DIRECTORY: u16 = 14;
    pub const SET_INFO: u16 = 17;
    pub const OPLOCK_BREAK: u16 = 18;
}

/// Header flags.
pub mod flags {
    pub const SERVER_TO_REDIR: u32 = 0x1;
    pub const ASYNC_COMMAND: u32 = 0x2;
    pub const RELATED_OPERATIONS: u32 = 0x4;
    pub const SIGNED: u32 = 0x8;
}

/// NTSTATUS values this client tells apart.
pub mod status {
    pub const SUCCESS: u32 = 0;
    pub const PENDING: u32 = 0x0000_0103;
    pub const NO_MORE_FILES: u32 = 0x8000_0006;
    pub const MORE_PROCESSING_REQUIRED: u32 = 0xc000_0016;
    pub const END_OF_FILE: u32 = 0xc000_0011;
    pub const NO_SUCH_FILE: u32 = 0xc000_000f;
    pub const OBJECT_NAME_NOT_FOUND: u32 = 0xc000_0034;
    pub const OBJECT_NAME_COLLISION: u32 = 0xc000_0035;
    pub const OBJECT_PATH_NOT_FOUND: u32 = 0xc000_003a;
    pub const OBJECT_NAME_INVALID: u32 = 0xc000_0033;
    pub const ACCESS_DENIED: u32 = 0xc000_0022;
    pub const SHARING_VIOLATION: u32 = 0xc000_0043;
    pub const DELETE_PENDING: u32 = 0xc000_0056;
    pub const FILE_IS_A_DIRECTORY: u32 = 0xc000_00ba;
    pub const NOT_A_DIRECTORY: u32 = 0xc000_0103;
    pub const DIRECTORY_NOT_EMPTY: u32 = 0xc000_0101;
    pub const DISK_FULL: u32 = 0xc000_007f;
    pub const LOGON_FAILURE: u32 = 0xc000_006d;
    pub const WRONG_PASSWORD: u32 = 0xc000_006a;
    pub const NO_SUCH_USER: u32 = 0xc000_0064;
    pub const ACCOUNT_RESTRICTION: u32 = 0xc000_006e;
    pub const PASSWORD_EXPIRED: u32 = 0xc000_0071;
    pub const ACCOUNT_DISABLED: u32 = 0xc000_0072;
    pub const ACCOUNT_LOCKED_OUT: u32 = 0xc000_0234;
    pub const PASSWORD_MUST_CHANGE: u32 = 0xc000_0224;
    pub const BAD_NETWORK_NAME: u32 = 0xc000_00cc;
    pub const NETWORK_NAME_DELETED: u32 = 0xc000_00c9;
    pub const USER_SESSION_DELETED: u32 = 0xc000_0203;
    pub const NETWORK_SESSION_EXPIRED: u32 = 0xc000_035c;
    pub const INVALID_PARAMETER: u32 = 0xc000_000d;
    pub const NOT_SUPPORTED: u32 = 0xc000_00bb;
    pub const MEDIA_WRITE_PROTECTED: u32 = 0xc000_00a2;
    /// A symbolic link or junction on the path (never followed).
    pub const STOPPED_ON_SYMLINK: u32 = 0x8000_002d;
    /// A DFS referral (never followed).
    pub const PATH_NOT_COVERED: u32 = 0xc000_0257;
}

/// Statuses that mean the user or password was refused.
pub fn is_logon_refusal(code: u32) -> bool {
    use status::*;
    matches!(code, LOGON_FAILURE | WRONG_PASSWORD | NO_SUCH_USER | ACCOUNT_RESTRICTION | PASSWORD_EXPIRED | ACCOUNT_DISABLED | ACCOUNT_LOCKED_OUT | PASSWORD_MUST_CHANGE)
}

/// A status's name, for messages.
pub fn status_name(code: u32) -> &'static str {
    use status::*;
    match code {
        SUCCESS => "success",
        PENDING => "pending",
        NO_MORE_FILES => "no more files",
        END_OF_FILE => "end of file",
        NO_SUCH_FILE | OBJECT_NAME_NOT_FOUND | OBJECT_PATH_NOT_FOUND => "not found",
        OBJECT_NAME_COLLISION => "already there",
        OBJECT_NAME_INVALID => "name not valid",
        ACCESS_DENIED => "access denied",
        SHARING_VIOLATION => "in use",
        DELETE_PENDING => "being deleted",
        FILE_IS_A_DIRECTORY => "is a directory",
        NOT_A_DIRECTORY => "not a directory",
        DIRECTORY_NOT_EMPTY => "directory not empty",
        DISK_FULL => "disk full",
        LOGON_FAILURE | WRONG_PASSWORD | NO_SUCH_USER => "logon failure",
        ACCOUNT_RESTRICTION | ACCOUNT_DISABLED | ACCOUNT_LOCKED_OUT => "account restricted",
        PASSWORD_EXPIRED | PASSWORD_MUST_CHANGE => "password expired",
        BAD_NETWORK_NAME => "no such share",
        NETWORK_NAME_DELETED => "share deleted",
        USER_SESSION_DELETED | NETWORK_SESSION_EXPIRED => "session ended",
        INVALID_PARAMETER => "invalid parameter",
        NOT_SUPPORTED => "not supported",
        MEDIA_WRITE_PROTECTED => "write protected",
        _ => "an error",
    }
}

/// A bounds-checked reader over a reply: every get fails, never panics,
/// past the end.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, at: 0 }
    }
    pub fn at(&self) -> usize {
        self.at
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).ok_or(Error::Malformed("length"))?;
        let piece = self.bytes.get(self.at..end).ok_or(Error::Malformed("short"))?;
        self.at = end;
        Ok(piece)
    }
    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.take(n).map(|_| ())
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn u64(&mut self) -> Result<u64> {
        let b = self.take(8)?;
        let mut w = [0u8; 8];
        w.copy_from_slice(b);
        Ok(u64::from_le_bytes(w))
    }
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
}

/// `length` bytes at `offset` from the message's start (the header's),
/// where the fixed part ends at `fixed_end`: nothing before the fixed
/// part's end, nothing past the message. A length of 0 is an empty
/// slice whatever the offset says (MS-SMB2 lets a server leave it 0).
pub fn region(message: &[u8], offset: usize, length: usize, fixed_end: usize) -> Result<&[u8]> {
    if length == 0 {
        return Ok(&[]);
    }
    if offset < fixed_end {
        return Err(Malformed("a buffer inside the fixed part"));
    }
    let end = offset.checked_add(length).ok_or(Malformed("a buffer's length"))?;
    message.get(offset..end).ok_or(Malformed("a buffer past the end"))
}
use Error::Malformed;

/// The header (MS-SMB2 2.2.1), sync or async.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Header {
    pub credit_charge: u16,
    /// Status in a reply; ChannelSequence and Reserved in a request (0).
    pub status: u32,
    pub command: u16,
    /// CreditRequest in a request, CreditResponse in a reply.
    pub credits: u16,
    pub flags: u32,
    pub next_command: u32,
    pub message_id: u64,
    /// Bytes 32..40 as one little-endian number: the AsyncId when
    /// ASYNC_COMMAND is set; otherwise Reserved (bytes 32..36, the low
    /// 32 bits) and the TreeId (bytes 36..40, the high 32 bits).
    pub async_or_tree: u64,
    pub session_id: u64,
    pub signature: [u8; 16],
}

impl Header {
    /// A sync header's TreeId: bytes 36..40 (after the 4 Reserved).
    pub fn tree_id(&self) -> u32 {
        (self.async_or_tree >> 32) as u32
    }

    /// `async_or_tree` for a sync header's TreeId.
    pub fn sync_tree(tree_id: u32) -> u64 {
        u64::from(tree_id) << 32
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&PROTOCOL);
        out.extend_from_slice(&(HEADER as u16).to_le_bytes());
        out.extend_from_slice(&self.credit_charge.to_le_bytes());
        out.extend_from_slice(&self.status.to_le_bytes());
        out.extend_from_slice(&self.command.to_le_bytes());
        out.extend_from_slice(&self.credits.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&self.next_command.to_le_bytes());
        out.extend_from_slice(&self.message_id.to_le_bytes());
        out.extend_from_slice(&self.async_or_tree.to_le_bytes());
        out.extend_from_slice(&self.session_id.to_le_bytes());
        out.extend_from_slice(&self.signature);
    }

    /// A reply's header: SMB2's ProtocolId (SMB1's refused by name), a
    /// StructureSize of 64, from the server.
    pub fn decode(message: &[u8]) -> Result<Header> {
        let mut r = Reader::new(message);
        let protocol = r.array::<4>()?;
        if protocol == SMB1 {
            return Err(Malformed("SMB1"));
        }
        if protocol != PROTOCOL {
            return Err(Malformed("not SMB2"));
        }
        if r.u16()? != HEADER as u16 {
            return Err(Malformed("header StructureSize"));
        }
        let header = Header {
            credit_charge: r.u16()?,
            status: r.u32()?,
            command: r.u16()?,
            credits: r.u16()?,
            flags: r.u32()?,
            next_command: r.u32()?,
            message_id: r.u64()?,
            async_or_tree: r.u64()?,
            session_id: r.u64()?,
            signature: r.array()?,
        };
        if header.flags & flags::SERVER_TO_REDIR == 0 {
            return Err(Malformed("a request, not a reply"));
        }
        if header.next_command != 0 || header.flags & flags::RELATED_OPERATIONS != 0 {
            return Err(Malformed("a compound reply to a request sent alone"));
        }
        Ok(header)
    }
}

/// The body after the header, its StructureSize checked: `size` as
/// MS-SMB2 fixes it for the reply. Returns a reader after it.
fn body(message: &[u8], size: u16) -> Result<Reader<'_>> {
    let mut r = Reader::new(message);
    r.skip(HEADER)?;
    if r.u16()? != size {
        return Err(Malformed("StructureSize"));
    }
    Ok(r)
}

/// An error reply's body (2.2.2): StructureSize 9. What else it holds
/// (error contexts) is not read - the status says enough.
pub fn check_error(message: &[u8]) -> Result<()> {
    // Some servers answer errors with the bare 8 bytes and no buffer
    // byte; both are taken.
    let mut r = Reader::new(message);
    r.skip(HEADER)?;
    if r.u16()? != 9 {
        return Err(Malformed("error StructureSize"));
    }
    Ok(())
}

/// UTF-16LE of `text`.
pub fn utf16(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// `bytes` (UTF-16LE) as text: an odd length or a lone surrogate is
/// refused.
pub fn from_utf16(bytes: &[u8]) -> Result<alloc::string::String> {
    if bytes.len() % 2 != 0 {
        return Err(Malformed("odd UTF-16 length"));
    }
    let units = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    char::decode_utf16(units).collect::<core::result::Result<_, _>>().map_err(|_| Malformed("a lone surrogate"))
}

fn pad8(out: &mut Vec<u8>) {
    while out.len() % 8 != 0 {
        out.push(0);
    }
}

// ---------------------------------------------------------------------
// NEGOTIATE (2.2.3, 2.2.4) with SMB 3.1.1's contexts.

/// Negotiate context types.
pub const CONTEXT_PREAUTH: u16 = 1;
pub const CONTEXT_ENCRYPTION: u16 = 2;
pub const CONTEXT_SIGNING: u16 = 8;
/// SHA-512, the only pre-authentication hash.
pub const HASH_SHA512: u16 = 1;
/// Ciphers.
pub const AES_128_GCM: u16 = 2;
pub const AES_256_GCM: u16 = 4;
/// Signing algorithms.
pub const AES_CMAC: u16 = 1;
pub const AES_GMAC: u16 = 2;
/// Security mode: signing enabled, and required.
pub const SIGNING_ENABLED: u16 = 1;
pub const SIGNING_REQUIRED: u16 = 2;
/// SMB2_GLOBAL_CAP_ENCRYPTION.
pub const CAP_ENCRYPTION: u32 = 0x40;

/// Our NEGOTIATE's body (after the header): 3.1.1 alone; SHA-512 with
/// `salt`; the ciphers and signing algorithms in our order.
pub fn negotiate_request(client_guid: &[u8; 16], salt: &[u8; 32], ciphers: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&36u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // DialectCount
    out.extend_from_slice(&(SIGNING_ENABLED | SIGNING_REQUIRED).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    // Capabilities: ENCRYPTION alone. MS-SMB2 leaves it to the contexts
    // in 3.1.1, but Samba (4.23 at least) answers no cipher to a client
    // that does not set it - found by smb-host-test, the journal's Bug 2.
    out.extend_from_slice(&CAP_ENCRYPTION.to_le_bytes());
    out.extend_from_slice(client_guid);
    let offset_at = out.len();
    out.extend_from_slice(&0u32.to_le_bytes()); // NegotiateContextOffset, below
    out.extend_from_slice(&3u16.to_le_bytes()); // NegotiateContextCount
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&DIALECT_311.to_le_bytes());
    // Contexts start 8-aligned from the header's start (which is 64,
    // itself 8-aligned).
    pad8(&mut out);
    let offset = (HEADER + out.len()) as u32;
    out[offset_at..offset_at + 4].copy_from_slice(&offset.to_le_bytes());
    let context = |out: &mut Vec<u8>, kind: u16, data: &[u8]| {
        pad8(out);
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(data);
    };
    let mut preauth = Vec::new();
    preauth.extend_from_slice(&1u16.to_le_bytes());
    preauth.extend_from_slice(&32u16.to_le_bytes());
    preauth.extend_from_slice(&HASH_SHA512.to_le_bytes());
    preauth.extend_from_slice(salt);
    context(&mut out, CONTEXT_PREAUTH, &preauth);
    let mut encryption = Vec::new();
    encryption.extend_from_slice(&(ciphers.len() as u16).to_le_bytes());
    for cipher in ciphers {
        encryption.extend_from_slice(&cipher.to_le_bytes());
    }
    context(&mut out, CONTEXT_ENCRYPTION, &encryption);
    let mut signing = Vec::new();
    signing.extend_from_slice(&2u16.to_le_bytes());
    signing.extend_from_slice(&AES_GMAC.to_le_bytes());
    signing.extend_from_slice(&AES_CMAC.to_le_bytes());
    context(&mut out, CONTEXT_SIGNING, &signing);
    out
}

/// What a NEGOTIATE reply says, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Negotiated {
    pub security_mode: u16,
    pub dialect: u16,
    pub max_transact: u32,
    pub max_read: u32,
    pub max_write: u32,
    /// The server's SPNEGO NegTokenInit (may be empty).
    pub security_blob: Vec<u8>,
    /// The cipher chosen (0: none).
    pub cipher: u16,
    /// The signing algorithm: the context's, or AES-CMAC without one.
    pub signing: u16,
}

/// A NEGOTIATE reply (2.2.4) to our request, which offered `ciphers`:
/// 3.1.1 (anything else: Unsupported), SHA-512 in its pre-authentication
/// context, a cipher and a signing algorithm we offered, or none. A
/// context twice, or one we did not send, is refused.
pub fn negotiate_reply(message: &[u8], ciphers: &[u16]) -> Result<Negotiated> {
    let mut r = body(message, 65)?;
    let security_mode = r.u16()?;
    let dialect = r.u16()?;
    if dialect != DIALECT_311 {
        return Err(Error::Unsupported("does not speak SMB 3.1.1"));
    }
    let context_count = r.u16()?;
    r.skip(16)?; // ServerGuid
    let _capabilities = r.u32()?;
    let max_transact = r.u32()?;
    let max_read = r.u32()?;
    let max_write = r.u32()?;
    r.skip(16)?; // SystemTime, ServerStartTime
    let blob_offset = r.u16()? as usize;
    let blob_length = r.u16()? as usize;
    let context_offset = r.u32()? as usize;
    let fixed_end = HEADER + 64;
    let security_blob = region(message, blob_offset, blob_length, fixed_end)?.to_vec();
    if security_mode & SIGNING_ENABLED == 0 {
        return Err(Error::Unsupported("does not sign"));
    }
    if context_count == 0 || context_count > 16 {
        return Err(Malformed("negotiate context count"));
    }
    if context_offset < fixed_end || context_offset % 8 != 0 {
        return Err(Malformed("negotiate context offset"));
    }
    let mut at = context_offset;
    let (mut preauth, mut cipher, mut signing) = (None, None, None);
    for n in 0..context_count {
        if n > 0 {
            at = at.checked_add(7).ok_or(Malformed("context"))? & !7;
        }
        let mut c = Reader::new(message.get(at..).ok_or(Malformed("context past the end"))?);
        let kind = c.u16()?;
        let length = c.u16()? as usize;
        c.skip(4)?;
        let data = c.take(length)?;
        at += 8 + length;
        let mut d = Reader::new(data);
        match kind {
            CONTEXT_PREAUTH => {
                if preauth.is_some() {
                    return Err(Malformed("two preauth contexts"));
                }
                let count = d.u16()?;
                let salt_length = d.u16()? as usize;
                if count != 1 || d.u16()? != HASH_SHA512 {
                    return Err(Error::Unsupported("chose a pre-authentication hash that is not SHA-512"));
                }
                d.skip(salt_length)?;
                preauth = Some(());
            }
            CONTEXT_ENCRYPTION => {
                if cipher.is_some() {
                    return Err(Malformed("two encryption contexts"));
                }
                if d.u16()? != 1 {
                    return Err(Malformed("cipher count"));
                }
                let chosen = d.u16()?;
                if chosen != 0 && !ciphers.contains(&chosen) {
                    return Err(Malformed("a cipher we did not offer"));
                }
                cipher = Some(chosen);
            }
            CONTEXT_SIGNING => {
                if signing.is_some() {
                    return Err(Malformed("two signing contexts"));
                }
                if d.u16()? != 1 {
                    return Err(Malformed("signing algorithm count"));
                }
                let chosen = d.u16()?;
                if chosen != AES_GMAC && chosen != AES_CMAC {
                    return Err(Malformed("a signing algorithm we did not offer"));
                }
                signing = Some(chosen);
            }
            // Others (compression, transport, RDMA, POSIX) we never
            // sent: a server must not answer them (3.3.5.4).
            _ => return Err(Malformed("a negotiate context we did not send")),
        }
    }
    if preauth.is_none() {
        return Err(Malformed("no preauth context"));
    }
    Ok(Negotiated {
        security_mode,
        dialect,
        max_transact,
        max_read,
        max_write,
        security_blob,
        cipher: cipher.unwrap_or(0),
        signing: signing.unwrap_or(AES_CMAC),
    })
}

// ---------------------------------------------------------------------
// SESSION_SETUP (2.2.5, 2.2.6).

pub const SESSION_FLAG_IS_GUEST: u16 = 0x1;
pub const SESSION_FLAG_IS_NULL: u16 = 0x2;
pub const SESSION_FLAG_ENCRYPT_DATA: u16 = 0x4;

pub fn session_setup_request(blob: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(24 + blob.len());
    out.extend_from_slice(&25u16.to_le_bytes());
    out.push(0); // Flags: not a binding
    out.push(SIGNING_REQUIRED as u8 | SIGNING_ENABLED as u8);
    out.extend_from_slice(&0u32.to_le_bytes()); // Capabilities
    out.extend_from_slice(&0u32.to_le_bytes()); // Channel
    out.extend_from_slice(&((HEADER + 24) as u16).to_le_bytes());
    out.extend_from_slice(&(blob.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes()); // PreviousSessionId
    out.extend_from_slice(blob);
    out
}

/// A SESSION_SETUP reply: its SessionFlags and security blob.
pub fn session_setup_reply(message: &[u8]) -> Result<(u16, &[u8])> {
    let mut r = body(message, 9)?;
    let flags = r.u16()?;
    let offset = r.u16()? as usize;
    let length = r.u16()? as usize;
    Ok((flags, region(message, offset, length, HEADER + 8)?))
}

/// LOGOFF, TREE_DISCONNECT and ECHO: a StructureSize of 4 each way.
pub fn small_request() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

pub fn small_reply(message: &[u8]) -> Result<()> {
    body(message, 4).map(|_| ())
}

// ---------------------------------------------------------------------
// TREE_CONNECT (2.2.9, 2.2.10).

pub const SHARE_TYPE_DISK: u8 = 1;
pub const SHAREFLAG_ENCRYPT_DATA: u32 = 0x8000;

pub fn tree_connect_request(path: &str) -> Vec<u8> {
    let path = utf16(path);
    let mut out = Vec::new();
    out.extend_from_slice(&9u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&((HEADER + 8) as u16).to_le_bytes());
    out.extend_from_slice(&(path.len() as u16).to_le_bytes());
    out.extend_from_slice(&path);
    out
}

/// ShareType, ShareFlags, MaximalAccess.
pub fn tree_connect_reply(message: &[u8]) -> Result<(u8, u32, u32)> {
    let mut r = body(message, 16)?;
    let share_type = r.u8()?;
    r.skip(1)?;
    let share_flags = r.u32()?;
    let _capabilities = r.u32()?;
    let access = r.u32()?;
    Ok((share_type, share_flags, access))
}

// ---------------------------------------------------------------------
// CREATE (2.2.13, 2.2.14) and CLOSE (2.2.15, 2.2.16).

/// Access masks.
pub mod access {
    pub const READ_DATA: u32 = 0x1;
    pub const WRITE_DATA: u32 = 0x2;
    pub const APPEND_DATA: u32 = 0x4;
    pub const READ_EA: u32 = 0x8;
    pub const WRITE_EA: u32 = 0x10;
    pub const READ_ATTRIBUTES: u32 = 0x80;
    pub const WRITE_ATTRIBUTES: u32 = 0x100;
    pub const DELETE: u32 = 0x1_0000;
    pub const READ_CONTROL: u32 = 0x2_0000;
    pub const SYNCHRONIZE: u32 = 0x10_0000;
    pub const LIST_DIRECTORY: u32 = READ_DATA;
}
/// Share access: others may read, write and delete meanwhile.
pub const SHARE_ALL: u32 = 0x7;
/// Create dispositions.
pub const FILE_OPEN: u32 = 1;
pub const FILE_CREATE: u32 = 2;
pub const FILE_OPEN_IF: u32 = 3;
pub const FILE_OVERWRITE_IF: u32 = 5;
/// Create options.
pub const FILE_DIRECTORY_FILE: u32 = 0x1;
pub const FILE_NON_DIRECTORY_FILE: u32 = 0x40;
pub const FILE_DELETE_ON_CLOSE: u32 = 0x1000;
/// File attributes.
pub const ATTRIBUTE_DIRECTORY: u32 = 0x10;
pub const ATTRIBUTE_NORMAL: u32 = 0x80;
/// Impersonation.
const IMPERSONATION: u32 = 2;

/// A file's or directory's id (persistent, volatile).
pub type FileId = [u8; 16];

/// CREATE of `name` (UTF-16LE already, backslashes between parts; empty
/// for the share's root).
pub fn create_request(name: &[u8], desired_access: u32, attributes: u32, disposition: u32, options: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(56 + name.len().max(8));
    out.extend_from_slice(&57u16.to_le_bytes());
    out.push(0); // SecurityFlags
    out.push(0); // RequestedOplockLevel: none
    out.extend_from_slice(&IMPERSONATION.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes()); // SmbCreateFlags
    out.extend_from_slice(&0u64.to_le_bytes()); // Reserved
    out.extend_from_slice(&desired_access.to_le_bytes());
    out.extend_from_slice(&attributes.to_le_bytes());
    out.extend_from_slice(&SHARE_ALL.to_le_bytes());
    out.extend_from_slice(&disposition.to_le_bytes());
    out.extend_from_slice(&options.to_le_bytes());
    out.extend_from_slice(&((HEADER + 56) as u16).to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // CreateContextsOffset
    out.extend_from_slice(&0u32.to_le_bytes()); // CreateContextsLength
    out.extend_from_slice(name);
    // The buffer is never empty (2.2.13: at least a byte), and 8 bytes
    // keep it as Windows sends it.
    while out.len() < 56 + 8 {
        out.push(0);
    }
    out
}

/// What CREATE's reply, or CLOSE's with its attributes, says of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Info {
    pub creation: u64,
    pub last_access: u64,
    pub last_write: u64,
    pub change: u64,
    pub allocation: u64,
    pub end_of_file: u64,
    pub attributes: u32,
}

impl Info {
    pub fn is_directory(&self) -> bool {
        self.attributes & ATTRIBUTE_DIRECTORY != 0
    }
    fn read(r: &mut Reader) -> Result<Info> {
        let info = Info { creation: r.u64()?, last_access: r.u64()?, last_write: r.u64()?, change: r.u64()?, allocation: r.u64()?, end_of_file: r.u64()?, attributes: r.u32()? };
        if info.end_of_file > i64::MAX as u64 {
            return Err(Malformed("a size over 2^63"));
        }
        Ok(info)
    }
}

pub fn create_reply(message: &[u8]) -> Result<(FileId, Info)> {
    let mut r = body(message, 89)?;
    let _oplock = r.u8()?;
    let _flags = r.u8()?;
    let _action = r.u32()?;
    let info = Info::read(&mut r)?;
    r.skip(4)?;
    let id = r.array::<16>()?;
    let contexts_offset = r.u32()? as usize;
    let contexts_length = r.u32()? as usize;
    // We asked for no create contexts: none may come back.
    if contexts_length != 0 {
        let _ = contexts_offset;
        return Err(Malformed("create contexts we did not ask for"));
    }
    Ok((id, info))
}

pub fn close_request(id: &FileId) -> Vec<u8> {
    let mut out = Vec::with_capacity(24);
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // Flags: no attributes back
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(id);
    out
}

pub fn close_reply(message: &[u8]) -> Result<()> {
    body(message, 60).map(|_| ())
}

pub fn flush_request(id: &FileId) -> Vec<u8> {
    let mut out = Vec::with_capacity(24);
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(id);
    out
}

// ---------------------------------------------------------------------
// READ (2.2.19, 2.2.20) and WRITE (2.2.21, 2.2.22).

pub fn read_request(id: &FileId, offset: u64, length: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(49);
    out.extend_from_slice(&49u16.to_le_bytes());
    out.push(0x50); // Padding: the data right after the reply's fixed part
    out.push(0); // Flags
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(id);
    out.extend_from_slice(&0u32.to_le_bytes()); // MinimumCount
    out.extend_from_slice(&0u32.to_le_bytes()); // Channel
    out.extend_from_slice(&0u32.to_le_bytes()); // RemainingBytes
    out.extend_from_slice(&0u16.to_le_bytes()); // ReadChannelInfoOffset
    out.extend_from_slice(&0u16.to_le_bytes()); // ReadChannelInfoLength
    out.push(0); // Buffer: a byte (2.2.19)
    out
}

/// A READ reply's data: no more than the `asked` bytes.
pub fn read_reply(message: &[u8], asked: u32) -> Result<&[u8]> {
    let mut r = body(message, 17)?;
    let offset = r.u8()? as usize;
    r.skip(1)?;
    let length = r.u32()? as usize;
    if length > asked as usize {
        return Err(Malformed("more read than asked for"));
    }
    region(message, offset, length, HEADER + 16)
}

pub fn write_request(id: &FileId, offset: u64, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(48 + data.len());
    out.extend_from_slice(&49u16.to_le_bytes());
    out.extend_from_slice(&((HEADER + 48) as u16).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(id);
    out.extend_from_slice(&0u32.to_le_bytes()); // Channel
    out.extend_from_slice(&0u32.to_le_bytes()); // RemainingBytes
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // Flags
    out.extend_from_slice(data);
    if data.is_empty() {
        out.push(0);
    }
    out
}

/// A WRITE reply's Count: no more than was sent.
pub fn write_reply(message: &[u8], sent: usize) -> Result<usize> {
    let mut r = body(message, 17)?;
    r.skip(2)?;
    let count = r.u32()? as usize;
    if count > sent {
        return Err(Malformed("more written than sent"));
    }
    Ok(count)
}

// ---------------------------------------------------------------------
// QUERY_DIRECTORY (2.2.33, 2.2.34): FileDirectoryInformation.

pub const FILE_DIRECTORY_INFORMATION: u8 = 1;
pub const RESTART_SCANS: u8 = 1;

pub fn query_directory_request(id: &FileId, restart: bool, output: u32) -> Vec<u8> {
    let pattern = utf16("*");
    let mut out = Vec::with_capacity(32 + pattern.len());
    out.extend_from_slice(&33u16.to_le_bytes());
    out.push(FILE_DIRECTORY_INFORMATION);
    out.push(if restart { RESTART_SCANS } else { 0 });
    out.extend_from_slice(&0u32.to_le_bytes()); // FileIndex
    out.extend_from_slice(id);
    out.extend_from_slice(&((HEADER + 32) as u16).to_le_bytes());
    out.extend_from_slice(&(pattern.len() as u16).to_le_bytes());
    out.extend_from_slice(&output.to_le_bytes());
    out.extend_from_slice(&pattern);
    out
}

/// One entry of a listing: its name checked (`name::check_component`'s
/// rules), "." and ".." passed over by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: alloc::string::String,
    pub info: Info,
}

/// A QUERY_DIRECTORY reply's entries: no more output than `asked`; each
/// entry inside it, 8-aligned, linked forward only, its name inside
/// itself. An entry whose name this client does not take (not UTF-16,
/// over 255 UTF-8 bytes, a `:` or a control character) is left out, not
/// the directory refused: how many were is the answer.
pub fn query_directory_reply(message: &[u8], asked: u32, out: &mut Vec<Entry>) -> Result<usize> {
    let mut skipped = 0;
    let mut r = body(message, 9)?;
    let offset = r.u16()? as usize;
    let length = r.u32()? as usize;
    if length > asked as usize {
        return Err(Malformed("a listing longer than asked for"));
    }
    let buffer = region(message, offset, length, HEADER + 8)?;
    let mut at = 0usize;
    loop {
        let entry = buffer.get(at..).ok_or(Malformed("an entry past the end"))?;
        let mut e = Reader::new(entry);
        let next = e.u32()? as usize;
        let _index = e.u32()?;
        let creation = e.u64()?;
        let last_access = e.u64()?;
        let last_write = e.u64()?;
        let change = e.u64()?;
        let end_of_file = e.u64()?;
        let allocation = e.u64()?;
        let attributes = e.u32()?;
        let name_length = e.u32()? as usize;
        let name = e.take(name_length)?;
        if next != 0 && (next < e.at() || next % 8 != 0) {
            return Err(Malformed("an entry's NextEntryOffset"));
        }
        if end_of_file > i64::MAX as u64 {
            return Err(Malformed("a size over 2^63"));
        }
        match from_utf16(name) {
            Ok(name) if name == "." || name == ".." => {}
            Ok(name) if crate::name::check_component(&name).is_ok() => {
                out.push(Entry { name, info: Info { creation, last_access, last_write, change, allocation, end_of_file, attributes } });
            }
            _ => skipped += 1,
        }
        if next == 0 {
            return Ok(skipped);
        }
        at = at.checked_add(next).ok_or(Malformed("an entry's NextEntryOffset"))?;
    }
}

// ---------------------------------------------------------------------
// SET_INFO (2.2.39, 2.2.40).

pub const INFO_FILE: u8 = 1;
pub const FILE_BASIC_INFORMATION: u8 = 4;
pub const FILE_RENAME_INFORMATION: u8 = 10;
pub const FILE_DISPOSITION_INFORMATION: u8 = 13;
pub const FILE_END_OF_FILE_INFORMATION: u8 = 20;

pub fn set_info_request(id: &FileId, class: u8, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + data.len());
    out.extend_from_slice(&33u16.to_le_bytes());
    out.push(INFO_FILE);
    out.push(class);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&((HEADER + 32) as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // AdditionalInformation
    out.extend_from_slice(id);
    out.extend_from_slice(data);
    out
}

pub fn set_info_reply(message: &[u8]) -> Result<()> {
    body(message, 2).map(|_| ())
}

/// FileRenameInformation for SMB2 (MS-FSCC 2.4.37.2): `to` (UTF-16LE,
/// from the share's root), replacing what is there if `replace`.
pub fn rename_information(to: &[u8], replace: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(20 + to.len());
    out.push(replace as u8);
    out.extend_from_slice(&[0; 7]);
    out.extend_from_slice(&0u64.to_le_bytes()); // RootDirectory
    out.extend_from_slice(&(to.len() as u32).to_le_bytes());
    out.extend_from_slice(to);
    out
}

/// FileBasicInformation (2.4.7) that changes only the last write time
/// (0 elsewhere: "do not change").
pub fn basic_information_write_time(last_write: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(40);
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&last_write.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

// ---------------------------------------------------------------------
// The transform header (2.2.41).

/// Flags: encrypted.
pub const TRANSFORM_ENCRYPTED: u16 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformHeader {
    pub signature: [u8; 16],
    pub nonce: [u8; 16],
    pub original_size: u32,
    pub flags: u16,
    pub session_id: u64,
}

impl TransformHeader {
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&TRANSFORM);
        out.extend_from_slice(&self.signature);
        out.extend_from_slice(&self.nonce);
        out.extend_from_slice(&self.original_size.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&self.session_id.to_le_bytes());
    }

    pub fn decode(frame: &[u8]) -> Result<TransformHeader> {
        let mut r = Reader::new(frame);
        if r.array::<4>()? != TRANSFORM {
            return Err(Malformed("not a transform header"));
        }
        let header = TransformHeader { signature: r.array()?, nonce: r.array()?, original_size: r.u32()?, flags: { r.skip(2)?; r.u16()? }, session_id: r.u64()? };
        if header.flags != TRANSFORM_ENCRYPTED {
            return Err(Malformed("a transform that is not encryption"));
        }
        if header.original_size as usize != frame.len() - TRANSFORM_HEADER {
            return Err(Malformed("a transform's OriginalMessageSize"));
        }
        Ok(header)
    }
}

/// A frame's 4-byte prefix (RFC 1002's session message, as SMB2 over TCP
/// has it): its first byte 0, the length in the other three. None: a
/// length over FRAME_MAX, or a first byte not 0 (NetBIOS's other kinds,
/// which direct TCP never sends).
pub fn frame_length(prefix: [u8; 4]) -> Option<usize> {
    if prefix[0] != 0 {
        return None;
    }
    let length = u32::from_be_bytes(prefix) as usize;
    (length <= FRAME_MAX).then_some(length)
}

pub fn frame_prefix(length: usize) -> [u8; 4] {
    (length as u32).to_be_bytes()
}
