//! Bluetooth's L2CAP (bluetooth/src/l2cap.rs, `Engine`; bt-4): what a
//! peer sends over a link, as a stream of steps. Each step's first byte
//! chooses (its low three bits), the next byte or bytes are its own:
//!   0  a link up: handle (2 bits), LE or classic (bit 2);
//!   1  a link down: handle;
//!   2  an ACL packet from the peer: handle, flags (packet boundary), a
//!      length byte and that many bytes - its header made to match, so
//!      that what is inside is what is fuzzed;
//!   3  time passes: that many tenths of a second;
//!   4  a link's security changes: handle, none / encrypted / more;
//!   5  a channel asked for by this host: handle, PSM (2 bytes);
//!   6  data sent by this host: handle, CID (2 bytes), a length byte;
//!   7  a link closes a channel: handle, CID (2 bytes).
//! Nothing may panic; what the engine keeps stays within its bounds,
//! and every frame it sends is whole and no longer than a frame can be
//! (on LE's signalling channel, no longer than LE's least MTU).
#![no_main]
use bluetooth::l2cap::{self, Engine, Out, Policy, Security};

fuzz::fuzz_target!(|data: &[u8]| {
    let mut policy = Policy::none();
    policy.serve(l2cap::PSM_SDP, Security::None);
    policy.serve(l2cap::PSM_HID_CONTROL, Security::None);
    let mut engine = Engine::new(policy);
    let mut now = 0u64;
    let mut check = |o: Out| {
        if let Out::Frame { frame, .. } = o {
            let (cid, payload) = l2cap::parse(frame).expect("a whole frame");
            assert_eq!(frame.len(), 4 + payload.len());
            assert!(payload.len() <= l2cap::FRAME_MAX, "{}", payload.len());
            if cid == l2cap::CID_LE_SIGNALLING {
                assert!(payload.len() <= l2cap::LE_SIGNALLING_MTU, "{}", payload.len());
            }
            if cid == l2cap::CID_SIGNALLING {
                assert!(payload.len() <= l2cap::SIGNALLING_MTU, "{}", payload.len());
            }
        }
    };
    let mut at = data;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (head, rest) = (at.get(..n)?, at.get(n..)?);
        at = rest;
        Some(head)
    };
    while let Some(&[step]) = take(1) {
        let Some(&[h]) = take(1) else { break };
        let handle = u16::from(h & 3);
        match step & 7 {
            0 => {
                engine.link_up(handle, h & 4 != 0);
            }
            1 => engine.link_down(handle, &mut check),
            2 => {
                let Some(&[flags, length]) = take(2) else { break };
                let Some(body) = take(usize::from(length)) else { break };
                let mut packet = Vec::with_capacity(4 + body.len());
                packet.extend_from_slice(&(handle | u16::from(flags & 3) << 12).to_le_bytes());
                packet.extend_from_slice(&(body.len() as u16).to_le_bytes());
                packet.extend_from_slice(body);
                engine.receive(&packet, now, &mut check);
            }
            3 => {
                now += u64::from(h) * 10;
                engine.tick(now, &mut check);
            }
            4 => {
                let security = match h >> 2 & 3 {
                    0 => Security::None,
                    1 => Security::Encrypted,
                    _ => Security::Authenticated,
                };
                engine.set_security(handle, security, now, &mut check);
            }
            5 => {
                let Some(psm) = take(2) else { break };
                let _ = engine.connect(handle, u16::from_le_bytes([psm[0], psm[1]]), now, &mut check);
            }
            6 => {
                let Some(&[c0, c1, length]) = take(3) else { break };
                let payload = vec![0x5A; usize::from(length) * 8];
                let _ = engine.send(handle, u16::from_le_bytes([c0, c1]), &payload, &mut check);
            }
            _ => {
                let Some(cid) = take(2) else { break };
                engine.disconnect(handle, u16::from_le_bytes([cid[0], cid[1]]), now, &mut check);
            }
        }
        assert!(engine.pending_requests() <= l2cap::PENDING);
        assert!(engine.channels_in_use() <= l2cap::CHANNELS);
    }
});
