//! ATT's tests (bt-att-1): each PDU read strictly, the requests made,
//! and the bearer's rules - one request at a time, the 30 s, the MTU,
//! answers that must be the ones asked for, the peer's requests answered.

use super::*;

/// An `out` that drops what is sent.
fn quiet() -> impl FnMut(&[u8]) {
    |_: &[u8]| {}
}

#[test]
fn uuids_short_and_long_are_one() {
    let hid = Uuid::short(uuid::HUMAN_INTERFACE_DEVICE);
    assert_eq!(hid.as_short(), Some(0x1812));
    let mut long = BASE;
    long[12] = 0x12;
    long[13] = 0x18;
    assert_eq!(Uuid::read(&long), Some(hid));
    assert_eq!(Uuid::read(&[0x12, 0x18]), Some(hid));
    let mut vendor = long;
    vendor[0] ^= 1;
    assert_eq!(Uuid::read(&vendor).unwrap().as_short(), None, "not the base: no short form");
    assert_eq!(Uuid::read(&[1, 2, 3]), None);
    assert_eq!(Uuid::read(&[]), None);
}

#[test]
fn each_pdu_has_its_length() {
    assert_eq!(parse(&[]), Err(Malformed));
    assert_eq!(parse(&[0x01, 0x10, 0x01, 0x00, 0x0A]), Ok(Pdu::Error { request: 0x10, handle: 1, code: 0x0A }));
    assert_eq!(parse(&[0x01, 0x10, 0x01, 0x00]), Err(Malformed));
    assert_eq!(parse(&[0x01, 0x10, 0x01, 0x00, 0x0A, 0]), Err(Malformed));
    assert_eq!(parse(&[0x03, 0xF7, 0x00]), Ok(Pdu::MtuResponse(247)));
    assert_eq!(parse(&[0x03, 0xF7]), Err(Malformed));
    assert_eq!(parse(&[0x02, 0x17, 0x00]), Ok(Pdu::MtuRequest(23)));
    assert_eq!(parse(&[0x13]), Ok(Pdu::WriteResponse));
    assert_eq!(parse(&[0x13, 0]), Err(Malformed));
    assert_eq!(parse(&[0x0B]), Ok(Pdu::Read(&[])));
    assert_eq!(parse(&[0x0D, 1, 2]), Ok(Pdu::ReadBlob(&[1, 2])));
    assert_eq!(parse(&[0x1B, 0x10, 0x00, 7]), Ok(Pdu::Notification { handle: 0x10, value: &[7] }));
    assert_eq!(parse(&[0x1B, 0x10]), Err(Malformed));
    assert_eq!(parse(&[0x1D, 0x10, 0x00]), Ok(Pdu::Indication { handle: 0x10, value: &[] }));
    assert_eq!(parse(&[0x52, 1, 0, 1]), Ok(Pdu::Command));
    assert_eq!(parse(&[0x0A, 3, 0]), Ok(Pdu::Request { opcode: 0x0A, handle: 3 }));
    assert_eq!(parse(&[0x30]), Ok(Pdu::Request { opcode: 0x30, handle: 0 }), "an unknown request is still one");
    assert_eq!(parse(&[0x1E]), Ok(Pdu::Other(0x1E)));
}

#[test]
fn entries_must_be_whole() {
    // Find Information: format 1 (4 bytes), format 2 (18), no other.
    let Ok(Pdu::FindInformation(e)) = parse(&[0x05, 1, 0x10, 0, 0x02, 0x29, 0x11, 0, 0x08, 0x29]) else { panic!() };
    assert_eq!((e.width, e.iter().count(), e.last_handle()), (4, 2, 0x11));
    assert_eq!(parse(&[0x05, 1, 0x10, 0, 0x02]), Err(Malformed));
    assert_eq!(parse(&[0x05, 3, 0x10, 0, 0x02, 0x29]), Err(Malformed));
    assert_eq!(parse(&[0x05, 1]), Err(Malformed), "no entry");
    let mut long = vec![0x05, 2, 0x10, 0];
    long.extend_from_slice(&[0; 16]);
    assert!(matches!(parse(&long), Ok(Pdu::FindInformation(Entries { width: 18, .. }))));
    // Read By Type: a width of at least the handle.
    assert!(matches!(parse(&[0x09, 7, 2, 0, 0x02, 3, 0, 0x4A, 0x2A]), Ok(Pdu::ReadByType(Entries { width: 7, .. }))));
    assert_eq!(parse(&[0x09, 7, 2, 0, 0x02, 3, 0, 0x4A]), Err(Malformed));
    assert_eq!(parse(&[0x09, 1, 2]), Err(Malformed));
    assert_eq!(parse(&[0x09, 0]), Err(Malformed));
    assert_eq!(parse(&[0x09]), Err(Malformed));
    // Read By Group Type: a start and an end at least.
    assert!(matches!(parse(&[0x11, 6, 1, 0, 5, 0, 0x00, 0x18]), Ok(Pdu::ReadByGroupType(Entries { width: 6, .. }))));
    assert_eq!(parse(&[0x11, 3, 1, 0, 5]), Err(Malformed));
    assert_eq!(parse(&[0x11, 6, 1, 0, 5, 0, 0x00, 0x18, 0]), Err(Malformed));
}

