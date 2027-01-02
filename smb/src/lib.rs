//! An SMB 3.1.1 client (smb-1, K302; docs/design/smb.md): Windows' and
//! Samba's file shares, for the `smbfs` service.
//!
//! | Module | What |
//! |---|---|
//! | `wire` | the reader, the header, each request's encoding and each reply's strict decoding, the transform header |
//! | `spnego` | the DER of SPNEGO's NegTokenInit and NegTokenResp that SMB's authentication needs |
//! | `ntlm` | NTLMSSP's three messages, NTLMv2, the MIC, the NTLM signature for mechListMIC |
//! | `keys` | the pre-authentication hash, the key derivation, signing (AES-GMAC, AES-CMAC) and encryption (AES-GCM) |
//! | `client` | a session over any `Link`: negotiate, authenticate, tree connect, and the file operations |
//! | `name` | `\\server\share` and `smb://user@server:port/share` |
//!
//! Only SMB 3.1.1 is spoken, never SMB1; every reply is read through one
//! bounds-checked reader and refused at the first thing out of place
//! (the design's "Refused in a reply"). No `unsafe`.
//!
//! `no_std` with `alloc`, tested on the host (`cargo test`): Microsoft's
//! published pre-authentication and encryption examples, MS-NLMP's
//! NTLMv2 values, deterministic fuzzing of every decoder, a scripted
//! server that lies, and - with `SMB_TEST_SERVER` set - a real Samba.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod client;
pub mod keys;
pub mod name;
pub mod ntlm;
pub mod spnego;
pub mod wire;

#[cfg(test)]
mod tests;

/// What can go wrong, said without any secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A reply that is not what SMB 3.1.1 allows here (the reason).
    Malformed(&'static str),
    /// The server answered with this NTSTATUS.
    Status(u32),
    /// The server refused the user or password (the NTSTATUS).
    LoggedOff(u32),
    /// The server cannot give what we require (the reason): no 3.1.1, no
    /// encryption, no NTLM, only a guest session.
    Unsupported(&'static str),
    /// A signature or an encryption tag was wrong: tampering, or keys
    /// that do not match.
    Forged,
    /// The connection broke or was closed.
    Closed,
    /// No reply came before the deadline.
    TimedOut,
    /// The session is down (after one of the above); why.
    Down(&'static str),
    /// A name we were asked to send that SMB or we do not allow.
    BadName,
    /// Too much: a listing, a reply, a count over our caps.
    TooBig,
}

impl Error {
    /// A line for people.
    pub fn describe(&self) -> alloc::string::String {
        use alloc::format;
        match self {
            Error::Malformed(why) => format!("the server's reply is malformed ({why})"),
            Error::Status(status) => format!("the server answered {} (0x{status:08x})", wire::status_name(*status)),
            Error::LoggedOff(status) => format!("the server refused the user or password ({}, 0x{status:08x})", wire::status_name(*status)),
            Error::Unsupported(why) => format!("the server {why}"),
            Error::Forged => "a reply's signature or encryption tag was wrong".into(),
            Error::Closed => "the connection was closed".into(),
            Error::TimedOut => "the server did not answer in time".into(),
            Error::Down(why) => format!("the connection is down ({why})"),
            Error::BadName => "a name SMB does not allow (empty, too long, or with \\ : * ? \" < > |)".into(),
            Error::TooBig => "more than this client takes (a cap)".into(),
        }
    }
}

pub type Result<T> = core::result::Result<T, Error>;
