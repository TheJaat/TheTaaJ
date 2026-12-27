//! PEAP and EAP-TTLS's inner protocols (k218-auth-1): what goes through
//! the TLS tunnel once the server's certificate has been checked against
//! the network's pinned CA and name - never before, never outside it.
//!
//! - **PEAP version 0** (MS-PEAP): inner EAP packets without their 4-byte
//!   header, except Extensions (type 33), which keep it. The server asks
//!   Identity, then EAP-MSCHAPv2 (type 26: Challenge, the peer's
//!   Response, the server's Success carrying its "S=" proof - checked -
//!   or Failure), then sends the Result TLV (33, TLV 3); the peer
//!   echoes Success only when it says Success and the proof checked.
//! - **EAP-TTLS version 0** (RFC 5281): Diameter AVPs. PAP: User-Name and
//!   User-Password (padded with zeros to a multiple of 16, so its length
//!   is not shown). MS-CHAPv2: User-Name, MS-CHAP-Challenge and
//!   MS-CHAP2-Response, the challenge and its ident taken from TLS's
//!   exporter ("ttls challenge", 17 bytes - RFC 9427 2.4) so that both
//!   ends have it without sending it; the server's MS-CHAP2-Success
//!   carries its proof, checked.
//!
//! MS-CHAPv2's crypto is `crypto::legacy` (MD4 and DES, broken, kept for
//! this alone). The password is had once, turned into its NT hash and
//! wiped; the NT hash is wiped once the answer is made, its hash kept only
//! until the server's proof is checked.
//!
//! The server's halves (`ServerInner`) are for the simulated network's
//! RADIUS-like server (`sim::Radius`) and the tests.

use crate::eap::{packet, Password, Why, REQUEST, RESPONSE};
use crate::Error;
use alloc::vec::Vec;
use crypto::ct;
use crypto::legacy::mschapv2;

/// The EAP types (RFC 3748's registry).
pub const TTLS: u8 = 21;
pub const PEAP: u8 = 25;
pub const MSCHAPV2: u8 = 26;
pub const EXTENSIONS: u8 = 33;
/// PEAP's Result TLV (MS-PEAP 2.2.8.1): its type, with the Mandatory bit,
/// and its two values.
pub const RESULT_TLV: u16 = 3;
pub const TLV_MANDATORY: u16 = 0x8000;
pub const RESULT_SUCCESS: u16 = 1;
pub const RESULT_FAILURE: u16 = 2;
/// EAP-MSCHAPv2's opcodes (draft-kamath-pppext-eap-mschapv2).
pub const CHALLENGE: u8 = 1;
pub const ANSWER: u8 = 2;
pub const SUCCESS: u8 = 3;
pub const FAILURE: u8 = 4;
/// TTLS's AVPs (RFC 5281, RFC 2865, RFC 2548): their codes, Microsoft's
/// vendor number, and the flags.
pub const USER_NAME: u32 = 1;
pub const USER_PASSWORD: u32 = 2;
pub const MICROSOFT: u32 = 311;
pub const MS_CHAP_CHALLENGE: u32 = 11;
pub const MS_CHAP2_RESPONSE: u32 = 25;
pub const MS_CHAP2_SUCCESS: u32 = 26;
pub const AVP_VENDOR: u8 = 0x80;
pub const AVP_MANDATORY: u8 = 0x40;
/// The exporter labels (RFC 9427 2.1, 2.4).
pub const KEY_MATERIAL: &[u8] = b"EXPORTER_EAP_TLS_Key_Material";
pub const TTLS_CHALLENGE: &[u8] = b"ttls challenge";
/// The longest password taken (MS-CHAPv2's limit is 256 characters).
pub const PASSWORD_MAX: usize = 256;

/// An AVP: its code, its vendor if it has one (the V flag), its data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Avp<'a> {
    pub code: u32,
    pub vendor: Option<u32>,
    pub mandatory: bool,
    pub data: &'a [u8],
}

