//! HID over GATT (HOGP 1.0): an LE keyboard's GATT client - discovery,
//! notifications enabled, input reports out, output reports (the LEDs)
//! in (bt-att-1, K219's step toward M7's "Pair a Bluetooth keyboard").
//!
//! A classic HID keyboard says what its reports are in its SDP record
//! (`sdp`) and sends them on L2CAP's interrupt channel. An LE keyboard
//! has a GATT server instead: a table of attributes (`att`), laid out
//! in services, each a range of handles - a declaration (type 0x2800),
//! then its characteristics, each a declaration (0x2803: properties,
//! the value's handle, the type), the value, and the value's
//! descriptors. A keyboard has the HID service (0x1812), and in it:
//!
//!   - **Report Map** (0x2A4B): the report descriptor, the same bytes a
//!     USB or classic keyboard gives, often longer than one PDU, so read
//!     in pieces with Read Blob (here at most `REPORT_MAP_MAX` bytes);
//!   - **Report** (0x2A4D), one per report: its value is the report
//!     without its ID, which is in the characteristic's **Report
//!     Reference** descriptor (0x2908: the ID, then 1 input, 2 output, 3
//!     feature). An input report is sent by notification once its
//!     **Client Characteristic Configuration** descriptor (0x2902) is
//!     written 0x0001;
//!   - **HID Information** (0x2A4A), **Protocol Mode** (0x2A4E: 0 boot,
//!     1 report, written without response), and the boot protocol's
//!     **Boot Keyboard Input** (0x2A22) and **Output** (0x2A32), used
//!     here only when there is no Report Map.
//!
//! `Client` walks that, one request at a time (`att::Bearer`): Exchange
//! MTU; the primary services (Read By Group Type), the first HID service
//! kept; its characteristics (Read By Type); the descriptors of each
//! report (Find Information); HID Information, the Report Map, each
//! Report Reference (Read, Read Blob); then, the link secure enough,
//! Protocol Mode written (report protocol) and each input report's
//! notifications enabled. After that, a notification of an input report
//! goes out as `Out::Report`: the report as a classic HID device sends
//! it on its interrupt channel (after the 0xA1 header) and as a USB
//! device sends it - the report ID's byte first when the Report Map uses
//! IDs - so that what reads the report descriptor reads LE, classic and
//! USB reports alike.
//!
//! **Security.** HOGP wants an encrypted link (HOGP 5.1.1), and keys
//! typed are worth an authenticated one: unauthenticated input is how
//! CVE-2023-45866 typed into hosts. So `Config::needs` is at least
//! `Encrypted` (btd asks for `Authenticated`), and no notification is
//! enabled, and none taken, while the link (`security`) is short of it.
//! A peer that refuses a request for want of authentication or
//! encryption gets `Out::NeedsSecurity` said: btd pairs (or encrypts
//! with the bond it has) and calls `security`, and the same request is
//! asked again. If the peer still refuses when the link has all this
//! host can give, the client fails (`Failure::Insecure`) rather than
//! ask forever.
//!
//! **Bounds.** Everything here is the peripheral's say. Tables are fixed
//! (`CHARACTERISTICS_MAX` kept, `REPORTS_MAX` reports, one HID service);
//! handles must go up within the range asked, and a characteristic's
//! value must follow its declaration, so every request starts past the
//! last answer; and discovery asks at most `STEPS_MAX` requests. A
//! notification is acted on only for a handle discovered here as an
//! input report whose notifications were enabled.

use crate::att::{self, error, op, property, uuid, Bearer, Entries, Failure, Pdu, Received, Uuid, MTU_MAX};
use crate::l2cap::Security;

/// The characteristics kept from the HID service (the others are
/// skipped and counted).
pub const CHARACTERISTICS_MAX: usize = 16;
/// The Report characteristics kept among them: a keyboard has one
/// input, one output, perhaps a consumer-control input and a feature.
pub const REPORTS_MAX: usize = 8;
/// The longest Report Map: the HID parser's own bound.
pub const REPORT_MAP_MAX: usize = hid::report::DESCRIPTOR_MAX;
/// The most requests discovery asks of one device. A keyboard needs
/// about 20 at a 23-byte MTU besides its Report Map's pieces (at most
/// 187 of 22 bytes for 4096): this is well past both, and stops a
/// server that answers every request with one more attribute.
pub const STEPS_MAX: u32 = 1024;

