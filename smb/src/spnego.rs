//! SPNEGO (RFC 4178, MS-SPNG) as SMB's SESSION_SETUP carries it, with
//! NTLMSSP the one mechanism: the DER of NegTokenInit and NegTokenResp,
//! and no more. Read strictly: one-byte tags, definite lengths of at
//! most three bytes, every length inside what holds it, nesting no
//! deeper than the messages' own.

use crate::{Error, Result};
use alloc::vec::Vec;

/// SPNEGO's OID, 1.3.6.1.5.5.2.
const SPNEGO_OID: [u8; 6] = [0x2b, 0x06, 0x01, 0x05, 0x05, 0x02];
/// NTLMSSP's OID, 1.3.6.1.4.1.311.2.2.10.
pub const NTLMSSP_OID: [u8; 10] = [0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x02, 0x0a];

/// negState values.
pub const ACCEPT_COMPLETED: u8 = 0;
pub const ACCEPT_INCOMPLETE: u8 = 1;
pub const REJECT: u8 = 2;

fn length(out: &mut Vec<u8>, n: usize) {
    if n < 0x80 {
        out.push(n as u8);
    } else if n < 0x100 {
        out.extend_from_slice(&[0x81, n as u8]);
    } else {
        out.extend_from_slice(&[0x82, (n >> 8) as u8, n as u8]);
    }
}

fn tlv(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 4);
    out.push(tag);
    length(&mut out, value.len());
    out.extend_from_slice(value);
    out
}

/// mechTypes as sent - a SEQUENCE OF one OID, NTLMSSP's: what the
/// mechListMIC covers (RFC 4178 4.2.1).
pub fn mech_types() -> Vec<u8> {
    tlv(0x30, &tlv(0x06, &NTLMSSP_OID))
}

/// Our first token: NegTokenInit with NTLMSSP and its NEGOTIATE.
pub fn init(ntlm_negotiate: &[u8]) -> Vec<u8> {
    let mut fields = tlv(0xa0, &mech_types());
    fields.extend_from_slice(&tlv(0xa2, &tlv(0x04, ntlm_negotiate)));
    let mut inner = tlv(0x06, &SPNEGO_OID);
    inner.extend_from_slice(&tlv(0xa0, &tlv(0x30, &fields)));
    tlv(0x60, &inner)
}

/// Our second: NegTokenResp with the AUTHENTICATE and the mechListMIC.
pub fn response(ntlm_authenticate: &[u8], mech_list_mic: &[u8]) -> Vec<u8> {
    let mut fields = tlv(0xa2, &tlv(0x04, ntlm_authenticate));
    fields.extend_from_slice(&tlv(0xa3, &tlv(0x04, mech_list_mic)));
    tlv(0xa1, &tlv(0x30, &fields))
}

struct Der<'a> {
    bytes: &'a [u8],
}

impl<'a> Der<'a> {
    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
    /// The next element: its tag and its contents.
    fn next(&mut self) -> Result<(u8, &'a [u8])> {
        let bad = Error::Malformed("SPNEGO's DER");
        let (&tag, rest) = self.bytes.split_first().ok_or(bad.clone())?;
        if tag & 0x1f == 0x1f {
            return Err(bad); // a high tag number: none in SPNEGO
        }
        let (&first, mut rest) = rest.split_first().ok_or(bad.clone())?;
        let n = if first < 0x80 {
            first as usize
        } else {
            let count = (first & 0x7f) as usize;
            if count == 0 || count > 3 || rest.len() < count {
                return Err(bad); // indefinite, or longer than any token
            }
            let n = rest[..count].iter().fold(0usize, |n, &b| (n << 8) | b as usize);
            rest = &rest[count..];
            n
        };
        if n > rest.len() {
            return Err(bad);
        }
        let (value, after) = rest.split_at(n);
        self.bytes = after;
        Ok((tag, value))
    }
    fn expect(&mut self, tag: u8) -> Result<&'a [u8]> {
        match self.next()? {
            (t, value) if t == tag => Ok(value),
            _ => Err(Error::Malformed("SPNEGO: an unexpected element")),
        }
    }
}

/// Whether the server's NegTokenInit (NEGOTIATE's security buffer)
/// offers NTLMSSP. An empty buffer says nothing: true (the client
/// starts, MS-SMB2 3.2.5.2).
pub fn offers_ntlmssp(blob: &[u8]) -> Result<bool> {
    if blob.is_empty() {
        return Ok(true);
    }
    let mut outer = Der { bytes: blob };
    let mut app = Der { bytes: outer.expect(0x60)? };
    if app.expect(0x06)? != SPNEGO_OID {
        return Err(Error::Malformed("not SPNEGO"));
    }
    let mut init = Der { bytes: Der { bytes: app.expect(0xa0)? }.expect(0x30)? };
    while !init.is_empty() {
        let (tag, value) = init.next()?;
        if tag == 0xa0 {
            let mut types = Der { bytes: Der { bytes: value }.expect(0x30)? };
            while !types.is_empty() {
                if types.expect(0x06)? == NTLMSSP_OID {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
    }
    Ok(false)
}

/// What a NegTokenResp holds.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Response<'a> {
    pub state: Option<u8>,
    pub mech: Option<&'a [u8]>,
    pub token: Option<&'a [u8]>,
    pub mic: Option<&'a [u8]>,
}

/// A server's NegTokenResp: each field once at most, in order; a
/// supportedMech that is not NTLMSSP is refused.
pub fn parse_response(blob: &[u8]) -> Result<Response<'_>> {
    let mut outer = Der { bytes: blob };
    let body = outer.expect(0xa1)?;
    let mut seq = Der { bytes: Der { bytes: body }.expect(0x30)? };
    let mut response = Response::default();
    let mut last = None;
    while !seq.is_empty() {
        let (tag, value) = seq.next()?;
        if last.is_some_and(|last| tag <= last) {
            return Err(Error::Malformed("SPNEGO: fields out of order or twice"));
        }
        last = Some(tag);
        let mut inner = Der { bytes: value };
        match tag {
            0xa0 => {
                let state = inner.expect(0x0a)?;
                if state.len() != 1 || state[0] > 3 {
                    return Err(Error::Malformed("SPNEGO: negState"));
                }
                response.state = Some(state[0]);
            }
            0xa1 => {
                let mech = inner.expect(0x06)?;
                if mech != NTLMSSP_OID {
                    return Err(Error::Unsupported("chose a mechanism other than NTLMSSP"));
                }
                response.mech = Some(mech);
            }
            0xa2 => response.token = Some(inner.expect(0x04)?),
            0xa3 => response.mic = Some(inner.expect(0x04)?),
            _ => return Err(Error::Malformed("SPNEGO: an unknown field")),
        }
        if !inner.is_empty() {
            return Err(Error::Malformed("SPNEGO: bytes after a field"));
        }
    }
    if !outer.is_empty() {
        return Err(Error::Malformed("SPNEGO: bytes after the token"));
    }
    Ok(response)
}
