//! Bluetooth's HID profile host (bluetooth/src/hidp.rs, `hidp::Client`;
//! bt-classic-hid-1): a classic keyboard's SDP record, its control and
//! interrupt channels, its HANDSHAKEs and reports, the fuzzer between
//! the client and an honest keyboard. The first byte chooses the link's
//! security at the start (bits 0-1: none, encrypted, authenticated) and
//! the keyboard (bit 2: its record has a descriptor; bit 3: report IDs;
//! bits 4-5: the SDP answer's piece size, 16 << n; bit 6: a keyboard
//! back, started with `again` - the descriptor kept if bit 2, else
//! none; bt-classic-again-1). Then steps, each's
//! first byte choosing (low three bits):
//!   0  the client's last ask answered as the keyboard does: a channel
//!      opened (its MTU the next byte, at least 48), SDP's next piece,
//!      SET_PROTOCOL's HANDSHAKE (SUCCESSFUL)
//!   1  a frame of the fuzzer's own: on SDP's, the control or the
//!      interrupt channel, or one not the client's (the top bits); a
//!      length byte and that many bytes
//!   2  a channel closed: the top bits choose which; cid 0 (refused)
//!      for one asked for and not open
//!   3  a channel opened that was not asked for: its PSM (one of five),
//!      its CID
//!   4  time passes: that many seconds
//!   5  the link's security now (the next byte, of three)
//!   6  an input report as the keyboard sends it: a key's usage
//!   7  SDP's answer with one byte changed: its place, the XOR
//! Nothing may panic. Nothing is said after the end (Failed, Unplugged,
//! NeedsSecurity), which comes once at most and exactly when `is_over`
//! says; Ready comes once at most and only once the interrupt channel is
//! open, after the control one; no HID channel is asked for while the
//! link is short of authenticated, and NeedsSecurity only then; a frame
//! is sent only on a channel opened to the client, never longer than its
//! MTU, never empty; only channels opened are closed; reports come only
//! after Ready, and are the boot keyboard's eight bytes in the boot
//! protocol. A keyboard back is never asked for SDP.
#![no_main]
use bluetooth::hidp::{Client, Out, BOOT_KEYBOARD_ID, BOOT_REPORT, DATA_INPUT};
use bluetooth::l2cap::{Security, PSM_HID_CONTROL, PSM_HID_INTERRUPT, PSM_SDP};

const SDP: u16 = 0x40;
const CONTROL: u16 = 0x41;
const INTERRUPT: u16 = 0x42;

const KEYBOARD: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, //
    0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x06, 0x75, 0x08, //
    0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
];
const WITH_IDS: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, //
    0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x06, //
    0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
];

fn seq(items: &[Vec<u8>]) -> Vec<u8> {
    let body = items.concat();
    let mut v = vec![0x36];
    v.extend_from_slice(&(body.len() as u16).to_be_bytes());
    v.extend_from_slice(&body);
    v
}
fn u16e(v: u16) -> Vec<u8> {
    let [a, b] = v.to_be_bytes();
    vec![0x09, a, b]
}
fn uuid(v: u16) -> Vec<u8> {
    let [a, b] = v.to_be_bytes();
    vec![0x19, a, b]
}
fn text(bytes: &[u8]) -> Vec<u8> {
    let mut v = vec![0x25, bytes.len() as u8];
    v.extend_from_slice(bytes);
    v
}

/// The keyboard's attribute lists: one HID record.
fn record(descriptor: Option<&[u8]>) -> Vec<u8> {
    let mut items = vec![
        u16e(0x0001),
        seq(&[uuid(0x1124)]),
        u16e(0x0004),
        seq(&[seq(&[uuid(0x0100), u16e(PSM_HID_CONTROL)]), seq(&[uuid(0x0011)])]),
        u16e(0x000D),
        seq(&[seq(&[seq(&[uuid(0x0100), u16e(PSM_HID_INTERRUPT)]), seq(&[uuid(0x0011)])])]),
        u16e(0x0202),
        vec![0x08, 0x40],
    ];
    if let Some(d) = descriptor {
        items.push(u16e(0x0206));
        items.push(seq(&[seq(&[vec![0x08, 0x22], text(d)])]));
    }
    seq(&[seq(&items)])
}

struct Watch {
    over: bool,
    ready: bool,
    boot: bool,
    security: Security,
    /// Channels open to the client: (cid, psm, mtu).
    open: Vec<(u16, u16, u16)>,
    /// What the client last asked for: a channel, SDP's answer, the
    /// HANDSHAKE.
    connect: Option<u16>,
    sdp_asked: Option<(u16, Vec<u8>)>,
    protocol_asked: bool,
    again: bool,
}

