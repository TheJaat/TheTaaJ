//! L2CAP, the Logical Link Control and Adaptation Protocol (Core,
//! volume 3, part A): the layer above HCI's ACL data. Every protocol a
//! keyboard, mouse or headset speaks - HID's control and interrupt
//! channels, SDP, RFCOMM, AVDTP for audio, and on LE the attribute
//! protocol - is an L2CAP channel.
//!
//! The basics, host-tested:
//!   - a frame (B-frame): its length, its channel ID (CID), the payload;
//!   - frames cut into ACL packets no longer than the controller's
//!     buffers, and put together again from them (the first packet's
//!     boundary flag 2, the rest 1);
//!   - the signalling channel (CID 1 on classic links): connection,
//!     configuration (the MTU), disconnection, echo, information
//!     requests, and command reject;
//!   - `Signaller`: the answers a host owes the other side - echo,
//!     information (no extended features), and "no" to a connection to
//!     a protocol nobody here serves.
//!
//!   - `Engine` (bt-4): every link's frames and signalling - channels
//!     opened both ways through their state machines (connected, then
//!     configured each way, then open; closed by either side or by a
//!     request that is never answered), the policy each protocol needs of
//!     its link (no channel to HID without an authenticated, encrypted
//!     link), and the limits: requests of ours waiting for an answer
//!     (`PENDING`), commands read from one frame (`COMMANDS_PER_FRAME`),
//!     the signalling channels' MTUs, every channel's MTU both ways,
//!     options read strictly. And the fixed channels a host that pairs
//!     with nobody yet must answer: SMP's (pairing refused) and ATT's
//!     ("request not supported").
//!
//! Not yet: LE's credit-based channels (refused), the enhanced modes
//! (refused: only the basic mode is agreed).

use crate::{acl_header, acl_parse};

/// Channel IDs: classic signalling, LE's attribute protocol and
/// signalling; dynamic channels from 0x40.
pub const CID_SIGNALLING: u16 = 0x0001;
pub const CID_ATT: u16 = 0x0004;
pub const CID_LE_SIGNALLING: u16 = 0x0005;
pub const CID_DYNAMIC: u16 = 0x0040;

/// Protocol/service multiplexers: what a connection asks for.
pub const PSM_SDP: u16 = 0x0001;
pub const PSM_RFCOMM: u16 = 0x0003;
pub const PSM_HID_CONTROL: u16 = 0x0011;
pub const PSM_HID_INTERRUPT: u16 = 0x0013;
pub const PSM_AVDTP: u16 = 0x0019;

/// The default MTU on classic channels: 672 bytes.
pub const MTU_DEFAULT: u16 = 672;

/// Signalling command codes.
pub mod code {
    pub const COMMAND_REJECT: u8 = 0x01;
    pub const CONNECTION_REQUEST: u8 = 0x02;
    pub const CONNECTION_RESPONSE: u8 = 0x03;
    pub const CONFIGURATION_REQUEST: u8 = 0x04;
    pub const CONFIGURATION_RESPONSE: u8 = 0x05;
    pub const DISCONNECTION_REQUEST: u8 = 0x06;
    pub const DISCONNECTION_RESPONSE: u8 = 0x07;
    pub const ECHO_REQUEST: u8 = 0x08;
    pub const ECHO_RESPONSE: u8 = 0x09;
    pub const INFORMATION_REQUEST: u8 = 0x0A;
    pub const INFORMATION_RESPONSE: u8 = 0x0B;
}

/// A connection response's results.
pub const RESULT_SUCCESS: u16 = 0x0000;
pub const RESULT_PENDING: u16 = 0x0001;
pub const RESULT_PSM_NOT_SUPPORTED: u16 = 0x0002;
pub const RESULT_SECURITY_BLOCK: u16 = 0x0003;
pub const RESULT_NO_RESOURCES: u16 = 0x0004;
pub const RESULT_INVALID_SOURCE_CID: u16 = 0x0006;
pub const RESULT_SOURCE_CID_TAKEN: u16 = 0x0007;

/// A frame's header: the payload's length, the channel.
pub fn header(length: u16, cid: u16) -> [u8; 4] {
    let [a, b] = length.to_le_bytes();
    let [c, d] = cid.to_le_bytes();
    [a, b, c, d]
}

/// A frame read: its channel and payload (None if it is not whole).
pub fn parse(frame: &[u8]) -> Option<(u16, &[u8])> {
    let length = u16::from_le_bytes([*frame.first()?, *frame.get(1)?]) as usize;
    let cid = u16::from_le_bytes([*frame.get(2)?, *frame.get(3)?]);
    Some((cid, frame.get(4..4 + length)?))
}

/// The ACL packets a frame goes in, for connection `handle`, each at most
/// `acl_length` bytes of data (Read Buffer Size's answer): calls `send`
/// with each packet, header and all.
pub fn fragment(handle: u16, frame: &[u8], acl_length: usize, mut send: impl FnMut(&[u8])) {
    assert!(acl_length > 0);
    let mut packet = [0u8; 4 + 1024];
    let acl_length = acl_length.min(1024);
    for (n, piece) in frame.chunks(acl_length).enumerate() {
        // The first packet of a frame "may be flushed" (2), the rest
        // continue it (1).
        let boundary = if n == 0 { 2 } else { 1 };
        packet[..4].copy_from_slice(&acl_header(handle, boundary, piece.len() as u16));
        packet[4..4 + piece.len()].copy_from_slice(piece);
        send(&packet[..4 + piece.len()]);
    }
}

/// A frame put together from ACL packets, per connection (one at a
/// time here: a host has a handful of links).
pub struct Reassembler {
    handle: u16,
    bytes: [u8; 4 + 1024],
    have: usize,
    /// The frame's whole length, once its header has come.
    whole: usize,
    /// Frames dropped: too long, or a continuation with no start.
    pub dropped: u32,
}

impl Default for Reassembler {
    fn default() -> Self {
        Self::new()
    }
}

/// The longest frame put together: 1024 bytes of payload - more than the
/// default MTU, as much as HID and the signalling need.
pub const FRAME_MAX: usize = 1024;

impl Reassembler {
    pub const fn new() -> Reassembler {
        Reassembler { handle: 0, bytes: [0; 4 + FRAME_MAX], have: 0, whole: 0, dropped: 0 }
    }

