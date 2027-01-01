//! 802.1X and EAP-TLS (k218-eap-1): Enterprise networks. The station
//! asks with EAPOL-Start, answers the network's EAP requests as the peer
//! (RFC 3748) - its identity, a Nak to any method but EAP-TLS - and runs
//! TLS 1.3 inside EAP-TLS (RFC 5216, RFC 9190) with the `tls` crate: the
//! server's certificate checked against the network's own CA and name,
//! pinned per network (no network is joined without both: any RADIUS
//! server could otherwise say it is the network's), and the station's
//! certificate, signed for through a `tls::Signer` so that its private
//! key stays in the keyring. The MSK comes from TLS's exporter; its first
//! 32 bytes are the PMK, and the 4-way handshake follows as for a PSK.
//!
//! ```text
//!   station                                  authenticator (its EAP server)
//!   EAPOL-Start          ------------------>
//!                        <------------------ Request/Identity
//!   Response/Identity    ------------------>
//!                        <------------------ Request/EAP-TLS (Start)
//!   Response/EAP-TLS (ClientHello) -------->
//!                        <------------------ Request/EAP-TLS (ServerHello ... Finished, in fragments)
//!   Response/EAP-TLS (ack), each fragment -->
//!   Response/EAP-TLS (Certificate, CertificateVerify, Finished) -->
//!                        <------------------ Request/EAP-TLS (application data 0x00: the commitment)
//!   Response/EAP-TLS (ack) ---------------->
//!                        <------------------ Success
//!   4-way handshake with PMK = MSK[0..32]
//! ```
//!
//! An EAP-TLS message's flags: L (the whole TLS message's length follows,
//! 4 bytes - in the first fragment), M (more fragments follow; each is
//! acknowledged by an empty message), S (the server's start). A message
//! longer than `FRAGMENT` goes in pieces the same way.
//!
//! RFC 9190's protected success indication: EAP-Success is believed only
//! once TLS is done and the server has sent its commitment (one byte of
//! application data, 0x00) under TLS's keys - an EAP-Success is sent in
//! the clear, by anyone, and before that is dropped.
//!
//! The authenticator's side (`Server`) is for the simulated access point
//! (`sim`) and the tests: the same framing, TLS's server half, and a
//! client certificate required.

use crate::{take, u16_be, Error};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

/// EAPOL's packet types (802.1X-2020 11.3.2).
pub const EAPOL_PACKET: u8 = 0;
pub const EAPOL_START: u8 = 1;
pub const EAPOL_LOGOFF: u8 = 2;
pub const EAPOL_KEY: u8 = 3;
/// The EAPOL version the station sends (802.1X-2004's).
pub const EAPOL_VERSION: u8 = 2;

/// EAP's codes (RFC 3748, 4).
pub const REQUEST: u8 = 1;
pub const RESPONSE: u8 = 2;
pub const SUCCESS: u8 = 3;
pub const FAILURE: u8 = 4;
/// EAP's method types (RFC 3748, 5; RFC 5216).
pub const IDENTITY: u8 = 1;
pub const NOTIFICATION: u8 = 2;
pub const NAK: u8 = 3;
pub const TLS: u8 = 13;

/// EAP-TLS's flags (RFC 5216, 3.1).
pub const FLAG_LENGTH: u8 = 0x80;
pub const FLAG_MORE: u8 = 0x40;
pub const FLAG_START: u8 = 0x20;

/// The most TLS bytes in one EAP-TLS message: what fits a 1500-byte
/// frame with EAPOL's, EAP's and EAP-TLS's headers and room to spare.
pub const FRAGMENT: usize = 1300;
/// The most a TLS message, whole, may be: a chain of certificates fits.
pub const MESSAGE_MAX: usize = 1 << 16;
/// The most fragments of one message: a server that sends more is not
/// believed (each costs an exchange).
pub const FRAGMENTS_MAX: usize = 64;
/// How long the station waits for the first EAP request after
/// associating before sending EAPOL-Start again, how many times it sends
/// it, and how long all of EAP may take (ms).
pub const START_AGAIN: u64 = 3000;
pub const STARTS: u8 = 3;
pub const EAP_WAIT: u64 = 30_000;
/// The MSK's and EMSK's length (RFC 5216, 2.3).
pub const MSK: usize = 64;

/// Why an EAP exchange ended without the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// No EAP request came after EAPOL-Start, sent `STARTS` times.
    NoAnswer,
    /// The exchange did not finish in `EAP_WAIT`.
    Unfinished,
    /// The network ended EAP before TLS began: it does not do EAP-TLS
    /// (the station said Nak to its method), or refused the identity.
    Method,
    /// The server's certificate is not signed by the network's CA (as
    /// pinned): not the network's server.
    ServerCa,
    /// The server's certificate is not for the network's server name (as
    /// pinned), or does not read.
    ServerName,
    /// TLS ended on this side with this alert (a server certificate
    /// expired or of a kind not understood, a signature that does not
    /// check...).
    Tls(u8),
    /// The server ended TLS with this alert: 116 (certificate_required)
    /// when it must have a client certificate and got none it takes; 42,
    /// 43, 45, 46 or 48 when it did not take the one sent.
    ServerSaid(u8),
    /// EAP-Failure after TLS: the network refused this identity.
    Refused,
    /// The station's certificate could not be had or signed with (the
    /// keyring locked, or refused).
    Certificate,
    /// TLS failed on this station for a fault of its own (an
    /// internal_error alert sent that its certificate's signer did not
    /// cause, k218-eap-2).
    Internal,
    /// PEAP or TTLS (k218-auth-1): the server said the password is wrong
    /// (MS-CHAPv2's failure), or refused it with EAP-Failure after it was
    /// sent.
    Password,
    /// The server's MS-CHAPv2 proof (its "S=") did not check: it does not
    /// know the password - not the network's server, though its
    /// certificate is from the CA pinned.
    ServerProof,
    /// No password was given to send.
    NoPassword,
}

