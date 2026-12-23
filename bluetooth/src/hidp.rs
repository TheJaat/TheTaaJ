//! HIDP, the HID profile's host side on a classic (BR/EDR) link (HID
//! Profile 1.1; bt-classic-hid-1, K219): what makes a paired classic
//! keyboard type. As `hogp` is for LE, it does no I/O: L2CAP's channels
//! are the caller's (`l2cap::Engine`), asked for with `Out::Connect`
//! and given back with `opened`, `data` and `closed`.
//!
//! On a link that pairing (or a bond) made secure, `Client`:
//!
//! 1. **reads the device's SDP record** (`sdp::Collector`, then
//!    `sdp::HidRecord`), on a channel to PSM 0x0001 that it closes once
//!    the answer is whole: whether it is a HID device at all (an answer
//!    without a HID record: `Why::NotHid`), and its report descriptor,
//!    which says what the reports are. SDP is open on any link (it is
//!    how a device says what it is);
//! 2. **opens the HID Control channel (PSM 0x11), then the Interrupt
//!    channel (0x13)**, in that order (HID 1.1, 7.3), only on an
//!    `Authenticated` link. L2CAP refuses both on a link short of that
//!    too (`l2cap::floor`), whatever is asked here;
//! 3. **in the report protocol** (a descriptor was read), is ready at
//!    once: a device is in the report protocol when its control channel
//!    opens (HID 1.1, 7.4.5). **Without a descriptor** - SDP refused,
//!    timed out or malformed, or a HID record without one - it
//!    falls back to the **boot protocol**: SET_PROTOCOL (boot) on the
//!    control channel, ready when the device's HANDSHAKE says
//!    SUCCESSFUL. A boot keyboard's reports are fixed (eight bytes, its
//!    report ID 1 first), so no descriptor is needed;
//! 4. then gives each input report on the interrupt channel (DATA,
//!    Input: 0xA1) as `Out::Report`: in the report protocol the bytes
//!    after the header (the report ID first if the descriptor uses IDs),
//!    as `hogp` gives an LE keyboard's and USB a USB one's; in the boot
//!    protocol the boot keyboard's eight bytes, for
//!    `input::usb::BootKeyboard`.
//!
//! **On the control channel**, a HANDSHAKE is taken only as the answer
//! to SET_PROTOCOL; any other is dropped and counted. HID_CONTROL's
//! VIRTUAL_CABLE_UNPLUG (the device ends the relationship) is said as
//! `Out::Unplugged`: the caller closes the link. Its bond is kept - only
//! the user forgets one (`bt forget`), as a device may not make the host
//! forget it any more than pair again. A request (GET_REPORT,
//! SET_PROTOCOL, ...: the host's to send, not the device's) is answered
//! HANDSHAKE ERR_UNSUPPORTED_REQUEST, as HID 1.1, 7.4.1 says.
//!
//! **Security.** No HID channel is asked for on a link short of
//! `Authenticated`: a Just Works (`Encrypted`) HID device gets
//! `Out::NeedsSecurity` once SDP says it is one, which btd answers as
//! for LE - the link closed, its bond forgotten (unauthenticated input
//! is how CVE-2023-45866 typed into hosts). A link that loses security
//! it had (`security`) fails the client (`Why::Insecure`): that is no
//! Just Works bond, and is not forgotten.
//!
//! **A bonded keyboard back** (bt-classic-again-1): one that paged this
//! host opens its control channel, then its interrupt channel, itself
//! (HID 1.1, 5.4.5: a reconnection is the device's to make). `again`
//! starts the client for that: SDP is not asked again, and the
//! descriptor the first pairing read is taken (the caller keeps it); with
//! none kept, the boot protocol (`Fallback::NotKept`). The client waits
//! `WAIT_MS` for the device's channels - the control channel, then the
//! interrupt channel - and asks for those not open by then itself, as
//! after a pairing. Only those two, in that order, are taken; any other
//! channel opened is closed, as always. On a link short of
//! `Authenticated` it is `Out::NeedsSecurity` at once.
//!
//! **Bounds.** Everything is the device's say. The SDP answer is the
//! collector's (`sdp::COLLECTED_MAX` bytes, `sdp::ROUNDS_MAX` rounds),
//! the descriptor at most `hid::report::DESCRIPTOR_MAX`; each step has
//! `STEP_MS` to finish. A channel opened that was not asked for is
//! closed; a frame on a channel not the client's, or of a kind not
//! taken there, is dropped and counted. Failed, unplugged or refused for
//! its security, the client says nothing more.