    /// Takes one ACL packet; returns the connection and the whole frame
    /// when this packet completes one.
    pub fn push(&mut self, packet: &[u8]) -> Option<(u16, &[u8])> {
        let (handle, boundary, data) = acl_parse(packet)?;
        match boundary {
            // A start: whatever was being put together is lost.
            0 | 2 => {
                if self.have > 0 {
                    self.dropped += 1;
                }
                self.handle = handle;
                self.have = 0;
                self.whole = 0;
            }
            // A continuation of nothing, or of another link's frame.
            _ if self.have == 0 || handle != self.handle => {
                self.dropped += 1;
                return None;
            }
            _ => {}
        }
        if self.have + data.len() > self.bytes.len() {
            self.dropped += 1;
            self.have = 0;
            return None;
        }
        self.bytes[self.have..self.have + data.len()].copy_from_slice(data);
        self.have += data.len();
        if self.whole == 0 && self.have >= 2 {
            self.whole = 4 + u16::from_le_bytes([self.bytes[0], self.bytes[1]]) as usize;
            if self.whole > self.bytes.len() {
                self.dropped += 1;
                self.have = 0;
                return None;
            }
        }
        if self.whole > 0 && self.have >= self.whole {
            let length = self.whole;
            self.have = 0;
            self.whole = 0;
            return Some((self.handle, &self.bytes[..length]));
        }
        None
    }
}

/// A signalling command: code, identifier (matches an answer to its
/// request), its data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signal<'a> {
    pub code: u8,
    pub identifier: u8,
    pub data: &'a [u8],
}

impl<'a> Signal<'a> {
    /// The commands in a signalling frame's payload (there may be
    /// several): calls `each` with each, stops at one cut short.
    pub fn each(payload: &'a [u8], mut each: impl FnMut(Signal<'a>)) {
        let mut rest = payload;
        while rest.len() >= 4 {
            let length = u16::from_le_bytes([rest[2], rest[3]]) as usize;
            let Some(data) = rest.get(4..4 + length) else { return };
            each(Signal { code: rest[0], identifier: rest[1], data });
            rest = &rest[4 + length..];
        }
    }

    /// The command's bytes (code, identifier, length, data) into `out`:
    /// how many.
    pub fn write(code: u8, identifier: u8, data: &[u8], out: &mut [u8]) -> usize {
        out[0] = code;
        out[1] = identifier;
        out[2..4].copy_from_slice(&(data.len() as u16).to_le_bytes());
        out[4..4 + data.len()].copy_from_slice(data);
        4 + data.len()
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]))
}

/// A connection request's data: the PSM asked for, the asker's CID.
pub fn connection_request(psm: u16, source: u16) -> [u8; 4] {
    let [a, b] = psm.to_le_bytes();
    let [c, d] = source.to_le_bytes();
    [a, b, c, d]
}

/// A configuration request's data asking for an MTU: the other side's
/// CID, no flags, the MTU option (type 1, length 2).
pub fn configure_mtu(destination: u16, mtu: u16) -> [u8; 8] {
    let [a, b] = destination.to_le_bytes();
    let [m, n] = mtu.to_le_bytes();
    [a, b, 0, 0, 1, 2, m, n]
}

/// The MTU option in a configuration request's data, if it has one.
pub fn mtu_of(configuration: &[u8]) -> Option<u16> {
    let mut at = 4;
    while at + 2 <= configuration.len() {
        let (kind, length) = (configuration[at] & 0x7F, configuration[at + 1] as usize);
        if kind == 1 && length == 2 {
            return u16_at(configuration, at + 2);
        }
        at += 2 + length;
    }
    None
}


/// What a link's security is, as the host knows it, from least to most:
/// nothing; encrypted; encrypted with a key from Secure Connections that
/// authenticated the other side, its size checked (pairing, bt-5 and
/// bt-6, is what raises a link to it). A requirement is met by itself or
/// anything after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Security {
    None,
    Encrypted,
    Authenticated,
}

/// The protocols served (PSM, and what its link must be), at most eight.
/// A connection to a protocol not listed is refused; a channel is never
/// opened, either way, on a link short of what its protocol needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    served: [(u16, Security); 8],
}

impl Default for Policy {
    fn default() -> Self {
        Self::none()
    }
}

impl Policy {
    /// Nothing served: every connection asked for is refused (the
    /// default until a profile is there).
    pub const fn none() -> Policy {
        Policy { served: [(0, Security::None); 8] }
    }

    /// Serves `psm` on links of `needs` or more (never less than the
    /// protocol's own floor, `floor`). False if eight are served already
    /// or the PSM is not a valid one.
    pub fn serve(&mut self, psm: u16, needs: Security) -> bool {
        if !psm_valid(psm) {
            return false;
        }
        let needs = needs.max(floor(psm));
        match self.served.iter_mut().find(|(p, _)| *p == psm || *p == 0) {
            Some(slot) => {
                *slot = (psm, needs);
                true
            }
            None => false,
        }
    }

    /// Whether `psm` is served here.
    pub fn serves(&self, psm: u16) -> bool {
        psm != 0 && self.served.iter().any(|(p, _)| *p == psm)
    }

    /// What a link must be for a channel to `psm`, either way.
    pub fn needs(&self, psm: u16) -> Security {
        self.served.iter().find(|(p, _)| *p == psm && psm != 0).map_or(floor(psm), |(_, n)| *n)
    }
}

/// The least any channel to `psm` may have, whatever a policy says: HID
/// (keyboards and mice) only on an authenticated, encrypted link -
/// unauthenticated input is how CVE-2023-45866 typed into hosts; SDP on
/// any link (it is how a device says what it is, before pairing); the
/// rest encrypted.
pub fn floor(psm: u16) -> Security {
    match psm {
        PSM_HID_CONTROL | PSM_HID_INTERRUPT => Security::Authenticated,
        PSM_SDP => Security::None,
        _ => Security::Encrypted,
    }
}

/// A PSM as the specification allows one: odd, its upper byte even.
pub fn psm_valid(psm: u16) -> bool {
    psm & 0x0001 == 1 && psm & 0x0100 == 0
}

/// LE's signalling commands (Core, volume 3, part A, 4.20-4.22).
pub mod le_code {
    pub const CONNECTION_PARAMETER_UPDATE_REQUEST: u8 = 0x12;
    pub const CONNECTION_PARAMETER_UPDATE_RESPONSE: u8 = 0x13;
    pub const CREDIT_BASED_CONNECTION_REQUEST: u8 = 0x14;
    pub const CREDIT_BASED_CONNECTION_RESPONSE: u8 = 0x15;
}

/// The fixed channels a host must answer on: LE's attribute protocol
/// (`CID_ATT`), and the security manager's on LE and on classic links.
pub const CID_SMP: u16 = 0x0006;
pub const CID_SMP_BREDR: u16 = 0x0007;

/// Links at once (a keyboard, a mouse, a headset, and one more).
pub const LINKS: usize = 4;