impl Why {
    pub fn describe(self) -> String {
        match self {
            Why::NoAnswer => String::from("the network did not start 802.1X (no EAP request came)"),
            Why::Unfinished => String::from("the network's EAP exchange did not finish"),
            Why::Method => String::from("the network ended EAP before TLS began: it does not do EAP-TLS, or refused the identity"),
            Why::ServerCa => String::from("refused: the network's server certificate is not signed by the CA pinned for it (another network's server, or a rogue access point)"),
            Why::ServerName => String::from("refused: the network's server certificate is not for the server name pinned for it"),
            Why::Tls(alert) => alloc::format!("refused: the network's server failed TLS's checks (alert {alert})"),
            Why::ServerSaid(116) => String::from("the network requires a client certificate, and none it takes was given"),
            Why::ServerSaid(42 | 43 | 45 | 46 | 48) => String::from("the network refused this station's client certificate"),
            Why::ServerSaid(alert) => alloc::format!("the network's server ended TLS (alert {alert})"),
            Why::Refused => String::from("the network refused this identity (EAP-Failure)"),
            Why::Certificate => String::from("the client certificate's key could not be used (is the keyring unlocked?)"),
            Why::Internal => String::from("this station's TLS failed with a fault of its own (alert 80)"),
            Why::Password => String::from("the network refused the identity or password (PEAP/TTLS)"),
            Why::ServerProof => String::from("refused: the network's server did not prove it knows the password (MS-CHAPv2's authenticator response): not the network's"),
            Why::NoPassword => String::from("the network asked for a password, and none was given"),
        }
    }
}

/// TLS as the peer uses it: `tls::Connection` in whichever suite the
/// caller names (`connect`).
pub trait Tls {
    fn receive(&mut self, bytes: &[u8]) -> Result<(), tls::Error>;
    fn take_output(&mut self) -> Vec<u8>;
    fn is_connected(&self) -> bool;
    fn read(&mut self, out: &mut [u8]) -> usize;
    fn eap_tls_key_material(&self) -> Result<[u8; 128], tls::Error>;
    /// Whether the handshake ended because the certificate's signer
    /// refused (`tls::Connection::signer_refused`).
    fn signer_refused(&self) -> bool;
    /// Application data sent (PEAP's and TTLS's inner messages,
    /// k218-auth-1).
    fn write(&mut self, data: &[u8]) -> Result<(), tls::Error>;
    /// TLS's exporter (RFC 8446 7.5): PEAP's and TTLS's keys and TTLS's
    /// challenge (RFC 9427).
    fn export(&self, label: &[u8], context: &[u8], out: &mut [u8]) -> Result<(), tls::Error>;
}

impl<S: crypto::Suite> Tls for tls::Connection<S> {
    fn receive(&mut self, bytes: &[u8]) -> Result<(), tls::Error> {
        tls::Connection::receive(self, bytes)
    }

    fn take_output(&mut self) -> Vec<u8> {
        tls::Connection::take_output(self)
    }

    fn is_connected(&self) -> bool {
        tls::Connection::is_connected(self)
    }

    fn read(&mut self, out: &mut [u8]) -> usize {
        tls::Connection::read(self, out)
    }

    fn eap_tls_key_material(&self) -> Result<[u8; 128], tls::Error> {
        tls::Connection::eap_tls_key_material(self)
    }

    fn signer_refused(&self) -> bool {
        tls::Connection::signer_refused(self)
    }

    fn write(&mut self, data: &[u8]) -> Result<(), tls::Error> {
        tls::Connection::write(self, data)
    }

    fn export(&self, label: &[u8], context: &[u8], out: &mut [u8]) -> Result<(), tls::Error> {
        tls::Connection::export(self, label, context, out)
    }
}

/// Makes a TLS client: `connect::<crypto::Chosen>` on the machine.
pub type Connect = fn(tls::ClientConfig, Option<tls::ClientIdentity>) -> Option<Box<dyn Tls>>;

/// A TLS client of the suite `S`, with the station's certificate if it
/// has one.
pub fn connect<S: crypto::Suite + 'static>(config: tls::ClientConfig, identity: Option<tls::ClientIdentity>) -> Option<Box<dyn Tls>> {
    let connection = match identity {
        Some(identity) => tls::Connection::<S>::client_with_identity(config, identity)?,
        None => tls::Connection::<S>::client(config)?,
    };
    Some(Box::new(connection))
}

/// What the station's certificate and the time come from: wlan's keyring
/// key and clock, or a test's.
pub trait Credentials {
    /// The station's certificate chain and its signer, for one TLS
    /// handshake; None if it has none (the network will say whether it
    /// must), or its key cannot be had now.
    fn identity(&mut self) -> Option<tls::ClientIdentity>;
    /// Seconds since 1970, for certificates' validity.
    fn now(&self) -> i64;
    /// The password, for PEAP and TTLS (k218-auth-1): asked for once,
    /// only after the server's certificate, CertificateVerify and
    /// Finished checked - never for a server that is not the one pinned.
    /// None if there is none.
    fn password(&mut self) -> Option<Password> {
        None
    }
}

/// A password, for PEAP's and TTLS's inner methods (k218-auth-1): wiped
/// when dropped, never formatted.
pub struct Password(Vec<u8>);

impl Password {
    pub fn new(bytes: Vec<u8>) -> Password {
        Password(bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.0);
    }
}

impl core::fmt::Debug for Password {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Password(not shown)")
    }
}

/// The EAP method an Enterprise network is joined with (k218-auth-1):
/// one, set with the network's settings - any other the server asks for,
/// in the clear or inside a tunnel, is answered Nak.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// EAP-TLS: the station's client certificate (k218-eap-1).
    Tls,
    /// PEAP version 0 with EAP-MSCHAPv2 inside.
    Peap,
    /// EAP-TTLS version 0 with PAP inside: the password itself goes
    /// through the tunnel.
    TtlsPap,
    /// EAP-TTLS version 0 with MS-CHAPv2 inside.
    TtlsMschapv2,
}

impl Method {
    /// Its EAP type.
    pub fn eap_type(self) -> u8 {
        match self {
            Method::Tls => TLS,
            Method::Peap => crate::tunnel::PEAP,
            Method::TtlsPap | Method::TtlsMschapv2 => crate::tunnel::TTLS,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Method::Tls => "EAP-TLS",
            Method::Peap => "PEAP-MSCHAPv2",
            Method::TtlsPap => "TTLS-PAP",
            Method::TtlsMschapv2 => "TTLS-MSCHAPv2",
        }
    }

