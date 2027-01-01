//! NTLMSSP with NTLMv2 (MS-NLMP), as the client: NEGOTIATE, the server's
//! CHALLENGE read strictly, AUTHENTICATE with NTLMv2's response and the
//! MIC; the session key; the NTLM signature that SPNEGO's mechListMIC is.
//!
//! No KEY_EXCH: the exported session key is NTLMv2's session base key
//! (MS-NLMP 3.4.5.1's KXKEY), so RC4 is never used. No LM, no NTLMv1:
//! the LM response is Z(24), as MS-NLMP 3.3.2 says for NTLMv2 with a
//! timestamp, and without one too. No anonymous: a user name is needed.

use crate::wire::{utf16, Reader};
use crate::{Error, Result};
use alloc::vec::Vec;
use crypto::legacy::md4::md4;
use crypto::legacy::md5::{hmac_md5, Md5};

pub const UNICODE: u32 = 0x1;
pub const REQUEST_TARGET: u32 = 0x4;
pub const SIGN: u32 = 0x10;
pub const NTLM: u32 = 0x200;
pub const ALWAYS_SIGN: u32 = 0x8000;
pub const EXTENDED_SESSIONSECURITY: u32 = 0x8_0000;
pub const TARGET_INFO: u32 = 0x80_0000;
pub const VERSION: u32 = 0x200_0000;
pub const NEGOTIATE_128: u32 = 0x2000_0000;
pub const KEY_EXCH: u32 = 0x4000_0000;
pub const NEGOTIATE_56: u32 = 0x8000_0000;

/// What we ask for.
pub const FLAGS: u32 = UNICODE | REQUEST_TARGET | SIGN | NTLM | ALWAYS_SIGN | EXTENDED_SESSIONSECURITY | TARGET_INFO | VERSION | NEGOTIATE_128 | NEGOTIATE_56;

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";
/// The version we say: 6.1 build 7601, NTLM revision 15 (what every
/// client sends; the server uses it for nothing but the MIC's presence).
const OUR_VERSION: [u8; 8] = [6, 1, 0xb1, 0x1d, 0, 0, 0, 0x0f];

/// AV pair ids (2.2.2.1).
pub const AV_EOL: u16 = 0;
pub const AV_FLAGS: u16 = 6;
pub const AV_TIMESTAMP: u16 = 7;
pub const AV_TARGET_NAME: u16 = 9;
/// MsvAvFlags: a MIC is in the AUTHENTICATE message.
const AV_FLAG_MIC: u32 = 0x2;
/// The most AV pairs and the longest TargetInfo taken.
const AV_MAX: usize = 32;
const TARGET_INFO_MAX: usize = 2048;

/// Our NEGOTIATE message (2.2.1.1): no domain, no workstation.
pub fn negotiate() -> Vec<u8> {
    let mut out = Vec::with_capacity(40);
    out.extend_from_slice(SIGNATURE);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&FLAGS.to_le_bytes());
    out.extend_from_slice(&[0; 8]); // DomainNameFields
    out.extend_from_slice(&[0; 8]); // WorkstationFields
    out.extend_from_slice(&OUR_VERSION);
    out
}

/// A server's CHALLENGE, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    pub flags: u32,
    pub server_challenge: [u8; 8],
    /// The AV pairs, each (id, value), without MsvAvEOL.
    pub pairs: Vec<(u16, Vec<u8>)>,
}