/// The longest PDU the host sends on a fixed channel (`send_fixed`): an
/// attribute protocol MTU of up to 247, the most one LE data packet of
/// 251 bytes carries with its L2CAP header.
pub const FIXED_MAX: usize = 247;
/// Channels at once, over every link.
pub const CHANNELS: usize = 16;
/// Requests of ours waiting for an answer, over every link: a request
/// that would be one more is not sent (the channel it is for is closed,
/// or not opened).
pub const PENDING: usize = 8;
/// Commands read from one signalling frame: the rest are skipped and
/// counted. A frame of 672 bytes could otherwise hold 168 four-byte
/// commands, each wanting an answer.
pub const COMMANDS_PER_FRAME: usize = 16;
/// The signalling channels' MTUs here (what this host takes in one
/// frame): classic's default, and LE's least.
pub const SIGNALLING_MTU: usize = 672;
pub const LE_SIGNALLING_MTU: usize = 23;
/// A channel's MTU here (the most this host takes in one frame), and the
/// least either side may ask for (Core, volume 3, part A, 5.1).
pub const MTU_IN: u16 = MTU_DEFAULT;
pub const MTU_MIN: u16 = 48;
/// How long a request of ours waits for its answer: 5 s (the
/// specification's RTX is 1 to 60 s), then the channel is given up.
pub const RTX: u64 = 500;

/// A connection asked for (bt-4's connect) could not be: why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No such link, or an LE link (only classic channels are asked for).
    NoLink,
    /// The PSM is not a valid one.
    BadPsm,
    /// The link is short of what the protocol needs.
    Insecure,
    /// Every channel, or every pending request, is in use.
    Busy,
    /// No such channel open, or (sending) longer than its MTU.
    NotOpen,
    TooLong,
}

/// What the engine says: frames to send, and what happened.
#[derive(Debug, PartialEq, Eq)]
pub enum Out<'a> {
    /// A whole L2CAP frame (header and all) to send on link `handle`: cut
    /// it into ACL packets with `fragment`.
    Frame { handle: u16, frame: &'a [u8] },
    /// A channel is open both ways: `mtu` is the most the other side
    /// takes in one frame.
    Opened { handle: u16, cid: u16, psm: u16, mtu: u16 },
    /// A channel is closed (by either side, by a link gone, by a request
    /// never answered, by a link's security lost).
    Closed { handle: u16, cid: u16, psm: u16 },
    /// A frame on an open channel, no longer than `MTU_IN`.
    Data { handle: u16, cid: u16, payload: &'a [u8] },
    /// A connection the other side asked for, refused, and why (one of
    /// the RESULT_ codes).
    Refused { handle: u16, psm: u16, result: u16 },
    /// A PDU on an LE fixed channel for the host's own protocols
    /// (bt-le-1): the security manager's (`CID_SMP`), on a link where
    /// pairing is allowed (`allow_pairing`); the attribute protocol's
    /// (`CID_ATT`) answers, notifications and indications, on a link with
    /// an attribute client (`att_client`).
    Fixed { handle: u16, cid: u16, payload: &'a [u8] },
}

/// What was dropped or refused, counted for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Frames on a channel not open, or of a kind not for that link.
    pub dropped: u32,
    /// Frames longer than the MTU they came on (signalling or data).
    pub over_mtu: u32,
    /// Commands past `COMMANDS_PER_FRAME`, or with identifier 0.
    pub skipped: u32,
    /// Requests of ours not sent: `PENDING` were waiting.
    pub busy: u32,
    /// Requests of ours never answered.
    pub timed_out: u32,
    /// Pairing asked for, and refused (no pairing is allowed yet).
    pub pairing_refused: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// We asked for it; the answer has not come.
    Connecting,
    /// Connected: each side's configuration is being agreed.
    Configuring,
    Open,
    /// We asked to close it, or gave up on it; told as closed already.
    Disconnecting,
}

#[derive(Clone, Copy, Debug)]
struct Channel {
    handle: u16,
    local: u16,
    remote: u16,
    psm: u16,
    state: State,
    /// Our configuration taken by the other side; theirs by us.
    ours_done: bool,
    theirs_done: bool,
    /// The most the other side takes in one frame.
    mtu_out: u16,
    /// What we ask the other side to send at most; lowered once if it
    /// will not take ours.
    mtu_in: u16,
    retried: bool,
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    handle: u16,
    identifier: u8,
    code: u8,
    local: u16,
    since: u64,
}

struct Link {
    handle: u16,
    le: bool,
    security: Security,
    reassembler: Reassembler,
    /// The security manager's PDUs go to the host (`Out::Fixed`), not
    /// refused here: the user asked to pair with this link's device.
    pairing: bool,
    /// The attribute protocol's answers and notifications go to the host:
    /// it reads this link's device's attributes (a keyboard's, HOGP).
    att_client: bool,
}

/// What a configuration request's options come to.
enum Options {
    /// Taken: the other side's MTU, if it said one.
    Taken(Option<u16>),
    /// A value refused, and the option that would be (result 1).
    Unacceptable([u8; 11], usize),
    /// Options not known and not hints: their types (result 3).
    Unknown([u8; 8], usize),
    /// Not options at all: one running past the end, a known one of the
    /// wrong length, or a continuation (result 2).
    Rejected,
}

/// Configuration responses' results.
const CONFIG_SUCCESS: u16 = 0;
const CONFIG_UNACCEPTABLE: u16 = 1;
const CONFIG_REJECTED: u16 = 2;
const CONFIG_UNKNOWN: u16 = 3;

/// Command Reject's reasons.
const REJECT_NOT_UNDERSTOOD: u16 = 0;
const REJECT_MTU_EXCEEDED: u16 = 1;
const REJECT_INVALID_CID: u16 = 2;

/// Every link's L2CAP: frames put together, the signalling answered and
/// asked, channels through their states, the fixed channels refused.
/// Frames to send come out through `out`, with what happened; nothing
/// here blocks or waits - time comes in as `now` (ticks), and `tick`
/// gives up on requests never answered.
pub struct Engine {
    links: [Option<Link>; LINKS],
    channels: [Option<Channel>; CHANNELS],
    pending: [Option<Pending>; PENDING],
    next_identifier: u8,
    pub policy: Policy,
    pub counts: Counts,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new(Policy::none())
    }
}

fn u16s(values: &[u16], out: &mut [u8]) -> usize {
    for (n, v) in values.iter().enumerate() {
        out[2 * n..2 * n + 2].copy_from_slice(&v.to_le_bytes());
    }
    2 * values.len()
}