/// An AVP, written: padded to 4 bytes, the M flag set.
pub fn avp(code: u32, vendor: Option<u32>, data: &[u8]) -> Vec<u8> {
    let length = 8 + if vendor.is_some() { 4 } else { 0 } + data.len();
    let mut out = Vec::with_capacity(length + 3);
    out.extend_from_slice(&code.to_be_bytes());
    out.push(AVP_MANDATORY | if vendor.is_some() { AVP_VENDOR } else { 0 });
    out.extend_from_slice(&(length as u32).to_be_bytes()[1..]);
    if let Some(vendor) = vendor {
        out.extend_from_slice(&vendor.to_be_bytes());
    }
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

/// The AVPs of `bytes`, each whole; Malformed for anything cut short or
/// a length below its header's.
pub fn avps(bytes: &[u8]) -> Result<Vec<Avp<'_>>, Error> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let header = bytes.get(at..at + 8).ok_or(Error::Malformed)?;
        let code = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let flags = header[4];
        let length = u32::from_be_bytes([0, header[5], header[6], header[7]]) as usize;
        let vendor = flags & AVP_VENDOR != 0;
        let head = if vendor { 12 } else { 8 };
        if length < head || out.len() >= 32 {
            return Err(Error::Malformed);
        }
        let whole = bytes.get(at..at + length).ok_or(Error::Malformed)?;
        let vendor = vendor.then(|| u32::from_be_bytes([whole[8], whole[9], whole[10], whole[11]]));
        out.push(Avp { code, vendor, mandatory: flags & AVP_MANDATORY != 0, data: &whole[head..] });
        at += (length + 3) & !3;
    }
    Ok(out)
}

/// A user name as MS-CHAPv2's ChallengeHash takes it: any "DOMAIN\"
/// before it left out (RFC 2759 8.2).
pub fn without_domain(user: &[u8]) -> &[u8] {
    match user.iter().rposition(|&b| b == b'\\') {
        Some(at) => &user[at + 1..],
        None => user,
    }
}

/// PEAP's Extensions packet with a Result TLV: whole, header and all.
pub fn result_packet(code: u8, id: u8, result: u16) -> Vec<u8> {
    let mut tlv = Vec::with_capacity(6);
    tlv.extend_from_slice(&(TLV_MANDATORY | RESULT_TLV).to_be_bytes());
    tlv.extend_from_slice(&2u16.to_be_bytes());
    tlv.extend_from_slice(&result.to_be_bytes());
    packet(code, id, Some(EXTENSIONS), &tlv)
}

/// The Result TLV's value in an Extensions packet's data; None if there
/// is none, or a mandatory TLV this peer does not know (crypto binding:
/// not done) - answered as a failure.
pub fn result_of(data: &[u8]) -> Option<u16> {
    let mut at = 0;
    let mut result = None;
    while at < data.len() {
        let kind = u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]);
        let length = usize::from(u16::from_be_bytes([*data.get(at + 2)?, *data.get(at + 3)?]));
        let value = data.get(at + 4..at + 4 + length)?;
        match kind & !TLV_MANDATORY {
            RESULT_TLV if length == 2 => result = Some(u16::from_be_bytes([value[0], value[1]])),
            _ if kind & TLV_MANDATORY != 0 => return None,
            _ => {}
        }
        at += 4 + length;
    }
    result
}

/// What MS-CHAPv2's answer leaves to check: the NT hash's hash and what
/// the server's proof is made of. Wiped when dropped.
struct Proof {
    hash_hash: [u8; 16],
    nt_response: [u8; 24],
    peer: [u8; 16],
    authenticator: [u8; 16],
    user: Vec<u8>,
    /// TTLS's ident; PEAP's MS-CHAPv2-ID.
    ident: u8,
}

impl Drop for Proof {
    fn drop(&mut self) {
        ct::wipe(&mut self.hash_hash);
    }
}

impl Proof {
    /// The answer to `authenticator`'s challenge for `user`, from the
    /// password (wiped by its owner): the NT response, and what is kept.
    fn make(password: &Password, user: &[u8], authenticator: [u8; 16], peer: [u8; 16], ident: u8) -> Proof {
        let mut hash = mschapv2::nt_password_hash(password.bytes());
        let user = without_domain(user).to_vec();
        let nt_response = mschapv2::nt_response(&authenticator, &peer, &user, &hash);
        let hash_hash = mschapv2::hash_nt_password_hash(&hash);
        ct::wipe(&mut hash);
        Proof { hash_hash, nt_response, peer, authenticator, user, ident }
    }