impl Watch {
    fn take(&mut self, o: Out) {
        assert!(!self.over, "said after the end: {o:?}");
        match o {
            Out::Connect(psm) => {
                assert!(matches!(psm, PSM_SDP | PSM_HID_CONTROL | PSM_HID_INTERRUPT));
                assert!(!(self.again && psm == PSM_SDP), "SDP asked of a keyboard back");
                if psm != PSM_SDP {
                    assert!(self.security == Security::Authenticated, "a HID channel on a link short of authenticated");
                }
                if psm == PSM_HID_INTERRUPT {
                    assert!(self.open.iter().any(|c| c.1 == PSM_HID_CONTROL), "interrupt before control");
                }
                assert!(!self.open.iter().any(|c| c.1 == psm), "a second channel to {psm:#x}");
                self.connect = Some(psm);
            }
            Out::Send { cid, payload } => {
                let Some(&(_, psm, mtu)) = self.open.iter().find(|c| c.0 == cid) else { panic!("sent on {cid:#x}, not open") };
                assert!(!payload.is_empty() && payload.len() <= usize::from(mtu));
                match psm {
                    PSM_SDP => {
                        assert_eq!(payload[0], 0x06);
                        self.sdp_asked = Some((u16::from_be_bytes([payload[1], payload[2]]), payload.to_vec()));
                    }
                    PSM_HID_CONTROL => {
                        assert_eq!(payload.len(), 1);
                        if payload[0] == 0x70 {
                            self.protocol_asked = true;
                        } else {
                            assert_eq!(payload[0], 0x03, "only HANDSHAKE unsupported, else");
                        }
                    }
                    _ => panic!("sent on the interrupt channel"),
                }
            }
            Out::Disconnect(cid) => {
                let at = self.open.iter().position(|c| c.0 == cid);
                // A channel opened that was not asked for is closed too:
                // the watch never kept it.
                if let Some(at) = at {
                    self.open.remove(at);
                }
            }
            Out::NeedsSecurity(s) => {
                assert!(self.security < s && s == Security::Authenticated);
                self.over = true;
            }
            Out::Ready(k) => {
                assert!(!self.ready, "Ready twice");
                assert!(self.open.iter().any(|c| c.1 == PSM_HID_CONTROL) && self.open.iter().any(|c| c.1 == PSM_HID_INTERRUPT));
                assert_eq!(k.boot, k.descriptor.is_empty());
                self.ready = true;
                self.boot = k.boot;
            }
            Out::Report(r) => {
                assert!(self.ready, "a report before Ready");
                if self.boot {
                    assert_eq!(r.len(), BOOT_REPORT);
                } else {
                    assert!(!r.is_empty());
                }
            }
            Out::Unplugged | Out::Failed(_) => self.over = true,
        }
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&first, mut at)) = data.split_first() else { return 0 };
    let security = [Security::None, Security::Encrypted, Security::Authenticated][usize::from(first & 3) % 3];
    let descriptor = if first & 8 != 0 { WITH_IDS } else { KEYBOARD };
    let lists = record((first & 4 != 0).then_some(descriptor));
    let piece = 16usize << ((first >> 4) & 3);
    let mut client = Client::new(security);
    let again = first & 0x40 != 0;
    let mut watch = Watch { over: false, ready: false, boot: false, security, open: Vec::new(), connect: None, sdp_asked: None, protocol_asked: false, again };
    let mut now = 0u64;
    macro_rules! run {
        ($call:expr) => {{
            let watch = &mut watch;
            $call(&mut client, &mut |o| watch.take(o));
            assert_eq!(watch.over, client.is_over(), "the end said and the end kept differ");
        }};
    }
    if again {
        let kept = (first & 4 != 0).then_some(descriptor);
        run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.again(kept, now, o));
    } else {
        run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.start(now, o));
    }
    let mut take = |n: usize| -> Option<&[u8]> {
        let (head, rest) = (at.get(..n)?, at.get(n..)?);
        at = rest;
        Some(head)
    };
    let cid_of = |psm: u16| match psm {
        PSM_SDP => SDP,
        PSM_HID_CONTROL => CONTROL,
        _ => INTERRUPT,
    };
    for _ in 0..256 {
        let Some(&[step]) = take(1) else { break };
        let which = step >> 6;
        match step & 7 {
            0 => {
                if let Some(psm) = watch.connect.take() {
                    let mtu = u16::from(take(1).map_or(0, |b| b[0])).max(48) + if psm == PSM_SDP { 0 } else { 600 };
                    let cid = cid_of(psm);
                    watch.open.push((cid, psm, mtu));
                    run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.opened(cid, psm, mtu, now, o));
                } else if let Some((transaction, request)) = watch.sdp_asked.take() {
                    // The continuation state: the piece's number, if any.
                    let offset = if request.get(19) == Some(&1) { usize::from(request[20]) * piece } else { 0 };
                    let start = offset.min(lists.len());
                    let end = (start + piece).min(lists.len());
                    let mut p = (end as u16 - start as u16).to_be_bytes().to_vec();
                    p.extend_from_slice(&lists[start..end]);
                    if end < lists.len() {
                        p.extend_from_slice(&[1, (end / piece) as u8]);
                    } else {
                        p.push(0);
                    }
                    let mut pdu = vec![0x07];
                    pdu.extend_from_slice(&transaction.to_be_bytes());
                    pdu.extend_from_slice(&(p.len() as u16).to_be_bytes());
                    pdu.extend_from_slice(&p);
                    run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.data(SDP, &pdu, now, o));
                } else if watch.protocol_asked {
                    watch.protocol_asked = false;
                    let control = watch.open.iter().find(|c| c.1 == PSM_HID_CONTROL).map_or(CONTROL, |c| c.0);
                    run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.data(control, &[0x00], now, o));
                }
            }
            1 => {
                let Some(&[n]) = take(1) else { break };
                let Some(bytes) = take(usize::from(n)) else { break };
                let cid = [SDP, CONTROL, INTERRUPT, 0x77][usize::from(which)];
                run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.data(cid, bytes, now, o));
            }
            2 => {
                let psm = [PSM_SDP, PSM_HID_CONTROL, PSM_HID_INTERRUPT, PSM_SDP][usize::from(which)];
                let cid = match watch.open.iter().position(|c| c.1 == psm) {
                    Some(at) => watch.open.remove(at).0,
                    None if watch.connect == Some(psm) => {
                        watch.connect = None;
                        0
                    }
                    None => 0x55,
                };
                run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.closed(cid, psm, now, o));
            }
            3 => {
                let Some(b) = take(2) else { break };
                let psm = [PSM_SDP, PSM_HID_CONTROL, PSM_HID_INTERRUPT, 0x0019, 0x0003][usize::from(b[0]) % 5];
                let cid = 0x60 + u16::from(b[1] & 0x1F);
                // L2CAP never gives one CID to two channels at once.
                if watch.open.iter().any(|c| c.0 == cid) {
                    continue;
                }
                // Kept open unless the client closes it at once.
                watch.open.push((cid, psm, 672));
                run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.opened(cid, psm, 672, now, o));
                if watch.connect == Some(psm) {
                    watch.connect = None;
                }
            }
            4 => {
                let Some(&[s]) = take(1) else { break };
                now += u64::from(s) * 1000;
                run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.tick(now, o));
            }
            5 => {
                let Some(&[s]) = take(1) else { break };
                let s = [Security::None, Security::Encrypted, Security::Authenticated][usize::from(s) % 3];
                watch.security = s;
                run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.security(s, o));
            }
            6 => {
                let Some(&[key]) = take(1) else { break };
                let mut r = vec![DATA_INPUT];
                if watch.boot {
                    r.extend_from_slice(&[BOOT_KEYBOARD_ID, 0, 0, key, 0, 0, 0, 0, 0]);
                } else if first & 8 != 0 {
                    r.extend_from_slice(&[1, 0, 0, key, 0, 0, 0, 0, 0]);
                } else {
                    r.extend_from_slice(&[0, 0, key, 0, 0, 0, 0, 0]);
                }
                let interrupt = watch.open.iter().find(|c| c.1 == PSM_HID_INTERRUPT).map_or(INTERRUPT, |c| c.0);
                run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.data(interrupt, &r, now, o));
            }
            _ => {
                let Some(b) = take(2) else { break };
                let Some((transaction, _)) = watch.sdp_asked.take() else { continue };
                let mut p = (lists.len() as u16).to_be_bytes().to_vec();
                p.extend_from_slice(&lists);
                p.push(0);
                let mut pdu = vec![0x07];
                pdu.extend_from_slice(&transaction.to_be_bytes());
                pdu.extend_from_slice(&(p.len() as u16).to_be_bytes());
                pdu.extend_from_slice(&p);
                let place = usize::from(b[0]) % pdu.len();
                pdu[place] ^= b[1];
                run!(|c: &mut Client, o: &mut dyn FnMut(Out)| c.data(SDP, &pdu, now, o));
            }
        }
    }
});
