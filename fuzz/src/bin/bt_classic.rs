//! Bluetooth's classic pairer (bluetooth/src/classic.rs, `Pairer`;
//! bt-classic-1): what a radio and the devices around it say, in any
//! order. Each step's first byte chooses (its low four bits; its top two
//! a device of four), the next bytes are its own:
//!   0  the user asks to pair with device D
//!   1  a classic link up to device D: handle (2 bits)
//!   2  the connection to D not made: a status
//!   3  a link down: handle
//!   4  encryption changed: handle, status, enabled
//!   5  an event: its code (one of Secure Simple Pairing's), a length
//!      and that many bytes after the device's address
//!   6  the user types a passkey (3 bytes), or gives up
//!   7  the user answers a comparison
//!   8  the user cancels
//!   9  time passes: that many seconds
//!   10 the user forgets device D
//!   11 a bond added from before, for device D
//!   12 Read Encryption Key Size answered: handle, status, size
//! Nothing may panic. Every command is one the pairer makes, with its
//! parameters' length; a link key is given only as a bond's own, to its
//! device; Paired and Secured come only just after the security they
//! give (Authenticated exactly when they say), and only after AES-CCM
//! was said and a whole key's size; at most `BONDS` bonds are kept.
#![no_main]
use bluetooth::classic::{Bond, Do, Pairer, AES_CCM, BONDS, KEY_SIZE};
use bluetooth::l2cap::Security;
use bluetooth::smp::Secret;
use bluetooth::{ev, op, Address, Event};

const DEVICES: [Address; 4] = [Address([1; 6]), Address([2; 6]), Address([3; 6]), Address([4; 6])];
const CODES: [u8; 10] = [
    ev::LINK_KEY_REQUEST,
    ev::IO_CAPABILITY_REQUEST,
    ev::IO_CAPABILITY_RESPONSE,
    ev::USER_CONFIRMATION_REQUEST,
    ev::USER_PASSKEY_NOTIFICATION,
    ev::USER_PASSKEY_REQUEST,
    ev::SIMPLE_PAIRING_COMPLETE,
    ev::LINK_KEY_NOTIFICATION,
    ev::AUTHENTICATION_COMPLETE,
    ev::COMMAND_STATUS,
];

#[derive(Default)]
struct Watch {
    security: [Option<Security>; 4],
    /// Per handle: AES-CCM was said, and then a whole key's size.
    aes: [bool; 4],
    sized: [bool; 4],
    /// The bonds' keys, as the pairer has them (for its link key replies).
    bonds: Vec<(Address, [u8; 16])>,
}

impl Watch {
    fn out(&mut self) -> impl FnMut(Do) + '_ {
        move |d| match d {
            Do::Command { opcode, parameters } => {
                let length = match opcode {
                    op::CREATE_CONNECTION => 13,
                    op::CREATE_CONNECTION_CANCEL
                    | op::LINK_KEY_REQUEST_NEGATIVE_REPLY
                    | op::USER_CONFIRMATION_REQUEST_REPLY
                    | op::USER_CONFIRMATION_REQUEST_NEGATIVE_REPLY
                    | op::USER_PASSKEY_REQUEST_NEGATIVE_REPLY => 6,
                    op::LINK_KEY_REQUEST_REPLY => 22,
                    op::IO_CAPABILITY_REQUEST_REPLY => 9,
                    op::IO_CAPABILITY_REQUEST_NEGATIVE_REPLY => 7,
                    op::USER_PASSKEY_REQUEST_REPLY => 10,
                    op::AUTHENTICATION_REQUESTED | op::READ_ENCRYPTION_KEY_SIZE => 2,
                    op::SET_CONNECTION_ENCRYPTION | op::DISCONNECT => 3,
                    other => panic!("an unknown command {other:#06x}"),
                };
                assert_eq!(parameters.len(), length);
                if opcode == op::LINK_KEY_REQUEST_REPLY {
                    let to = Address(parameters[..6].try_into().unwrap());
                    assert!(self.bonds.iter().any(|(a, k)| *a == to && k[..] == parameters[6..]), "a key given that is not that device's bond");
                }
                if opcode == op::USER_PASSKEY_REQUEST_REPLY {
                    assert!(u32::from_le_bytes([parameters[6], parameters[7], parameters[8], parameters[9]]) <= 999_999);
                }
            }
            Do::Security { handle, security } => self.security[usize::from(handle & 3)] = Some(security),
            Do::Paired { handle, authenticated, .. } | Do::Secured { handle, authenticated, .. } => {
                let h = usize::from(handle & 3);
                assert_eq!(self.security[h] == Some(Security::Authenticated), authenticated);
                assert!(self.security[h].is_some_and(|s| s != Security::None));
                assert!(self.aes[h] && self.sized[h], "secure without AES-CCM and a whole key");
            }
            Do::Show(v) | Do::Compare(v) => assert!(v <= 999_999),
            _ => {}
        }
    }
}

