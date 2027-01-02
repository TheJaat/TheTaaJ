//! DHCP's client half (K30, TheTaaJ net-2): asking the network for an
//! address (RFC 2131), as bytes - and, since dhcp-renew-1, keeping it:
//! the lease's whole life (`Client`), by a clock it is given. The
//! network service sends what it says and hands it what comes; nothing
//! here knows of cards or clocks.
//!
//! The exchange is four messages, all UDP between port 68 (the client)
//! and 67 (the server), the client's from 0.0.0.0 to everyone, as it has
//! no address yet:
//!
//!   DISCOVER  "is there an address for this card?"
//!   OFFER     a server's answer: this one (yiaddr), from me (option 54)
//!   REQUEST   "I take that one, from that server"
//!   ACK       it is yours, with the network's mask, router and name
//!             server, for so many seconds (or NAK: start again)
//!
//! Each message is BOOTP's 236 bytes, a four-byte "magic cookie", and
//! options (a kind, a length, that many bytes). The client sets BOOTP's
//! "broadcast" flag: answers come to everyone, since a card with no
//! address could not take one sent to the address being offered.
//!
//! A lease is for so many seconds (RFC 2131 4.4.5). At T1 - half of it,
//! unless the server said otherwise (option 58) - the client asks the
//! server that gave it for more, to it alone (RENEWING: a REQUEST from
//! its address, `ciaddr`, naming neither address nor server). At T2 -
//! seven eighths, or option 59 - any server may answer (REBINDING: the
//! same REQUEST to everyone). At the end, nobody having answered, the
//! address is gone: the machine must stop using it and ask for one from
//! the start. A NAK at any point ends the lease at once. A card whose
//! link comes back asks to keep what it has (INIT-REBOOT: a REQUEST
//! naming the address, option 50, to everyone, RFC 2131 3.2): an ACK
//! keeps it, a NAK - another network - ends it, silence keeps it too.

use crate::Ipv4;

pub const CLIENT_PORT: u16 = 68;
pub const SERVER_PORT: u16 = 67;

const BOOTREQUEST: u8 = 1;
const BOOTREPLY: u8 = 2;
const ETHERNET: u8 = 1;
const BROADCAST_FLAG: u16 = 0x8000;
const COOKIE: [u8; 4] = [99, 130, 83, 99];
const FIXED: usize = 236;

// Options.
const PAD: u8 = 0;
const SUBNET_MASK: u8 = 1;
const ROUTER: u8 = 3;
const DNS: u8 = 6;
/// The network's time servers (K156).
const NTP: u8 = 42;
const REQUESTED_ADDRESS: u8 = 50;
const LEASE_TIME: u8 = 51;
const MESSAGE_TYPE: u8 = 53;
const SERVER_ID: u8 = 54;
const PARAMETERS: u8 = 55;
/// T1 and T2, in seconds from the lease's start (RFC 2132 9.11, 9.12).
const RENEWAL_TIME: u8 = 58;
const REBINDING_TIME: u8 = 59;
const END: u8 = 255;

/// What the client asks the server to say.
const ASKED: [u8; 7] = [SUBNET_MASK, ROUTER, DNS, NTP, LEASE_TIME, RENEWAL_TIME, REBINDING_TIME];

// Message types.
const DISCOVER: u8 = 1;
const OFFER: u8 = 2;
const REQUEST: u8 = 3;
const ACK: u8 = 5;
const NAK: u8 = 6;

/// The most a message here is: what is written, and the room a reply's
/// options may take that is read.
pub const MESSAGE_MAX: usize = 576;

/// A lease for ever: 0xffffffff seconds (RFC 2132 9.2). Also what an
/// ACK without a lease time is taken for, as dhcpcd takes it - RFC 2131
/// says an ACK must have one; a server that leaves it out has not said
/// when the lease ends.
pub const INFINITE: u32 = u32::MAX;

/// The shortest lease taken as given, in seconds (dhcpcd's floor): a
/// lease of 0 or 1 s would have the client asking again and again.
pub const LEASE_MIN: u32 = 20;