    /// Whether it carries a password inside a tunnel.
    pub fn tunnels(self) -> bool {
        self != Method::Tls
    }
}

/// TLS's key material for `method` (RFC 9190 2.3, RFC 9427 2.1): the
/// exporter's 128 bytes with the method's type as its context; the MSK is
/// the first 64.
fn key_material(tls: &dyn Tls, method: u8) -> Result<[u8; 128], tls::Error> {
    if method == TLS {
        return tls.eap_tls_key_material();
    }
    let mut out = [0u8; 128];
    tls.export(crate::tunnel::KEY_MATERIAL, &[method], &mut out)?;
    Ok(out)
}

/// An Enterprise network's settings: who the station is, and who the
/// network's server must be.
pub struct Enterprise {
    /// EAP's identity (an NAI, `user@realm`).
    pub identity: Vec<u8>,
    /// The network's CA certificates, DER: its server's chain must end at
    /// one of them.
    pub ca: Vec<Vec<u8>>,
    /// The name the server's certificate must have.
    pub server_name: String,
    pub credentials: Box<dyn Credentials>,
    pub connect: Connect,
    /// The method (k218-auth-1): EAP-TLS, PEAP or TTLS.
    pub method: Method,
}

impl Enterprise {
    /// Whether the settings pin the server: a CA that reads, a server
    /// name a certificate can have, an identity. Without them no network
    /// is joined.
    pub fn is_pinned(&self) -> bool {
        let name_ok = !self.server_name.is_empty() && self.server_name.len() <= 253 && self.server_name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        let identity_ok = (1..=253).contains(&self.identity.len());
        name_ok && identity_ok && !self.ca.is_empty() && tls::Anchors::new(self.ca.clone()).is_ok()
    }
}

/// An EAPOL frame of `kind` with `body`.
pub fn eapol(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&[EAPOL_VERSION, kind]);
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// An EAP packet: `code`, `id`, and for a request or response its type
/// and data.
pub fn packet(code: u8, id: u8, kind: Option<u8>, data: &[u8]) -> Vec<u8> {
    let length = 4 + usize::from(kind.is_some()) + data.len();
    let mut out = Vec::with_capacity(length);
    out.extend_from_slice(&[code, id]);
    out.extend_from_slice(&(length as u16).to_be_bytes());
    out.extend(kind);
    out.extend_from_slice(data);
    out
}

/// An EAPOL frame, read: its type and body (padding past its length
/// passed over).
pub fn parse_eapol(frame: &[u8]) -> Result<(u8, &[u8]), Error> {
    let header = take(frame, 0, 4)?;
    if !(1..=3).contains(&header[0]) {
        return Err(Error::Unsupported);
    }
    let length = usize::from(u16_be(frame, 2)?);
    Ok((header[1], take(frame, 4, length)?))
}

/// An EAP packet, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    pub code: u8,
    pub id: u8,
    /// A request's or response's type; None for Success and Failure.
    pub kind: Option<u8>,
    pub data: &'a [u8],
}

impl<'a> Packet<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Packet<'a>, Error> {
        let header = take(bytes, 0, 4)?;
        let (code, id) = (header[0], header[1]);
        let length = usize::from(u16_be(bytes, 2)?);
        if length < 4 {
            return Err(Error::Malformed);
        }
        let whole = take(bytes, 0, length)?;
        match code {
            SUCCESS | FAILURE if length == 4 => Ok(Packet { code, id, kind: None, data: &[] }),
            SUCCESS | FAILURE => Err(Error::Malformed),
            REQUEST | RESPONSE => {
                let kind = *whole.get(4).ok_or(Error::Truncated)?;
                // Expanded types (254) are not spoken here: answered Nak.
                Ok(Packet { code, id, kind: Some(kind), data: &whole[5..] })
            }
            _ => Err(Error::Unsupported),
        }
    }
}

/// One EAP-TLS message's flags and TLS bytes, read.
fn tls_data(data: &[u8]) -> Result<(u8, Option<usize>, &[u8]), Error> {
    let flags = *data.first().ok_or(Error::Truncated)?;
    if flags & FLAG_LENGTH != 0 {
        let length = u32::from_be_bytes(take(data, 1, 4)?.try_into().map_err(|_| Error::Truncated)?) as usize;
        Ok((flags, Some(length), &data[5..]))
    } else {
        Ok((flags, None, &data[1..]))
    }
}

/// A TLS message going out in fragments, and one coming in.
#[derive(Default)]
struct Fragments {
    /// What is being sent, and how much of it has gone.
    outgoing: Vec<u8>,
    sent: usize,
    /// What has come of a message in pieces, and the length its first
    /// piece said.
    incoming: Vec<u8>,
    expected: Option<usize>,
    pieces: usize,
}

impl Fragments {
    /// The next fragment's EAP-TLS data (flags and bytes); None if all
    /// has gone.
    fn next(&mut self) -> Option<Vec<u8>> {
        if self.sent >= self.outgoing.len() {
            return None;
        }
        let total = self.outgoing.len();
        let end = (self.sent + FRAGMENT).min(total);
        let more = end < total;
        let mut data = Vec::with_capacity(5 + end - self.sent);
        if self.sent == 0 && more {
            data.push(FLAG_LENGTH | FLAG_MORE);
            data.extend_from_slice(&(total as u32).to_be_bytes());
        } else {
            data.push(if more { FLAG_MORE } else { 0 });
        }
        data.extend_from_slice(&self.outgoing[self.sent..end]);
        self.sent = end;
        Some(data)
    }

    /// Whether fragments of ours are waiting for their acknowledgement.
    fn sending(&self) -> bool {
        self.sent > 0 && self.sent < self.outgoing.len()
    }

    fn send(&mut self, bytes: Vec<u8>) {
        self.outgoing = bytes;
        self.sent = 0;
    }