fn event(code: u8, parameters: &[u8]) -> Vec<u8> {
    let mut bytes = vec![code, parameters.len() as u8];
    bytes.extend_from_slice(parameters);
    bytes
}

fuzz::fuzz_target!(|data: &[u8]| {
    let mut pairer = Pairer::new();
    let mut watch = Watch::default();
    let mut now = 0u64;
    let mut at = data;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (head, rest) = (at.get(..n)?, at.get(n..)?);
        at = rest;
        Some(head)
    };
    for _ in 0..2048 {
        let Some(&[step]) = take(1) else { break };
        let device = DEVICES[usize::from(step >> 6)];
        match step & 15 {
            0 => {
                let _ = pairer.connect(device, now, &mut watch.out());
            }
            1 => {
                let Some(&[h]) = take(1) else { break };
                let handle = u16::from(h & 3);
                if pairer.accepts(&device) {
                    let i = usize::from(handle);
                    watch.aes[i] = false;
                    watch.sized[i] = false;
                    pairer.start(handle, &device, now, &mut watch.out());
                }
            }
            2 => {
                let Some(&[status]) = take(1) else { break };
                pairer.connect_failed(&device, status, &mut watch.out());
            }
            3 => {
                let Some(&[h]) = take(1) else { break };
                pairer.link_down(u16::from(h & 3), &mut watch.out());
            }
            4 => {
                let Some(&[h, status, enabled]) = take(3) else { break };
                let i = usize::from(h & 3);
                watch.aes[i] = status == 0 && enabled == AES_CCM;
                watch.sized[i] = false;
                pairer.encryption(u16::from(h & 3), status, enabled, &mut watch.out());
            }
            5 => {
                let Some(&[which, length]) = take(2) else { break };
                let Some(rest) = take(usize::from(length) % 24) else { break };
                let code = CODES[usize::from(which) % CODES.len()];
                // Simple Pairing Complete and Authentication Complete
                // begin with a status; the rest with the address.
                let mut p = Vec::new();
                match code {
                    ev::SIMPLE_PAIRING_COMPLETE => {
                        p.push(rest.first().copied().unwrap_or(0));
                        p.extend_from_slice(&device.0);
                    }
                    ev::AUTHENTICATION_COMPLETE | ev::COMMAND_STATUS => p.extend_from_slice(rest),
                    _ => {
                        p.extend_from_slice(&device.0);
                        p.extend_from_slice(rest);
                    }
                }
                let bytes = event(code, &p);
                if let Some(e) = Event::parse(&bytes) {
                    pairer.on_event(&e, now, &mut watch.out());
                }
            }
            6 => {
                let Some(digits) = take(3) else { break };
                let value = u32::from_le_bytes([digits[0], digits[1], digits[2], 0]);
                pairer.passkey((value != 0xFF_FFFF).then_some(value), &mut watch.out());
            }
            7 => {
                let Some(&[same]) = take(1) else { break };
                pairer.confirm(same & 1 == 1, &mut watch.out());
            }
            8 => pairer.cancel(&mut watch.out()),
            9 => {
                let Some(&[seconds]) = take(1) else { break };
                now += u64::from(seconds) * 1000;
                pairer.tick(now, &mut watch.out());
            }
            10 => {
                pairer.forget(&device);
            }
            11 => {
                let Some(&[authenticated]) = take(1) else { break };
                pairer.add_bond(Bond { peer: device, key: Secret([step; 16]), authenticated: authenticated & 1 == 1 });
            }
            12 => {
                let Some(&[h, status, size]) = take(3) else { break };
                let i = usize::from(h & 3);
                watch.sized[i] = status == 0 && size == KEY_SIZE;
                let o = op::READ_ENCRYPTION_KEY_SIZE.to_le_bytes();
                let bytes = event(ev::COMMAND_COMPLETE, &[1, o[0], o[1], status, h & 3, 0, size]);
                if let Some(e) = Event::parse(&bytes) {
                    pairer.on_event(&e, now, &mut watch.out());
                }
            }
            _ => {}
        }
        // The pairer's bonds, as its link key replies must match them.
        watch.bonds = pairer.bonds().map(|b| (b.peer, b.key.0)).collect();
        assert!(pairer.bonds().count() <= BONDS);
    }
});
