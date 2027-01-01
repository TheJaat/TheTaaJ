//! The `wlan` protocol, version 5. Wi-Fi (K218, k218-sim-1), served by wlan, the station, on "wlan": networks found, joining one, leaving, and what it is doing. Its Ethernet frames go to the network service as any card's, on "nic.wlan". Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no network of that name answered), 2 WRONG_KEY (the 4-way handshake failed: the passphrase is probably wrong), 3 FAILED (the reason is the text), 4 BUSY (a scan or join is already running), 5 REFUSED (no request of this protocol, or a passphrase WPA2 does not allow). The passphrase is never said back or logged, and kept only when asked (JoinKeep), sealed by the keyring. Version 2 (k218-wifi-1): WPA3-Personal (SAE) networks are joined too, and networks are kept across boots - JoinKeep, Forget and Kept - in /var/wifi/networks, sealed with keyring.wifi's key wifi.networks; wlan joins the strongest network kept that it hears when it starts, or once the ring is unlocked. Version 3 (k218-wifi-2): open networks, joined only when asked for as open (JoinOpen), and the simulated radio's tests (Simulate); a connection that ends by itself is joined again, and 802.11w's management frame protection is used where the network offers it (Status says). Still version 3 (k218-wifi-3, no message changed): a Scan while connected scans without leaving; wlan roams by itself to a stronger access point of the network joined; beacon protection (BIGTK) is used where the network offers it; Simulate's actions forge-beacon and signal. Version 4 (k218-eap-1): WPA2/WPA3-Enterprise networks with EAP-TLS (JoinEnterprise) - the network's CA and server name pinned, the station's client certificate signed for by keyd (keyring.wifi's key wifi.eap.NAME), never seen by wlan. Version 5 (k218-auth-1): Enterprise networks with a password (JoinPassword) - PEAP with MS-CHAPv2 inside, or EAP-TTLS with PAP or MS-CHAPv2 inside - the password sent only inside TLS to the server pinned; and 802.11r fast transition (FT-PSK, FT-802.1X) used where the network offers it, roams within its mobility domain made without a 4-way handshake (Status says).
//!
//! Written by tools/idl from idl/wlan.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "wlan";
pub const VERSION: u16 = 5;

pub const OP_VERSION: u8 = 0;
pub const OP_SCAN: u8 = 1;
pub const OP_JOIN: u8 = 2;
pub const OP_LEAVE: u8 = 3;
pub const OP_STATUS: u8 = 4;
pub const OP_JOIN_KEEP: u8 = 5;
pub const OP_FORGET: u8 = 6;
pub const OP_KEPT: u8 = 7;
pub const OP_JOIN_OPEN: u8 = 8;
pub const OP_SIMULATE: u8 = 9;
pub const OP_JOIN_ENTERPRISE: u8 = 10;
pub const OP_JOIN_PASSWORD: u8 = 11;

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

/// Looks for networks on every channel, then answers Answer with what was found, a line each: the network's name, its address, channel, signal and security. Answered when the scan has ended (a few seconds). Connected, the connection stays (since k218-wifi-3): each other channel is visited briefly.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scan;

impl Scan {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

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
        (at == message.len()).then_some(Scan)
    }
}

/// Joins the network `ssid` (1 to 32 bytes) with `passphrase` (WPA2- or WPA3-Personal: 8 to 63 printable characters): a scan, authentication (open system, or SAE since version 2), association and the 4-way handshake. Answered Answer when connected (OK, with the network's line) or when it has failed (NOT_FOUND, WRONG_KEY, FAILED).
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Join<'a> {
    pub ssid: &'a [u8],
    pub passphrase: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for Join<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Join")
            .field("ssid", &self.ssid)
            .field("passphrase", &format_args!("<{} bytes, not shown>", self.passphrase.len()))
            .finish()
    }
}

impl<'a> Join<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.ssid)?;
        put_bytes(out, &mut at, self.passphrase)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ssid = get_bytes8(message, &mut at)?;
        let passphrase = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Join { ssid, passphrase })
    }
}

/// Leaves the network joined, or stops a join. Answered Answer with OK.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leave;

impl Leave {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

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
        (at == message.len()).then_some(Leave)
    }
}

/// What the station is doing: a line - connected (to which network), joining, scanning or idle - and why the last join ended, if it failed; then the frames counted. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status;

impl Status {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 1;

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
        (at == message.len()).then_some(Status)
    }
}

/// What a request is answered: its status, and its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer<'a> {
    pub status: u8,
    pub text: &'a str,
}

impl<'a> Answer<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_text(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let text = get_text(message, &mut at)?;
        (at == message.len()).then_some(Answer { status, text })
    }
}

/// Since version 2: as Join, and once connected the network is kept - its name and passphrase, sealed by the keyring - to be joined again at the next start. Kept for this run alone while the ring is locked, and written once it is unlocked. Answered Answer as Join, its text saying whether it was kept.
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct JoinKeep<'a> {
    pub ssid: &'a [u8],
    pub passphrase: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for JoinKeep<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("JoinKeep")
            .field("ssid", &self.ssid)
            .field("passphrase", &format_args!("<{} bytes, not shown>", self.passphrase.len()))
            .finish()
    }
}

