//! Bluetooth's ATT client and HOGP (bluetooth/src/att.rs and hogp.rs,
//! `hogp::Client`; bt-att-1): a keyboard's discovery, the fuzzer
//! between this host and an honest keyboard's GATT server. The first
//! byte chooses the link's security at the start (bit 0: authenticated,
//! else none), the keyboard (bit 1: a Report Map, else the boot
//! keyboard only; bit 2: report IDs), the MTU asked (bits 3-4). Then
//! steps, each's first byte choosing (low three bits):
//!   0  the client's next PDU answered by the keyboard, as it is;
//!   1  the same with one byte of the answer changed: its place, the XOR;
//!   2  a PDU of the fuzzer's own: a length byte and that many bytes;
//!   3  a notification: a handle's low byte, a length, the value;
//!   4  the link's security now (the next byte, of three);
//!   5  time passes: that many seconds;
//!   6  the client's next PDU dropped (never answered);
//!   7  an output report: its ID, a length, the bytes.
//! Nothing may panic. Every PDU sent is one byte at least and no longer
//! than the MTU; nothing is said after the end, which comes once at most
//! and exactly when `is_over` says; Ready comes once at most; and no
//! report comes out while the link is short of authenticated.
#![no_main]
use bluetooth::att::{self, op, property, uuid, Uuid};
use bluetooth::hogp::{Client, Config, Out};
use bluetooth::l2cap::Security;
use std::collections::VecDeque;

const MAP: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, //
    0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, //
    0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, //
    0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, //
    0xC0, 0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x02, 0x15, 0x00, 0x26, 0xFF, 0x03, 0x19, 0x00, //
    0x2A, 0xFF, 0x03, 0x75, 0x10, 0x95, 0x01, 0x81, 0x00, 0xC0,
];

/// The keyboard's attributes: handle order, type, value.
fn table(with_map: bool, ids: bool) -> Vec<(Uuid, Vec<u8>)> {
    let mut t: Vec<(Uuid, Vec<u8>)> = Vec::new();
    let service = |t: &mut Vec<(Uuid, Vec<u8>)>, kind: u16| t.push((Uuid::short(uuid::PRIMARY_SERVICE), kind.to_le_bytes().to_vec()));
    let characteristic = |t: &mut Vec<(Uuid, Vec<u8>)>, kind: u16, properties: u8, value: &[u8]| {
        let value_handle = t.len() as u16 + 2;
        let mut d = vec![properties];
        d.extend_from_slice(&value_handle.to_le_bytes());
        d.extend_from_slice(&kind.to_le_bytes());
        t.push((Uuid::short(uuid::CHARACTERISTIC), d));
        t.push((Uuid::short(kind), value.to_vec()));
    };
    let descriptor = |t: &mut Vec<(Uuid, Vec<u8>)>, kind: u16, value: &[u8]| t.push((Uuid::short(kind), value.to_vec()));
    let notify = property::READ | property::NOTIFY;
    let id = |n: u8| if ids { n } else { 0 };
    service(&mut t, uuid::BATTERY);
    characteristic(&mut t, 0x2A19, notify, &[90]);
    descriptor(&mut t, uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0]);
    service(&mut t, uuid::HUMAN_INTERFACE_DEVICE);
    characteristic(&mut t, uuid::HID_INFORMATION, property::READ, &[0x11, 0x01, 0, 2]);
    if with_map {
        characteristic(&mut t, uuid::REPORT_MAP, property::READ, if ids { MAP } else { &MAP[..65] });
    }
    characteristic(&mut t, uuid::PROTOCOL_MODE, property::READ | property::WRITE_WITHOUT_RESPONSE, &[1]);
    characteristic(&mut t, uuid::REPORT, notify, &[0; 8]);
    descriptor(&mut t, uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0]);
    descriptor(&mut t, uuid::REPORT_REFERENCE, &[id(1), 1]);
    if ids {
        characteristic(&mut t, uuid::REPORT, notify, &[0; 2]);
        descriptor(&mut t, uuid::REPORT_REFERENCE, &[2, 1]);
        descriptor(&mut t, uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0]);
    }
    characteristic(&mut t, uuid::REPORT, property::READ | property::WRITE, &[0]);
    descriptor(&mut t, uuid::REPORT_REFERENCE, &[id(1), 2]);
    characteristic(&mut t, uuid::BOOT_KEYBOARD_INPUT, notify, &[0; 8]);
    descriptor(&mut t, uuid::CLIENT_CHARACTERISTIC_CONFIGURATION, &[0, 0]);
    characteristic(&mut t, uuid::BOOT_KEYBOARD_OUTPUT, property::READ | property::WRITE_WITHOUT_RESPONSE, &[0]);
    service(&mut t, uuid::DEVICE_INFORMATION);
    characteristic(&mut t, 0x2A50, property::READ, &[2, 0x6D, 0x04, 1, 0, 1, 0]);
    t
}