    /// What has come of a message in pieces forgotten (k218-eap-2): after
    /// a piece that is refused, so that one spoofed fragment - a length
    /// that is too long, or another than the first's - does not leave the
    /// next message's pieces refused until EAP_WAIT.
    fn forget_incoming(&mut self) {
        self.incoming = Vec::new();
        self.expected = None;
        self.pieces = 0;
    }

    /// A piece that came: Some(the whole message) once the last has. A
    /// piece refused forgets the message's pieces before it.
    fn came(&mut self, flags: u8, length: Option<usize>, bytes: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let came = self.piece(flags, length, bytes);
        if came.is_err() {
            self.forget_incoming();
        }
        came
    }

    fn piece(&mut self, flags: u8, length: Option<usize>, bytes: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        if let Some(length) = length {
            // The length in a later piece must be the first's (RFC 5216:
            // only the first need have it).
            if length > MESSAGE_MAX || self.expected.is_some_and(|expected| expected != length) {
                return Err(Error::Malformed);
            }
            self.expected = Some(length);
        }
        self.pieces += 1;
        if self.incoming.len() + bytes.len() > MESSAGE_MAX || self.pieces > FRAGMENTS_MAX {
            return Err(Error::Malformed);
        }
        self.incoming.extend_from_slice(bytes);
        if self.expected.is_some_and(|expected| self.incoming.len() > expected) {
            return Err(Error::Malformed);
        }
        if flags & FLAG_MORE != 0 {
            return Ok(None);
        }
        if self.expected.is_some_and(|expected| self.incoming.len() != expected) {
            return Err(Error::Malformed);
        }
        self.expected = None;
        self.pieces = 0;
        Ok(Some(core::mem::take(&mut self.incoming)))
    }
}

/// What the peer has for the station.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// An EAPOL frame to send.
    Send(Vec<u8>),
    /// EAP succeeded: the MSK, and nothing more to send.
    Success(Msk),
    /// It failed so; the frame, if any, to send first (TLS's alert, or
    /// the acknowledgement of the server's).
    Failed(Why, Option<Vec<u8>>),
}

/// The MSK (RFC 5216): wiped when dropped, never formatted, its bytes
/// not public - the PMK alone is taken from it - and compared in
/// constant time.
pub struct Msk([u8; MSK]);

impl PartialEq for Msk {
    fn eq(&self, other: &Msk) -> bool {
        crypto::ct::equal(&self.0, &other.0)
    }
}

impl Eq for Msk {}

impl Msk {
    #[cfg(test)]
    pub(crate) fn new(bytes: [u8; MSK]) -> Msk {
        Msk(bytes)
    }

    /// The PMK of AKM 1 and 5: the MSK's first 256 bits (802.11-2020
    /// 12.7.1.3).
    pub fn pmk(&self) -> [u8; 32] {
        let mut pmk = [0u8; 32];
        pmk.copy_from_slice(&self.0[..32]);
        pmk
    }

    /// FT-802.1X's XXKey (k218-auth-1): the MSK's second 256 bits
    /// (12.7.1.7.3).
    pub fn xxkey(&self) -> [u8; 32] {
        let mut xxkey = [0u8; 32];
        xxkey.copy_from_slice(&self.0[32..64]);
        xxkey
    }
}

impl Drop for Msk {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.0);
    }
}

impl core::fmt::Debug for Msk {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Msk(not shown)")
    }
}

/// The station's side of EAP (the peer, RFC 3748): Identity, a Nak to
/// anything but the method set, EAP-TLS with TLS 1.3 per RFC 9190, or
/// PEAP or TTLS per RFC 9427 with their inner methods (k218-auth-1).
pub struct Peer {
    enterprise: Enterprise,
    nonces: fn() -> [u8; 32],
    tls: Option<Box<dyn Tls>>,
    fragments: Fragments,
    /// The last request's identifier and our answer, for a request sent
    /// again (its answer was lost).
    last: Option<(u8, Vec<u8>)>,
    /// The server's commitment came (RFC 9190, 2.5): EAP-Success may be
    /// believed.
    committed: bool,
    /// Whether any EAP request has come.
    heard: bool,
    /// PEAP's or TTLS's inner side (k218-auth-1).
    inner: crate::tunnel::PeerInner,
}

impl Peer {
    pub fn new(enterprise: Enterprise, nonces: fn() -> [u8; 32]) -> Peer {
        Peer { enterprise, nonces, tls: None, fragments: Fragments::default(), last: None, committed: false, heard: false, inner: Default::default() }
    }

    /// EAPOL-Start: what the station sends once associated.
    pub fn start(&self) -> Vec<u8> {
        eapol(EAPOL_START, &[])
    }

    /// Whether the network has said anything yet.
    pub fn heard(&self) -> bool {
        self.heard
    }

    /// The method set (k218-auth-1).
    pub fn method(&self) -> Method {
        self.enterprise.method
    }

    /// Whether a password went into the tunnel (PEAP's MS-CHAPv2 answer,
    /// TTLS's AVPs): never before the server was checked.
    pub fn password_sent(&self) -> bool {
        self.inner.sent
    }

    /// Why a join that ran out of time failed.
    pub fn unfinished(&self) -> Why {
        if self.heard {
            Why::Unfinished
        } else {
            Why::NoAnswer
        }
    }

    fn respond(&mut self, id: u8, kind: u8, data: &[u8]) -> Step {
        let frame = eapol(EAPOL_PACKET, &packet(RESPONSE, id, Some(kind), data));
        self.last = Some((id, frame.clone()));
        Step::Send(frame)
    }

    /// Whether EAP-Success may be believed now: TLS connected, and the
    /// server's commitment (EAP-TLS) or the inner method done (PEAP,
    /// TTLS).
    fn may_succeed(&self) -> bool {
        let method = self.enterprise.method;
        self.tls.as_ref().is_some_and(|tls| tls.is_connected()) && if method.tunnels() { self.inner.done(method) } else { self.committed }
    }

