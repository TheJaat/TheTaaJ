//! The pieces alone: run lists, update sequences, LZNT1, times, and what
//! is not NTFS. (Whole volumes, made by mkntfs and written by ntfs-3g,
//! are tests/volumes.rs's.)

use super::*;
use crate::data::{decode_runs, Run};
use crate::record::fixup;

#[test]
fn run_lists_decode_with_their_signed_places() {
    // 0x21: a one-byte length, a two-byte place. 0x11: one and one, the
    // place -0x10 from the run before. 0x01: sparse.
    let bytes = [0x21, 0x10, 0x00, 0x01, 0x11, 0x08, 0xF0, 0x01, 0x04, 0x00];
    let runs = decode_runs(&bytes, 0, 1000).unwrap();
    assert_eq!(
        runs,
        [Run { vcn: 0, length: 16, lcn: Some(256) }, Run { vcn: 16, length: 8, lcn: Some(240) }, Run { vcn: 24, length: 4, lcn: None }]
    );
    // Outside the volume; before its start; a header past the end.
    assert!(decode_runs(&[0x21, 0x10, 0x00, 0x10], 0, 1000).is_err());
    assert!(decode_runs(&[0x11, 0x10, 0x80], 0, 1000).is_err());
    assert!(decode_runs(&[0x48, 0x10], 0, 1000).is_err());
    assert!(decode_runs(&[0x11, 0x00, 0x10], 0, 1000).is_err(), "an empty run");
}

#[test]
fn an_update_sequence_must_hold_and_is_given_back() {
    let mut block = vec![0u8; 1024];
    block[..4].copy_from_slice(b"FILE");
    block[4] = 0x30; // the sequence at 0x30, three entries: 1 + 2 strides
    block[6] = 3;
    block[0x30..0x32].copy_from_slice(&[0x07, 0x00]);
    block[0x32..0x34].copy_from_slice(&[0xAA, 0xBB]);
    block[0x34..0x36].copy_from_slice(&[0xCC, 0xDD]);
    block[510..512].copy_from_slice(&[0x07, 0x00]);
    block[1022..1024].copy_from_slice(&[0x07, 0x00]);
    let mut good = block.clone();
    assert!(fixup(&mut good).is_ok());
    assert_eq!((&good[510..512], &good[1022..1024]), (&[0xAA, 0xBB][..], &[0xCC, 0xDD][..]));
    // A stride written and the other not: torn.
    let mut torn = block.clone();
    torn[1022] = 0x08;
    assert!(fixup(&mut torn).is_err());
    let mut wrong = block.clone();
    wrong[6] = 2;
    assert!(fixup(&mut wrong).is_err(), "a count that is not its strides'");
}

#[test]
fn lznt1_literals_and_references() {
    // Eight literals.
    let mut out = [0u8; 4096];
    assert_eq!(decompress_chunk(&[0x00, b'a', b'b', b'c', b'd', b'e', b'f', b'g', b'h'], &mut out), Ok(8));
    assert_eq!(&out[..8], b"abcdefgh");
    // "abc", then a reference 3 back, 9 long: overlapping, as LZ77's.
    // At 3 bytes in: 4 bits of distance (3 - 1 = 2), 12 of length (9 - 3).
    let token: u16 = (2 << 12) | 6;
    let chunk = [0b0000_1000, b'a', b'b', b'c', token as u8, (token >> 8) as u8];
    assert_eq!(decompress_chunk(&chunk, &mut out), Ok(12));
    assert_eq!(&out[..12], b"abcabcabcabc");
    // A reference before the start, or past the room: errors.
    assert!(decompress_chunk(&[0b1, 0x00, 0x10], &mut out).is_err());
    let mut small = [0u8; 5];
    assert!(decompress_chunk(&chunk, &mut small).is_err());
    // A reference cut in half.
    assert!(decompress_chunk(&[0b1000, b'a', b'b', b'c', 0x01], &mut out).is_err());
}

#[test]
fn times_and_errors() {
    assert_eq!(time_ns(116_444_736_000_000_000), 0);
    assert_eq!(time_ns(116_444_736_000_000_001), 100);
    assert_eq!(time_ns(5), 0, "before 1970");
    assert_eq!(Ntfs::mount(MemDevice(vec![0; 100])).err(), Some(Error::NotNtfs("the device is too small for a boot sector")));
    assert_eq!(Ntfs::mount(MemDevice(vec![0; 4096])).err(), Some(Error::NotNtfs("no NTFS boot sector")));
    for (error, words) in [
        (Error::Hibernated, "Windows is hibernated"),
        (Error::Unclean, "Windows was not shut down cleanly"),
        (Error::Unsupported("an encrypted file"), "an encrypted file: not read here"),
        (Error::Torn("a record", 4096), "damaged: a record at byte 4096 is not whole"),
        (Error::Device(DeviceError("gone")), "device: gone"),
    ] {
        assert!(error.to_string().starts_with(words), "{error}");
    }
}