impl Engine {
    pub fn new(policy: Policy) -> Engine {
        Engine { links: [const { None }; LINKS], channels: [None; CHANNELS], pending: [None; PENDING], next_identifier: 1, policy, counts: Counts::default() }
    }

    /// A link is up (HCI's connection complete): false if `LINKS` are up
    /// already (the host should then disconnect it).
    pub fn link_up(&mut self, handle: u16, le: bool) -> bool {
        if self.links.iter().flatten().any(|l| l.handle == handle) {
            return true;
        }
        match self.links.iter_mut().find(|l| l.is_none()) {
            Some(slot) => {
                *slot = Some(Link { handle, le, security: Security::None, reassembler: Reassembler::new(), pairing: false, att_client: false });
                true
            }
            None => false,
        }
    }

    /// A link is gone: every channel on it closed, every request on it
    /// forgotten.
    pub fn link_down(&mut self, handle: u16, out: &mut dyn FnMut(Out)) {
        for slot in self.links.iter_mut() {
            if slot.as_ref().is_some_and(|l| l.handle == handle) {
                *slot = None;
            }
        }
        for p in self.pending.iter_mut() {
            if p.is_some_and(|p| p.handle == handle) {
                *p = None;
            }
        }
        for slot in self.channels.iter_mut() {
            if let Some(c) = slot.filter(|c| c.handle == handle) {
                *slot = None;
                if c.state != State::Disconnecting {
                    out(Out::Closed { handle, cid: c.local, psm: c.psm });
                }
            }
        }
    }

    /// The link's security changed (encryption on or off; pairing's
    /// checks passed). Channels that need more than it now has are
    /// closed.
    pub fn set_security(&mut self, handle: u16, security: Security, now: u64, out: &mut dyn FnMut(Out)) {
        let Some(link) = self.links.iter_mut().flatten().find(|l| l.handle == handle) else { return };
        link.security = security;
        for at in 0..CHANNELS {
            if let Some(c) = self.channels[at].filter(|c| c.handle == handle && c.state != State::Disconnecting) {
                if self.policy.needs(c.psm) > security {
                    self.close(at, now, out);
                }
            }
        }
    }

    /// Whether the security manager's PDUs on LE link `handle` go to the
    /// host (`Out::Fixed`) or are refused here ("pairing not supported").
    /// False if there is no such LE link.
    pub fn allow_pairing(&mut self, handle: u16, on: bool) -> bool {
        match self.links.iter_mut().flatten().find(|l| l.handle == handle && l.le) {
            Some(link) => {
                link.pairing = on;
                true
            }
            None => false,
        }
    }

    /// Whether the attribute protocol's answers, notifications and
    /// indications on LE link `handle` go to the host (`Out::Fixed`).
    /// Requests from the other side are answered here either way (this
    /// host serves no attributes). False if there is no such LE link.
    pub fn att_client(&mut self, handle: u16, on: bool) -> bool {
        match self.links.iter_mut().flatten().find(|l| l.handle == handle && l.le) {
            Some(link) => {
                link.att_client = on;
                true
            }
            None => false,
        }
    }

    /// A PDU of the host's own on LE link `handle`'s fixed channel `cid`
    /// (`CID_SMP` while pairing is allowed, `CID_ATT` with an attribute
    /// client), as one frame. False, and nothing sent, for any other
    /// channel or link, or a PDU longer than `FIXED_MAX`.
    pub fn send_fixed(&mut self, handle: u16, cid: u16, payload: &[u8], out: &mut dyn FnMut(Out)) -> bool {
        let Some(link) = self.link(handle) else { return false };
        let allowed = link.le && ((cid == CID_SMP && link.pairing) || (cid == CID_ATT && link.att_client));
        if !allowed || payload.is_empty() || payload.len() > FIXED_MAX {
            return false;
        }
        Self::frame(handle, cid, payload, out);
        true
    }

    /// The link's security as known here.
    pub fn security(&self, handle: u16) -> Option<Security> {
        self.links.iter().flatten().find(|l| l.handle == handle).map(|l| l.security)
    }

    /// Channels in use (any state).
    pub fn channels_in_use(&self) -> usize {
        self.channels.iter().flatten().count()
    }

    /// Requests of ours waiting for an answer.
    pub fn pending_requests(&self) -> usize {
        self.pending.iter().flatten().count()
    }

    fn link(&self, handle: u16) -> Option<&Link> {
        self.links.iter().flatten().find(|l| l.handle == handle)
    }

    /// One ACL packet from link `handle`: put together, and the frame it
    /// completes acted on.
    pub fn receive(&mut self, packet: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let Some((handle, _, _)) = crate::acl_parse(packet) else { return };
        let Some(link) = self.links.iter_mut().flatten().find(|l| l.handle == handle) else {
            self.counts.dropped += 1;
            return;
        };
        let le = link.le;
        let mut frame = [0u8; 4 + FRAME_MAX];
        let Some(length) = link.reassembler.push(packet).map(|(_, whole)| {
            frame[..whole.len()].copy_from_slice(whole);
            whole.len()
        }) else {
            return;
        };
        let Some((cid, payload)) = parse(&frame[..length]) else { return };
        match (cid, le) {
            (CID_SIGNALLING, false) => self.signalling(handle, payload, now, out),
            (CID_LE_SIGNALLING, true) => self.le_signalling(handle, payload, out),
            (CID_ATT, true) => self.att(handle, payload, out),
            (CID_SMP, true) if self.link(handle).is_some_and(|l| l.pairing) => out(Out::Fixed { handle, cid, payload }),
            (CID_SMP, true) | (CID_SMP_BREDR, false) => self.smp(handle, cid, payload, out),
            (cid, false) if cid >= CID_DYNAMIC => {
                let open = self.channels.iter().flatten().any(|c| c.handle == handle && c.local == cid && c.state == State::Open);
                if !open {
                    self.counts.dropped += 1;
                } else if payload.len() > usize::from(MTU_IN) {
                    self.counts.over_mtu += 1;
                } else {
                    out(Out::Data { handle, cid, payload });
                }
            }
            _ => self.counts.dropped += 1,
        }
    }

    /// A frame of `cid` on link `handle`, out.
    fn frame(handle: u16, cid: u16, payload: &[u8], out: &mut dyn FnMut(Out)) {
        let mut frame = [0u8; 4 + FRAME_MAX];
        let n = payload.len().min(FRAME_MAX);
        frame[..4].copy_from_slice(&header(n as u16, cid));
        frame[4..4 + n].copy_from_slice(&payload[..n]);
        out(Out::Frame { handle, frame: &frame[..4 + n] });
    }