/// What a server gave: an address, and what the network is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    pub address: Ipv4,
    /// Leading bits of the mask (24 for 255.255.255.0).
    pub prefix: u8,
    pub router: Option<Ipv4>,
    pub dns: Option<Ipv4>,
    /// The first time server the network names (K156).
    pub ntp: Option<Ipv4>,
    pub server: Ipv4,
    /// How long it is this machine's, in seconds; INFINITE for ever.
    pub seconds: u32,
    /// T1 and T2, if the server said them (options 58 and 59).
    pub renew: Option<u32>,
    pub rebind: Option<u32>,
}

/// A server's answer, as far as this client cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// `address`, offered by `server`.
    Offer { address: Ipv4, server: Ipv4 },
    Ack(Lease),
    Nak,
}

/// BOOTP's fixed part and the cookie. `ciaddr`: the client's address if
/// it has one it may use (RENEWING, REBINDING) - answered to it, so no
/// broadcast flag - else 0.0.0.0 and the flag.
fn header(out: &mut [u8], mac: [u8; 6], xid: u32, ciaddr: Ipv4) -> usize {
    out[..FIXED + 4].fill(0);
    out[0] = BOOTREQUEST;
    out[1] = ETHERNET;
    out[2] = 6;
    out[4..8].copy_from_slice(&xid.to_be_bytes());
    if ciaddr == Ipv4::NONE {
        out[10..12].copy_from_slice(&BROADCAST_FLAG.to_be_bytes());
    }
    out[12..16].copy_from_slice(&ciaddr.0);
    out[28..34].copy_from_slice(&mac);
    out[FIXED..FIXED + 4].copy_from_slice(&COOKIE);
    FIXED + 4
}

/// Appends option `kind` with `value`.
fn option(out: &mut [u8], at: usize, kind: u8, value: &[u8]) -> usize {
    out[at] = kind;
    out[at + 1] = value.len() as u8;
    out[at + 2..at + 2 + value.len()].copy_from_slice(value);
    at + 2 + value.len()
}

/// Ends the options, and pads to 300 bytes, which some servers want.
fn end(out: &mut [u8], at: usize) -> usize {
    out[at] = END;
    let length = (at + 1).max(300);
    out[at + 1..length].fill(PAD);
    length
}

/// A DISCOVER from the card `mac`: its length in `out` (at least
/// MESSAGE_MAX bytes).
pub fn discover(out: &mut [u8], mac: [u8; 6], xid: u32) -> usize {
    let at = header(out, mac, xid, Ipv4::NONE);
    let at = option(out, at, MESSAGE_TYPE, &[DISCOVER]);
    let at = option(out, at, PARAMETERS, &ASKED);
    end(out, at)
}

/// A REQUEST taking `address` from `server` (SELECTING's answer).
pub fn request(out: &mut [u8], mac: [u8; 6], xid: u32, address: Ipv4, server: Ipv4) -> usize {
    let at = header(out, mac, xid, Ipv4::NONE);
    let at = option(out, at, MESSAGE_TYPE, &[REQUEST]);
    let at = option(out, at, REQUESTED_ADDRESS, &address.0);
    let at = option(out, at, SERVER_ID, &server.0);
    let at = option(out, at, PARAMETERS, &ASKED);
    end(out, at)
}

/// A REQUEST for more of the lease on `address` (RENEWING, REBINDING:
/// RFC 2131 4.3.2): from the address, in `ciaddr`, naming neither it
/// nor a server.
pub fn renew(out: &mut [u8], mac: [u8; 6], xid: u32, address: Ipv4) -> usize {
    let at = header(out, mac, xid, address);
    let at = option(out, at, MESSAGE_TYPE, &[REQUEST]);
    let at = option(out, at, PARAMETERS, &ASKED);
    end(out, at)
}