    /// An EAPOL frame of type EAP-Packet's body, or any EAPOL frame: what
    /// to do. Errors are frames dropped (counted by the station).
    pub fn receive(&mut self, frame: &[u8]) -> Result<Step, Error> {
        let (kind, body) = parse_eapol(frame)?;
        if kind != EAPOL_PACKET {
            return Err(Error::Unexpected);
        }
        let packet = Packet::parse(body)?;
        let method = self.enterprise.method;
        match packet.code {
            REQUEST => {}
            SUCCESS => {
                // Only after TLS and the server's commitment, or the inner
                // method's end, under TLS's keys (RFC 9190 2.5, RFC 9427):
                // before that anyone's.
                if !self.may_succeed() {
                    return Err(Error::Unexpected);
                }
                let tls = self.tls.as_ref().ok_or(Error::Unexpected)?;
                let mut material = key_material(tls.as_ref(), method.eap_type()).map_err(|_| Error::Unexpected)?;
                let mut msk = [0u8; MSK];
                msk.copy_from_slice(&material[..MSK]);
                crypto::ct::wipe(&mut material);
                self.tls = None;
                // Ready for the network's reauthentication (k218-auth-1):
                // a new exchange from its Request/Identity or Start (each
                // forgets this one), the same pinned CA and name; no
                // answer of this one sent again for a new request that
                // happens to have its identifier.
                self.last = None;
                return Ok(Step::Success(Msk(msk)));
            }
            FAILURE => {
                let why = if self.inner.refused || self.inner.sent && !self.inner.verified {
                    Why::Password
                } else if self.tls.is_some() {
                    Why::Refused
                } else {
                    Why::Method
                };
                return Ok(Step::Failed(why, None));
            }
            _ => return Err(Error::Unexpected),
        }
        self.heard = true;
        // The same request again: our answer was lost.
        if let Some((id, answer)) = &self.last {
            if *id == packet.id {
                return Ok(Step::Send(answer.clone()));
            }
        }
        match packet.kind {
            Some(IDENTITY) => {
                // (A new exchange: whatever TLS there was is over.)
                self.forget();
                let identity = self.enterprise.identity.clone();
                Ok(self.respond(packet.id, IDENTITY, &identity))
            }
            Some(NOTIFICATION) => Ok(self.respond(packet.id, NOTIFICATION, &[])),
            Some(kind) if kind == method.eap_type() => self.tls_method(packet.id, kind, packet.data),
            // Any other method - MS-CHAPv2 or MD5 in the clear included: a
            // Nak, asking for the one set.
            _ => Ok(self.respond(packet.id, NAK, &[method.eap_type()])),
        }
    }

    /// Whatever TLS, pieces and inner state there were, forgotten.
    fn forget(&mut self) {
        self.tls = None;
        self.committed = false;
        self.fragments = Fragments::default();
        self.inner = Default::default();
    }

    /// A request of the method's type: EAP-TLS's, PEAP's or TTLS's - the
    /// same framing (their flags' low three bits a version: 0 answered).
    fn tls_method(&mut self, id: u8, kind: u8, data: &[u8]) -> Result<Step, Error> {
        let (flags, length, bytes) = tls_data(data)?;
        if flags & FLAG_START != 0 {
            return self.begin(id, kind);
        }
        if self.tls.is_none() {
            return Err(Error::Unexpected);
        }
        // An empty request while ours goes in pieces: the next piece.
        if bytes.is_empty() && length.is_none() && self.fragments.sending() {
            let piece = self.fragments.next().ok_or(Error::Unexpected)?;
            return Ok(self.respond(id, kind, &piece));
        }
        let Some(message) = self.fragments.came(flags, length, bytes)? else {
            // More to come: acknowledged.
            return Ok(self.respond(id, kind, &[0]));
        };
        let mut tls = self.tls.take().ok_or(Error::Unexpected)?;
        let received = tls.receive(&message);
        let mut out = tls.take_output();
        if let Err(error) = received {
            let why = match error {
                tls::Error::Sent(tls::Alert::UnknownCa) => Why::ServerCa,
                tls::Error::Sent(tls::Alert::BadCertificate) => Why::ServerName,
                // The certificate's signer refused (the keyring locked,
                // or the key not there); any other internal_error is TLS's.
                tls::Error::Sent(tls::Alert::InternalError) if tls.signer_refused() => Why::Certificate,
                tls::Error::Sent(tls::Alert::InternalError) => Why::Internal,
                tls::Error::Sent(alert) => Why::Tls(alert as u8),
                tls::Error::Received(code) => Why::ServerSaid(code),
                tls::Error::NotReady | tls::Error::Closed | tls::Error::Unsupported => Why::Tls(80),
            };
            // Our alert goes to the server; or the server's is
            // acknowledged. Then the network is left.
            let data = if out.is_empty() { alloc::vec![0] } else { [&[0u8][..], &out].concat() };
            let frame = eapol(EAPOL_PACKET, &packet(RESPONSE, id, Some(kind), &data));
            return Ok(Step::Failed(why, Some(frame)));
        }
        if tls.is_connected() {
            let done = if self.enterprise.method.tunnels() { self.tunnel(tls.as_mut()) } else { self.commitment(tls.as_mut()) };
            out.extend_from_slice(&tls.take_output());
            if let Err(why) = done {
                self.committed = false;
                let frame = eapol(EAPOL_PACKET, &packet(RESPONSE, id, Some(kind), &[0]));
                return Ok(Step::Failed(why, Some(frame)));
            }
        }
        self.tls = Some(tls);
        if out.is_empty() {
            // Nothing to say: acknowledged (the server's last message,
            // its commitment; TTLS's MS-CHAP2-Success).
            return Ok(self.respond(id, kind, &[0]));
        }
        self.fragments.send(out);
        let piece = self.fragments.next().ok_or(Error::Unexpected)?;
        Ok(self.respond(id, kind, &piece))
    }

    /// EAP-TLS, connected: the server's commitment (RFC 9190 2.5), one
    /// byte 0x00; anything else is not EAP-TLS 1.3's.
    fn commitment(&mut self, tls: &mut dyn Tls) -> Result<(), Why> {
        let mut commitment = [0u8; 2];
        let n = tls.read(&mut commitment);
        match &commitment[..n] {
            [] => Ok(()),
            [0] => {
                self.committed = true;
                Ok(())
            }
            _ => Err(Why::Tls(10)),
        }
    }