/// A CHALLENGE (2.2.1.2): type 2; the flags NTLMv2 needs (UNICODE,
/// EXTENDED_SESSIONSECURITY, TARGET_INFO); TargetInfo inside the message,
/// its pairs inside it, ending in MsvAvEOL, each id once at most.
pub fn parse_challenge(message: &[u8]) -> Result<Challenge> {
    let mut r = Reader::new(message);
    if r.take(8)? != SIGNATURE || r.u32()? != 2 {
        return Err(Error::Malformed("not an NTLM CHALLENGE"));
    }
    r.skip(8)?; // TargetNameFields: not used
    let flags = r.u32()?;
    let server_challenge = r.array::<8>()?;
    r.skip(8)?;
    let info_length = r.u16()? as usize;
    let _max = r.u16()?;
    let info_offset = r.u32()? as usize;
    let need = UNICODE | EXTENDED_SESSIONSECURITY | TARGET_INFO | NEGOTIATE_128;
    if flags & need != need {
        return Err(Error::Unsupported("does not offer NTLMv2 with extended session security"));
    }
    if flags & (SIGN | ALWAYS_SIGN) == 0 {
        return Err(Error::Unsupported("does not sign NTLM"));
    }
    if info_length > TARGET_INFO_MAX || info_offset < 48 {
        return Err(Error::Malformed("NTLM TargetInfo"));
    }
    let end = info_offset.checked_add(info_length).ok_or(Error::Malformed("NTLM TargetInfo"))?;
    let info = message.get(info_offset..end).ok_or(Error::Malformed("NTLM TargetInfo past the end"))?;
    let mut pairs: Vec<(u16, Vec<u8>)> = Vec::new();
    let mut a = Reader::new(info);
    loop {
        let id = a.u16()?;
        let length = a.u16()? as usize;
        let value = a.take(length)?;
        if id == AV_EOL {
            if length != 0 {
                return Err(Error::Malformed("NTLM MsvAvEOL with a value"));
            }
            break;
        }
        if pairs.len() == AV_MAX || pairs.iter().any(|(seen, _)| *seen == id) {
            return Err(Error::Malformed("NTLM AV pairs"));
        }
        match id {
            AV_FLAGS if length != 4 => return Err(Error::Malformed("NTLM MsvAvFlags")),
            AV_TIMESTAMP if length != 8 => return Err(Error::Malformed("NTLM MsvAvTimestamp")),
            _ => {}
        }
        pairs.push((id, value.to_vec()));
    }
    Ok(Challenge { flags, server_challenge, pairs })
}

/// NTOWFv2 (3.3.2): HMAC-MD5 of the NT hash over UPPER(user) and domain,
/// both UTF-16LE.
pub fn ntowf_v2(password: &str, user: &str, domain: &str) -> [u8; 16] {
    let mut unicode = utf16(password);
    let mut nt_hash = md4(&unicode);
    crypto::ct::wipe(&mut unicode);
    let mut who = alloc::string::String::new();
    // One unit to one unit, as Windows uppercases (RtlUpcaseUnicodeChar):
    // a letter whose capital is longer (ß, "SS") stays as it is.
    for c in user.chars() {
        let mut upper = c.to_uppercase();
        match (upper.next(), upper.next()) {
            (Some(one), None) if one.len_utf16() == c.len_utf16() => who.push(one),
            _ => who.push(c),
        }
    }
    who.push_str(domain);
    let key = hmac_md5(&nt_hash, &utf16(&who));
    crypto::ct::wipe(&mut nt_hash);
    key
}

/// What authenticating makes.
pub struct Authenticated {
    /// The AUTHENTICATE message, its MIC in place.
    pub message: Vec<u8>,
    /// The session key (ExportedSessionKey): SMB's keys are made from it.
    pub session_key: [u8; 16],
}

impl Drop for Authenticated {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.session_key);
    }
}

/// NTLMv2's response and session key (3.3.2), given NTOWFv2 and the
/// `temp` blob: (NTProofStr, the NtChallengeResponse, SessionBaseKey).
pub fn ntlmv2_response(ntowf: &[u8; 16], server_challenge: &[u8; 8], temp: &[u8]) -> ([u8; 16], Vec<u8>, [u8; 16]) {
    let mut proof_input = Vec::with_capacity(8 + temp.len());
    proof_input.extend_from_slice(server_challenge);
    proof_input.extend_from_slice(temp);
    let proof = hmac_md5(ntowf, &proof_input);
    let mut response = proof.to_vec();
    response.extend_from_slice(temp);
    let base = hmac_md5(ntowf, &proof);
    (proof, response, base)
}

/// `temp` (3.3.2): version 1, Z(6), the time, the client's challenge,
/// Z(4), the AV pairs, Z(4).
pub fn temp(time: u64, client_challenge: &[u8; 8], pairs: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(28 + pairs.len() + 4);
    out.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&time.to_le_bytes());
    out.extend_from_slice(client_challenge);
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(pairs);
    out.extend_from_slice(&[0; 4]);
    out
}

