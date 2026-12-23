//! Bluetooth's bond table on disk (bluetooth/src/bonds.rs; bt-bond-1):
//! arbitrary bytes decoded. Nothing may panic; a table refused leaves
//! `out` all None; a table taken holds exactly the count said, and
//! encodes back to the very same bytes - so that what `decode` takes is
//! only ever what `encode` writes.
#![no_main]
use bluetooth::bonds::{decode, encode, ENCODED_MAX};
use bluetooth::le::{Stored, BONDS};

fuzz::fuzz_target!(|data: &[u8]| {
    let mut table: [Option<Stored>; BONDS] = [None; BONDS];
    match decode(data, &mut table) {
        None => assert!(table.iter().all(Option::is_none), "a partial table"),
        Some(count) => {
            assert!(count <= BONDS);
            assert!(table[..count].iter().all(Option::is_some) && table[count..].iter().all(Option::is_none));
            let bonds: Vec<Stored> = table.iter().flatten().copied().collect();
            let mut again = [0u8; ENCODED_MAX];
            let n = encode(&bonds, &mut again).expect("a table decoded encodes");
            assert_eq!(&again[..n], data, "encodes back to the same bytes");
        }
    }
});