#[test]
fn requests_are_made_as_on_the_air() {
    assert_eq!(exchange_mtu_request(247), [0x02, 0xF7, 0x00]);
    assert_eq!(find_information_request(0x10, 0x20), [0x04, 0x10, 0, 0x20, 0]);
    assert_eq!(read_by_type_request(1, 0xFFFF, 0x2803), [0x08, 1, 0, 0xFF, 0xFF, 0x03, 0x28]);
    assert_eq!(read_by_group_type_request(1, 0xFFFF, 0x2800), [0x10, 1, 0, 0xFF, 0xFF, 0x00, 0x28]);
    assert_eq!(read_request(0x0102), [0x0A, 2, 1]);
    assert_eq!(read_blob_request(0x0C, 22), [0x0C, 0x0C, 0, 22, 0]);
    let mut b = [0u8; 8];
    assert_eq!(write(op::WRITE_REQUEST, 0x11, &[1, 0], &mut b), Some(5));
    assert_eq!(b[..5], [0x12, 0x11, 0, 1, 0]);
    assert_eq!(write(op::WRITE_COMMAND, 0x11, &[0; 6], &mut b), None, "does not fit");
    for request in [0x02, 0x04, 0x06, 0x08, 0x0A, 0x0C, 0x0E, 0x10, 0x12, 0x16, 0x18] {
        assert_eq!(response_to(request), Some(request + 1));
    }
    assert_eq!(response_to(0x52), None);
    assert_eq!(response_to(0x1B), None);
}

#[test]
fn one_request_at_a_time() {
    let mut out = quiet();
    let mut b = Bearer::new(247);
    assert!(b.request(&read_request(3), 0, &mut out));
    assert!(!b.request(&read_request(4), 0, &mut out), "the first is not answered yet");
    assert!(b.busy());
    assert!(matches!(b.receive(&[0x0B, 9], 1, &mut out), Received::Response(Pdu::Read(&[9]))));
    assert!(b.request(&read_request(4), 1, &mut out));
    // Not requests: refused.
    let mut c = Bearer::new(23);
    assert!(!c.request(&[0x52, 1, 0], 0, &mut out));
    assert!(!c.request(&[], 0, &mut out));
    assert!(!c.request(&[0x12; 24], 0, &mut out), "longer than the MTU");
    assert!(c.command(&[0x52, 1, 0, 1], &mut out));
    assert!(!c.command(&[0x12, 1, 0, 1], &mut out), "not a command");
}

#[test]
fn an_answer_must_be_the_one_asked_for() {
    let mut out = quiet();
    let mut b = Bearer::new(23);
    assert_eq!(b.receive(&[0x0B, 1], 0, &mut out), Received::Dead(Failure::Unexpected), "nothing asked");
    assert!(b.is_dead());
    assert!(!b.request(&read_request(1), 0, &mut out), "dead");
    assert_eq!(b.receive(&[0x1B, 1, 0], 0, &mut out), Received::Nothing);

    let mut b = Bearer::new(23);
    b.request(&read_request(1), 0, &mut out);
    assert_eq!(b.receive(&[0x0D, 1], 0, &mut out), Received::Dead(Failure::Unexpected), "a blob's answer to a read");
    let mut b = Bearer::new(23);
    b.request(&read_request(1), 0, &mut out);
    assert_eq!(b.receive(&[0x01, 0x0C, 1, 0, 0x0A], 0, &mut out), Received::Dead(Failure::Unexpected), "another request's error");
    let mut b = Bearer::new(23);
    b.request(&read_request(1), 0, &mut out);
    assert!(matches!(b.receive(&[0x01, 0x0A, 1, 0, 0x02], 0, &mut out), Received::Response(Pdu::Error { code: 2, .. })));
    let mut b = Bearer::new(23);
    b.request(&read_request(1), 0, &mut out);
    assert_eq!(b.receive(&[0x01, 0x0A, 1, 0], 0, &mut out), Received::Dead(Failure::Malformed));
}

