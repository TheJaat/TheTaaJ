//! Bluetooth's LE central (bluetooth/src/le.rs, `Central`; bt-le-1):
//! what a radio and the devices around it say, in any order. Each step's
//! first byte chooses (its low four bits), the next bytes are its own:
//!   0  the user asks to pair with device D (the byte's top bits: one of
//!      four; two of them random addresses)
//!   1  a link up: handle (2 bits), device, central or not
//!   2  the connection not made: a status
//!   3  a link down: handle
//!   4  encryption on or off: handle
//!   5  an SMP PDU from a link: handle, a length byte and that many bytes
//!   6  the user types a passkey (3 bytes), or gives up
//!   7  the user answers a comparison
//!   8  the user cancels
//!   9  time passes: that many seconds
//!   10 the user forgets device D
//!   11 a bond added from before, for device D
//!   12 the host watches for bonded devices, or stops (bt-hogp-1)
//!   13 the host's own search takes the scanner, or gives it back
//!   14 device D advertises, connectable or not
//! Nothing may panic. An SMP PDU is sent only on a link where the pairing
//! channel was given to the host, and only while it is; the security a
//! link is given when paired or secured with a bond is authenticated
//! exactly when that pairing or bond is; at
//! most `BONDS` bonds are kept; every command is one the central makes,
//! with its parameters' length; the scanner is turned on only when off
//! and off only when on, never on while the host's search has it, and
//! no connection is asked for while it is on.
#![no_main]
use bluetooth::l2cap::Security;
use bluetooth::le::{Central, Do, Stored, BONDS};
use bluetooth::smp::{self, Bond, Secret};
use bluetooth::{op, Address};

const DEVICES: [smp::Address; 4] = [
    smp::Address { bytes: [1, 1, 1, 1, 1, 1], random: false },
    smp::Address { bytes: [2, 2, 2, 2, 2, 0xC2], random: true },
    smp::Address { bytes: [3, 3, 3, 3, 3, 0x43], random: true },
    smp::Address { bytes: [4, 4, 4, 4, 4, 4], random: false },
];

#[derive(Default)]
struct Watch {
    /// Per handle (0-3): the pairing channel the host's.
    allowed: [bool; 4],
    /// Per handle: the security last given.
    security: [Option<Security>; 4],
    /// The scanner as the central last set it.
    scanning: bool,
    /// The host's search has the scanner.
    paused: bool,
}