    /// Whether `text` ("S=..." and perhaps " M=...") is the server's proof.
    fn checks(&self, text: &[u8]) -> bool {
        let expected = mschapv2::authenticator_response(&self.hash_hash, &self.nt_response, &self.peer, &self.authenticator, &self.user);
        mschapv2::check_authenticator_text(text, &expected)
    }
}

/// What the peer's inner side has to say.
#[derive(Debug, PartialEq, Eq)]
pub enum Inner {
    /// Bytes for the tunnel.
    Send(Vec<u8>),
    /// Nothing to send (an empty EAP response acknowledges).
    Nothing,
    /// The join ends so.
    Failed(Why),
}

/// The peer's side of the tunnel: PEAP's or TTLS's.
#[derive(Default)]
pub struct PeerInner {
    proof: Option<Proof>,
    /// The server's MS-CHAPv2 proof checked (it knows the password).
    pub verified: bool,
    /// PEAP's Result TLV said Success, and Success was echoed.
    pub result: bool,
    /// The server said MS-CHAPv2 failed (a wrong password).
    pub refused: bool,
    /// The credentials went into the tunnel (TTLS's AVPs, PEAP's answer).
    pub sent: bool,
}

impl PeerInner {
    /// A PEAP inner message, decrypted: the answer for the tunnel.
    /// `password` is asked for only at MS-CHAPv2's challenge, once.
    pub fn peap(&mut self, message: &[u8], identity: &[u8], password: &mut dyn FnMut() -> Option<Password>, nonce: [u8; 32]) -> Inner {
        // Extensions keep their header (MS-PEAP 3.1.5.6).
        if message.len() >= 5 && message[0] == REQUEST && message[4] == EXTENSIONS {
            let Ok(request) = crate::eap::Packet::parse(message) else { return Inner::Failed(Why::Method) };
            let said = result_of(request.data);
            let good = said == Some(RESULT_SUCCESS) && self.verified;
            self.result = good;
            return Inner::Send(result_packet(RESPONSE, request.id, if good { RESULT_SUCCESS } else { RESULT_FAILURE }));
        }
        let Some((&kind, data)) = message.split_first() else { return Inner::Nothing };
        match kind {
            crate::eap::IDENTITY => Inner::Send([&[crate::eap::IDENTITY][..], identity].concat()),
            MSCHAPV2 => self.peap_mschapv2(data, identity, password, nonce),
            // Anything else inside: a Nak naming MS-CHAPv2.
            _ => Inner::Send(alloc::vec![crate::eap::NAK, MSCHAPV2]),
        }
    }

    fn peap_mschapv2(&mut self, data: &[u8], identity: &[u8], password: &mut dyn FnMut() -> Option<Password>, nonce: [u8; 32]) -> Inner {
        let (Some(&opcode), Some(&ms_id)) = (data.first(), data.get(1)) else { return Inner::Nothing };
        match opcode {
            CHALLENGE => {
                // OpCode, MS-CHAPv2-ID, MS-Length, Value-Size (16), the
                // challenge, the server's name.
                let (Some(16), Some(challenge)) = (data.get(4).copied(), data.get(5..21)) else { return Inner::Failed(Why::Method) };
                if self.proof.is_some() || self.sent {
                    // One answer a join: a second challenge is not taken.
                    return Inner::Failed(Why::Method);
                }
                let Some(password) = password() else { return Inner::Failed(Why::NoPassword) };
                let mut authenticator = [0u8; 16];
                authenticator.copy_from_slice(challenge);
                let mut peer = [0u8; 16];
                peer.copy_from_slice(&nonce[..16]);
                let proof = Proof::make(&password, identity, authenticator, peer, ms_id);
                drop(password);
                let mut answer = alloc::vec![MSCHAPV2, ANSWER, ms_id];
                let ms_length = (54 + identity.len()) as u16;
                answer.extend_from_slice(&ms_length.to_be_bytes());
                answer.push(49);
                answer.extend_from_slice(&peer);
                answer.extend_from_slice(&[0; 8]);
                answer.extend_from_slice(&proof.nt_response);
                answer.push(0);
                answer.extend_from_slice(identity);
                self.proof = Some(proof);
                self.sent = true;
                Inner::Send(answer)
            }
            SUCCESS => {
                let text = data.get(4..).unwrap_or(&[]);
                match self.proof.take() {
                    Some(proof) if proof.checks(text) && proof.ident == ms_id => {
                        self.verified = true;
                        Inner::Send(alloc::vec![MSCHAPV2, SUCCESS])
                    }
                    // The server does not know the password: not the
                    // network's (or its RADIUS server is someone else's).
                    _ => Inner::Failed(Why::ServerProof),
                }
            }
            FAILURE => {
                self.proof = None;
                self.refused = true;
                Inner::Send(alloc::vec![MSCHAPV2, FAILURE])
            }
            _ => Inner::Nothing,
        }
    }

