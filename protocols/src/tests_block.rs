//! The disk's protocol as idl/block.idl says it is the one abi::block
//! and its users lay out by hand (K152).

extern crate std;

use crate::block as idl;
use abi::block;

#[test]
fn the_block_requests_are_laid_out_as_abi_block_says() {
    let mut out = [0u8; 1 + 8 + block::SECTOR];
    // A byte and a u64: REQUEST_SIZE.
    let n = idl::Read { sector: 7 }.encode(&mut out).unwrap();
    assert_eq!(n, block::REQUEST_SIZE);
    assert_eq!(&out[..n], &[block::READ, 7, 0, 0, 0, 0, 0, 0, 0]);
    let n = idl::Crash { writes: 3 }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &block::crash_request(3).unwrap());
    let n = idl::CrashAt { sector: 8 }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &block::crash_at_request(8));
    assert_eq!(block::crash_count(&out[..n]), None);
    // The MANY two: a byte, a u64 and a u32.
    let n = idl::ReadMany { first: 1, count: 2 }.encode(&mut out).unwrap();
    assert_eq!(n, block::MANY_REQUEST_SIZE);
    // WRITE: the sector, then its bytes.
    let sector = [0xAB; block::SECTOR];
    let n = idl::Write { sector: 9, data: &sector }.encode(&mut out).unwrap();
    assert_eq!(n, block::REQUEST_SIZE + block::SECTOR);
    // Their byte alone.
    for (op, bytes) in [
        (block::INFO, idl::Info.encode(&mut [0u8; 1]).map(|_| [block::INFO])),
        (block::FLUSH, idl::Flush.encode(&mut [0u8; 1]).map(|_| [block::FLUSH])),
        (block::SHUT_DOWN, idl::ShutDown.encode(&mut [0u8; 1]).map(|_| [block::SHUT_DOWN])),
    ] {
        assert_eq!(bytes, Some([op]));
    }
    assert_eq!(
        (idl::OP_INFO, idl::OP_READ, idl::OP_WRITE, idl::OP_READ_MANY, idl::OP_WRITE_MANY, idl::OP_STALL, idl::OP_FLUSH, idl::OP_CRASH, idl::OP_CRASH_AT, idl::OP_SHUT_DOWN),
        (block::INFO, block::READ, block::WRITE, block::READ_MANY, block::WRITE_MANY, block::STALL, block::FLUSH, block::CRASH, block::CRASH_AT, block::SHUT_DOWN)
    );
    // INFO's answer, as block_service writes it: with K10's depth
    // (version 2) and J117's discard fields (version 3). idl/block.idl
    // describes version 3 (`protocol block 3`): the answer's version 3
    // length. (j115-commit-2 made abi::block::INFO_SIZE version 4's, a
    // byte longer for WRITE_MANY_FUA, and this test, written with
    // INFO_SIZE, no longer decoded - found in stack-night-1. Version 4 in
    // idl/block.idl, Described's byte and WriteManyFua 13, is left to
    // j115-commit-2.)
    let mut answer = [0u8; 1 + block::INFO_SIZE_V3];
    answer[1..9].copy_from_slice(&24576u64.to_le_bytes());
    answer[9] = 1;
    answer[10] = 8;
    answer[11] = 1;
    answer[12..16].copy_from_slice(&8u32.to_le_bytes());
    answer[16..20].copy_from_slice(&65536u32.to_le_bytes());
    assert_eq!(
        idl::Described::decode(&answer),
        Some(idl::Described { status: block::OK, sectors: 24576, read_only: 1, depth: 8, discard: 1, discard_granularity: 8, discard_max: 65536 })
    );
    // DISCARD (J117): the request as abi::block builds it.
    let n = idl::Discard { first: 4096, count: 2048 }.encode(&mut out).unwrap();
    assert_eq!(&out[..n], &block::discard_request(4096, 2048));
    assert_eq!(block::discard_range(&out[..n]), Some((4096, 2048)));
    assert_eq!(idl::OP_DISCARD, block::DISCARD);
}