/// A REQUEST to keep `address` after the link was away (INIT-REBOOT):
/// from 0.0.0.0, the address in option 50, no server named.
pub fn reboot(out: &mut [u8], mac: [u8; 6], xid: u32, address: Ipv4) -> usize {
    let at = header(out, mac, xid, Ipv4::NONE);
    let at = option(out, at, MESSAGE_TYPE, &[REQUEST]);
    let at = option(out, at, REQUESTED_ADDRESS, &address.0);
    let at = option(out, at, PARAMETERS, &ASKED);
    end(out, at)
}

/// A server's message, if it is a reply to this card's `xid`.
pub fn parse(data: &[u8], mac: [u8; 6], xid: u32) -> Option<Reply> {
    if data.len() < FIXED + 4 || data[0] != BOOTREPLY || data[4..8] != xid.to_be_bytes() || data[28..34] != mac || data[FIXED..FIXED + 4] != COOKIE {
        return None;
    }
    let address = Ipv4([data[16], data[17], data[18], data[19]]);
    let (mut kind, mut mask, mut router, mut dns, mut ntp, mut server) = (None, None, None, None, None, None);
    let (mut seconds, mut renew, mut rebind) = (None, None, None);
    let four = |value: &[u8]| value.get(..4).map(|v| Ipv4([v[0], v[1], v[2], v[3]]));
    let number = |value: &[u8]| value.get(..4).map(|v| u32::from_be_bytes([v[0], v[1], v[2], v[3]]));
    let mut at = FIXED + 4;
    while at < data.len() {
        match data[at] {
            PAD => at += 1,
            END => break,
            code => {
                let length = usize::from(*data.get(at + 1)?);
                let value = data.get(at + 2..at + 2 + length)?;
                match code {
                    MESSAGE_TYPE => kind = value.first().copied(),
                    SUBNET_MASK => mask = four(value),
                    ROUTER => router = four(value),
                    DNS => dns = four(value),
                    NTP => ntp = four(value),
                    SERVER_ID => server = four(value),
                    LEASE_TIME => seconds = number(value),
                    RENEWAL_TIME => renew = number(value),
                    REBINDING_TIME => rebind = number(value),
                    _ => {}
                }
                at += 2 + length;
            }
        }
    }
    match kind? {
        // A server named 0.0.0.0 or everyone is none: RENEWING could
        // not send to it.
        OFFER | ACK if matches!(server, Some(Ipv4::NONE | Ipv4::BROADCAST)) => None,
        OFFER => Some(Reply::Offer { address, server: server? }),
        ACK => {
            // A mask is leading ones; anything else is not one.
            let mask = u32::from_be_bytes(mask.unwrap_or(Ipv4([255, 255, 255, 0])).0);
            let prefix = mask.leading_ones() as u8;
            if mask.checked_shl(u32::from(prefix)).unwrap_or(0) != 0 {
                return None;
            }
            // No address is no lease (an ACK to an INFORM, which this
            // client never sends), and neither is everyone's.
            if address == Ipv4::NONE || address == Ipv4::BROADCAST {
                return None;
            }
            let seconds = seconds.unwrap_or(INFINITE);
            Some(Reply::Ack(Lease { address, prefix, router, dns, ntp, server: server?, seconds, renew, rebind }))
        }
        NAK => Some(Reply::Nak),
        _ => None,
    }
}

/// Where the client is in RFC 2131's figure 5.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// No lease, about to DISCOVER.
    Init,
    /// DISCOVERs sent, waiting for an OFFER.
    Selecting,
    /// An offer taken: its REQUEST sent, waiting for the ACK.
    Requesting,
    /// The link came back: asking to keep the lease (INIT-REBOOT).
    Rebooting,
    /// A lease, and nothing to do until T1.
    Bound,
    /// Past T1: asking its server for more.
    Renewing,
    /// Past T2: asking any server for more.
    Rebinding,
}

/// Why a lease was lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Its time ran out with no server answering.
    Expired,
    /// A server said no (a NAK).
    Refused,
}