impl<'a> JoinKeep<'a> {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.ssid)?;
        put_bytes(out, &mut at, self.passphrase)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ssid = get_bytes8(message, &mut at)?;
        let passphrase = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(JoinKeep { ssid, passphrase })
    }
}

/// Since version 2: the network `ssid` no longer kept (and written so). OK, or NOT_FOUND if it was not kept. A connection to it stays.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forget<'a> {
    pub ssid: &'a [u8],
}

impl<'a> Forget<'a> {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.ssid)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ssid = get_bytes8(message, &mut at)?;
        (at == message.len()).then_some(Forget { ssid })
    }
}

/// Since version 2: the networks kept, a name a line - never a passphrase - and whether the keyring has been read yet. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept;

impl Kept {
    pub const OP: u8 = 7;
    pub const HANDLES: usize = 1;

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
        (at == message.len()).then_some(Kept)
    }
}

/// Since version 3 (k218-wifi-2): joins the open network `ssid` (1 to 32 bytes) - no passphrase, nothing encrypted: anyone near can read what is sent, and the answer says so. Only a network with no RSN element and no Privacy bit is joined so (an encrypted one of that name: FAILED); Join never joins an open network. `keep` 1: kept as open, joined again at the next start (only open). Answered Answer as Join.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinOpen<'a> {
    pub ssid: &'a [u8],
    pub keep: u8,
}

impl<'a> JoinOpen<'a> {
    pub const OP: u8 = 8;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.ssid)?;
        put_u8(out, &mut at, self.keep)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ssid = get_bytes8(message, &mut at)?;
        let keep = get_u8(message, &mut at)?;
        (at == message.len()).then_some(JoinOpen { ssid, keep })
    }
}

/// Since version 3: the simulated radio's tests (the kernel's `wifisim` only; REFUSED with a card's radio). `action`, words: `forge-deauth NAME` (a deauthentication in the access point NAME's name, unprotected, to this station - what anyone in range can send), `deauth-all NAME` (the access point sends every station away, under BIP if it has 802.11w), `drop NAME SECONDS` (the access point out of the air that long: the link lost); since k218-wifi-3 `forge-beacon NAME` (a beacon in NAME's name under a key the forger made up) and `signal NAME|ADDRESS DBM|off` (an access point heard so, or out of range - for roaming). Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Simulate<'a> {
    pub action: &'a str,
}

impl<'a> Simulate<'a> {
    pub const OP: u8 = 9;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.action)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let action = get_text(message, &mut at)?;
        (at == message.len()).then_some(Simulate { action })
    }
}

/// Since version 4 (k218-eap-1): joins the Enterprise network `ssid` (802.1X, EAP-TLS with TLS 1.3) as `identity` (an NAI, user@realm). The network's server must show a certificate for `server_name` that chains to one of the CA certificates given: neither is optional - no Enterprise network is joined without both. `key`: the name of the client certificate's key in the keyring - Ed25519 or, since k218-eap-2, P-256 (wifi.eap.NAME, imported with `keyring import sign` or `keyring import sign-p256`), opened on keyring.wifi when the server asks for a certificate - empty for none. `certificates`: DER certificates one after another - the first `ca_length` bytes the CA's, the rest the client's chain (its own certificate first; none if `key` is empty). Answered Answer as Join: OK; NOT_FOUND; FAILED with why (the server not the one pinned, the client certificate refused or wanted, EAP not finished); REFUSED for settings that pin nothing. Not kept across boots, not joined again by itself.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinEnterprise<'a> {
    pub ssid: &'a [u8],
    pub identity: &'a str,
    pub server_name: &'a str,
    pub key: &'a str,
    pub ca_length: u16,
    pub certificates: &'a [u8],
}

impl<'a> JoinEnterprise<'a> {
    pub const OP: u8 = 10;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.ssid)?;
        put_text8(out, &mut at, self.identity)?;
        put_text8(out, &mut at, self.server_name)?;
        put_text8(out, &mut at, self.key)?;
        put_u16(out, &mut at, self.ca_length)?;
        put_bytes(out, &mut at, self.certificates)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ssid = get_bytes8(message, &mut at)?;
        let identity = get_text8(message, &mut at)?;
        let server_name = get_text8(message, &mut at)?;
        let key = get_text8(message, &mut at)?;
        let ca_length = get_u16(message, &mut at)?;
        let certificates = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(JoinEnterprise { ssid, identity, server_name, key, ca_length, certificates })
    }
}

