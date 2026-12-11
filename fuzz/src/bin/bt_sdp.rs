//! Bluetooth's SDP (bluetooth/src/sdp.rs; bt-sdp-1): what a classic
//! device answers when asked what it offers. The first byte chooses:
//!   0  the rest is data elements, walked whole: within ELEMENTS_MAX
//!      and DEPTH_MAX, never past the end;
//!   1  the rest is a joined answer's attribute lists, searched for a
//!      HID record, and its report descriptor given to the HID parser;
//!   2  the rest is an answer in pieces (`fuzz::pieces`), each taken by
//!      a `Collector` after its request: a piece's first byte says how
//!      it is sent - bit 0 clear, as it is (a whole PDU, fuzzed); set,
//!      the rest made into a well-formed response, its lists repeated
//!      (bits 1-5) times and its last (bits 6-7) bytes as the state, so
//!      that the joining and its bounds are what is fuzzed. Rounds stay
//!      within ROUNDS_MAX, the joined answer within COLLECTED_MAX, every
//!      request sent back holds the last state exactly, and a whole
//!      answer is searched as in 1.
//! Nothing may panic.
#![no_main]
use bluetooth::sdp::{self, Budget, Collector, HidRecord, Sequence};

fn hid(lists: &[u8]) {
    if let Ok(Some(record)) = HidRecord::find(lists) {
        assert!(record.descriptor.is_none_or(|d| d.len() <= hid::report::DESCRIPTOR_MAX));
        let _ = record.report();
        let _ = record.offers_keyboard();
    }
}

fn response(transaction: u16, lists: &[u8], state: &[u8]) -> Vec<u8> {
    let mut p = (lists.len() as u16).to_be_bytes().to_vec();
    p.extend_from_slice(lists);
    p.push(state.len() as u8);
    p.extend_from_slice(state);
    let mut out = vec![sdp::pdu::SERVICE_SEARCH_ATTRIBUTE_RESPONSE];
    out.extend(transaction.to_be_bytes());
    out.extend((p.len() as u16).to_be_bytes());
    out.extend(p);
    out
}

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&chooser, rest)) = data.split_first() else { return 0 };
    match chooser % 3 {
        0 => {
            let mut budget = Budget::default();
            if let Ok(count) = Sequence::top(rest).check(&mut budget) {
                assert!(count <= sdp::ELEMENTS_MAX);
            }
        }
        1 => hid(rest),
        _ => {
            let mut collector = Collector::default();
            let mut out = [0u8; sdp::REQUEST_MAX];
            let mut last_state: Vec<u8> = Vec::new();
            for (n, piece) in fuzz::pieces(rest).into_iter().enumerate() {
                let transaction = n as u16;
                let length = match collector.request(transaction, 0x1124, &mut out) {
                    Ok(Some(length)) => length,
                    Ok(None) | Err(_) => break,
                };
                // The state sent back: the last one, exactly.
                assert_eq!(usize::from(out[length - 1 - last_state.len()]), last_state.len());
                assert_eq!(&out[length - last_state.len()..length], &last_state[..]);
                assert!(collector.rounds() <= sdp::ROUNDS_MAX);
                let Some((&how, body)) = piece.split_first() else { break };
                let pdu = if how & 1 == 0 {
                    body.to_vec()
                } else {
                    let state = usize::from(how >> 6).min(body.len());
                    let (lists, state) = body.split_at(body.len() - state);
                    let lists = lists.repeat(usize::from(how >> 1 & 0x1F) + 1);
                    if lists.len() > usize::from(u16::MAX) - 4 {
                        break;
                    }
                    response(transaction, &lists, state)
                };
                match collector.take(&pdu, transaction) {
                    Ok(true) => break,
                    Ok(false) => {
                        if let Ok(piece) = sdp::piece(&pdu, transaction) {
                            last_state = piece.continuation.to_vec();
                        }
                    }
                    Err(_) => break,
                }
            }
            if let Some(lists) = collector.lists() {
                assert!(lists.len() <= sdp::COLLECTED_MAX);
                hid(lists);
            }
        }
    }
});