/// What the network service must do about the lease.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A lease taken - after an OFFER, renewed, rebound or kept over the
    /// link's coming back. `before` is the lease it replaces: None for a
    /// machine that had none; its address may be another than `lease`'s.
    Bound { lease: Lease, before: Option<Lease> },
    /// The lease is over: its address, routes and name server must go.
    /// Discovery starts again at once.
    Lost { lease: Lease, why: Why },
    /// The link came back and no server answered the INIT-REBOOT: the
    /// lease is kept for what is left of it (RFC 2131 3.2).
    Kept(Lease),
}

/// A message for the network service to send, written in the buffer
/// `poll` was given: `length` bytes from port 68 to port 67 of `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Send {
    pub to: Ipv4,
    pub length: usize,
}

/// What a `poll` says: at most one of each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Poll {
    pub event: Option<Event>,
    pub send: Option<Send>,
}

/// How many times a REQUEST is sent in REQUESTING and REBOOTING before
/// the client gives up on it: back to discovery, or to the lease it had.
pub const REQUEST_TRIES: u32 = 3;
/// SELECTING's, REQUESTING's and REBOOTING's first wait for an answer,
/// doubled each time to 64 s, each give or take a second at random (RFC
/// 2131 4.1).
const FIRST_WAIT: u64 = 4_000;
const LONGEST_WAIT: u64 = 64_000;
const JITTER: u64 = 1_000;
/// After a NAK, discovery waits 1 s, then 2, 4 ... up to a minute for
/// NAKs in a row (as dhcpcd): a server or relay that refuses every
/// REQUEST would otherwise have DISCOVER, REQUEST and NAK go round at
/// its pace (the second review of dhcp-renew-1).
const REFUSED_WAIT: u64 = 1_000;
const REFUSED_LONGEST: u64 = 60_000;
/// RENEWING's and REBINDING's waits: half of what is left until T2 or
/// the end, but not less than a minute (RFC 2131 4.4.5) - and never
/// past T2 or the end themselves.
const SHORTEST_RENEW_WAIT: u64 = 60_000;

/// The shortest T1 or T2 a server's options may set, in ms: half of
/// LEASE_MIN, what the defaults give the shortest lease.
const TIMER_MIN: u64 = LEASE_MIN as u64 * 1000 / 2;

/// The lease's times, in the clock's milliseconds: when to renew, to
/// rebind, and when it is over. u64::MAX for never.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Times {
    pub renew: u64,
    pub rebind: u64,
    pub expiry: u64,
}

impl Times {
    const NEVER: Times = Times { renew: u64::MAX, rebind: u64::MAX, expiry: u64::MAX };

    /// `lease`'s times counted from `start` (RFC 2131 4.4.1: the moment
    /// the REQUEST it answers was sent). T1 and T2 as the server said
    /// them if they are in order - T1 before T2 before the end - and not
    /// under TIMER_MIN, else
    /// 0.5 and 0.875 of the lease (dhcpcd does the same with ones that
    /// are not). The lease at least LEASE_MIN; INFINITE is never.
    pub fn of(lease: &Lease, start: u64) -> Times {
        if lease.seconds == INFINITE {
            return Times::NEVER;
        }
        let whole = u64::from(lease.seconds.max(LEASE_MIN)) * 1000;
        let given = |seconds: Option<u32>| seconds.map(|seconds| u64::from(seconds) * 1000);
        // (A T1 or T2 under TIMER_MIN is not taken: a server saying 0
        // would have the client asking again the moment each ACK came -
        // a flood at the server's pace. The review of dhcp-renew-1.)
        let rebind = given(lease.rebind).filter(|&t2| (TIMER_MIN..whole).contains(&t2)).unwrap_or(whole * 7 / 8);
        let renew = given(lease.renew).filter(|&t1| TIMER_MIN <= t1 && t1 < rebind).unwrap_or(whole / 2).min(rebind);
        Times { renew: start.saturating_add(renew), rebind: start.saturating_add(rebind), expiry: start.saturating_add(whole) }
    }
}

