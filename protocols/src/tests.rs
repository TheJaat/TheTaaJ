extern crate std;

use crate::{audit, settings};

#[test]
fn messages_go_out_and_come_back_the_same() {
    let mut out = [0u8; 64];
    let n = audit::Read { from: 7 }.encode(&mut out).unwrap();
    assert_eq!(audit::Read::decode(&out[..n]), Some(audit::Read { from: 7 }));
    assert_eq!(audit::Request::decode(&out[..n]), Some(audit::Request::Read(audit::Read { from: 7 })));
    let n = settings::Set { text: "time.zone=utc" }.encode(&mut out).unwrap();
    assert_eq!(settings::Request::decode(&out[..n]), Some(settings::Request::Set(settings::Set { text: "time.zone=utc" })));
    let n = settings::Answer { status: 0, text: "utc" }.encode(&mut out).unwrap();
    assert_eq!(settings::Answer::decode(&out[..n]), Some(settings::Answer { status: 0, text: "utc" }));
    let n = audit::Version { version: audit::VERSION }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[0, 1, 0]);
    let n = audit::Ping.encode(&mut out).unwrap();
    assert_eq!(audit::Ping::decode(&out[..n]), Some(audit::Ping));
}

/// The bytes are the ones the services spoke before they were described
/// (abi::audit, abi::settings).
#[test]
fn the_layouts_are_the_services_own() {
    let mut out = [0u8; 64];
    let n = audit::Record { text: "init: off" }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], b"\x02init: off");
    let n = audit::Read { from: 1 }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &[3, 1, 0, 0, 0, 0, 0, 0, 0]);
    let n = settings::Get { name: "a" }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], b"\x02a");
    let n = settings::Changed { text: "a=b" }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], b"\x06a=b");
    assert_eq!((settings::OP_WATCH, settings::Watch::HANDLES), (5, 2));
}

#[test]
fn what_is_not_a_message_is_refused() {
    let mut small = [0u8; 4];
    assert_eq!(audit::Record { text: "too long for four" }.encode(&mut small), None);
    assert_eq!(audit::Read::decode(&[3, 1]), None); // cut short
    assert_eq!(audit::Read::decode(&[2, 0, 0, 0, 0, 0, 0, 0, 0]), None); // another request
    assert_eq!(audit::Read::decode(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 9]), None); // one byte too many
    assert_eq!(settings::Get::decode(&[2, 0xff]), None); // not UTF-8
    assert_eq!(audit::Request::decode(&[]), None);
    assert_eq!(audit::Request::decode(&[99]), None);
}

#[test]
fn every_field_type_goes_out_and_comes_back() {
    use crate::wire::*;
    let mut out = [0u8; 64];
    let mut at = 0;
    put_u16(&mut out, &mut at, 0x1234).unwrap();
    put_u32(&mut out, &mut at, 0xdead_beef).unwrap();
    put_i64(&mut out, &mut at, -5).unwrap();
    put_text8(&mut out, &mut at, "hi").unwrap();
    put_bytes8(&mut out, &mut at, &[9, 8]).unwrap();
    put_bytes(&mut out, &mut at, &[7]).unwrap();
    let message = &out[..at];
    let mut at = 0;
    assert_eq!(get_u16(message, &mut at), Some(0x1234));
    assert_eq!(get_u32(message, &mut at), Some(0xdead_beef));
    assert_eq!(get_i64(message, &mut at), Some(-5));
    assert_eq!(get_text8(message, &mut at), Some("hi"));
    assert_eq!(get_bytes8(message, &mut at), Some(&[9u8, 8][..]));
    assert_eq!(get_bytes(message, &mut at), Some(&[7u8][..]));
    assert_eq!(put_bytes8(&mut out, &mut 0, &[0u8; 256]), None);
    assert_eq!(get_text8(&[3, b'a'], &mut 0), None);
}