#[test]
fn thirty_seconds_and_the_bearer_is_dead() {
    let mut out = quiet();
    let mut b = Bearer::new(23);
    b.request(&read_request(1), 1000, &mut out);
    assert!(!b.tick(1000 + TIMEOUT_MS - 1));
    assert!(b.tick(1000 + TIMEOUT_MS));
    assert!(b.is_dead());
    assert!(!b.tick(1000 + 2 * TIMEOUT_MS), "once");
    assert_eq!(b.receive(&[0x0B, 1], 1000 + TIMEOUT_MS, &mut out), Received::Nothing);
    // An answer that comes late, before any tick, is not taken either.
    let mut b = Bearer::new(23);
    b.request(&read_request(1), 0, &mut out);
    assert_eq!(b.receive(&[0x0B, 1], TIMEOUT_MS, &mut out), Received::Dead(Failure::Timeout));
    // Nothing waiting: no timeout.
    let mut b = Bearer::new(23);
    assert!(!b.tick(u64::MAX));
}

#[test]
fn the_mtu_is_the_smaller_and_bounded() {
    let mut out = quiet();
    for (ours, theirs, agreed) in [(247, 100, 100), (247, 0xFFFF, 247), (247, 10, 23), (1000, 517, 247), (5, 517, 23), (23, 517, 23)] {
        let mut b = Bearer::new(ours);
        assert!(b.ours() <= MTU_MAX && b.ours() >= MTU_DEFAULT);
        b.request(&exchange_mtu_request(b.ours()), 0, &mut out);
        let [x, y] = u16::to_le_bytes(theirs);
        assert!(matches!(b.receive(&[0x03, x, y], 0, &mut out), Received::Response(Pdu::MtuResponse(_))));
        assert_eq!(b.mtu(), agreed, "{ours} {theirs}");
    }
    // A PDU longer than the MTU is the peer's fault.
    let mut b = Bearer::new(247);
    let mut long = vec![0x1B, 1, 0];
    long.resize(24, 0);
    assert_eq!(b.receive(&long, 0, &mut out), Received::Dead(Failure::Malformed), "23 until exchanged");
    let mut b = Bearer::new(247);
    long.truncate(23);
    assert!(matches!(b.receive(&long, 0, &mut out), Received::Value { handle: 1, .. }));
}

#[test]
fn the_peers_requests_are_answered_once_each() {
    let mut sent: Vec<Vec<u8>> = Vec::new();
    let mut b = Bearer::new(100);
    let mut out = |p: &[u8]| sent.push(p.to_vec());
    assert_eq!(b.receive(&[0x02, 0x00, 0x02], 0, &mut out), Received::Nothing);
    assert_eq!(b.mtu(), 100);
    b.receive(&[0x10, 1, 0, 0xFF, 0xFF, 0x00, 0x28], 0, &mut out);
    b.receive(&[0x0A, 0x05, 0x00], 0, &mut out);
    b.receive(&[0x18, 0x01], 0, &mut out);
    b.receive(&[0x52, 0x05, 0x00, 1], 0, &mut out);
    b.receive(&[0x1D, 0x05, 0x00, 1], 0, &mut out);
    assert_eq!(
        sent,
        vec![
            vec![0x03, 100, 0],
            vec![0x01, 0x10, 1, 0, error::ATTRIBUTE_NOT_FOUND],
            vec![0x01, 0x0A, 5, 0, error::INVALID_HANDLE],
            vec![0x01, 0x18, 0, 0, error::REQUEST_NOT_SUPPORTED],
            vec![0x1E],
        ],
        "the command not answered, the indication confirmed"
    );
    assert!(!b.is_dead() && !b.busy());
}

#[test]
fn security_wanted_goes_up_and_stops() {
    use Security::*;
    assert_eq!(security_wanted(error::INSUFFICIENT_ENCRYPTION, None), Some(Encrypted));
    assert_eq!(security_wanted(error::INSUFFICIENT_ENCRYPTION, Encrypted), Some(Authenticated));
    assert_eq!(security_wanted(error::INSUFFICIENT_ENCRYPTION_KEY_SIZE, None), Some(Encrypted));
    assert_eq!(security_wanted(error::INSUFFICIENT_AUTHENTICATION, None), Some(Authenticated));
    assert_eq!(security_wanted(error::READ_NOT_PERMITTED, None), Option::None);
    assert_eq!(security_wanted(error::INSUFFICIENT_AUTHORIZATION, None), Option::None, "authorization is not pairing");
}
