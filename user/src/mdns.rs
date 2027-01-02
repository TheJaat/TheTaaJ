//! Multicast DNS's client side (mdns-1, idl/mdns.idl): what a program
//! asks of the machine's mdnsd - a `.local` name's addresses (the
//! resolver's, `Net::resolve_family`), the services of a type on the
//! link, one service's host, port and TXT, and (on "mdns.publish",
//! administrators') a service announced while a channel is held open.
//!
//! Everything answered came from the link, from any machine on it:
//! names and TXT strings are shown through `mdns::client::escape`.

use alloc::string::String;
use alloc::vec::Vec;

use mdns::client::{self as shared, addresses_decode, list_decode};
use protocols::mdns as protocol;

use crate::net::Ip;
use crate::{Error, Handle};

pub use mdns::client::{describe, escape, txt_value, FAMILY_BOTH, FAMILY_V4, FAMILY_V6, HELD, WAIT_MAX_MS};

/// The largest answer mdnsd writes.
const REPLY_MAX: usize = abi::MESSAGE_MAX as usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdnsError {
    /// mdnsd answered this status (`mdns::client`).
    Refused(u8),
    /// It could not be asked: not given "mdns", or not running.
    Unreachable(Error),
}

impl MdnsError {
    pub fn describe(self) -> &'static str {
        match self {
            MdnsError::Refused(status) => shared::describe(status),
            MdnsError::Unreachable(Error::PeerClosed) => "mdnsd is not running",
            MdnsError::Unreachable(Error::TimedOut) => "mdnsd is not answering",
            MdnsError::Unreachable(_) => "mdnsd cannot be reached (this program was not given \"mdns\")",
        }
    }
}

/// One service found (Lookup).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The host's name, as heard (escape it to show it).
    pub host: Vec<u8>,
    pub port: u16,
    pub addresses: Vec<Ip>,
    pub txt: Vec<Vec<u8>>,
}

/// A service being announced (Publish): said goodbye to when dropped.
pub struct Published {
    keep: Handle,
    /// OK, or HELD while announcing is off.
    pub status: u8,
    /// Its instance name now, after any rename.
    pub instance: String,
}

impl Drop for Published {
    fn drop(&mut self) {
        let _ = crate::close(self.keep);
    }
}

pub struct Mdns {
    requests: Handle,
}

impl Mdns {
    pub fn new(requests: Handle) -> Mdns {
        Mdns { requests }
    }

    /// mdnsd, if this program was given "mdns".
    pub fn find() -> Option<Mdns> {
        crate::services()?.lookup(protocol::NAME).ok().map(Mdns::new)
    }

    /// "mdns.publish" (administrators'), if this program was given it.
    pub fn find_publish() -> Option<Mdns> {
        crate::services()?.lookup("mdns.publish").ok().map(Mdns::new)
    }

    /// One exchange: the answer's bytes in `reply`, and its length.
    fn call(&self, request: &[u8], also: Option<Handle>, wait_ms: u16, reply: &mut [u8]) -> Result<usize, MdnsError> {
        let (answer, theirs) = crate::channel_create().map_err(MdnsError::Unreachable)?;
        let sent = match also {
            Some(also) => crate::send(self.requests, request, &[theirs, also]),
            None => crate::send(self.requests, request, &[theirs]),
        };
        if sent.is_err() {
            let _ = crate::close(theirs);
            if let Some(also) = also {
                let _ = crate::close(also);
            }
        }
        let wait = u64::from(wait_ms.min(WAIT_MAX_MS)) * abi::TICKS_PER_SECOND / 1000;
        let deadline = crate::ticks() + wait + crate::ANSWER_WAIT;
        let received = sent.and_then(|()| crate::receive_until(answer, reply, &mut [], deadline));
        let _ = crate::close(answer);
        let (length, _) = received.map_err(MdnsError::Unreachable)?;
        if length == 0 {
            return Err(MdnsError::Refused(shared::BAD_REQUEST));
        }
        Ok(length)
    }

    /// A failure's status, if `reply` is an Answer that is not OK.
    fn refused(reply: &[u8]) -> Option<MdnsError> {
        (reply[0] != shared::OK && reply[0] != shared::HELD).then_some(MdnsError::Refused(reply[0]))
    }