    /// One signalling command, alone in its frame (classic or LE).
    fn command(handle: u16, cid: u16, code: u8, identifier: u8, data: &[u8], out: &mut dyn FnMut(Out)) {
        let mut payload = [0u8; 4 + 64];
        let data = &data[..data.len().min(64)];
        let n = Signal::write(code, identifier, data, &mut payload);
        Self::frame(handle, cid, &payload[..n], out);
    }

    fn reject(handle: u16, cid: u16, identifier: u8, reason: u16, extra: &[u16], out: &mut dyn FnMut(Out)) {
        let mut data = [0u8; 6];
        let mut n = u16s(&[reason], &mut data);
        n += u16s(extra, &mut data[n..]);
        Self::command(handle, cid, code::COMMAND_REJECT, identifier, &data[..n], out);
    }

    /// The next identifier for a request of ours: never 0, never one
    /// still waiting.
    fn identifier(&mut self) -> u8 {
        loop {
            let id = self.next_identifier;
            self.next_identifier = if id == 255 { 1 } else { id + 1 };
            if !self.pending.iter().flatten().any(|p| p.identifier == id) {
                return id;
            }
        }
    }

    /// Sends a request of ours, remembered until answered: false (and
    /// counted) if `PENDING` are waiting already.
    fn request(&mut self, handle: u16, code: u8, local: u16, data: &[u8], now: u64, out: &mut dyn FnMut(Out)) -> bool {
        let Some(at) = self.pending.iter().position(Option::is_none) else {
            self.counts.busy += 1;
            return false;
        };
        let identifier = self.identifier();
        self.pending[at] = Some(Pending { handle, identifier, code, local, since: now });
        Self::command(handle, CID_SIGNALLING, code, identifier, data, out);
        true
    }

    /// Takes the request of ours `identifier` answers with `answer`: the
    /// request, if it was one of that kind on that link.
    fn answered(&mut self, handle: u16, identifier: u8, request: Option<u8>) -> Option<Pending> {
        let at = self.pending.iter().position(|p| p.is_some_and(|p| p.handle == handle && p.identifier == identifier && request.is_none_or(|c| c == p.code)))?;
        self.pending[at].take()
    }

    fn channel_at(&self, handle: u16, local: u16) -> Option<usize> {
        self.channels.iter().position(|c| c.is_some_and(|c| c.handle == handle && c.local == local))
    }

    /// A free local CID on the link.
    fn free_cid(&self, handle: u16) -> Option<u16> {
        (CID_DYNAMIC..CID_DYNAMIC + 2 * CHANNELS as u16).find(|&cid| !self.channels.iter().flatten().any(|c| c.handle == handle && c.local == cid))
    }

    /// Asks the other side for our configuration (our MTU).
    fn configure(&mut self, at: usize, now: u64, out: &mut dyn FnMut(Out)) -> bool {
        let Some(c) = self.channels[at] else { return false };
        self.request(c.handle, code::CONFIGURATION_REQUEST, c.local, &configure_mtu(c.remote, c.mtu_in), now, out)
    }

    fn maybe_open(&mut self, at: usize, out: &mut dyn FnMut(Out)) {
        if let Some(c) = self.channels[at].as_mut() {
            if c.state == State::Configuring && c.ours_done && c.theirs_done {
                c.state = State::Open;
                out(Out::Opened { handle: c.handle, cid: c.local, psm: c.psm, mtu: c.mtu_out });
            }
        }
    }

    /// Closes a channel: told as closed now; the other side asked to
    /// close it if it knows of it, the slot kept until it answers (or
    /// not, `RTX` later).
    fn close(&mut self, at: usize, now: u64, out: &mut dyn FnMut(Out)) {
        let Some(c) = self.channels[at] else { return };
        if c.state == State::Disconnecting {
            return;
        }
        out(Out::Closed { handle: c.handle, cid: c.local, psm: c.psm });
        // Its requests waiting are moot.
        for p in self.pending.iter_mut() {
            if p.is_some_and(|p| p.handle == c.handle && p.local == c.local) {
                *p = None;
            }
        }
        let mut data = [0u8; 4];
        u16s(&[c.remote, c.local], &mut data);
        if c.state != State::Connecting && self.request(c.handle, code::DISCONNECTION_REQUEST, c.local, &data, now, out) {
            if let Some(c) = self.channels[at].as_mut() {
                c.state = State::Disconnecting;
            }
        } else {
            self.channels[at] = None;
        }
    }

    /// Opens a channel to `psm` on classic link `handle` (bt-4 asks for
    /// none yet; HID will): its local CID. Refused if the link is short
    /// of what the protocol needs.
    pub fn connect(&mut self, handle: u16, psm: u16, now: u64, out: &mut dyn FnMut(Out)) -> Result<u16, Refusal> {
        let link = self.link(handle).filter(|l| !l.le).ok_or(Refusal::NoLink)?;
        if !psm_valid(psm) {
            return Err(Refusal::BadPsm);
        }
        if link.security < self.policy.needs(psm) {
            return Err(Refusal::Insecure);
        }
        let (Some(at), Some(local)) = (self.channels.iter().position(Option::is_none), self.free_cid(handle)) else {
            return Err(Refusal::Busy);
        };
        self.channels[at] = Some(Channel { handle, local, remote: 0, psm, state: State::Connecting, ours_done: false, theirs_done: false, mtu_out: MTU_DEFAULT, mtu_in: MTU_IN, retried: false });
        if !self.request(handle, code::CONNECTION_REQUEST, local, &connection_request(psm, local), now, out) {
            self.channels[at] = None;
            return Err(Refusal::Busy);
        }
        Ok(local)
    }

    /// Closes channel `cid` on link `handle`.
    pub fn disconnect(&mut self, handle: u16, cid: u16, now: u64, out: &mut dyn FnMut(Out)) {
        if let Some(at) = self.channel_at(handle, cid) {
            self.close(at, now, out);
        }
    }

    /// Sends `payload` on open channel `cid`: no longer than the other
    /// side takes.
    pub fn send(&mut self, handle: u16, cid: u16, payload: &[u8], out: &mut dyn FnMut(Out)) -> Result<(), Refusal> {
        let c = self.channel_at(handle, cid).and_then(|at| self.channels[at]).filter(|c| c.state == State::Open).ok_or(Refusal::NotOpen)?;
        if payload.len() > usize::from(c.mtu_out).min(FRAME_MAX) {
            return Err(Refusal::TooLong);
        }
        Self::frame(handle, c.remote, payload, out);
        Ok(())
    }