    /// TTLS's AVPs, sent with the client's Finished: PAP's or MS-CHAPv2's.
    /// `challenge` is the exporter's 17 bytes (MS-CHAPv2 alone).
    pub fn ttls_start(&mut self, mschapv2: bool, identity: &[u8], password: &Password, challenge: &[u8; 17], nonce: [u8; 32]) -> Vec<u8> {
        let mut out = avp(USER_NAME, None, identity);
        if mschapv2 {
            let mut authenticator = [0u8; 16];
            authenticator.copy_from_slice(&challenge[..16]);
            let mut peer = [0u8; 16];
            peer.copy_from_slice(&nonce[..16]);
            let proof = Proof::make(password, identity, authenticator, peer, challenge[16]);
            let mut response = Vec::with_capacity(50);
            response.push(challenge[16]);
            response.push(0);
            response.extend_from_slice(&peer);
            response.extend_from_slice(&[0; 8]);
            response.extend_from_slice(&proof.nt_response);
            out.extend_from_slice(&avp(MS_CHAP_CHALLENGE, Some(MICROSOFT), &authenticator));
            out.extend_from_slice(&avp(MS_CHAP2_RESPONSE, Some(MICROSOFT), &response));
            self.proof = Some(proof);
        } else {
            // (Each buffer that holds the password made at its full size
            // and wiped: none is grown, leaving a copy behind - the
            // review's finding.)
            let length = password.bytes().len().div_ceil(16).max(1) * 16;
            let mut padded = Vec::with_capacity(length);
            padded.extend_from_slice(password.bytes());
            padded.resize(length, 0);
            let mut attribute = avp(USER_PASSWORD, None, &padded);
            ct::wipe(&mut padded);
            out.reserve_exact(attribute.len());
            out.extend_from_slice(&attribute);
            ct::wipe(&mut attribute);
        }
        self.sent = true;
        out
    }

    /// The server's AVPs inside TTLS: MS-CHAP2-Success checked.
    pub fn ttls(&mut self, message: &[u8]) -> Inner {
        let Ok(found) = avps(message) else { return Inner::Failed(Why::Method) };
        // An AVP not known here with its M flag set ends the exchange
        // (RFC 5281 10.1): what it asks cannot be done.
        if found.iter().any(|avp| avp.mandatory && !(avp.code == MS_CHAP2_SUCCESS && avp.vendor == Some(MICROSOFT))) {
            return Inner::Failed(Why::Method);
        }
        for avp in found {
            if avp.code == MS_CHAP2_SUCCESS && avp.vendor == Some(MICROSOFT) {
                let good = match self.proof.take() {
                    Some(proof) => avp.data.first() == Some(&proof.ident) && proof.checks(&avp.data[1..]),
                    None => false,
                };
                if !good {
                    return Inner::Failed(Why::ServerProof);
                }
                self.verified = true;
            }
        }
        Inner::Nothing
    }

    /// Whether the clear EAP-Success may be believed now: the inner method
    /// done (and, for MS-CHAPv2, the server's proof checked).
    pub fn done(&self, method: crate::eap::Method) -> bool {
        match method {
            crate::eap::Method::Peap => self.verified && self.result,
            crate::eap::Method::TtlsMschapv2 => self.verified,
            crate::eap::Method::TtlsPap => self.sent,
            crate::eap::Method::Tls => false,
        }
    }
}

/// A user the RADIUS-like server knows: an identity and its password.
#[derive(Clone)]
pub struct User {
    pub identity: Vec<u8>,
    pub password: Vec<u8>,
}

impl Drop for User {
    fn drop(&mut self) {
        ct::wipe(&mut self.password);
    }
}