    /// PEAP or TTLS, connected - the server checked: TTLS's AVPs sent
    /// once (the password asked for now, and wiped once used); then
    /// whatever the server said inside, answered.
    fn tunnel(&mut self, tls: &mut dyn Tls) -> Result<(), Why> {
        let method = self.enterprise.method;
        let identity = self.enterprise.identity.clone();
        if matches!(method, Method::TtlsPap | Method::TtlsMschapv2) && !self.inner.sent {
            let password = self.enterprise.credentials.password().filter(|p| (1..=crate::tunnel::PASSWORD_MAX).contains(&p.bytes().len())).ok_or(Why::NoPassword)?;
            let mschapv2 = method == Method::TtlsMschapv2;
            let mut challenge = [0u8; 17];
            if mschapv2 {
                tls.export(crate::tunnel::TTLS_CHALLENGE, &[], &mut challenge).map_err(|_| Why::Internal)?;
            }
            let mut avps = self.inner.ttls_start(mschapv2, &identity, &password, &challenge, (self.nonces)());
            drop(password);
            let written = tls.write(&avps);
            crypto::ct::wipe(&mut avps);
            written.map_err(|_| Why::Internal)?;
        }
        let mut message = Vec::new();
        let mut piece = [0u8; 1024];
        loop {
            let n = tls.read(&mut piece);
            if n == 0 || message.len() + n > MESSAGE_MAX {
                break;
            }
            message.extend_from_slice(&piece[..n]);
        }
        if message.is_empty() {
            return Ok(());
        }
        let nonce = (self.nonces)();
        let credentials = &mut self.enterprise.credentials;
        let inner = match method {
            Method::Peap => self.inner.peap(&message, &identity, &mut || credentials.password(), nonce),
            _ => self.inner.ttls(&message),
        };
        crypto::ct::wipe(&mut message);
        match inner {
            crate::tunnel::Inner::Send(mut bytes) => {
                let written = tls.write(&bytes);
                crypto::ct::wipe(&mut bytes);
                written.map_err(|_| Why::Internal)
            }
            crate::tunnel::Inner::Nothing => Ok(()),
            crate::tunnel::Inner::Failed(why) => Err(why),
        }
    }

    /// The method's start: a TLS client, pinned to the network's CA and
    /// server name, its ClientHello sent. PEAP and TTLS send no client
    /// certificate: the password inside is who the station is.
    fn begin(&mut self, id: u8, kind: u8) -> Result<Step, Error> {
        // A new start: whatever TLS and pieces there were are over, even
        // if no new client can be made (k218-eap-2).
        self.forget();
        let mut random = [0u8; tls::CLIENT_RANDOM];
        for piece in random.chunks_mut(32) {
            piece.copy_from_slice(&(self.nonces)()[..piece.len()]);
        }
        let anchors = tls::Anchors::new(self.enterprise.ca.clone()).map_err(|_| Error::Malformed);
        let tunnels = self.enterprise.method.tunnels();
        let made = anchors.ok().and_then(|anchors| {
            let config = tls::ClientConfig { name: self.enterprise.server_name.clone(), trust: tls::Trust::Anchors(anchors), now: self.enterprise.credentials.now(), random };
            let identity = if tunnels { None } else { self.enterprise.credentials.identity() };
            (self.enterprise.connect)(config, identity)
        });
        crypto::ct::wipe(&mut random);
        let Some(mut tls) = made else {
            let frame = eapol(EAPOL_PACKET, &packet(RESPONSE, id, Some(NAK), &[0]));
            return Ok(Step::Failed(Why::Certificate, Some(frame)));
        };
        self.fragments.send(tls.take_output());
        self.tls = Some(tls);
        let piece = self.fragments.next().ok_or(Error::Unexpected)?;
        Ok(self.respond(id, kind, &piece))
    }
}

/// The authenticator's EAP server (for `sim` and the tests): Identity,
/// then EAP-TLS with TLS 1.3, a client certificate required, the
/// commitment, Success with the MSK - or Failure.
/// The certificates of a file as `wifi enterprise` is given it, DER:
/// one or more DER certificates one after another, or PEM's
/// `-----BEGIN CERTIFICATE-----` blocks (text around them ignored).
/// None if a piece does not read, or there is none, or more than 8.
pub fn certificates(file: &[u8]) -> Option<Vec<Vec<u8>>> {
    const BEGIN: &[u8] = b"-----BEGIN CERTIFICATE-----";
    const END: &[u8] = b"-----END CERTIFICATE-----";
    let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
    let mut out = Vec::new();
    if find(file, BEGIN).is_some() {
        let mut rest = file;
        while let Some(at) = find(rest, BEGIN) {
            rest = &rest[at + BEGIN.len()..];
            let end = find(rest, END)?;
            out.push(base64(&rest[..end])?);
            rest = &rest[end + END.len()..];
        }
    } else {
        let mut rest = file;
        while !rest.is_empty() {
            let length = der_length(rest)?;
            out.push(rest[..length].to_vec());
            rest = &rest[length..];
        }
    }
    (!out.is_empty() && out.len() <= 8).then_some(out)
}

/// The whole length of the DER SEQUENCE `bytes` starts with (header
/// included), if it is all there: a certificate is one.
fn der_length(bytes: &[u8]) -> Option<usize> {
    let (&tag, rest) = bytes.split_first()?;
    let (&first, rest) = rest.split_first()?;
    if tag != 0x30 {
        return None;
    }
    let (length, header) = match first {
        0..=0x7F => (usize::from(first), 2),
        0x81..=0x83 => {
            let n = usize::from(first & 0x7F);
            let digits = rest.get(..n)?;
            (digits.iter().fold(0usize, |a, &d| a << 8 | usize::from(d)), 2 + n)
        }
        _ => return None,
    };
    let total = header + length;
    (total <= bytes.len()).then_some(total)
}

/// Base64 (RFC 4648), white space skipped; None for anything else, or
/// a length that does not end a group.
fn base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut bits, mut count, mut padding) = (0u32, 0u8, 0usize);
    for &c in text {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                padding += 1;
                0
            }
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        if padding > 0 && c != b'=' || padding > 2 {
            return None;
        }
        bits = bits << 6 | u32::from(value);
        count += 1;
        if count == 4 {
            out.extend_from_slice(&[(bits >> 16) as u8, (bits >> 8) as u8, bits as u8][..3 - padding]);
            bits = 0;
            count = 0;
        }
    }
    (count == 0 && !out.is_empty()).then_some(out)
}