    /// `name`'s addresses (`name` ends in `.local`): `family` FAMILY_V4,
    /// FAMILY_V6 or FAMILY_BOTH; waiting at most `wait_ms` for the link.
    pub fn resolve(&self, name: &str, family: u8, wait_ms: u16) -> Result<Vec<Ip>, MdnsError> {
        let mut request = [0u8; 300];
        let length = protocol::Resolve { family, wait_ms, name }.encode(&mut request).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let mut reply = [0u8; REPLY_MAX];
        let n = self.call(&request[..length], None, wait_ms, &mut reply)?;
        if let Some(error) = Self::refused(&reply[..n]) {
            return Err(error);
        }
        let answer = protocol::Addresses::decode(&reply[..n]).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let addresses = addresses_decode(answer.addresses).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        Ok(addresses.into_iter().map(|a| Ip::from_ipv6(crate::net::Ipv6(a))).collect())
    }

    /// The instances of `kind` (`_ipp._tcp.local`) heard within `wait_ms`:
    /// each one's label, as heard.
    pub fn browse(&self, kind: &str, wait_ms: u16) -> Result<Vec<Vec<u8>>, MdnsError> {
        let mut request = [0u8; 300];
        let length = protocol::Browse { wait_ms, kind }.encode(&mut request).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let mut reply = [0u8; REPLY_MAX];
        let n = self.call(&request[..length], None, wait_ms, &mut reply)?;
        if let Some(error) = Self::refused(&reply[..n]) {
            return Err(error);
        }
        let answer = protocol::Instances::decode(&reply[..n]).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let list = list_decode(answer.instances).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        Ok(list.into_iter().map(<[u8]>::to_vec).collect())
    }

    /// Instance `instance` of `kind`: its host, port, TXT and addresses.
    pub fn lookup(&self, instance: &[u8], kind: &str, wait_ms: u16) -> Result<Found, MdnsError> {
        let instance = core::str::from_utf8(instance).map_err(|_| MdnsError::Refused(shared::BAD_REQUEST))?;
        let mut request = [0u8; 600];
        let length = protocol::Lookup { wait_ms, instance, kind }.encode(&mut request).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let mut reply = [0u8; REPLY_MAX];
        let n = self.call(&request[..length], None, wait_ms, &mut reply)?;
        if let Some(error) = Self::refused(&reply[..n]) {
            return Err(error);
        }
        let answer = protocol::Service::decode(&reply[..n]).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let addresses = addresses_decode(answer.addresses).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let txt = list_decode(answer.txt).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        Ok(Found {
            host: answer.host.as_bytes().to_vec(),
            port: answer.port,
            addresses: addresses.into_iter().map(|a| Ip::from_ipv6(crate::net::Ipv6(a))).collect(),
            txt: txt.into_iter().map(<[u8]>::to_vec).collect(),
        })
    }

    /// mdnsd's own account: its lines.
    pub fn status(&self) -> Result<String, MdnsError> {
        let mut request = [0u8; 8];
        let length = protocol::Status.encode(&mut request).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let mut reply = [0u8; REPLY_MAX];
        let n = self.call(&request[..length], None, 0, &mut reply)?;
        let answer = protocol::Answer::decode(&reply[..n]).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        if answer.status != shared::OK {
            return Err(MdnsError::Refused(answer.status));
        }
        Ok(String::from(answer.text))
    }

    /// `instance` of `kind` on `port` with `txt`, announced until the
    /// answer is dropped (on "mdns.publish"). Waits for its probes (or
    /// says HELD at once).
    pub fn publish(&self, instance: &str, kind: &str, port: u16, txt: &[Vec<u8>]) -> Result<Published, MdnsError> {
        let txt = shared::list_encode(txt).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let mut request = alloc::vec![0u8; 600 + txt.len()];
        let length = protocol::Publish { port, instance, kind, txt: &txt }.encode(&mut request).ok_or(MdnsError::Refused(shared::BAD_REQUEST))?;
        let (keep, theirs) = crate::channel_create().map_err(MdnsError::Unreachable)?;
        let mut reply = [0u8; REPLY_MAX];
        // Probing takes a second or so; a conflict or two, a few more.
        let n = match self.call(&request[..length], Some(theirs), WAIT_MAX_MS, &mut reply) {
            Ok(n) => n,
            Err(error) => {
                let _ = crate::close(keep);
                return Err(error);
            }
        };
        let published = protocol::Published::decode(&reply[..n]).filter(|p| p.status == shared::OK || p.status == shared::HELD);
        match published {
            Some(answer) => Ok(Published { keep, status: answer.status, instance: String::from(answer.instance) }),
            None => {
                let _ = crate::close(keep);
                Err(MdnsError::Refused(if reply[0] == shared::OK { shared::BAD_REQUEST } else { reply[0] }))
            }
        }
    }
}