impl Watch {
    fn out(&mut self) -> impl FnMut(Do) + '_ {
        move |d| match d {
            Do::Command { opcode, parameters } => {
                let length = match opcode {
                    op::LE_CREATE_CONNECTION => 25,
                    op::LE_CREATE_CONNECTION_CANCEL => 0,
                    op::LE_ENABLE_ENCRYPTION => 28,
                    op::DISCONNECT => 3,
                    op::LE_SET_SCAN_PARAMETERS => 7,
                    op::LE_SET_SCAN_ENABLE => 2,
                    other => panic!("an unknown command {other:#06x}"),
                };
                assert_eq!(parameters.len(), length);
                match opcode {
                    op::LE_SET_SCAN_PARAMETERS => assert!(!self.scanning && parameters[0] == 0, "set up while on, or not passive"),
                    op::LE_SET_SCAN_ENABLE => {
                        let on = parameters[0] == 1;
                        assert_ne!(on, self.scanning, "the scanner set as it was");
                        assert!(!(on && self.paused), "scanning while the host's search has the scanner");
                        self.scanning = on;
                    }
                    op::LE_CREATE_CONNECTION => assert!(!self.scanning, "a connection asked for while scanning"),
                    _ => {}
                }
            }
            Do::Smp { handle, pdu } => {
                assert!(self.allowed[usize::from(handle & 3)], "SMP sent on a link not pairing");
                assert_eq!(smp::length(pdu[0]), Some(pdu.len()));
            }
            Do::AllowPairing { handle, on } => self.allowed[usize::from(handle & 3)] = on,
            Do::Security { handle, security } => self.security[usize::from(handle & 3)] = Some(security),
            // Said just after the security they give.
            Do::Paired { handle, bond, .. } => {
                let given = self.security[usize::from(handle & 3)];
                assert_eq!(given == Some(Security::Authenticated), bond.authenticated, "{given:?} for {bond:?}");
                assert!(given != Some(Security::None));
            }
            Do::Secured { handle, authenticated, .. } => {
                let given = self.security[usize::from(handle & 3)];
                assert_eq!(given == Some(Security::Authenticated), authenticated, "{given:?}");
                assert!(given != Some(Security::None));
            }
            Do::Show(v) | Do::Compare(v) => assert!(v <= smp::PASSKEY_MAX),
            _ => {}
        }
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    let mut central = Central::new(smp::Address { bytes: [9; 6], random: false }, Central::host_config());
    let mut watch = Watch::default();
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut random = |bytes: &mut [u8]| {
        for byte in bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = (state >> 40) as u8;
        }
    };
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
                let _ = central.connect(device, now, &mut watch.out());
            }
            1 => {
                let Some(&[h]) = take(1) else { break };
                let handle = u16::from(h & 3);
                let is_central = h & 4 != 0;
                let address = Address(device.bytes);
                if central.accepts(&address, device.random, is_central) {
                    central.start(handle, &address, device.random, now, &mut watch.out());
                }
            }
            2 => {
                let Some(&[status]) = take(1) else { break };
                central.connect_failed(status, &mut watch.out());
            }
            3 => {
                let Some(&[h]) = take(1) else { break };
                let handle = u16::from(h & 3);
                watch.allowed[usize::from(handle)] = false;
                central.link_down(handle, &mut watch.out());
            }
            4 => {
                let Some(&[h]) = take(1) else { break };
                central.encryption(u16::from(h & 3), h & 4 != 0, &mut watch.out());
            }
            5 => {
                let Some(&[h, length]) = take(2) else { break };
                let Some(pdu) = take(usize::from(length) % (smp::PDU_MAX + 2)) else { break };
                let pdu = pdu.to_vec();
                // L2CAP gives the host only what comes on a link where the
                // pairing channel is its own.
                if watch.allowed[usize::from(h & 3)] {
                    central.smp(u16::from(h & 3), &pdu, now, &mut random, &mut watch.out());
                }
            }
            6 => {
                let Some(digits) = take(3) else { break };
                let value = u32::from_le_bytes([digits[0], digits[1], digits[2], 0]);
                let typed = (value != 0xFF_FFFF).then_some(value);
                central.passkey(typed, &mut random, &mut watch.out());
            }
            7 => {
                let Some(&[same]) = take(1) else { break };
                central.confirm(same & 1 == 1, &mut watch.out());
            }
            8 => central.cancel(&mut watch.out()),
            9 => {
                let Some(&[seconds]) = take(1) else { break };
                now += u64::from(seconds) * 1000;
                central.tick(now, &mut watch.out());
            }
            10 => {
                central.forget(&device);
            }
            11 => {
                let Some(&[authenticated]) = take(1) else { break };
                let bond = Bond {
                    ltk: Secret([step; 16]),
                    authenticated: authenticated & 1 == 1,
                    method: smp::Method::NumericComparison,
                    bonding: true,
                    peer_irk: None,
                    peer_identity: None,
                };
                central.add_bond(Stored { peer: device, bond });
            }
            12 => {
                let Some(&[on]) = take(1) else { break };
                central.watch(on & 1 == 1, &mut watch.out());
            }
            13 => {
                let Some(&[on]) = take(1) else { break };
                watch.paused = on & 1 == 1;
                central.pause(watch.paused, &mut watch.out());
            }
            14 => {
                let Some(&[connectable]) = take(1) else { break };
                central.advertised(device, connectable & 1 == 1, now, &mut watch.out());
            }
            _ => {}
        }
        assert!(central.bonds().count() <= BONDS);
        assert_eq!(central.is_scanning(), watch.scanning);
    }
});