/// The keyboard's answer to `pdu`, from `t` (handle n is t[n - 1]).
fn answer(t: &mut [(Uuid, Vec<u8>)], mtu: &mut usize, pdu: &[u8]) -> Option<Vec<u8>> {
    let error = |request: u8, handle: u16, code: u8| {
        let [a, b] = handle.to_le_bytes();
        Some(vec![op::ERROR_RESPONSE, request, a, b, code])
    };
    let &opcode = pdu.first()?;
    let h = |at: usize| pdu.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let at = |handle: u16| usize::from(handle).checked_sub(1).filter(|&i| i < t.len());
    match opcode {
        op::EXCHANGE_MTU_REQUEST => {
            *mtu = usize::from(h(1)?).clamp(23, 64);
            Some(vec![op::EXCHANGE_MTU_RESPONSE, 64, 0])
        }
        op::READ_BY_GROUP_TYPE_REQUEST | op::READ_BY_TYPE_REQUEST | op::FIND_INFORMATION_REQUEST => {
            let (start, end) = (h(1)?, h(3)?);
            let kind = if opcode == op::FIND_INFORMATION_REQUEST { None } else { Some(Uuid::short(h(5)?)) };
            let mut rsp = vec![opcode + 1, 0];
            let mut width = 0;
            for handle in start.max(1)..=end.min(t.len() as u16) {
                let (k, v) = &t[usize::from(handle) - 1];
                if kind.map_or(false, |kind| kind != *k) {
                    continue;
                }
                let mut e = handle.to_le_bytes().to_vec();
                match opcode {
                    op::READ_BY_GROUP_TYPE_REQUEST => {
                        let next = (usize::from(handle)..t.len()).find(|&i| t[i].0 == *k).map_or(0xFFFF, |i| i as u16);
                        e.extend_from_slice(&next.to_le_bytes());
                        e.extend_from_slice(v);
                    }
                    op::READ_BY_TYPE_REQUEST => e.extend_from_slice(&v[..v.len().min(*mtu - 4)]),
                    _ => e.extend_from_slice(&k.as_short()?.to_le_bytes()),
                }
                if width == 0 {
                    width = e.len();
                }
                if e.len() != width || rsp.len() + width > *mtu {
                    break;
                }
                rsp.extend_from_slice(&e);
            }
            if width == 0 {
                return error(opcode, start, att::error::ATTRIBUTE_NOT_FOUND);
            }
            rsp[1] = if opcode == op::FIND_INFORMATION_REQUEST { 1 } else { width as u8 };
            Some(rsp)
        }
        op::READ_REQUEST | op::READ_BLOB_REQUEST => {
            let handle = h(1)?;
            let Some(i) = at(handle) else { return error(opcode, handle, att::error::INVALID_HANDLE) };
            let offset = if opcode == op::READ_BLOB_REQUEST { usize::from(h(3)?) } else { 0 };
            let v = &t[i].1;
            if offset > v.len() {
                return error(opcode, handle, att::error::INVALID_OFFSET);
            }
            let mut rsp = vec![opcode + 1];
            rsp.extend_from_slice(&v[offset..v.len().min(offset + *mtu - 1)]);
            Some(rsp)
        }
        op::WRITE_REQUEST | op::WRITE_COMMAND => {
            let handle = h(1)?;
            if let Some(i) = at(handle) {
                t[i].1 = pdu[3..].to_vec();
            }
            (opcode == op::WRITE_REQUEST).then(|| vec![op::WRITE_RESPONSE])
        }
        _ => None,
    }
}