/// A report's kind, from its Report Reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportKind {
    Input,
    Output,
    Feature,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Information,
    ReportMap,
    ProtocolMode,
    Report,
    BootInput,
    BootOutput,
}

/// A characteristic kept: its value's handle, its last handle (its
/// descriptors are between), its properties, and what its descriptors
/// and Report Reference said.
#[derive(Clone, Copy, Debug)]
struct Characteristic {
    kind: Kind,
    value: u16,
    end: u16,
    properties: u8,
    cccd: u16,
    reference: u16,
    id: u8,
    report: Option<ReportKind>,
    enabled: bool,
}

const NONE: Characteristic =
    Characteristic { kind: Kind::Report, value: 0, end: 0, properties: 0, cccd: 0, reference: 0, id: 0, report: None, enabled: false };

/// HID Information's value (HOGP 2.4.1 and HID 1.11 6.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Information {
    /// bcdHID: the HID version, BCD.
    pub version: u16,
    pub country: u8,
    /// Bit 0 remote wake, bit 1 normally connectable.
    pub flags: u8,
}

/// What btd asks of the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// The MTU to ask for (kept to 23..=`att::MTU_MAX`).
    pub mtu: u16,
    /// What the link must be before notifications are enabled and
    /// taken: never less than `Encrypted`.
    pub needs: Security,
}

/// The keyboard, discovered and its notifications enabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keyboard<'a> {
    /// The Report Map: the report descriptor, for `hid::report`. Empty
    /// when `boot`.
    pub report_map: &'a [u8],
    /// Whether its reports begin with an ID byte (the Report Map uses
    /// IDs), as `hid::report::Descriptor::has_ids` says.
    pub has_ids: bool,
    /// No Report Map: the boot protocol, its reports the boot
    /// keyboard's eight bytes (`input::usb::BootKeyboard`).
    pub boot: bool,
    pub information: Option<Information>,
}