/// The client for one card: its state, its lease and when it next has
/// something to do. Its clock is the caller's milliseconds (`now`):
/// anything that only goes forward.
#[derive(Clone, Debug)]
pub struct Client {
    mac: [u8; 6],
    state: State,
    /// This exchange's number (random: K29).
    xid: u32,
    lease: Option<Lease>,
    /// When the lease's times count from.
    start: u64,
    times: Times,
    /// When this exchange's first REQUEST went: the next lease's start.
    asked: u64,
    /// SELECTING's choice: the address and the server that offered it.
    offered: Option<(Ipv4, Ipv4)>,
    /// When to send again; u64::MAX for not until a timer says.
    next: u64,
    /// Sent so far in this exchange.
    tries: u32,
    /// NAKs in a row since the last lease: the wait before DISCOVER
    /// after one doubles with each (REFUSED_WAIT).
    refused: u32,
    /// For xids and the waits' jitter.
    dice: u64,
}

impl Client {
    /// A client with no lease, to DISCOVER at its first `poll`. `seed`:
    /// random bits, for the xids.
    pub fn new(mac: [u8; 6], seed: u64) -> Client {
        let mut client = Client { mac, state: State::Init, xid: 0, lease: None, start: 0, times: Times::NEVER, asked: 0, offered: None, next: 0, tries: 0, refused: 0, dice: seed | 1 };
        client.xid = client.roll() as u32;
        client
    }

