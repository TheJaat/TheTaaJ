//! USB network adapters (usb/src/net.rs, usb/src/rndis.rs; usbnet-1 to
//! usbnet-3): everything an ECM, NCM or RNDIS adapter says - its
//! configuration, its address string, its notifications, NCM's NTB
//! parameters and the blocks it sends, RNDIS's answers, messages and
//! packets. The
//! first byte chooses which; the rest is what it said. Nothing may panic;
//! a block taken has every frame inside it and of a frame's length;
//! parameters taken lay a full frame out in a block that reads back.
#![no_main]
use usb::net;

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&which, data)) = data.split_first() else { return 0 };
    match which % 7 {
        5 => {
            if let Ok(l) = usb::rndis::initialized(data) {
                assert!(l.max_transfer as usize <= usb::rndis::OUT_MAX && l.packets_per_transfer == 1 && l.alignment <= 7);
            }
            if let Ok(a) = usb::rndis::queried_address(data) {
                assert!(a[0] & 1 == 0 && a != [0; 6]);
            }
            let _ = usb::rndis::said(data);
            let _ = usb::rndis::initialize_answer(data, 1);
            let _ = usb::rndis::response_available(data);
        }
        6 => {
            if let Ok(p) = usb::rndis::packets(data) {
                for n in 0..p.len() {
                    let frame = p.frame(data, n).expect("inside the transfer");
                    assert!((net::FRAME_MIN..=net::FRAME_MAX).contains(&frame.len()));
                }
            }
        }
        0 => {
            if let Ok(ntb) = net::ntb16(data) {
                let length = usize::from(u16::from_le_bytes([data[8], data[9]]));
                assert!(ntb.len() <= net::DATAGRAMS_MAX);
                for n in 0..ntb.len() {
                    let frame = ntb.frame(data, n).expect("inside the block");
                    let at = frame.as_ptr() as usize - data.as_ptr() as usize;
                    assert!(at >= 12 && at + frame.len() <= length);
                    assert!((net::FRAME_MIN..=net::FRAME_MAX).contains(&frame.len()));
                }
            }
        }
        1 => {
            let capabilities = data.first().copied().unwrap_or(0);
            if let Ok(setup) = net::ntb_parameters(data.get(1..).unwrap_or(&[]), capabilities) {
                assert_eq!(setup.layout.checked(), Some(setup.layout));
                let mut out = [0u8; net::NTB_OUT_MAX];
                let frame = [0x55u8; net::FRAME_MAX];
                let n = net::ntb16_out(&frame, &setup.layout, 0, &mut out).expect("a full frame fits");
                assert!(net::ntb16(&out[..n]).is_ok());
            }
        }
        2 => {
            let _ = net::ecm(data);
        }
        3 => {
            let _ = net::address(data);
            let _ = net::notification(data, data.first().copied().unwrap_or(0));
        }
        _ => {
            // Pieces of blocks: lengths from the bytes, at most a piece
            // and one more.
            let mut gatherer = net::Gatherer::new(u16::from_le_bytes([data.first().copied().unwrap_or(0), data.get(1).copied().unwrap_or(0)]));
            let mut assembler = net::Assembler::new();
            let piece = [0xA5u8; net::PIECE + 1];
            for &b in data.iter().skip(2) {
                let n = match b % 4 {
                    0 => net::PIECE,
                    1 => usize::from(b),
                    2 => net::PIECE + 1,
                    _ => 0,
                };
                if b == 0xFF {
                    let _ = gatherer.lost();
                    let _ = assembler.lost();
                    continue;
                }
                if let net::Gathered::Block(block) = gatherer.piece(&piece[..n]) {
                    assert!(block.len() <= net::NTB_IN_MAX);
                }
                if let net::Assembled::Frame(frame) = assembler.piece(&piece[..n]) {
                    assert!((net::FRAME_MIN..=net::FRAME_MAX).contains(&frame.len()));
                }
            }
        }
    }
});