/// What the client asks of its caller.
#[derive(Debug, PartialEq, Eq)]
pub enum Out<'a> {
    /// An ATT PDU to send on the link's ATT channel (`l2cap::CID_ATT`).
    Send(&'a [u8]),
    /// The peer, or this host's policy, wants the link at least this
    /// secure: pair, or encrypt with the bond, then call `security`. The
    /// client waits, asking nothing, until it is.
    NeedsSecurity(Security),
    /// Discovery done and notifications enabled.
    Ready(Keyboard<'a>),
    /// An input report: the ID's byte first if the Report Map uses IDs;
    /// in the boot protocol, the boot keyboard's report.
    Report(&'a [u8]),
    /// The client is over: disconnect the link (ATT on it is not to be
    /// used again).
    Failed(Failure),
}

/// What was dropped or skipped, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Notifications of a handle not an enabled input report's.
    pub unknown: u32,
    /// Notifications while the link was short of `Config::needs`.
    pub insecure: u32,
    /// Characteristics or HID services past the tables, and reports
    /// without a usable Report Reference.
    pub skipped: u32,
    /// Output reports the peer refused.
    pub refused: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Mtu,
    /// Each: the start of the range the request waiting asked for.
    Services { start: u16 },
    Characteristics { start: u16 },
    Descriptors { index: usize, start: u16 },
    Information,
    ReportMap,
    References { index: usize },
    /// The link must be secure enough to go on.
    Secure,
    Subscribe { index: usize },
    Ready,
    Over,
}

/// The longest output report value sent: what fits in one Write.
const OUTPUT_MAX: usize = MTU_MAX as usize - 3;

/// One link's HOGP client.
pub struct Client {
    bearer: Bearer,
    config: Config,
    security: Security,
    step: Step,
    steps: u32,
    service: (u16, u16),
    have_service: bool,
    chars: [Characteristic; CHARACTERISTICS_MAX],
    count: usize,
    map: [u8; REPORT_MAP_MAX],
    map_len: usize,
    information: Option<Information>,
    boot: bool,
    has_ids: bool,
    /// Waiting for the link to be this secure.
    wanted: Option<Security>,
    /// An output report waiting for the bearer (a Write Request's), and
    /// whether the request waiting is one.
    queued: Option<(u16, [u8; OUTPUT_MAX], usize)>,
    writing: bool,
    counts: Counts,
}

impl Client {
    /// A client for a link now `security`. Nothing is sent before
    /// `start`.
    pub fn new(config: Config, security: Security) -> Client {
        let config = Config { mtu: config.mtu, needs: config.needs.max(Security::Encrypted) };
        Client {
            bearer: Bearer::new(config.mtu),
            config,
            security,
            step: Step::Mtu,
            steps: 0,
            service: (0, 0),
            have_service: false,
            chars: [NONE; CHARACTERISTICS_MAX],
            count: 0,
            map: [0; REPORT_MAP_MAX],
            map_len: 0,
            information: None,
            boot: false,
            has_ids: false,
            wanted: None,
            queued: None,
            writing: false,
            counts: Counts::default(),
        }
    }

    /// Begins discovery: Exchange MTU is sent.
    pub fn start(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if self.step == Step::Mtu && !self.bearer.busy() && self.steps == 0 {
            self.advance(now, out);
        }
    }

    pub fn is_ready(&self) -> bool {
        self.step == Step::Ready
    }

    pub fn is_over(&self) -> bool {
        self.step == Step::Over
    }

    pub fn mtu(&self) -> u16 {
        self.bearer.mtu()
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// The Report Map read (empty until read, or in the boot protocol).
    pub fn report_map(&self) -> &[u8] {
        &self.map[..self.map_len]
    }

    fn fail(&mut self, why: Failure, out: &mut dyn FnMut(Out)) {
        if self.step != Step::Over {
            self.step = Step::Over;
            out(Out::Failed(why));
        }
    }

    /// Time: a request unanswered for 30 s ends the client.
    pub fn tick(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if self.step != Step::Over && self.bearer.tick(now) {
            self.fail(Failure::Timeout, out);
        }
    }

    /// The link's security, whenever it changes (pairing done, the bond's
    /// key used, the link's encryption lost).
    pub fn security(&mut self, security: Security, now: u64, out: &mut dyn FnMut(Out)) {
        self.security = security;
        if let Some(wanted) = self.wanted {
            if security >= wanted {
                self.wanted = None;
                self.advance(now, out);
            }
        }
    }

    /// A PDU from the peer on the ATT channel.
    pub fn receive(&mut self, pdu: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        if self.step == Step::Over {
            return;
        }
        let received = self.bearer.receive(pdu, now, &mut |bytes| out(Out::Send(bytes)));
        match received {
            Received::Dead(why) => self.fail(why, out),
            Received::Nothing => {}
            Received::Value { handle, value } => self.value(handle, value, out),
            Received::Response(response) => self.response(response, now, out),
        }
    }

    /// Sends output report `id` (for a keyboard, its LEDs), `data`
    /// without the ID's byte; in the boot protocol `id` is not looked
    /// at. False if not ready, the link not secure enough, no such
    /// output report, or `data` too long.
    pub fn output(&mut self, id: u8, data: &[u8], now: u64, out: &mut dyn FnMut(Out)) -> bool {
        if self.step != Step::Ready || self.security < self.config.needs || data.len() > usize::from(self.bearer.mtu()) - 3 {
            return false;
        }
        let boot = self.boot;
        let Some(c) = self.chars[..self.count].iter().find(|c| {
            if boot {
                c.kind == Kind::BootOutput
            } else {
                c.kind == Kind::Report && c.report == Some(ReportKind::Output) && c.id == id
            }
        }) else {
            return false;
        };
        let (handle, properties) = (c.value, c.properties);
        let mut pdu = [0u8; MTU_MAX as usize];
        if properties & property::WRITE_WITHOUT_RESPONSE != 0 {
            let Some(n) = att::write(op::WRITE_COMMAND, handle, data, &mut pdu) else { return false };
            return self.bearer.command(&pdu[..n], &mut |bytes| out(Out::Send(bytes)));
        }
        if properties & property::WRITE == 0 {
            return false;
        }
        let mut value = [0u8; OUTPUT_MAX];
        value[..data.len()].copy_from_slice(data);
        // The latest wins: an LED state superseded need not be sent.
        self.queued = Some((handle, value, data.len()));
        self.flush(now, out);
        true
    }

    fn flush(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        if self.bearer.busy() {
            return;
        }
        let Some((handle, value, n)) = self.queued.take() else { return };
        let mut pdu = [0u8; MTU_MAX as usize];
        if let Some(len) = att::write(op::WRITE_REQUEST, handle, &value[..n], &mut pdu) {
            self.writing = self.bearer.request(&pdu[..len], now, &mut |bytes| out(Out::Send(bytes)));
        }
    }

    fn value(&mut self, handle: u16, value: &[u8], out: &mut dyn FnMut(Out)) {
        let boot = self.boot;
        let Some(c) = self.chars[..self.count].iter().find(|c| {
            c.value == handle
                && c.enabled
                && if boot { c.kind == Kind::BootInput } else { c.kind == Kind::Report && c.report == Some(ReportKind::Input) }
        }) else {
            self.counts.unknown += 1;
            return;
        };
        if self.security < self.config.needs {
            self.counts.insecure += 1;
            return;
        }
        let mut report = [0u8; 1 + MTU_MAX as usize];
        let at = usize::from(!boot && self.has_ids);
        report[0] = c.id;
        // The bearer took no PDU longer than the MTU: the value fits.
        let n = value.len().min(report.len() - at);
        report[at..at + n].copy_from_slice(&value[..n]);
        out(Out::Report(&report[..at + n]));
    }

    /// Asks a discovery request.
    fn ask(&mut self, pdu: &[u8], now: u64, out: &mut dyn FnMut(Out)) {
        self.steps += 1;
        if self.steps > STEPS_MAX {
            return self.fail(Failure::TooMany, out);
        }
        self.bearer.request(pdu, now, &mut |bytes| out(Out::Send(bytes)));
    }

    /// The link must be `want` (and at least `needs`); a link that is so
    /// already and still refused cannot be given more.
    fn need(&mut self, want: Security, out: &mut dyn FnMut(Out)) {
        let want = want.max(self.config.needs);
        if self.security >= want {
            return self.fail(Failure::Insecure, out);
        }
        self.wanted = Some(want);
        out(Out::NeedsSecurity(want));
    }

    fn find(&self, from: usize, mut what: impl FnMut(&Characteristic) -> bool) -> Option<usize> {
        (from..self.count).find(|&i| what(&self.chars[i]))
    }

    /// The characteristics' table is complete: the last one ends with the
    /// service.
    fn close_characteristics(&mut self) {
        if self.count > 0 && self.chars[self.count - 1].end == 0 {
            self.chars[self.count - 1].end = self.service.1;
        }
        self.step = Step::Descriptors { index: 0, start: 0 };
    }

    /// The Report Map is read (or there is none): which protocol.
    fn map_done(&mut self, out: &mut dyn FnMut(Out)) {
        if self.map_len > 0 {
            match hid::report::Descriptor::parse(&self.map[..self.map_len]) {
                Ok(d) => self.has_ids = d.has_ids,
                Err(_) => return self.fail(Failure::ReportMap, out),
            }
            self.boot = false;
        } else if self.find(0, |c| c.kind == Kind::BootInput).is_some() {
            self.boot = true;
        } else {
            return self.fail(Failure::NotHid, out);
        }
        self.step = Step::References { index: 0 };
    }

    /// Sends the next request, or goes on to the next step if there is
    /// nothing to ask in this one. Each `continue` moves to a later step
    /// or a later characteristic, so this ends.
    fn advance(&mut self, now: u64, out: &mut dyn FnMut(Out)) {
        loop {
            if self.bearer.busy() || self.wanted.is_some() {
                return;
            }
            match self.step {
                Step::Mtu => return self.ask(&att::exchange_mtu_request(self.bearer.ours()), now, out),
                Step::Services { start } => {
                    return self.ask(&att::read_by_group_type_request(start, 0xFFFF, uuid::PRIMARY_SERVICE), now, out);
                }
                Step::Characteristics { start } => {
                    if start > self.service.1 {
                        self.close_characteristics();
                        continue;
                    }
                    return self.ask(&att::read_by_type_request(start, self.service.1, uuid::CHARACTERISTIC), now, out);
                }
                Step::Descriptors { index, start } => {
                    let Some(i) = self.find(index, |c| matches!(c.kind, Kind::Report | Kind::BootInput)) else {
                        self.step = Step::Information;
                        continue;
                    };
                    let c = self.chars[i];
                    if c.value >= c.end {
                        self.step = Step::Descriptors { index: i + 1, start: 0 };
                        continue;
                    }
                    let start = start.max(c.value + 1);
                    if start > c.end {
                        self.step = Step::Descriptors { index: i + 1, start: 0 };
                        continue;
                    }
                    self.step = Step::Descriptors { index: i, start };
                    return self.ask(&att::find_information_request(start, c.end), now, out);
                }
                Step::Information => {
                    let Some(i) = self.find(0, |c| c.kind == Kind::Information) else {
                        self.step = Step::ReportMap;
                        continue;
                    };
                    return self.ask(&att::read_request(self.chars[i].value), now, out);
                }
                Step::ReportMap => {
                    let Some(i) = self.find(0, |c| c.kind == Kind::ReportMap) else {
                        self.map_done(out);
                        continue;
                    };
                    let handle = self.chars[i].value;
                    if self.map_len == 0 {
                        return self.ask(&att::read_request(handle), now, out);
                    }
                    return self.ask(&att::read_blob_request(handle, self.map_len as u16), now, out);
                }
                Step::References { index } => {
                    let boot = self.boot;
                    let Some(i) = self.find(index, |c| !boot && c.kind == Kind::Report && c.reference != 0) else {
                        self.step = Step::Secure;
                        continue;
                    };
                    self.step = Step::References { index: i };
                    return self.ask(&att::read_request(self.chars[i].reference), now, out);
                }
                Step::Secure => {
                    if self.security < self.config.needs {
                        self.wanted = Some(self.config.needs);
                        out(Out::NeedsSecurity(self.config.needs));
                        return;
                    }
                    // Report protocol (or boot, with no Report Map), written
                    // without response as HOGP has it (HOGP 4.4).
                    if let Some(i) = self.find(0, |c| c.kind == Kind::ProtocolMode) {
                        let c = self.chars[i];
                        if c.properties & property::WRITE_WITHOUT_RESPONSE != 0 {
                            let mut pdu = [0u8; 4];
                            if let Some(n) = att::write(op::WRITE_COMMAND, c.value, &[u8::from(!self.boot)], &mut pdu) {
                                self.bearer.command(&pdu[..n], &mut |bytes| out(Out::Send(bytes)));
                            }
                        }
                    }
                    self.step = Step::Subscribe { index: 0 };
                }
                Step::Subscribe { index } => {
                    let (boot, has_ids) = (self.boot, self.has_ids);
                    let subscribable = |c: &Characteristic| {
                        c.cccd != 0
                            && c.properties & property::NOTIFY != 0
                            && if boot {
                                c.kind == Kind::BootInput
                            } else {
                                // An ID 0 report where the map has IDs is
                                // no report the map describes.
                                c.kind == Kind::Report && c.report == Some(ReportKind::Input) && (c.id != 0 || !has_ids)
                            }
                    };
                    let Some(i) = self.find(index, subscribable) else {
                        if !self.chars[..self.count].iter().any(|c| c.enabled) {
                            return self.fail(Failure::NoInput, out);
                        }
                        self.step = Step::Ready;
                        let keyboard = Keyboard {
                            report_map: &self.map[..self.map_len],
                            has_ids: self.has_ids,
                            boot: self.boot,
                            information: self.information,
                        };
                        out(Out::Ready(keyboard));
                        return;
                    };
                    self.step = Step::Subscribe { index: i };
                    let mut pdu = [0u8; 5];
                    let n = att::write(op::WRITE_REQUEST, self.chars[i].cccd, &[0x01, 0x00], &mut pdu).unwrap_or(0);
                    return self.ask(&pdu[..n], now, out);
                }
                Step::Ready | Step::Over => return,
            }
        }
    }

    fn response(&mut self, response: Pdu, now: u64, out: &mut dyn FnMut(Out)) {
        if self.step == Step::Ready {
            // Only an output report's Write Request is asked once ready.
            if self.writing {
                self.writing = false;
                if response != Pdu::WriteResponse {
                    self.counts.refused += 1;
                }
            }
            return self.flush(now, out);
        }
        if let Pdu::Error { request, code, .. } = response {
            if let Some(want) = att::security_wanted(code, self.security) {
                return self.need(want, out);
            }
            return self.refused(request, code, now, out);
        }
        let done = match (self.step, response) {
            (Step::Mtu, Pdu::MtuResponse(_)) => {
                self.step = Step::Services { start: 1 };
                Ok(())
            }
            (Step::Services { start }, Pdu::ReadByGroupType(e)) => self.services(start, e),
            (Step::Characteristics { start }, Pdu::ReadByType(e)) => self.characteristics(start, e),
            (Step::Descriptors { index, start }, Pdu::FindInformation(e)) => self.descriptors(index, start, e),
            (Step::Information, Pdu::Read(v)) => {
                if let &[a, b, country, flags] = v {
                    self.information = Some(Information { version: u16::from_le_bytes([a, b]), country, flags });
                    self.step = Step::ReportMap;
                    Ok(())
                } else {
                    Err(Failure::Malformed)
                }
            }
            (Step::ReportMap, Pdu::Read(v) | Pdu::ReadBlob(v)) => {
                if self.map_len + v.len() > REPORT_MAP_MAX {
                    Err(Failure::TooLong)
                } else {
                    self.map[self.map_len..self.map_len + v.len()].copy_from_slice(v);
                    self.map_len += v.len();
                    // A piece shorter than a whole response is the last.
                    if v.len() < usize::from(self.bearer.mtu()) - 1 {
                        self.map_done(out);
                    }
                    Ok(())
                }
            }
            (Step::References { index }, Pdu::Read(v)) => {
                let &[id, kind] = v else { return self.fail(Failure::Malformed, out) };
                let c = &mut self.chars[index];
                c.id = id;
                c.report = match kind {
                    1 => Some(ReportKind::Input),
                    2 => Some(ReportKind::Output),
                    3 => Some(ReportKind::Feature),
                    _ => None,
                };
                if c.report.is_none() {
                    self.counts.skipped += 1;
                }
                self.step = Step::References { index: index + 1 };
                Ok(())
            }
            (Step::Subscribe { index }, Pdu::WriteResponse) => {
                self.chars[index].enabled = true;
                self.step = Step::Subscribe { index: index + 1 };
                Ok(())
            }
            // The bearer has matched the response to the request; a
            // request of no step's is a bug of ours, not the peer's.
            _ => Err(Failure::Unexpected),
        };
        match done {
            Ok(()) => self.advance(now, out),
            Err(why) => self.fail(why, out),
        }
    }

    /// An Error Response not for want of security.
    fn refused(&mut self, request: u8, code: u8, now: u64, out: &mut dyn FnMut(Out)) {
        let not_found = code == error::ATTRIBUTE_NOT_FOUND;
        match self.step {
            // A server without Exchange MTU: 23 it is.
            Step::Mtu => self.step = Step::Services { start: 1 },
            Step::Services { .. } if not_found => {
                if !self.have_service {
                    return self.fail(Failure::NotHid, out);
                }
                self.step = Step::Characteristics { start: self.service.0 };
            }
            Step::Characteristics { .. } if not_found => self.close_characteristics(),
            Step::Descriptors { index, .. } if not_found => self.step = Step::Descriptors { index: index + 1, start: 0 },
            // HID Information is not needed to use the keyboard.
            Step::Information => self.step = Step::ReportMap,
            Step::ReportMap if self.map_len == 0 => self.map_done(out),
            // A Read Blob past the end: the map is whole.
            Step::ReportMap if code == error::ATTRIBUTE_NOT_LONG || code == error::INVALID_OFFSET => self.map_done(out),
            Step::References { index } => {
                self.counts.skipped += 1;
                self.step = Step::References { index: index + 1 };
            }
            _ => return self.fail(Failure::Refused { request, code }, out),
        }
        self.advance(now, out);
    }

    /// A Read By Group Type response of primary services from `start`.
    fn services(&mut self, start: u16, e: Entries) -> Result<(), Failure> {
        if e.width != 6 && e.width != 20 {
            return Err(Failure::Malformed);
        }
        let mut floor = start;
        let mut last = 0;
        for entry in e.iter() {
            let (first, end) = (le16(entry, 0), le16(entry, 2));
            if first < floor || end < first {
                return Err(Failure::Handles);
            }
            let kind = Uuid::read(&entry[4..]).ok_or(Failure::Malformed)?;
            if kind.as_short() == Some(uuid::HUMAN_INTERFACE_DEVICE) {
                if self.have_service {
                    self.counts.skipped += 1;
                } else {
                    self.service = (first, end);
                    self.have_service = true;
                }
            }
            last = end;
            floor = end.saturating_add(1);
            if end == u16::MAX {
                break;
            }
        }
        self.step = if last == u16::MAX {
            if !self.have_service {
                return Err(Failure::NotHid);
            }
            Step::Characteristics { start: self.service.0 }
        } else {
            Step::Services { start: last + 1 }
        };
        Ok(())
    }

    /// A Read By Type response of characteristic declarations from
    /// `start`, in the HID service.
    fn characteristics(&mut self, start: u16, e: Entries) -> Result<(), Failure> {
        if e.width != 7 && e.width != 21 {
            return Err(Failure::Malformed);
        }
        let end = self.service.1;
        let mut floor = start;
        let mut last = start;
        for entry in e.iter() {
            let (declaration, properties, value) = (le16(entry, 0), entry[2], le16(entry, 3));
            // The value follows its declaration (GATT, Part G 3.3.2).
            if declaration < floor || declaration >= end || value != declaration + 1 {
                return Err(Failure::Handles);
            }
            let kind = Uuid::read(&entry[5..]).ok_or(Failure::Malformed)?;
            if self.count > 0 && self.chars[self.count - 1].end == 0 {
                self.chars[self.count - 1].end = declaration - 1;
            }
            let kind = match kind.as_short() {
                Some(uuid::HID_INFORMATION) => Some(Kind::Information),
                Some(uuid::REPORT_MAP) => Some(Kind::ReportMap),
                Some(uuid::PROTOCOL_MODE) => Some(Kind::ProtocolMode),
                Some(uuid::REPORT) => Some(Kind::Report),
                Some(uuid::BOOT_KEYBOARD_INPUT) => Some(Kind::BootInput),
                Some(uuid::BOOT_KEYBOARD_OUTPUT) => Some(Kind::BootOutput),
                _ => None,
            };
            if let Some(kind) = kind {
                let reports = self.chars[..self.count].iter().filter(|c| c.kind == Kind::Report).count();
                let taken = if kind == Kind::Report {
                    reports < REPORTS_MAX
                } else {
                    // One of each other kind: the first.
                    !self.chars[..self.count].iter().any(|c| c.kind == kind)
                };
                if taken && self.count < CHARACTERISTICS_MAX {
                    self.chars[self.count] = Characteristic { kind, value, properties, ..NONE };
                    self.count += 1;
                } else {
                    self.counts.skipped += 1;
                }
            }
            floor = value.saturating_add(1);
            last = value;
        }
        if last >= end {
            self.close_characteristics();
        } else {
            self.step = Step::Characteristics { start: last + 1 };
        }
        Ok(())
    }

    /// A Find Information response for characteristic `index`'s
    /// descriptors, from `start`.
    fn descriptors(&mut self, index: usize, start: u16, e: Entries) -> Result<(), Failure> {
        let end = self.chars[index].end;
        let mut floor = start;
        let mut last = start;
        for entry in e.iter() {
            let handle = le16(entry, 0);
            if handle < floor || handle > end {
                return Err(Failure::Handles);
            }
            let kind = Uuid::read(&entry[2..]).ok_or(Failure::Malformed)?;
            let c = &mut self.chars[index];
            match kind.as_short() {
                Some(uuid::CLIENT_CHARACTERISTIC_CONFIGURATION) if c.cccd == 0 => c.cccd = handle,
                Some(uuid::REPORT_REFERENCE) if c.reference == 0 => c.reference = handle,
                _ => {}
            }
            last = handle;
            floor = handle.saturating_add(1);
        }
        self.step = if last >= end {
            Step::Descriptors { index: index + 1, start: 0 }
        } else {
            Step::Descriptors { index, start: last + 1 }
        };
        Ok(())
    }
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

#[cfg(test)]
#[path = "hogp_tests.rs"]
mod tests;