#[derive(Default)]
struct Seen {
    queue: VecDeque<Vec<u8>>,
    ended: bool,
    ready: bool,
    security: Option<Security>,
    /// The longest PDU sent in this step.
    longest: usize,
}

impl Seen {
    fn out(&mut self) -> impl FnMut(Out) + '_ {
        move |out| {
            assert!(!self.ended, "{out:?} after the end");
            match out {
                Out::Send(pdu) => {
                    assert!(!pdu.is_empty() && pdu.len() <= usize::from(att::MTU_MAX), "{pdu:02x?}");
                    self.longest = self.longest.max(pdu.len());
                    self.queue.push_back(pdu.to_vec());
                }
                Out::NeedsSecurity(s) => assert!(s >= Security::Encrypted),
                Out::Ready(k) => {
                    assert!(!self.ready, "ready twice");
                    assert!(k.report_map.len() <= bluetooth::hogp::REPORT_MAP_MAX);
                    self.ready = true;
                }
                Out::Report(r) => {
                    assert_eq!(self.security, Some(Security::Authenticated), "a report on a link short of its needs");
                    assert!(r.len() <= 1 + usize::from(att::MTU_MAX));
                }
                Out::Failed(_) => self.ended = true,
            }
        }
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&setup, mut at)) = data.split_first() else { return 0 };
    let start = if setup & 1 != 0 { Security::Authenticated } else { Security::None };
    let mut t = table(setup & 2 != 0, setup & 4 != 0);
    let asked = [23u16, 64, 247, 0][usize::from(setup >> 3 & 3)];
    let mut client = Client::new(Config { mtu: asked, needs: Security::Authenticated }, start);
    let mut seen = Seen { security: Some(start), ..Seen::default() };
    let mut server_mtu = 23usize;
    let mut now = 0u64;
    client.start(now, &mut seen.out());
    let mut take = |n: usize| -> Option<&[u8]> {
        let (head, rest) = (at.get(..n)?, at.get(n..)?);
        at = rest;
        Some(head)
    };
    for _ in 0..4096 {
        let Some(&[step]) = take(1) else { break };
        let mtu_before = client.mtu();
        seen.longest = 0;
        match step & 7 {
            0 | 1 => {
                let Some(pdu) = seen.queue.pop_front() else { continue };
                let Some(mut reply) = answer(&mut t, &mut server_mtu, &pdu) else { continue };
                if step & 7 == 1 {
                    let Some(&[place, xor]) = take(2) else { break };
                    let i = usize::from(place) % reply.len();
                    reply[i] ^= xor;
                }
                client.receive(&reply, now, &mut seen.out());
            }
            2 => {
                let Some(&[length]) = take(1) else { break };
                let Some(pdu) = take(usize::from(length)) else { break };
                let pdu = pdu.to_vec();
                client.receive(&pdu, now, &mut seen.out());
            }
            3 => {
                let Some(&[handle, length]) = take(2) else { break };
                let Some(value) = take(usize::from(length) % 32) else { break };
                let mut pdu = vec![op::HANDLE_VALUE_NOTIFICATION, handle, 0];
                pdu.extend_from_slice(value);
                client.receive(&pdu, now, &mut seen.out());
            }
            4 => {
                let Some(&[level]) = take(1) else { break };
                let level = [Security::None, Security::Encrypted, Security::Authenticated][usize::from(level % 3)];
                seen.security = Some(level);
                client.security(level, now, &mut seen.out());
            }
            5 => {
                let Some(&[seconds]) = take(1) else { break };
                now += u64::from(seconds) * 1000;
                client.tick(now, &mut seen.out());
            }
            6 => {
                seen.queue.pop_front();
            }
            _ => {
                let Some(&[id, length]) = take(2) else { break };
                let Some(bytes) = take(usize::from(length) % 32) else { break };
                let bytes = bytes.to_vec();
                client.output(id, &bytes, now, &mut seen.out());
            }
        }
        assert_eq!(client.is_over(), seen.ended, "over exactly when it said so");
        assert!(client.mtu() >= att::MTU_DEFAULT && client.mtu() <= att::MTU_MAX);
        // A step's MTU is the one before it or the one it agreed.
        assert!(seen.longest <= usize::from(mtu_before.max(client.mtu())), "a PDU past the MTU");
    }
});