use crate::l2cap::{Security, PSM_HID_CONTROL, PSM_HID_INTERRUPT, PSM_SDP};
use crate::sdp::{self, Collector, HidRecord, REQUEST_MAX};

/// A HIDP message's type: its header's upper four bits (HID 1.1, 7.3).
pub mod message {
    pub const HANDSHAKE: u8 = 0x0;
    pub const HID_CONTROL: u8 = 0x1;
    pub const GET_REPORT: u8 = 0x4;
    pub const SET_REPORT: u8 = 0x5;
    pub const GET_PROTOCOL: u8 = 0x6;
    pub const SET_PROTOCOL: u8 = 0x7;
    /// GET_IDLE and SET_IDLE: deprecated, still requests.
    pub const GET_IDLE: u8 = 0x8;
    pub const SET_IDLE: u8 = 0x9;
    pub const DATA: u8 = 0xA;
    /// DATC: deprecated (a continuation).
    pub const DATC: u8 = 0xB;
}

/// HANDSHAKE's results (its lower four bits).
pub mod result {
    pub const SUCCESSFUL: u8 = 0x0;
    pub const NOT_READY: u8 = 0x1;
    pub const ERR_INVALID_REPORT_ID: u8 = 0x2;
    pub const ERR_UNSUPPORTED_REQUEST: u8 = 0x3;
    pub const ERR_INVALID_PARAMETER: u8 = 0x4;
    pub const ERR_UNKNOWN: u8 = 0xE;
    pub const ERR_FATAL: u8 = 0xF;
}

/// HID_CONTROL's operations (its lower four bits).
pub mod control {
    pub const NOP: u8 = 0x0;
    pub const HARD_RESET: u8 = 0x1;
    pub const SOFT_RESET: u8 = 0x2;
    pub const SUSPEND: u8 = 0x3;
    pub const EXIT_SUSPEND: u8 = 0x4;
    pub const VIRTUAL_CABLE_UNPLUG: u8 = 0x5;
}

/// DATA's report types (its lower two bits).
pub mod report {
    pub const OTHER: u8 = 0x0;
    pub const INPUT: u8 = 0x1;
    pub const OUTPUT: u8 = 0x2;
    pub const FEATURE: u8 = 0x3;
}

/// SET_PROTOCOL's protocols.
pub const PROTOCOL_BOOT: u8 = 0;
pub const PROTOCOL_REPORT: u8 = 1;
/// DATA | Input: an input report's header.
pub const DATA_INPUT: u8 = message::DATA << 4 | report::INPUT;
/// SET_PROTOCOL (boot).
pub const SET_PROTOCOL_BOOT: u8 = message::SET_PROTOCOL << 4 | PROTOCOL_BOOT;
/// A boot keyboard's report: its ID (1, HID 1.1, 7.4.5's boot reports),
/// then the eight bytes.
pub const BOOT_KEYBOARD_ID: u8 = 1;
pub const BOOT_REPORT: usize = 8;
/// What each step (SDP's channel and each answer, each HID channel, the
/// HANDSHAKE) may take.
pub const STEP_MS: u64 = 10_000;
/// How long a keyboard back (`again`) has to open its own channels.
pub const WAIT_MS: u64 = 3_000;
/// The longest descriptor kept: the HID parser's own bound.
pub const DESCRIPTOR_MAX: usize = hid::report::DESCRIPTOR_MAX;

/// Why the boot protocol is used: SDP did not give a report descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    /// The answer, or the record, was not SDP's or not a HID record's.
    Sdp(sdp::Error),
    /// The HID record had no report descriptor.
    NoDescriptor,
    /// SDP's channel was refused or closed.
    Closed,
    /// SDP's channel, or its answer, took longer than `STEP_MS`.
    TimedOut,
    /// A keyboard back (`again`), with no descriptor kept from its
    /// pairing.
    NotKept,
}

/// Why the client is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// SDP's answer has no HID record: not a HID device.
    NotHid,
    /// The link lost the security it had.
    Insecure,
    /// The channel to this PSM was refused or closed.
    Closed(u16),
    /// A step took longer than `STEP_MS`.
    TimedOut,
    /// SET_PROTOCOL's HANDSHAKE said this result.
    Handshake(u8),
}

/// The keyboard, ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keyboard<'a> {
    /// Its report descriptor (SDP's), for `hid::report`; empty when
    /// `boot`.
    pub descriptor: &'a [u8],
    /// The boot protocol: reports are the boot keyboard's eight bytes.
    pub boot: bool,
    /// Why the boot protocol (None in the report protocol).
    pub fallback: Option<Fallback>,
}