/// What the server's inner side decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Decided {
    /// Bytes for the tunnel.
    Send(Vec<u8>),
    /// The user is in: EAP-Success.
    Accept,
    /// Not: EAP-Failure.
    Reject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Identity,
    Challenged,
    /// PEAP: MS-CHAPv2's Success sent, its acknowledgement awaited; or
    /// its Failure.
    Succeeded,
    Failed,
    /// PEAP: the Result TLV sent.
    Result(bool),
    /// TTLS: MS-CHAP2-Success sent, the empty answer awaited.
    Proved,
}

/// The server's side of the tunnel (the simulated network's).
pub struct ServerInner {
    users: Vec<User>,
    stage: Stage,
    identity: Vec<u8>,
    challenge: [u8; 16],
    ms_id: u8,
    /// What it saw, for its log: an identity, a password that checked or not.
    pub seen: Vec<alloc::string::String>,
}

impl ServerInner {
    pub fn new(users: Vec<User>, challenge: [u8; 16]) -> ServerInner {
        ServerInner { users, stage: Stage::Identity, identity: Vec::new(), challenge, ms_id: 0, seen: Vec::new() }
    }

    fn password(&self) -> Option<&[u8]> {
        self.users.iter().find(|user| user.identity == self.identity).map(|user| user.password.as_slice())
    }

    fn say(&mut self, text: alloc::string::String) {
        if self.seen.len() < 16 {
            self.seen.push(text);
        }
    }

    /// PEAP's first inner message, once the tunnel is up: Identity asked.
    pub fn peap_start(&mut self) -> Vec<u8> {
        alloc::vec![crate::eap::IDENTITY]
    }

    /// A PEAP inner message from the peer; `id` is the next Extensions
    /// packet's identifier.
    pub fn peap(&mut self, message: &[u8], id: u8, server_name: &[u8]) -> Decided {
        if message.len() >= 5 && message[0] == RESPONSE && message[4] == EXTENSIONS {
            let echoed = crate::eap::Packet::parse(message).ok().and_then(|p| result_of(p.data));
            return match (self.stage, echoed) {
                (Stage::Result(true), Some(RESULT_SUCCESS)) => Decided::Accept,
                _ => Decided::Reject,
            };
        }
        let Some((&kind, data)) = message.split_first() else { return Decided::Reject };
        match (self.stage, kind) {
            (Stage::Identity, crate::eap::IDENTITY) => {
                self.identity = data.to_vec();
                self.say(alloc::format!("inner identity {}", crate::station::printable(data)));
                self.stage = Stage::Challenged;
                self.ms_id = self.ms_id.wrapping_add(1);
                let mut out = alloc::vec![MSCHAPV2, CHALLENGE, self.ms_id];
                out.extend_from_slice(&((21 + server_name.len()) as u16).to_be_bytes());
                out.push(16);
                out.extend_from_slice(&self.challenge);
                out.extend_from_slice(server_name);
                Decided::Send(out)
            }
            (Stage::Challenged, MSCHAPV2) if data.first() == Some(&ANSWER) && data.len() >= 54 && data[1] == self.ms_id && data[4] == 49 => {
                let mut peer = [0u8; 16];
                peer.copy_from_slice(&data[5..21]);
                let mut nt_response = [0u8; 24];
                nt_response.copy_from_slice(&data[29..53]);
                match self.check(&peer, &nt_response) {
                    Some(proof) => {
                        self.say(alloc::format!("MS-CHAPv2 answer checked for {}", crate::station::printable(&self.identity)));
                        self.stage = Stage::Succeeded;
                        let mut out = alloc::vec![MSCHAPV2, SUCCESS, self.ms_id];
                        let text = [&mschapv2::authenticator_text(&proof)[..], b" M=welcome"].concat();
                        out.extend_from_slice(&((4 + text.len()) as u16).to_be_bytes());
                        out.extend_from_slice(&text);
                        Decided::Send(out)
                    }
                    None => {
                        self.say(alloc::format!("MS-CHAPv2 answer wrong for {}", crate::station::printable(&self.identity)));
                        self.stage = Stage::Failed;
                        let text = b"E=691 R=0 C=00000000000000000000000000000000 V=3 M=wrong password";
                        let mut out = alloc::vec![MSCHAPV2, FAILURE, self.ms_id];
                        out.extend_from_slice(&((4 + text.len()) as u16).to_be_bytes());
                        out.extend_from_slice(text);
                        Decided::Send(out)
                    }
                }
            }
            (Stage::Succeeded, MSCHAPV2) if data == [SUCCESS] => {
                self.stage = Stage::Result(true);
                Decided::Send(result_packet(REQUEST, id, RESULT_SUCCESS))
            }
            (Stage::Failed, MSCHAPV2) if data == [FAILURE] => {
                self.stage = Stage::Result(false);
                Decided::Send(result_packet(REQUEST, id, RESULT_FAILURE))
            }
            _ => Decided::Reject,
        }
    }