    /// Gives up on requests of ours unanswered for `RTX`: the channel
    /// they were for is closed.
    pub fn tick(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        for n in 0..PENDING {
            let Some(p) = self.pending[n].filter(|p| now.saturating_sub(p.since) > RTX) else { continue };
            self.pending[n] = None;
            self.counts.timed_out += 1;
            let Some(at) = self.channel_at(p.handle, p.local) else { continue };
            match self.channels[at].map(|c| c.state) {
                Some(State::Disconnecting) => self.channels[at] = None,
                Some(State::Connecting) => {
                    if let Some(c) = self.channels[at].take() {
                        out(Out::Closed { handle: c.handle, cid: c.local, psm: c.psm });
                    }
                }
                Some(_) => self.close(at, now, out),
                None => {}
            }
        }
    }

    /// Classic signalling (CID 1): every command answered or acted on,
    /// within the limits.
    fn signalling(&mut self, handle: u16, payload: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        if payload.len() > SIGNALLING_MTU {
            self.counts.over_mtu += 1;
            let identifier = payload.get(1).copied().filter(|&i| i != 0).unwrap_or(1);
            Self::reject(handle, CID_SIGNALLING, identifier, REJECT_MTU_EXCEEDED, &[SIGNALLING_MTU as u16], out);
            return;
        }
        let mut commands: [(u8, u8, usize, usize); COMMANDS_PER_FRAME] = [(0, 0, 0, 0); COMMANDS_PER_FRAME];
        let mut count = 0;
        let mut skipped = 0;
        let base = payload.as_ptr() as usize;
        Signal::each(payload, |s| {
            if count == COMMANDS_PER_FRAME || s.identifier == 0 {
                skipped += 1;
                return;
            }
            commands[count] = (s.code, s.identifier, s.data.as_ptr() as usize - base, s.data.len());
            count += 1;
        });
        self.counts.skipped += skipped;
        for &(code, identifier, at, length) in &commands[..count] {
            self.signal(handle, code, identifier, &payload[at..at + length], now, out);
        }
    }

    fn signal(&mut self, handle: u16, code: u8, identifier: u8, data: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let short = |n: usize| data.len() < n;
        match code {
            code::CONNECTION_REQUEST if !short(4) => self.connection_request(handle, identifier, u16_at(data, 0).unwrap_or(0), u16_at(data, 2).unwrap_or(0), now, out),
            code::CONFIGURATION_REQUEST if !short(4) => self.configuration_request(handle, identifier, data, out),
            code::DISCONNECTION_REQUEST if !short(4) => {
                let (local, remote) = (u16_at(data, 0).unwrap_or(0), u16_at(data, 2).unwrap_or(0));
                match self.channels.iter().position(|c| c.is_some_and(|c| c.handle == handle && c.local == local && c.remote == remote)) {
                    Some(at) => {
                        let mut answer = [0u8; 4];
                        u16s(&[local, remote], &mut answer);
                        Self::command(handle, CID_SIGNALLING, code::DISCONNECTION_RESPONSE, identifier, &answer, out);
                        if let Some(c) = self.channels[at].take() {
                            if c.state != State::Disconnecting {
                                out(Out::Closed { handle, cid: c.local, psm: c.psm });
                            }
                        }
                        for p in self.pending.iter_mut() {
                            if p.is_some_and(|p| p.handle == handle && p.local == local) {
                                *p = None;
                            }
                        }
                    }
                    None => Self::reject(handle, CID_SIGNALLING, identifier, REJECT_INVALID_CID, &[local, remote], out),
                }
            }
            code::CONNECTION_RESPONSE if !short(8) => self.connection_response(handle, identifier, data, now, out),
            code::CONFIGURATION_RESPONSE if !short(6) => self.configuration_response(handle, identifier, data, now, out),
            code::DISCONNECTION_RESPONSE if !short(4) => {
                if let Some(p) = self.answered(handle, identifier, Some(code::DISCONNECTION_REQUEST)) {
                    if let Some(at) = self.channel_at(handle, p.local) {
                        self.channels[at] = None;
                    }
                }
            }
            code::COMMAND_REJECT => {
                if let Some(p) = self.answered(handle, identifier, None) {
                    if let Some(at) = self.channel_at(handle, p.local) {
                        match p.code {
                            code::DISCONNECTION_REQUEST => self.channels[at] = None,
                            code::CONNECTION_REQUEST => {
                                if let Some(c) = self.channels[at].take() {
                                    out(Out::Closed { handle, cid: c.local, psm: c.psm });
                                }
                            }
                            _ => self.close(at, now, out),
                        }
                    }
                }
            }
            code::ECHO_REQUEST => {
                // What fits in the least MTU a peer may have (48).
                let echoed = &data[..data.len().min(usize::from(MTU_MIN) - 4)];
                Self::command(handle, CID_SIGNALLING, code::ECHO_RESPONSE, identifier, echoed, out);
            }
            code::INFORMATION_REQUEST if !short(2) => {
                let kind = u16_at(data, 0).unwrap_or(0);
                let [a, b] = kind.to_le_bytes();
                let answer: &[u8] = match kind {
                    // Connectionless MTU: the default.
                    1 => &[a, b, 0, 0, 0xA0, 0x02],
                    // Extended features: none.
                    2 => &[a, b, 0, 0, 0, 0, 0, 0],
                    // Fixed channels: signalling only.
                    3 => &[a, b, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0],
                    // Not supported (result 1).
                    _ => &[a, b, 1, 0],
                };
                Self::command(handle, CID_SIGNALLING, code::INFORMATION_RESPONSE, identifier, answer, out);
            }
            code::ECHO_RESPONSE | code::INFORMATION_RESPONSE => {}
            // Not understood, or too short for what it says it is.
            _ => Self::reject(handle, CID_SIGNALLING, identifier, REJECT_NOT_UNDERSTOOD, &[], out),
        }
    }

    fn connection_request(&mut self, handle: u16, identifier: u8, psm: u16, remote: u16, now: u64, out: &mut dyn FnMut(Out)) {
        let security = self.link(handle).map_or(Security::None, |l| l.security);
        let taken = self.channels.iter().flatten().any(|c| c.handle == handle && c.remote == remote);
        let slot = self.channels.iter().position(Option::is_none);
        let local = self.free_cid(handle);
        let result = if remote < CID_DYNAMIC {
            RESULT_INVALID_SOURCE_CID
        } else if taken {
            RESULT_SOURCE_CID_TAKEN
        } else if !psm_valid(psm) || !self.policy.serves(psm) {
            RESULT_PSM_NOT_SUPPORTED
        } else if security < self.policy.needs(psm) {
            RESULT_SECURITY_BLOCK
        } else if slot.is_none() || local.is_none() || self.pending.iter().all(Option::is_some) {
            RESULT_NO_RESOURCES
        } else {
            RESULT_SUCCESS
        };
        let local = if result == RESULT_SUCCESS { local.unwrap_or(0) } else { 0 };
        let mut answer = [0u8; 8];
        u16s(&[local, remote, result, 0], &mut answer);
        Self::command(handle, CID_SIGNALLING, code::CONNECTION_RESPONSE, identifier, &answer, out);
        if result != RESULT_SUCCESS {
            out(Out::Refused { handle, psm, result });
            return;
        }
        let Some(at) = slot else { return };
        self.channels[at] = Some(Channel { handle, local, remote, psm, state: State::Configuring, ours_done: false, theirs_done: false, mtu_out: MTU_DEFAULT, mtu_in: MTU_IN, retried: false });
        if !self.configure(at, now, out) {
            self.close(at, now, out);
        }
    }