/// What the client asks of its caller.
#[derive(Debug, PartialEq, Eq)]
pub enum Out<'a> {
    /// Open a channel to this PSM on the link (`l2cap::Engine::connect`):
    /// `opened` when it is, `closed` if it is refused.
    Connect(u16),
    /// A frame on the client's channel `cid`.
    Send { cid: u16, payload: &'a [u8] },
    /// Close channel `cid` (the client has forgotten it already).
    Disconnect(u16),
    /// The link must be at least this secure for a HID device, and is
    /// not: close it (its bond is too weak to keep). Nothing more is
    /// said.
    NeedsSecurity(Security),
    /// The channels open, the protocol chosen: reports follow.
    Ready(Keyboard<'a>),
    /// An input report: in the report protocol the report (its ID first
    /// if the descriptor uses IDs); in the boot protocol the eight bytes.
    Report(&'a [u8]),
    /// The device unplugged its virtual cable: close the link. Nothing
    /// more is said.
    Unplugged,
    /// Over: close the link. Nothing more is said.
    Failed(Why),
}

/// What was dropped or answered, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Frames on a channel not the client's, of a kind not taken there,
    /// or before the client was ready for them.
    pub dropped: u32,
    /// HANDSHAKEs not asked for, HID_CONTROLs other than an unplug, and
    /// channels opened that were not asked for.
    pub unexpected: u32,
    /// The device's requests, answered "unsupported".
    pub answered: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Not started.
    Idle,
    /// SDP's channel asked for.
    Sdp,
    /// SDP's answer awaited.
    Asking,
    /// The control channel asked for, then the interrupt channel.
    Control,
    Interrupt,
    /// A keyboard back: its own channels awaited (control, then
    /// interrupt), until `WAIT_MS`.
    Waiting,
    /// SET_PROTOCOL (boot) sent, its HANDSHAKE awaited.
    Protocol,
    Ready,
    Over,
}

/// The HID profile's host on one classic link.
pub struct Client {
    step: Step,
    deadline: u64,
    security: Security,
    sdp: Option<u16>,
    sdp_mtu: u16,
    control: Option<u16>,
    interrupt: Option<u16>,
    transaction: u16,
    collector: Collector,
    descriptor: [u8; DESCRIPTOR_MAX],
    descriptor_length: usize,
    boot: bool,
    fallback: Option<Fallback>,
    counts: Counts,
}

impl Client {
    /// A client for a link of `security`.
    pub fn new(security: Security) -> Client {
        Client {
            step: Step::Idle,
            deadline: 0,
            security,
            sdp: None,
            sdp_mtu: 0,
            control: None,
            interrupt: None,
            transaction: 0,
            collector: Collector::default(),
            descriptor: [0; DESCRIPTOR_MAX],
            descriptor_length: 0,
            boot: false,
            fallback: None,
            counts: Counts::default(),
        }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn is_ready(&self) -> bool {
        self.step == Step::Ready
    }

    /// Failed, unplugged, or refused for its security: nothing more.
    pub fn is_over(&self) -> bool {
        self.step == Step::Over
    }

    /// Starts: SDP's channel asked for.
    pub fn start(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if self.step != Step::Idle {
            return;
        }
        self.go(Step::Sdp, now);
        out(Out::Connect(PSM_SDP));
    }

    /// Starts on a bonded keyboard's link that it made (it came back):
    /// no SDP; `descriptor`, the one its pairing read, or None (the boot
    /// protocol). Its channels awaited.
    pub fn again(&mut self, descriptor: Option<&[u8]>, now: u64, out: &mut dyn FnMut(Out)) {
        if self.step != Step::Idle {
            return;
        }
        match descriptor.filter(|d| !d.is_empty() && d.len() <= DESCRIPTOR_MAX) {
            Some(d) => {
                self.descriptor[..d.len()].copy_from_slice(d);
                self.descriptor_length = d.len();
            }
            None => {
                self.boot = true;
                self.fallback = Some(Fallback::NotKept);
            }
        }
        if self.security < Security::Authenticated {
            self.step = Step::Over;
            return out(Out::NeedsSecurity(Security::Authenticated));
        }
        self.step = Step::Waiting;
        self.deadline = now.saturating_add(WAIT_MS);
    }

    /// The interrupt channel open: the boot protocol set, or ready.
    fn interrupt_open(&mut self, cid: u16, now: u64, out: &mut dyn FnMut(Out)) {
        self.interrupt = Some(cid);
        if self.boot {
            self.go(Step::Protocol, now);
            let control = self.control.unwrap_or(0);
            out(Out::Send { cid: control, payload: &[SET_PROTOCOL_BOOT] });
        } else {
            self.ready(out);
        }
    }

    fn go(&mut self, step: Step, now: u64) {
        self.step = step;
        self.deadline = now.saturating_add(STEP_MS);
    }

    fn fail(&mut self, why: Why, out: &mut dyn FnMut(Out)) {
        self.step = Step::Over;
        out(Out::Failed(why));
    }

    /// No descriptor from SDP: its channel closed, the boot protocol's
    /// way taken - the control channel asked for.
    fn boot(&mut self, why: Fallback, now: u64, out: &mut dyn FnMut(Out)) {
        self.boot = true;
        self.fallback = Some(why);
        self.descriptor_length = 0;
        self.control_channel(now, out);
    }

    /// SDP done: its channel closed; the control channel asked for, on
    /// an authenticated link only.
    fn control_channel(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if let Some(cid) = self.sdp.take() {
            out(Out::Disconnect(cid));
        }
        if self.security < Security::Authenticated {
            self.step = Step::Over;
            return out(Out::NeedsSecurity(Security::Authenticated));
        }
        self.go(Step::Control, now);
        out(Out::Connect(PSM_HID_CONTROL));
    }

    /// The next round of SDP's request.
    fn ask(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        let Some(cid) = self.sdp else { return };
        self.transaction = self.transaction.wrapping_add(1);
        let mut request = [0u8; REQUEST_MAX];
        match self.collector.request(self.transaction, sdp::uuid::HUMAN_INTERFACE_DEVICE, &mut request) {
            Ok(Some(n)) if n <= usize::from(self.sdp_mtu) => {
                self.go(Step::Asking, now);
                out(Out::Send { cid, payload: &request[..n] });
            }
            Ok(Some(_)) => self.boot(Fallback::Sdp(sdp::Error::TooLong), now, out),
            Ok(None) => self.boot(Fallback::Sdp(sdp::Error::Unexpected), now, out),
            Err(why) => self.boot(Fallback::Sdp(why), now, out),
        }
    }

    /// SDP's answer whole: the record read, its descriptor kept.
    fn answered(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        let found = match self.collector.lists().map(HidRecord::find) {
            Some(Ok(Some(record))) => match record.descriptor {
                Some(d) if !d.is_empty() && d.len() <= DESCRIPTOR_MAX => {
                    self.descriptor[..d.len()].copy_from_slice(d);
                    self.descriptor_length = d.len();
                    Ok(())
                }
                _ => Err(Fallback::NoDescriptor),
            },
            Some(Ok(None)) => {
                if let Some(cid) = self.sdp.take() {
                    out(Out::Disconnect(cid));
                }
                return self.fail(Why::NotHid, out);
            }
            Some(Err(why)) => Err(Fallback::Sdp(why)),
            None => Err(Fallback::Sdp(sdp::Error::Unexpected)),
        };
        match found {
            Ok(()) => self.control_channel(now, out),
            Err(why) => self.boot(why, now, out),
        }
    }

    fn ready(&mut self, out: &mut dyn FnMut(Out)) {
        self.step = Step::Ready;
        let descriptor = if self.boot { &[][..] } else { &self.descriptor[..self.descriptor_length] };
        out(Out::Ready(Keyboard { descriptor, boot: self.boot, fallback: self.fallback }));
    }

    /// A channel the client asked for is open (`mtu`: the most the
    /// device takes in a frame). One it did not ask for is closed.
    pub fn opened(&mut self, cid: u16, psm: u16, mtu: u16, now: u64, out: &mut dyn FnMut(Out)) {
        match (self.step, psm) {
            (Step::Over, _) => {}
            (Step::Sdp, PSM_SDP) => {
                self.sdp = Some(cid);
                self.sdp_mtu = mtu;
                self.ask(now, out);
            }
            (Step::Control, PSM_HID_CONTROL) => {
                self.control = Some(cid);
                self.go(Step::Interrupt, now);
                out(Out::Connect(PSM_HID_INTERRUPT));
            }
            (Step::Interrupt, PSM_HID_INTERRUPT) => self.interrupt_open(cid, now, out),
            // A keyboard back opens its own: control first, then
            // interrupt.
            (Step::Waiting, PSM_HID_CONTROL) if self.control.is_none() => self.control = Some(cid),
            (Step::Waiting, PSM_HID_INTERRUPT) if self.control.is_some() => self.interrupt_open(cid, now, out),
            _ => {
                self.counts.unexpected += 1;
                out(Out::Disconnect(cid));
            }
        }
    }

    /// A channel to `psm` was refused, or closed (`cid`: 0 if it never
    /// had one). SDP's: the boot protocol. A HID channel's: over.
    pub fn closed(&mut self, cid: u16, psm: u16, now: u64, out: &mut dyn FnMut(Out)) {
        let asked = |have: Option<u16>, step: Step, wanted: u16| match have {
            Some(c) => c == cid,
            None => step == wanted_step(wanted) && psm == wanted,
        };
        fn wanted_step(psm: u16) -> Step {
            match psm {
                PSM_SDP => Step::Sdp,
                PSM_HID_CONTROL => Step::Control,
                _ => Step::Interrupt,
            }
        }
        match self.step {
            Step::Over | Step::Idle => {}
            Step::Sdp | Step::Asking if asked(self.sdp, self.step, PSM_SDP) => {
                self.sdp = None;
                self.boot(Fallback::Closed, now, out);
            }
            _ if asked(self.control, self.step, PSM_HID_CONTROL) => self.fail(Why::Closed(PSM_HID_CONTROL), out),
            _ if asked(self.interrupt, self.step, PSM_HID_INTERRUPT) => self.fail(Why::Closed(PSM_HID_INTERRUPT), out),
            _ => {}
        }
    }

    /// A frame on channel `cid`.
    pub fn data(&mut self, cid: u16, payload: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        if self.step == Step::Over {
            return;
        }
        // SDP's channel is known only while its answer is awaited.
        if self.sdp == Some(cid) {
            let transaction = self.transaction;
            match self.collector.take(payload, transaction) {
                Ok(true) => self.answered(now, out),
                Ok(false) => self.ask(now, out),
                Err(why) => self.boot(Fallback::Sdp(why), now, out),
            }
        } else if self.control == Some(cid) {
            self.on_control(payload, now, out);
        } else if self.interrupt == Some(cid) {
            self.on_interrupt(payload, out);
        } else {
            self.counts.dropped += 1;
        }
    }

    fn on_control(&mut self, payload: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        let _ = now;
        let Some(&header) = payload.first() else {
            self.counts.dropped += 1;
            return;
        };
        let (kind, parameter) = (header >> 4, header & 0x0F);
        match kind {
            message::HANDSHAKE if self.step == Step::Protocol => {
                if parameter == result::SUCCESSFUL {
                    self.ready(out);
                } else {
                    self.fail(Why::Handshake(parameter), out);
                }
            }
            message::HID_CONTROL if parameter == control::VIRTUAL_CABLE_UNPLUG => {
                self.step = Step::Over;
                out(Out::Unplugged);
            }
            message::HANDSHAKE | message::HID_CONTROL => self.counts.unexpected += 1,
            message::GET_REPORT..=message::SET_IDLE => {
                self.counts.answered += 1;
                let control = self.control.unwrap_or(0);
                out(Out::Send { cid: control, payload: &[message::HANDSHAKE << 4 | result::ERR_UNSUPPORTED_REQUEST] });
            }
            _ => self.counts.dropped += 1,
        }
    }

    fn on_interrupt(&mut self, payload: &[u8], out: &mut dyn FnMut(Out)) {
        if self.step != Step::Ready {
            self.counts.dropped += 1;
            return;
        }
        match payload {
            [DATA_INPUT, BOOT_KEYBOARD_ID, report @ ..] if self.boot && report.len() >= BOOT_REPORT => out(Out::Report(&report[..BOOT_REPORT])),
            [DATA_INPUT, report @ ..] if !self.boot && !report.is_empty() => out(Out::Report(report)),
            _ => self.counts.dropped += 1,
        }
    }

    /// The link's security changed. Less than it had: over.
    pub fn security(&mut self, security: Security, out: &mut dyn FnMut(Out)) {
        let lost = security < self.security;
        self.security = security;
        if lost && !matches!(self.step, Step::Over | Step::Idle) {
            self.fail(Why::Insecure, out);
        }
    }

    /// Time: a step not done by its deadline. SDP's: the boot protocol;
    /// the rest: over.
    pub fn tick(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if now < self.deadline {
            return;
        }
        match self.step {
            Step::Sdp | Step::Asking => self.boot(Fallback::TimedOut, now, out),
            // The keyboard back did not open its channels: asked for
            // here, as after a pairing.
            Step::Waiting if self.control.is_none() => {
                self.go(Step::Control, now);
                out(Out::Connect(PSM_HID_CONTROL));
            }
            Step::Waiting => {
                self.go(Step::Interrupt, now);
                out(Out::Connect(PSM_HID_INTERRUPT));
            }
            Step::Control | Step::Interrupt | Step::Protocol => self.fail(Why::TimedOut, out),
            Step::Idle | Step::Ready | Step::Over => {}
        }
    }
}

#[cfg(test)]
#[path = "hidp_tests.rs"]
mod tests;