#[cfg(any(test, feature = "sim"))]
pub mod server {
    use super::*;
    use alloc::format;
    use crate::tunnel::{Decided, ServerInner, User};

    /// What the server needs: its chain and key, whom it trusts for
    /// clients' certificates, the methods it takes and, for PEAP and TTLS,
    /// its users (k218-auth-1).
    #[derive(Clone)]
    pub struct Config {
        pub chain: Vec<Vec<u8>>,
        pub key: tls::ServerKey,
        pub client_ca: Vec<Vec<u8>>,
        /// Seconds since 1970.
        pub now: i64,
        /// Whether a client certificate is required (it is, for EAP-TLS;
        /// false only to test a network that lets anyone in).
        pub required: bool,
        /// The EAP types it takes, the first proposed: `TLS`, and since
        /// k218-auth-1 `tunnel::PEAP` and `tunnel::TTLS`.
        pub methods: Vec<u8>,
        /// The users PEAP and TTLS check passwords against.
        pub users: Vec<User>,
        /// Its name in MS-CHAPv2's challenge.
        pub name: Vec<u8>,
    }

    /// What the server has for the authenticator.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Step {
        /// An EAPOL frame to send.
        Send(Vec<u8>),
        /// Success: the MSK, and the frame (EAP-Success) to send.
        Success(Msk, Vec<u8>),
        /// Failure, and the frame (EAP-Failure) to send.
        Failure(Vec<u8>),
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum State {
        Identity,
        Tls,
        /// The commitment sent: the client's acknowledgement awaited.
        Committed,
        /// PEAP or TTLS: the tunnel up, the inner method running.
        Tunnel,
        /// TLS failed here: the alert sent, the acknowledgement awaited.
        Failing,
        Done,
    }

    pub struct Server {
        config: Config,
        random: fn() -> [u8; 32],
        id: u8,
        state: State,
        /// The method under way (its EAP type).
        method: u8,
        tls: Option<tls::Connection<crypto::Ours>>,
        fragments: Fragments,
        inner: Option<ServerInner>,
        /// The last request sent.
        last: Vec<u8>,
        /// The identity the client gave, and its certificate's leaf once
        /// it checked.
        pub identity: Vec<u8>,
        pub client_certificate: Option<Vec<u8>>,
        /// What it saw, a line each (k218-auth-1): the method, TLS refused
        /// by the peer or by it, the tunnel up, inner identities and
        /// passwords checked or not - never a password.
        pub log: Vec<String>,
    }

    impl Server {
        pub fn new(config: Config, random: fn() -> [u8; 32]) -> Server {
            let method = config.methods.first().copied().unwrap_or(TLS);
            Server { config, random, id: 0, state: State::Identity, method, tls: None, fragments: Fragments::default(), inner: None, last: Vec::new(), identity: Vec::new(), client_certificate: None, log: Vec::new() }
        }

        fn say(&mut self, text: String) {
            if self.log.len() < 32 {
                self.log.push(text);
            }
        }

        fn request(&mut self, kind: u8, data: &[u8]) -> Step {
            self.id = self.id.wrapping_add(1);
            self.last = eapol(EAPOL_PACKET, &packet(REQUEST, self.id, Some(kind), data));
            Step::Send(self.last.clone())
        }

        fn failure(&mut self) -> Step {
            self.state = State::Done;
            self.tls = None;
            self.inner = None;
            Step::Failure(eapol(EAPOL_PACKET, &packet(FAILURE, self.id, None, &[])))
        }

        fn success(&mut self) -> Result<Step, Error> {
            let tls = self.tls.as_ref().ok_or(Error::Unexpected)?;
            let mut material = key_material(tls, self.method).map_err(|_| Error::Unexpected)?;
            let mut msk = [0u8; MSK];
            msk.copy_from_slice(&material[..MSK]);
            crypto::ct::wipe(&mut material);
            self.client_certificate = tls.client_certificate().first().cloned();
            self.state = State::Done;
            self.tls = None;
            self.inner = None;
            Ok(Step::Success(Msk(msk), eapol(EAPOL_PACKET, &packet(SUCCESS, self.id, None, &[]))))
        }

        /// Request/Identity: the first message, on EAPOL-Start or the
        /// association.
        pub fn start(&mut self) -> Step {
            self.state = State::Identity;
            self.tls = None;
            self.inner = None;
            self.fragments = Fragments::default();
            self.method = self.config.methods.first().copied().unwrap_or(TLS);
            self.request(IDENTITY, &[])
        }

        /// The method's start: TLS's server made (asking for a client
        /// certificate with EAP-TLS alone), Start sent.
        fn begin(&mut self, method: u8) -> Result<Step, Error> {
            self.method = method;
            let mut random = [0u8; tls::SERVER_RANDOM];
            for piece in random.chunks_mut(32) {
                piece.copy_from_slice(&(self.random)()[..piece.len()]);
            }
            let config = tls::ServerConfig { chain: self.config.chain.clone(), key: self.config.key.clone(), random };
            let made = if method == TLS {
                let check = tls::ClientCheck { anchors: tls::Anchors::new(self.config.client_ca.clone()).map_err(|_| Error::Malformed)?, now: self.config.now, required: self.config.required };
                tls::Connection::server_asking_client(config, check)
            } else {
                tls::Connection::server(config)
            };
            self.tls = Some(made.ok_or(Error::Malformed)?);
            self.state = State::Tls;
            self.say(format!("{} started for {}", method_name(method), crate::station::printable(&self.identity)));
            Ok(self.request(method, &[FLAG_START]))
        }