    fn connection_response(&mut self, handle: u16, identifier: u8, data: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let (remote, local, result) = (u16_at(data, 0).unwrap_or(0), u16_at(data, 2).unwrap_or(0), u16_at(data, 4).unwrap_or(0));
        let Some(p) = self.pending.iter().flatten().copied().find(|p| p.handle == handle && p.identifier == identifier && p.code == code::CONNECTION_REQUEST) else { return };
        if p.local != local {
            return;
        }
        let Some(at) = self.channel_at(handle, local) else { return };
        if result == RESULT_PENDING {
            // Still waiting: the request stays, its time running.
            return;
        }
        let _ = self.answered(handle, identifier, Some(code::CONNECTION_REQUEST));
        let taken = self.channels.iter().flatten().any(|c| c.handle == handle && c.remote == remote);
        if result != RESULT_SUCCESS || remote < CID_DYNAMIC || taken {
            if let Some(c) = self.channels[at].take() {
                out(Out::Closed { handle, cid: c.local, psm: c.psm });
            }
            return;
        }
        if let Some(c) = self.channels[at].as_mut() {
            c.remote = remote;
            c.state = State::Configuring;
        }
        if !self.configure(at, now, out) {
            self.close(at, now, out);
        }
    }

    fn configuration_request(&mut self, handle: u16, identifier: u8, data: &[u8], out: &mut dyn FnMut(Out)) {
        let (local, flags) = (u16_at(data, 0).unwrap_or(0), u16_at(data, 2).unwrap_or(0));
        let Some(at) = self.channels.iter().position(|c| c.is_some_and(|c| c.handle == handle && c.local == local && matches!(c.state, State::Configuring | State::Open))) else {
            Self::reject(handle, CID_SIGNALLING, identifier, REJECT_INVALID_CID, &[local, 0], out);
            return;
        };
        let Some(c) = self.channels[at] else { return };
        // A configuration in several requests (the continuation flag) is
        // not put together here: refused whole.
        let options = if flags & 1 != 0 { Options::Rejected } else { read_options(&data[4..]) };
        let mut answer = [0u8; 6 + 11];
        let mut n = u16s(&[c.remote, 0], &mut answer);
        let result = match options {
            Options::Taken(mtu) => {
                if let Some(c) = self.channels[at].as_mut() {
                    c.mtu_out = mtu.unwrap_or(MTU_DEFAULT).min(FRAME_MAX as u16);
                    c.theirs_done = true;
                }
                CONFIG_SUCCESS
            }
            Options::Unacceptable(option, length) => {
                n += u16s(&[CONFIG_UNACCEPTABLE], &mut answer[n..]);
                answer[n..n + length].copy_from_slice(&option[..length]);
                n += length;
                Self::command(handle, CID_SIGNALLING, code::CONFIGURATION_RESPONSE, identifier, &answer[..n], out);
                return;
            }
            Options::Unknown(types, count) => {
                n += u16s(&[CONFIG_UNKNOWN], &mut answer[n..]);
                let count = count.min(answer.len() - n);
                answer[n..n + count].copy_from_slice(&types[..count]);
                n += count;
                Self::command(handle, CID_SIGNALLING, code::CONFIGURATION_RESPONSE, identifier, &answer[..n], out);
                return;
            }
            Options::Rejected => CONFIG_REJECTED,
        };
        n += u16s(&[result], &mut answer[n..]);
        Self::command(handle, CID_SIGNALLING, code::CONFIGURATION_RESPONSE, identifier, &answer[..n], out);
        self.maybe_open(at, out);
    }

    fn configuration_response(&mut self, handle: u16, identifier: u8, data: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let (local, result) = (u16_at(data, 0).unwrap_or(0), u16_at(data, 4).unwrap_or(0));
        let Some(p) = self.pending.iter().flatten().copied().find(|p| p.handle == handle && p.identifier == identifier && p.code == code::CONFIGURATION_REQUEST) else { return };
        if p.local != local {
            return;
        }
        let _ = self.answered(handle, identifier, Some(code::CONFIGURATION_REQUEST));
        let Some(at) = self.channel_at(handle, local) else { return };
        let Some(c) = self.channels[at] else { return };
        match result {
            CONFIG_SUCCESS => {
                if let Some(c) = self.channels[at].as_mut() {
                    c.ours_done = true;
                }
                self.maybe_open(at, out);
            }
            // Our MTU too much for it: once, the one it proposes, if that
            // is one this host takes.
            CONFIG_UNACCEPTABLE if !c.retried => {
                // The response's options read as a request's are: after
                // four bytes (its CID and flags; here its result follows).
                let mut with = [0u8; 4 + 64];
                let length = (data.len() - 6).min(64);
                with[4..4 + length].copy_from_slice(&data[6..6 + length]);
                match mtu_of(&with[..4 + length]).filter(|m| (MTU_MIN..=MTU_IN).contains(m)) {
                    Some(mtu) => {
                        if let Some(c) = self.channels[at].as_mut() {
                            c.mtu_in = mtu;
                            c.retried = true;
                        }
                        if !self.configure(at, now, out) {
                            self.close(at, now, out);
                        }
                    }
                    None => self.close(at, now, out),
                }
            }
            _ => self.close(at, now, out),
        }
    }