    /// A client holding `lease`, taken at `start` (its REQUEST's time) -
    /// by an exchange made elsewhere (the network service's first, which
    /// waits for it), or kept over the network service's restart. Its
    /// first `poll` renews, rebinds or drops it if their time has come.
    pub fn bound(mac: [u8; 6], seed: u64, lease: Lease, start: u64) -> Client {
        let mut client = Client::new(mac, seed);
        client.take(lease, start);
        client
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// This exchange's number: what a server's answer must carry.
    pub fn xid(&self) -> u32 {
        self.xid
    }

    pub fn lease(&self) -> Option<&Lease> {
        self.lease.as_ref()
    }

    /// When the lease's times count from (0 with no lease).
    pub fn start(&self) -> u64 {
        self.start
    }

    pub fn times(&self) -> Times {
        self.times
    }

    /// When `poll` next has something to do.
    pub fn deadline(&self) -> u64 {
        let timer = match self.state {
            State::Bound => self.times.renew,
            State::Renewing => self.times.rebind,
            State::Rebinding | State::Rebooting => self.times.expiry,
            State::Init | State::Selecting | State::Requesting => u64::MAX,
        };
        // (Every state with a lease ends at its expiry at the latest.)
        let expiry = if self.lease.is_some() { self.times.expiry } else { u64::MAX };
        self.next.min(timer).min(expiry)
    }

    /// xorshift64*: xids another machine cannot work out from the last
    /// one's, given a random seed.
    fn roll(&mut self) -> u64 {
        self.dice ^= self.dice >> 12;
        self.dice ^= self.dice << 25;
        self.dice ^= self.dice >> 27;
        self.dice.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A new exchange in `state`: a new xid, nothing sent yet, the first
    /// at `now`.
    fn exchange(&mut self, state: State, now: u64) {
        self.state = state;
        self.xid = self.roll() as u32;
        self.tries = 0;
        self.asked = now;
        self.next = now;
    }

    /// The wait before sending again, after `tries` sends: 4 s, 8, 16,
    /// 32, then 64 s, each give or take a second.
    fn backoff(&mut self) -> u64 {
        let wait = (FIRST_WAIT << self.tries.saturating_sub(1).min(4)).min(LONGEST_WAIT);
        wait - JITTER + self.roll() % (2 * JITTER + 1)
    }

    fn take(&mut self, lease: Lease, start: u64) {
        self.lease = Some(lease);
        self.start = start;
        self.times = Times::of(&lease, start);
        self.state = State::Bound;
        self.offered = None;
        self.tries = 0;
        self.refused = 0;
        self.next = u64::MAX;
    }

    /// The lease given up: discovery again, at once (RFC 2131 4.4.5: as
    /// if the client had never had one).
    fn lose(&mut self, why: Why, now: u64) -> Option<Event> {
        let lease = self.lease.take();
        self.times = Times::NEVER;
        self.start = 0;
        self.offered = None;
        self.exchange(State::Init, now);
        lease.map(|lease| Event::Lost { lease, why })
    }

    /// The link came back (K32): a lease still good is asked to be kept
    /// (INIT-REBOOT); with none, discovery starts again at once. (A lease
    /// whose time is over is `poll`'s to drop, and say so.)
    pub fn link_up(&mut self, now: u64) {
        match self.lease {
            Some(_) if now < self.times.expiry => self.exchange(State::Rebooting, now),
            Some(_) => {}
            None => {
                self.offered = None;
                self.exchange(State::Init, now);
            }
        }
    }

    /// The timers, and what is to be sent now, written in `out` (at least
    /// MESSAGE_MAX bytes). Called whenever `deadline` has come, and after
    /// `received` (which may leave a message to send at once).
    pub fn poll(&mut self, now: u64, out: &mut [u8]) -> Poll {
        let mut poll = Poll::default();
        // Over, whatever was being done.
        if self.lease.is_some() && now >= self.times.expiry {
            poll.event = self.lose(Why::Expired, now);
        }
        if self.state == State::Bound && now >= self.times.renew {
            self.exchange(State::Renewing, now);
        }
        if self.state == State::Renewing && now >= self.times.rebind {
            self.exchange(State::Rebinding, now);
        }
        if now < self.next {
            return poll;
        }
        let (to, length) = match (self.state, self.lease, self.offered) {
            (State::Init | State::Selecting, _, _) => {
                if self.state == State::Init {
                    self.exchange(State::Selecting, now);
                }
                (Ipv4::BROADCAST, discover(out, self.mac, self.xid))
            }
            (State::Requesting, _, Some((address, server))) => {
                if self.tries >= REQUEST_TRIES {
                    // No ACK: another server may do better.
                    self.offered = None;
                    self.exchange(State::Selecting, now);
                    (Ipv4::BROADCAST, discover(out, self.mac, self.xid))
                } else {
                    (Ipv4::BROADCAST, request(out, self.mac, self.xid, address, server))
                }
            }
            (State::Rebooting, Some(lease), _) => {
                if self.tries >= REQUEST_TRIES {
                    // Nobody said yes or no: the lease is used for what
                    // is left of it, and renewed at its times.
                    let start = self.start;
                    self.take(lease, start);
                    poll.event = poll.event.or(Some(Event::Kept(lease)));
                    return poll;
                }
                (Ipv4::BROADCAST, reboot(out, self.mac, self.xid, lease.address))
            }
            (State::Renewing | State::Rebinding, Some(lease), _) => {
                // RENEWING to the server that gave it, up to T2; then
                // REBINDING to everyone, up to the end.
                let (to, until) = if self.state == State::Renewing { (lease.server, self.times.rebind) } else { (Ipv4::BROADCAST, self.times.expiry) };
                let left = until.saturating_sub(now);
                self.tries += 1;
                self.next = now + (left / 2).max(SHORTEST_RENEW_WAIT).min(left);
                poll.send = Some(Send { to, length: renew(out, self.mac, self.xid, lease.address) });
                return poll;
            }
            // Bound: nothing to send until T1.
            (State::Bound, _, _) => {
                self.next = u64::MAX;
                return poll;
            }
            // (A state without the lease or offer it needs cannot be;
            // started again from nothing if it were.)
            _ => {
                let _ = self.lose(Why::Expired, now);
                return poll;
            }
        };
        self.tries += 1;
        self.next = now + self.backoff();
        poll.send = Some(Send { to, length });
        poll
    }

    /// A datagram that came to port 68 from port 67: what it changes.
    /// Anything not a reply to this exchange is passed over.
    pub fn received(&mut self, data: &[u8], now: u64) -> Option<Event> {
        let reply = parse(data, self.mac, self.xid)?;
        match (self.state, reply) {
            (State::Selecting, Reply::Offer { address, server }) if address != Ipv4::NONE && address != Ipv4::BROADCAST => {
                self.offered = Some((address, server));
                // Its REQUEST at the next `poll`, the lease counted from
                // then.
                self.state = State::Requesting;
                self.tries = 0;
                self.asked = now;
                self.next = now;
                None
            }
            (State::Requesting | State::Rebooting | State::Renewing | State::Rebinding, Reply::Ack(lease)) => {
                let before = self.lease;
                let start = self.asked;
                self.take(lease, start);
                Some(Event::Bound { lease, before })
            }
            (State::Requesting | State::Rebooting | State::Renewing | State::Rebinding, Reply::Nak) => {
                // (REQUESTING has no lease to lose: discovery again, and
                // nothing to say.) Not at once: REFUSED_WAIT.
                let event = self.lose(Why::Refused, now);
                let wait = (REFUSED_WAIT << self.refused.min(6)).min(REFUSED_LONGEST);
                self.refused = self.refused.saturating_add(1);
                self.next = now.saturating_add(wait);
                event
            }
            _ => None,
        }
    }
}

/// A lease as the network service keeps it in its hold (dhcp-renew-1),
/// for a service started again to go on with: the card's address, the
/// lease and when it started - on the clock of ticks since boot, which
/// goes on through the service's restart. KEPT bytes: a version (1), the
/// card (6), address, server (4 each), prefix (1), which of the rest
/// there are (1), router, name server, time server (4 each, 0 if not
/// there), seconds, T1, T2 (4 each), the start (8), little-endian.
pub const KEPT: usize = 1 + 6 + 4 + 4 + 1 + 1 + 3 * 4 + 3 * 4 + 8;

const KEPT_VERSION: u8 = 1;

/// `lease` of card `mac`, from `start`, as kept.
pub fn keep(mac: [u8; 6], lease: &Lease, start: u64) -> [u8; KEPT] {
    let mut out = [0u8; KEPT];
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        out[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    };
    let there = [lease.router.is_some(), lease.dns.is_some(), lease.ntp.is_some(), lease.renew.is_some(), lease.rebind.is_some()];
    let flags = there.iter().enumerate().fold(0u8, |flags, (bit, &set)| flags | (u8::from(set) << bit));
    put(&[KEPT_VERSION]);
    put(&mac);
    put(&lease.address.0);
    put(&lease.server.0);
    put(&[lease.prefix, flags]);
    for address in [lease.router, lease.dns, lease.ntp] {
        put(&address.unwrap_or(Ipv4::NONE).0);
    }
    for number in [Some(lease.seconds), lease.renew, lease.rebind] {
        put(&number.unwrap_or(0).to_le_bytes());
    }
    put(&start.to_le_bytes());
    out
}

/// What `keep` wrote: the card, the lease and its start - None for bytes
/// of another version or length, or that are not a lease.
pub fn kept(bytes: &[u8]) -> Option<([u8; 6], Lease, u64)> {
    if bytes.len() != KEPT || bytes[0] != KEPT_VERSION {
        return None;
    }
    let four = |at: usize| [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
    let mut mac = [0u8; 6];
    mac.copy_from_slice(&bytes[1..7]);
    let (prefix, flags) = (bytes[15], bytes[16]);
    let has = |bit: u8| flags & (1 << bit) != 0;
    let address = |n: usize, bit: u8| has(bit).then(|| Ipv4(four(17 + 4 * n)));
    let number = |n: usize| u32::from_le_bytes(four(29 + 4 * n));
    let mut start = [0u8; 8];
    start.copy_from_slice(&bytes[41..49]);
    let lease = Lease {
        address: Ipv4(four(7)),
        prefix,
        router: address(0, 0),
        dns: address(1, 1),
        ntp: address(2, 2),
        server: Ipv4(four(11)),
        seconds: number(0),
        renew: has(3).then(|| number(1)),
        rebind: has(4).then(|| number(2)),
    };
    if prefix > 32 || flags >> 5 != 0 || lease.address == Ipv4::NONE || lease.address == Ipv4::BROADCAST {
        return None;
    }
    Some((mac, lease, u64::from_le_bytes(start)))
}

#[cfg(test)]
mod tests;
