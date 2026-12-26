//! Bluetooth's bond table on disk (bluetooth/src/bonds.rs; bt-bond-1,
//! classic bonds since bt-keyring-1): arbitrary bytes decoded. Nothing
//! may panic; a table refused leaves both tables all None; a table taken
//! holds exactly the counts said, and encodes back to the very same
//! bytes - so that what `decode` takes is only ever what `encode` writes.
//! A version 2 table (read since k219-reconnect-1 made version 3) encodes
//! as version 3: its classic entries 4 bytes longer, and read back as
//! the same table.
#![no_main]
use bluetooth::bonds::{decode, encode, Refused, CLASSIC_ENTRY, CLASSIC_ENTRY_V2, ENCODED_MAX, MAGIC, MAGIC_V2};
use bluetooth::classic;
use bluetooth::le::{Stored, BONDS};

fuzz::fuzz_target!(|data: &[u8]| {
    let mut table: [Option<Stored>; BONDS] = [None; BONDS];
    let mut classic_table: [Option<classic::Bond>; classic::BONDS] = [None; classic::BONDS];
    match decode(data, &mut table, &mut classic_table) {
        Err(why) => {
            assert!(table.iter().all(Option::is_none) && classic_table.iter().all(Option::is_none), "a partial table");
            if let Refused::Version(version) = why {
                assert!(data.len() >= 4 && data[..3] == MAGIC[..3] && data[3] == version && version != MAGIC[3] && version != MAGIC_V2[3]);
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
            if data[..4] == MAGIC_V2 {
                assert!(classic.iter().all(|b| b.class == 0), "version 2 has no class");
                assert_eq!(again[..4], MAGIC);
                assert_eq!(n, data.len() + classic_count * (CLASSIC_ENTRY - CLASSIC_ENTRY_V2));
                let mut table_again: [Option<Stored>; BONDS] = [None; BONDS];
                let mut classic_again: [Option<classic::Bond>; classic::BONDS] = [None; classic::BONDS];
                assert_eq!(decode(&again[..n], &mut table_again, &mut classic_again), Ok((count, classic_count)));
                assert!(table_again == table && classic_again == classic_table, "version 3 reads back the same table");
            } else {
                assert_eq!(&again[..n], data, "encodes back to the same bytes");
            }
        }
    }
});