    /// The NT response checked against the user's password: the proof's
    /// 20 bytes if it is right.
    fn check(&self, peer: &[u8; 16], nt_response: &[u8; 24]) -> Option<[u8; 20]> {
        let password = Password::new(self.password()?.to_vec());
        let mut hash = mschapv2::nt_password_hash(password.bytes());
        let user = without_domain(&self.identity);
        let expected = mschapv2::nt_response(&self.challenge, peer, user, &hash);
        let hash_hash = mschapv2::hash_nt_password_hash(&hash);
        ct::wipe(&mut hash);
        ct::equal(&expected, nt_response).then(|| mschapv2::authenticator_response(&hash_hash, nt_response, peer, &self.challenge, user))
    }

    /// TTLS's AVPs from the peer; `challenge` the exporter's 17 bytes.
    pub fn ttls(&mut self, message: &[u8], challenge: &[u8; 17]) -> Decided {
        if self.stage == Stage::Proved {
            // The empty answer to MS-CHAP2-Success.
            return if message.is_empty() { Decided::Accept } else { Decided::Reject };
        }
        let Ok(found) = avps(message) else { return Decided::Reject };
        let field = |code: u32, vendor: Option<u32>| found.iter().find(|avp| avp.code == code && avp.vendor == vendor).map(|avp| avp.data);
        let Some(name) = field(USER_NAME, None) else { return Decided::Reject };
        self.identity = name.to_vec();
        self.say(alloc::format!("inner identity {}", crate::station::printable(name)));
        if let Some(given) = field(USER_PASSWORD, None) {
            let mut given = given.to_vec();
            while given.last() == Some(&0) {
                given.pop();
            }
            let good = self.password().is_some_and(|password| ct::equal(password, &given));
            ct::wipe(&mut given);
            self.say(alloc::format!("PAP password {} for {}", if good { "checked" } else { "wrong" }, crate::station::printable(&self.identity)));
            return if good { Decided::Accept } else { Decided::Reject };
        }
        let (Some(sent_challenge), Some(response)) = (field(MS_CHAP_CHALLENGE, Some(MICROSOFT)), field(MS_CHAP2_RESPONSE, Some(MICROSOFT))) else { return Decided::Reject };
        // The challenge must be the exporter's: a peer cannot choose it.
        if sent_challenge != &challenge[..16] || response.len() != 50 || response[0] != challenge[16] {
            self.say(alloc::string::String::from("MS-CHAPv2 challenge not the exporter's"));
            return Decided::Reject;
        }
        self.challenge.copy_from_slice(&challenge[..16]);
        let mut peer = [0u8; 16];
        peer.copy_from_slice(&response[2..18]);
        let mut nt_response = [0u8; 24];
        nt_response.copy_from_slice(&response[26..50]);
        match self.check(&peer, &nt_response) {
            Some(proof) => {
                self.say(alloc::format!("MS-CHAPv2 answer checked for {}", crate::station::printable(&self.identity)));
                self.stage = Stage::Proved;
                let data = [&[challenge[16]][..], &mschapv2::authenticator_text(&proof)].concat();
                Decided::Send(avp(MS_CHAP2_SUCCESS, Some(MICROSOFT), &data))
            }
            None => {
                self.say(alloc::format!("MS-CHAPv2 answer wrong for {}", crate::station::printable(&self.identity)));
                Decided::Reject
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avps_are_written_and_read_back() {
        let one = avp(USER_NAME, None, b"ann");
        assert_eq!(one, [0, 0, 0, 1, 0x40, 0, 0, 11, b'a', b'n', b'n', 0]);
        let two = avp(MS_CHAP_CHALLENGE, Some(MICROSOFT), &[7; 16]);
        assert_eq!(two.len(), 28);
        let both = [one, two].concat();
        let read = avps(&both).unwrap();
        assert_eq!(read, [Avp { code: 1, vendor: None, mandatory: true, data: b"ann" }, Avp { code: 11, vendor: Some(311), mandatory: true, data: &[7; 16] }]);
        // Cut short, or a length below the header.
        assert_eq!(avps(&both[..both.len() - 1]), Err(Error::Malformed));
        assert_eq!(avps(&[0, 0, 0, 1, 0x40, 0, 0, 7]), Err(Error::Malformed));
        assert_eq!(avps(&[0, 0, 0, 1, 0xc0, 0, 0, 11, 0, 0, 0]), Err(Error::Malformed));
        assert_eq!(avps(&[]), Ok(Vec::new()));
    }

    #[test]
    fn result_tlvs_and_domains() {
        let request = result_packet(REQUEST, 9, RESULT_SUCCESS);
        assert_eq!(request, [1, 9, 0, 11, 33, 0x80, 3, 0, 2, 0, 1]);
        assert_eq!(result_of(&request[5..]), Some(RESULT_SUCCESS));
        assert_eq!(result_of(&result_packet(REQUEST, 9, RESULT_FAILURE)[5..]), Some(RESULT_FAILURE));
        // A mandatory TLV not known (crypto binding, 12): no result.
        assert_eq!(result_of(&[0x80, 12, 0, 1, 0, 0x80, 3, 0, 2, 0, 1]), None);
        // An optional one passed over.
        assert_eq!(result_of(&[0, 12, 0, 1, 0, 0x80, 3, 0, 2, 0, 1]), Some(RESULT_SUCCESS));
        assert_eq!(result_of(&[0x80, 3, 0, 2, 0]), None);
        assert_eq!(without_domain(b"TAAJ\\ann"), b"ann");
        assert_eq!(without_domain(b"ann@taaj.test"), b"ann@taaj.test");
    }

    fn talk_peap(password: &[u8], known: &[u8]) -> (PeerInner, ServerInner, Vec<Vec<u8>>, bool) {
        let mut peer = PeerInner::default();
        let mut server = ServerInner::new(alloc::vec![User { identity: b"ann".to_vec(), password: known.to_vec() }], [5; 16]);
        let mut sent = Vec::new();
        let mut message = server.peap_start();
        let mut asked = 0;
        for id in 10..20 {
            let mut give = || {
                asked += 1;
                Some(Password::new(password.to_vec()))
            };
            let answer = match peer.peap(&message, b"ann", &mut give, [9; 32]) {
                Inner::Send(bytes) => bytes,
                other => panic!("{other:?}"),
            };
            sent.push(answer.clone());
            match server.peap(&answer, id, b"radius") {
                Decided::Send(next) => message = next,
                Decided::Accept => return (peer, server, sent, true),
                Decided::Reject => return (peer, server, sent, false),
            }
        }
        assert_eq!(asked, 1);
        panic!("no end");
    }

    #[test]
    fn peap_inner_with_the_right_and_a_wrong_password() {
        let (peer, server, sent, accepted) = talk_peap(b"clientPass", b"clientPass");
        assert!(accepted && peer.verified && peer.result && peer.done(crate::eap::Method::Peap));
        assert_eq!(server.seen[1], "MS-CHAPv2 answer checked for ann");
        // The password, and its NT hash, are in nothing sent.
        let hash = mschapv2::nt_password_hash(b"clientPass");
        for bytes in &sent {
            assert!(!bytes.windows(10).any(|w| w == b"clientPass"));
            assert!(!bytes.windows(16).any(|w| w == hash));
        }
        let (peer, server, _, accepted) = talk_peap(b"wrong", b"clientPass");
        assert!(!accepted && peer.refused && !peer.result && !peer.done(crate::eap::Method::Peap));
        assert_eq!(server.seen[1], "MS-CHAPv2 answer wrong for ann");
    }

    #[test]
    fn a_server_that_does_not_know_the_password_is_found_out() {
        let mut peer = PeerInner::default();
        let mut give = || Some(Password::new(b"clientPass".to_vec()));
        let challenge = [&[MSCHAPV2, CHALLENGE, 1, 0, 25, 16][..], &[5; 16], b"evil"].concat();
        assert!(matches!(peer.peap(&challenge, b"ann", &mut give, [9; 32]), Inner::Send(_)));
        // A Success with a made-up proof.
        let mut success = alloc::vec![MSCHAPV2, SUCCESS, 1, 0, 46];
        success.extend_from_slice(b"S=0000000000000000000000000000000000000000");
        assert_eq!(peer.peap(&success, b"ann", &mut give, [9; 32]), Inner::Failed(Why::ServerProof));
        // Then a Result TLV Success is not echoed as Success.
        let result = result_packet(REQUEST, 4, RESULT_SUCCESS);
        assert_eq!(peer.peap(&result, b"ann", &mut give, [9; 32]), Inner::Send(result_packet(RESPONSE, 4, RESULT_FAILURE)));
        assert!(!peer.done(crate::eap::Method::Peap));
        // A Result TLV before any MS-CHAPv2 at all: Failure echoed.
        let mut fresh = PeerInner::default();
        assert_eq!(fresh.peap(&result, b"ann", &mut give, [9; 32]), Inner::Send(result_packet(RESPONSE, 4, RESULT_FAILURE)));
        // Another inner method: Nak naming MS-CHAPv2. No password, no answer.
        assert_eq!(fresh.peap(&[6, 1, 2], b"ann", &mut give, [9; 32]), Inner::Send(alloc::vec![3, 26]));
        let mut none = || None;
        assert_eq!(fresh.peap(&challenge, b"ann", &mut none, [9; 32]), Inner::Failed(Why::NoPassword));
    }

    #[test]
    fn ttls_inner_pap_and_mschapv2() {
        let users = || alloc::vec![User { identity: b"ann".to_vec(), password: b"secret-word".to_vec() }];
        let challenge: [u8; 17] = core::array::from_fn(|i| i as u8);
        for (mschapv2, right) in [(false, true), (false, false), (true, true), (true, false)] {
            let mut peer = PeerInner::default();
            let mut server = ServerInner::new(users(), [0; 16]);
            let password = Password::new(if right { b"secret-word".to_vec() } else { b"secret-wort".to_vec() });
            let sent = peer.ttls_start(mschapv2, b"ann", &password, &challenge, [3; 32]);
            assert!(!sent.windows(11).any(|w| w == b"secret-word") || !mschapv2, "MS-CHAPv2 sends no password");
            let decided = server.ttls(&sent, &challenge);
            match (mschapv2, right, decided) {
                (false, true, Decided::Accept) | (false, false, Decided::Reject) | (true, false, Decided::Reject) => {}
                (true, true, Decided::Send(success)) => {
                    assert_eq!(peer.ttls(&success), Inner::Nothing);
                    assert!(peer.done(crate::eap::Method::TtlsMschapv2));
                    assert_eq!(server.ttls(&[], &challenge), Decided::Accept);
                }
                other => panic!("{other:?}"),
            }
        }
        // PAP's password is padded to 16 bytes.
        let mut peer = PeerInner::default();
        let sent = peer.ttls_start(false, b"ann", &Password::new(b"x".to_vec()), &challenge, [3; 32]);
        let read = avps(&sent).unwrap();
        assert_eq!(read[1].data.len(), 16);
        // A challenge the peer chose is not taken.
        let mut server = ServerInner::new(users(), [0; 16]);
        let mut other = challenge;
        other[0] ^= 1;
        let mut peer = PeerInner::default();
        let sent = peer.ttls_start(true, b"ann", &Password::new(b"secret-word".to_vec()), &other, [3; 32]);
        assert_eq!(server.ttls(&sent, &challenge), Decided::Reject);
        // A made-up MS-CHAP2-Success is found out.
        let mut peer = PeerInner::default();
        let _ = peer.ttls_start(true, b"ann", &Password::new(b"secret-word".to_vec()), &challenge, [3; 32]);
        let forged = avp(MS_CHAP2_SUCCESS, Some(MICROSOFT), &[&[16u8][..], b"S=0000000000000000000000000000000000000000"].concat());
        assert_eq!(peer.ttls(&forged), Inner::Failed(Why::ServerProof));
        // An AVP not known with the M flag ends it (RFC 5281 10.1); one
        // without the flag is passed over.
        let mut peer = PeerInner::default();
        assert_eq!(peer.ttls(&avp(79, None, b"?")), Inner::Failed(Why::Method));
        let mut optional = avp(79, None, b"?");
        optional[4] &= !AVP_MANDATORY;
        assert_eq!(peer.ttls(&optional), Inner::Nothing);
    }
}
