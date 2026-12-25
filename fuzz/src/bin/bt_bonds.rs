//! Bluetooth's bond table on disk (bluetooth/src/bonds.rs; bt-bond-1,
//! classic bonds since bt-keyring-1): arbitrary bytes decoded. Nothing
//! may panic; a table refused leaves both tables all None; a table taken
//! holds exactly the counts said, and encodes back to the very same
//! bytes - so that what `decode` takes is only ever what `encode` writes.
#![no_main]
use bluetooth::bonds::{decode, encode, Refused, ENCODED_MAX, MAGIC};
use bluetooth::classic;
use bluetooth::le::{Stored, BONDS};

fuzz::fuzz_target!(|data: &[u8]| {
    let mut table: [Option<Stored>; BONDS] = [None; BONDS];
    let mut classic_table: [Option<classic::Bond>; classic::BONDS] = [None; classic::BONDS];
    match decode(data, &mut table, &mut classic_table) {
        Err(why) => {
            assert!(table.iter().all(Option::is_none) && classic_table.iter().all(Option::is_none), "a partial table");
            if let Refused::Version(version) = why {
                assert!(data.len() >= 4 && data[..3] == MAGIC[..3] && data[3] == version && version != MAGIC[3]);
            }
        }
        Ok((count, classic_count)) => {
            assert!(count <= BONDS && classic_count <= classic::BONDS);
            assert!(table[..count].iter().all(Option::is_some) && table[count..].iter().all(Option::is_none));
            assert!(classic_table[..classic_count].iter().all(Option::is_some) && classic_table[classic_count..].iter().all(Option::is_none));
            let bonds: Vec<Stored> = table.iter().flatten().copied().collect();
            let classic: Vec<classic::Bond> = classic_table.iter().flatten().copied().collect();
            let mut again = [0u8; ENCODED_MAX];
            let n = encode(&bonds, &classic, &mut again).expect("a table decoded encodes");
            assert_eq!(&again[..n], data, "encodes back to the same bytes");
        }
    }
});