    /// LE signalling (CID 5): parameter updates and credit-based channels
    /// refused, the rest rejected; within LE's signalling MTU.
    fn le_signalling(&mut self, handle: u16, payload: &[u8], out: &mut dyn FnMut(Out)) {
        if payload.len() > LE_SIGNALLING_MTU {
            self.counts.over_mtu += 1;
            let identifier = payload.get(1).copied().filter(|&i| i != 0).unwrap_or(1);
            Self::reject(handle, CID_LE_SIGNALLING, identifier, REJECT_MTU_EXCEEDED, &[LE_SIGNALLING_MTU as u16], out);
            return;
        }
        let mut count = 0;
        Signal::each(payload, |s| {
            if count == COMMANDS_PER_FRAME || s.identifier == 0 {
                self.counts.skipped += 1;
                return;
            }
            count += 1;
            match s.code {
                // This host is the central: it keeps the parameters it set.
                le_code::CONNECTION_PARAMETER_UPDATE_REQUEST if s.data.len() == 8 => {
                    Self::command(handle, CID_LE_SIGNALLING, le_code::CONNECTION_PARAMETER_UPDATE_RESPONSE, s.identifier, &[1, 0], out)
                }
                // No LE channel is served: "LE_PSM not supported".
                le_code::CREDIT_BASED_CONNECTION_REQUEST if s.data.len() == 10 => {
                    Self::command(handle, CID_LE_SIGNALLING, le_code::CREDIT_BASED_CONNECTION_RESPONSE, s.identifier, &[0, 0, 0, 0, 0, 0, 0, 0, 2, 0], out)
                }
                code::DISCONNECTION_REQUEST if s.data.len() == 4 => {
                    let (local, remote) = (u16_at(s.data, 0).unwrap_or(0), u16_at(s.data, 2).unwrap_or(0));
                    Self::reject(handle, CID_LE_SIGNALLING, s.identifier, REJECT_INVALID_CID, &[local, remote], out);
                }
                code::COMMAND_REJECT | le_code::CONNECTION_PARAMETER_UPDATE_RESPONSE | le_code::CREDIT_BASED_CONNECTION_RESPONSE | code::DISCONNECTION_RESPONSE => {}
                _ => Self::reject(handle, CID_LE_SIGNALLING, s.identifier, REJECT_NOT_UNDERSTOOD, &[], out),
            }
        });
    }

    /// The security manager's channel: pairing asked for by the other
    /// side is refused ("pairing not supported") - this host pairs only
    /// when the user opens a window for one device (bt-5, bt-6), never
    /// because a device asked.
    fn smp(&mut self, handle: u16, cid: u16, payload: &[u8], out: &mut dyn FnMut(Out)) {
        const PAIRING_REQUEST: u8 = 0x01;
        const PAIRING_FAILED: u8 = 0x05;
        const SECURITY_REQUEST: u8 = 0x0B;
        const PAIRING_NOT_SUPPORTED: u8 = 0x05;
        if matches!(payload.first(), Some(&PAIRING_REQUEST) | Some(&SECURITY_REQUEST)) {
            self.counts.pairing_refused += 1;
            Self::frame(handle, cid, &[PAIRING_FAILED, PAIRING_NOT_SUPPORTED], out);
        }
    }

    /// The attribute protocol's channel: this host serves no attributes.
    /// Its MTU exchange is answered with the least (23); every other
    /// request with "request not supported"; an indication confirmed;
    /// commands and notifications dropped.
    fn att(&mut self, handle: u16, payload: &[u8], out: &mut dyn FnMut(Out)) {
        const ERROR_RESPONSE: u8 = 0x01;
        const EXCHANGE_MTU_REQUEST: u8 = 0x02;
        const EXCHANGE_MTU_RESPONSE: u8 = 0x03;
        const INDICATION: u8 = 0x1D;
        const CONFIRMATION: u8 = 0x1E;
        const REQUEST_NOT_SUPPORTED: u8 = 0x06;
        let Some(&opcode) = payload.first() else { return };
        let client = self.link(handle).is_some_and(|l| l.att_client);
        match opcode {
            // What a client is sent (Core, volume 3, part F, 3.4): the
            // answers to its requests (each odd), and the server's
            // notifications and indications - to the host's client, when
            // there is one. An indication is confirmed by the client.
            0x01 | 0x03 | 0x05 | 0x07 | 0x09 | 0x0B | 0x0D | 0x0F | 0x11 | 0x13 | 0x17 | 0x19 | 0x1B | 0x1D | 0x21 | 0x23 | 0x25 if client => {
                out(Out::Fixed { handle, cid: CID_ATT, payload })
            }
            EXCHANGE_MTU_REQUEST => Self::frame(handle, CID_ATT, &[EXCHANGE_MTU_RESPONSE, 23, 0], out),
            INDICATION => Self::frame(handle, CID_ATT, &[CONFIRMATION], out),
            // The requests a server is asked (Core, volume 3, part F,
            // 3.4.8): each wants an answer.
            0x04 | 0x06 | 0x08 | 0x0A | 0x0C | 0x0E | 0x10 | 0x12 | 0x16 | 0x18 | 0x20 => {
                Self::frame(handle, CID_ATT, &[ERROR_RESPONSE, opcode, 0, 0, REQUEST_NOT_SUPPORTED], out)
            }
            _ => self.counts.dropped += 1,
        }
    }
}

/// A configuration request's options (after its CID and flags), read
/// strictly: every option whole, a known one of exactly its length.
fn read_options(options: &[u8]) -> Options {
    let mut mtu = None;
    let mut unknown = [0u8; 8];
    let mut unknowns = 0;
    let mut at = 0;
    while at < options.len() {
        let (Some(&kind), Some(&length)) = (options.get(at), options.get(at + 1)) else { return Options::Rejected };
        let length = usize::from(length);
        let Some(value) = options.get(at + 2..at + 2 + length) else { return Options::Rejected };
        let hint = kind & 0x80 != 0;
        match (kind & 0x7F, length) {
            (1, 2) => {
                let v = u16::from_le_bytes([value[0], value[1]]);
                if v < MTU_MIN {
                    let [a, b] = MTU_MIN.to_le_bytes();
                    let mut option = [0u8; 11];
                    option[..4].copy_from_slice(&[1, 2, a, b]);
                    return Options::Unacceptable(option, 4);
                }
                mtu = Some(v);
            }
            // Flush timeout, quality of service, frame check: taken (the
            // basic mode has no use for them).
            (2, 2) | (3, 22) | (5, 1) => {}
            // Retransmission and flow control: only the basic mode.
            (4, 9) => {
                if value[0] != 0 {
                    let mut option = [0u8; 11];
                    option[..2].copy_from_slice(&[4, 9]);
                    return Options::Unacceptable(option, 11);
                }
            }
            (1..=5, _) => return Options::Rejected,
            _ if hint => {}
            (kind, _) => {
                if unknowns < unknown.len() {
                    unknown[unknowns] = kind;
                    unknowns += 1;
                }
            }
        }
        at += 2 + length;
    }
    if unknowns > 0 {
        return Options::Unknown(unknown, unknowns);
    }
    Options::Taken(mtu)
}