        /// An EAPOL frame from the station.
        pub fn receive(&mut self, frame: &[u8]) -> Result<Step, Error> {
            let (kind, body) = parse_eapol(frame)?;
            if kind == EAPOL_START {
                // Its Request/Identity already sent (at the association):
                // the same again, not a new exchange.
                if self.state == State::Identity && self.id != 0 {
                    return Ok(Step::Send(self.last.clone()));
                }
                return Ok(self.start());
            }
            if kind != EAPOL_PACKET {
                return Err(Error::Unexpected);
            }
            let packet = Packet::parse(body)?;
            if packet.code != RESPONSE || packet.id != self.id {
                return Err(Error::Unexpected);
            }
            match (self.state, packet.kind) {
                (State::Identity, Some(IDENTITY)) => {
                    self.identity = packet.data.to_vec();
                    let method = self.method;
                    self.begin(method)
                }
                // The client wants another method: one this server takes,
                // before TLS began; else it does not do ours.
                (State::Tls, Some(NAK)) if self.fragments.sending() || self.tls.as_ref().is_some_and(|tls| tls.is_connected()) => Ok(self.failure()),
                (State::Identity | State::Tls, Some(NAK)) => match packet.data.iter().copied().find(|wanted| self.config.methods.contains(wanted) && *wanted != self.method) {
                    Some(wanted) => self.begin(wanted),
                    None => {
                        self.say(String::from("the peer refused every method offered (Nak)"));
                        Ok(self.failure())
                    }
                },
                (State::Tls | State::Committed | State::Tunnel | State::Failing, Some(kind)) if kind == self.method => self.tls_method(packet.data),
                _ => Err(Error::Unexpected),
            }
        }

        fn send_tls(&mut self, out: Vec<u8>) -> Result<Step, Error> {
            if out.is_empty() {
                return Err(Error::Unexpected);
            }
            self.fragments.send(out);
            let piece = self.fragments.next().ok_or(Error::Unexpected)?;
            let method = self.method;
            Ok(self.request(method, &piece))
        }

        fn tls_method(&mut self, data: &[u8]) -> Result<Step, Error> {
            let (flags, length, bytes) = tls_data(data)?;
            let ack = bytes.is_empty() && length.is_none() && flags & FLAG_MORE == 0;
            if ack {
                match self.state {
                    _ if self.fragments.sending() => {
                        let piece = self.fragments.next().ok_or(Error::Unexpected)?;
                        let method = self.method;
                        return Ok(self.request(method, &piece));
                    }
                    State::Committed => return self.success(),
                    // TTLS: the empty answer to MS-CHAP2-Success.
                    State::Tunnel if self.method == crate::tunnel::TTLS => return self.inner_said(&[]),
                    State::Failing => return Ok(self.failure()),
                    _ => {}
                }
            }
            let Some(message) = self.fragments.came(flags, length, bytes)? else {
                let method = self.method;
                return Ok(self.request(method, &[0]));
            };
            let tls = self.tls.as_mut().ok_or(Error::Unexpected)?;
            let received = tls.receive(&message);
            if let Err(error) = received {
                let out = tls.take_output();
                self.say(match error {
                    tls::Error::Received(alert) => format!("TLS refused by the peer (alert {alert}): nothing more came"),
                    other => format!("TLS refused here ({other:?})"),
                });
                // The client's alert: done. Ours: sent, then Failure.
                if out.is_empty() {
                    return Ok(self.failure());
                }
                self.state = State::Failing;
                return self.send_tls(out);
            }
            if tls.is_connected() && self.state == State::Tls {
                if self.method == TLS {
                    // RFC 9190's commitment: no more handshake messages.
                    tls.write(&[0]).map_err(|_| Error::Unexpected)?;
                    self.state = State::Committed;
                } else {
                    self.state = State::Tunnel;
                    let challenge = (self.random)();
                    let mut inner = ServerInner::new(self.config.users.clone(), challenge[..16].try_into().map_err(|_| Error::Length)?);
                    if self.method == crate::tunnel::PEAP {
                        let first = inner.peap_start();
                        tls.write(&first).map_err(|_| Error::Unexpected)?;
                    }
                    self.inner = Some(inner);
                    self.say(format!("{}: the tunnel is up", method_name(self.method)));
                }
            }
            if self.state == State::Tunnel {
                let mut inner = Vec::new();
                let mut piece = [0u8; 1024];
                loop {
                    let n = self.tls.as_mut().map_or(0, |tls| tls.read(&mut piece));
                    if n == 0 || inner.len() + n > MESSAGE_MAX {
                        break;
                    }
                    inner.extend_from_slice(&piece[..n]);
                }
                if !inner.is_empty() {
                    let said = self.inner_said(&inner);
                    crypto::ct::wipe(&mut inner);
                    return said;
                }
            }
            let out = self.tls.as_mut().map(|tls| tls.take_output()).unwrap_or_default();
            self.send_tls(out)
        }

        /// What the peer said inside the tunnel: the inner side's answer
        /// sent in it, or Success, or Failure.
        fn inner_said(&mut self, message: &[u8]) -> Result<Step, Error> {
            let next = self.id.wrapping_add(1);
            let mut challenge = [0u8; 17];
            if self.method == crate::tunnel::TTLS {
                self.tls.as_ref().ok_or(Error::Unexpected)?.export(crate::tunnel::TTLS_CHALLENGE, &[], &mut challenge).map_err(|_| Error::Unexpected)?;
            }
            let name = self.config.name.clone();
            let inner = self.inner.as_mut().ok_or(Error::Unexpected)?;
            let decided = if self.method == crate::tunnel::PEAP { inner.peap(message, next, &name) } else { inner.ttls(message, &challenge) };
            let seen = core::mem::take(&mut inner.seen);
            for line in seen {
                self.say(line);
            }
            match decided {
                Decided::Send(bytes) => {
                    let tls = self.tls.as_mut().ok_or(Error::Unexpected)?;
                    tls.write(&bytes).map_err(|_| Error::Unexpected)?;
                    let out = tls.take_output();
                    self.send_tls(out)
                }
                Decided::Accept => self.success(),
                Decided::Reject => Ok(self.failure()),
            }
        }
    }

    fn method_name(method: u8) -> &'static str {
        match method {
            crate::tunnel::PEAP => "PEAP",
            crate::tunnel::TTLS => "TTLS",
            _ => "EAP-TLS",
        }
    }
}