/// Since version 5 (k218-auth-1): joins the Enterprise network `ssid` (802.1X) as `identity` with a password: `method` 1 PEAP (version 0, EAP-MS-CHAPv2 inside), 2 EAP-TTLS with PAP inside, 3 EAP-TTLS with MS-CHAPv2 inside. The network's server must show a certificate for `server_name` that chains to one of the CA certificates given: neither is optional, and the password goes nowhere until that certificate has been checked - then only inside TLS. `ca_and_password`: the CA certificates (DER, one after another) in its first `ca_length` bytes, the password (1 to 256 bytes) after them - never formatted, held by wlan for this join alone and wiped when the join ends, never said back or logged. Answered Answer as JoinEnterprise: OK; NOT_FOUND; FAILED with why (the server not the one pinned, the password refused, the server's MS-CHAPv2 proof wrong); REFUSED for settings that pin nothing, no password, or a method not 1-3. Not kept across boots, not joined again by itself.
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct JoinPassword<'a> {
    pub ssid: &'a [u8],
    pub identity: &'a str,
    pub server_name: &'a str,
    pub method: u8,
    pub ca_length: u16,
    pub ca_and_password: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for JoinPassword<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("JoinPassword")
            .field("ssid", &self.ssid)
            .field("identity", &self.identity)
            .field("server_name", &self.server_name)
            .field("method", &self.method)
            .field("ca_length", &self.ca_length)
            .field("ca_and_password", &format_args!("<{} bytes, not shown>", self.ca_and_password.len()))
            .finish()
    }
}

impl<'a> JoinPassword<'a> {
    pub const OP: u8 = 11;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.ssid)?;
        put_text8(out, &mut at, self.identity)?;
        put_text8(out, &mut at, self.server_name)?;
        put_u8(out, &mut at, self.method)?;
        put_u16(out, &mut at, self.ca_length)?;
        put_bytes(out, &mut at, self.ca_and_password)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ssid = get_bytes8(message, &mut at)?;
        let identity = get_text8(message, &mut at)?;
        let server_name = get_text8(message, &mut at)?;
        let method = get_u8(message, &mut at)?;
        let ca_length = get_u16(message, &mut at)?;
        let ca_and_password = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(JoinPassword { ssid, identity, server_name, method, ca_length, ca_and_password })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Scan(Scan),
    Join(Join<'a>),
    Leave(Leave),
    Status(Status),
    JoinKeep(JoinKeep<'a>),
    Forget(Forget<'a>),
    Kept(Kept),
    JoinOpen(JoinOpen<'a>),
    Simulate(Simulate<'a>),
    JoinEnterprise(JoinEnterprise<'a>),
    JoinPassword(JoinPassword<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Scan::OP => Scan::decode(message).map(Request::Scan),
            Join::OP => Join::decode(message).map(Request::Join),
            Leave::OP => Leave::decode(message).map(Request::Leave),
            Status::OP => Status::decode(message).map(Request::Status),
            JoinKeep::OP => JoinKeep::decode(message).map(Request::JoinKeep),
            Forget::OP => Forget::decode(message).map(Request::Forget),
            Kept::OP => Kept::decode(message).map(Request::Kept),
            JoinOpen::OP => JoinOpen::decode(message).map(Request::JoinOpen),
            Simulate::OP => Simulate::decode(message).map(Request::Simulate),
            JoinEnterprise::OP => JoinEnterprise::decode(message).map(Request::JoinEnterprise),
            JoinPassword::OP => JoinPassword::decode(message).map(Request::JoinPassword),
            _ => None,
        }
    }
}

#[cfg(test)]
mod written_tests {
    extern crate std;
    use super::*;

    #[test]
    fn every_message_goes_out_and_comes_back() {
        let mut out = [0u8; 512];
        let sent = Version { version: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Version::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Version(sent)));
        assert_eq!(Version::decode(&out[..n + 1]), None);
        let sent = Scan;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Scan::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Scan(sent)));
        assert_eq!(Scan::decode(&out[..n + 1]), None);
        let sent = Join { ssid: b"x", passphrase: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Join::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("passphrase: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::Join(sent)));
        let sent = Leave;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Leave::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Leave(sent)));
        assert_eq!(Leave::decode(&out[..n + 1]), None);
        let sent = Status;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Status::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Status(sent)));
        assert_eq!(Status::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
        let sent = JoinKeep { ssid: b"x", passphrase: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(JoinKeep::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("passphrase: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::JoinKeep(sent)));
        let sent = Forget { ssid: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Forget::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Forget(sent)));
        assert_eq!(Forget::decode(&out[..n + 1]), None);
        let sent = Kept;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Kept::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Kept(sent)));
        assert_eq!(Kept::decode(&out[..n + 1]), None);
        let sent = JoinOpen { ssid: b"x", keep: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(JoinOpen::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::JoinOpen(sent)));
        assert_eq!(JoinOpen::decode(&out[..n + 1]), None);
        let sent = Simulate { action: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Simulate::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Simulate(sent)));
        let sent = JoinEnterprise { ssid: b"x", identity: "x", server_name: "x", key: "x", ca_length: 0x1234, certificates: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(JoinEnterprise::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::JoinEnterprise(sent)));
        let sent = JoinPassword { ssid: b"x", identity: "x", server_name: "x", method: 7, ca_length: 0x1234, ca_and_password: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(JoinPassword::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("ca_and_password: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::JoinPassword(sent)));
    }
}