/// The server's pairs as we send them back: MsvAvFlags with the MIC bit
/// set (the server's other bits kept), MsvAvTargetName `spn` (the
/// service we mean: "cifs/SERVER"), MsvAvEOL.
fn our_pairs(challenge: &Challenge, spn: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let put = |out: &mut Vec<u8>, id: u16, value: &[u8]| {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(value.len() as u16).to_le_bytes());
        out.extend_from_slice(value);
    };
    let mut flags = AV_FLAG_MIC;
    for (id, value) in &challenge.pairs {
        match *id {
            AV_FLAGS => flags |= u32::from_le_bytes([value[0], value[1], value[2], value[3]]),
            AV_TARGET_NAME => {}
            _ => put(&mut out, *id, value),
        }
    }
    put(&mut out, AV_FLAGS, &flags.to_le_bytes());
    put(&mut out, AV_TARGET_NAME, &utf16(spn));
    put(&mut out, AV_EOL, &[]);
    out
}

/// The AUTHENTICATE (2.2.1.3) answering `challenge_message` (parsed as
/// `challenge`) after our `negotiate_message`: NTLMv2 for `user` in
/// `domain`, `client_challenge` random, `now` the time as FILETIME (the
/// server's MsvAvTimestamp is used where it gave one).
pub fn authenticate(negotiate_message: &[u8], challenge_message: &[u8], challenge: &Challenge, user: &str, domain: &str, password: &str, client_challenge: &[u8; 8], now: u64, spn: &str) -> Result<Authenticated> {
    if user.is_empty() {
        return Err(Error::Unsupported("needs a user: anonymous sessions are not made"));
    }
    let time = challenge
        .pairs
        .iter()
        .find(|(id, _)| *id == AV_TIMESTAMP)
        .map(|(_, value)| u64::from_le_bytes([value[0], value[1], value[2], value[3], value[4], value[5], value[6], value[7]]))
        .unwrap_or(now);
    let mut ntowf = ntowf_v2(password, user, domain);
    let blob = temp(time, client_challenge, &our_pairs(challenge, spn));
    let (_proof, nt_response, session_key) = ntlmv2_response(&ntowf, &challenge.server_challenge, &blob);
    crypto::ct::wipe(&mut ntowf);
    let flags = FLAGS & challenge.flags;
    let lm = [0u8; 24];
    let domain = utf16(domain);
    let user = utf16(user);
    let fields: [&[u8]; 6] = [&lm, &nt_response, &domain, &user, &[], &[]];
    let mut message = Vec::with_capacity(88 + fields.iter().map(|f| f.len()).sum::<usize>());
    message.extend_from_slice(SIGNATURE);
    message.extend_from_slice(&3u32.to_le_bytes());
    let mut at = 88u32;
    for field in fields {
        if field.len() > u16::MAX as usize {
            return Err(Error::TooBig);
        }
        message.extend_from_slice(&(field.len() as u16).to_le_bytes());
        message.extend_from_slice(&(field.len() as u16).to_le_bytes());
        message.extend_from_slice(&at.to_le_bytes());
        at += field.len() as u32;
    }
    message.extend_from_slice(&flags.to_le_bytes());
    message.extend_from_slice(&OUR_VERSION);
    message.extend_from_slice(&[0; 16]); // the MIC, below
    for field in fields {
        message.extend_from_slice(field);
    }
    let mut mic_input = Vec::with_capacity(negotiate_message.len() + challenge_message.len() + message.len());
    mic_input.extend_from_slice(negotiate_message);
    mic_input.extend_from_slice(challenge_message);
    mic_input.extend_from_slice(&message);
    let mic = hmac_md5(&session_key, &mic_input);
    message[72..88].copy_from_slice(&mic);
    Ok(Authenticated { message, session_key })
}

/// SIGNKEY (3.4.5.2): the client's or the server's signing key.
pub fn sign_key(session_key: &[u8; 16], client: bool) -> [u8; 16] {
    let mut hash = Md5::new();
    hash.update(session_key);
    hash.update(if client { b"session key to client-to-server signing key magic constant\0" as &[u8] } else { b"session key to server-to-client signing key magic constant\0" });
    hash.finish()
}

/// The NTLM signature (3.4.4.2, extended session security, no KEY_EXCH:
/// no RC4): version 1, HMAC-MD5(key, seq || message)'s first 8 bytes,
/// seq.
pub fn signature(key: &[u8; 16], sequence: u32, message: &[u8]) -> [u8; 16] {
    let mut input = Vec::with_capacity(4 + message.len());
    input.extend_from_slice(&sequence.to_le_bytes());
    input.extend_from_slice(message);
    let mac = hmac_md5(key, &input);
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&1u32.to_le_bytes());
    out[4..12].copy_from_slice(&mac[..8]);
    out[12..].copy_from_slice(&sequence.to_le_bytes());
    out
}
