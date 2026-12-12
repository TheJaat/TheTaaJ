//! The pieces, alone: the checksums against their published check
//! values, times, and mounts that must be refused. (Whole volumes, made
//! by mkfs.ext4, are tests/volumes.rs's.)

use super::*;

#[test]
fn the_checksums_are_the_published_ones() {
    // CRC-32C's check value is 0xE3069283, with the final inversion
    // Linux's crc32c_le leaves to its caller.
    assert_eq!(!crc32c(!0, b"123456789"), 0xE306_9283);
    // CRC-16 from !0 is CRC-16/MODBUS: 0x4B37.
    assert_eq!(crc16(!0, b"123456789"), 0x4B37);
    // In pieces, as ext4 chains them.
    assert_eq!(crc32c(crc32c(!0, b"1234"), b"56789"), crc32c(!0, b"123456789"));
}

#[test]
fn times_take_their_epoch_bits_and_nanoseconds() {
    assert_eq!(Time::from_inode(10, None), Time { seconds: 10, nanoseconds: 0 });
    assert_eq!(Time::from_inode(10, Some(5 << 2)), Time { seconds: 10, nanoseconds: 5 });
    // Before 1970, and past 2038.
    assert_eq!(Time::from_inode(u32::MAX, None).seconds, -1);
    assert_eq!(Time::from_inode(u32::MAX, Some(1)).seconds, (1 << 32) - 1);
    assert_eq!(Time::from_inode(u32::MAX, None).as_nanoseconds(), 0);
    assert_eq!(Time { seconds: 2, nanoseconds: 7 }.as_nanoseconds(), 2_000_000_007);
}

#[test]
fn what_is_not_ext4_is_refused() {
    assert_eq!(Ext4::mount(MemDevice(vec![0; 1000])).err(), Some(Error::NotExt4("the device is too small for a superblock")));
    assert_eq!(Ext4::mount(MemDevice(vec![0; 8192])).err(), Some(Error::NotExt4("no ext2/3/4 magic number in its superblock")));
    // Every error says what it is.
    for (error, words) in [
        (Error::NotFound, "not found"),
        (Error::NotDirectory, "not a directory"),
        (Error::IsDirectory, "is a directory"),
        (Error::NotLink, "not a symbolic link"),
        (Error::Name, "a name ext4 cannot have"),
        (Error::Device(DeviceError("gone")), "device: gone"),
        (Error::Unsupported("casefold"), "it uses the feature casefold, which is not read here"),
        (Error::Journal("why"), "its journal needs replaying and cannot be: why"),
        (Error::ExternalJournal([0x11; 16]), "its journal needs replaying and is on another device (UUID 11111111-1111-1111-1111-111111111111), which is not read here"),
        (Error::Corrupt("x"), "damaged: x"),
        (Error::Checksum("an inode", 7), "damaged: an inode is not what its checksum says (block 7)"),
    ] {
        assert!(error.to_string().starts_with(words), "{error}");
    }
}

#[test]
fn names_are_hashed_as_linux_does() {
    // Fixed points: a hash is even, and never 0xFFFFFFFE.
    let seed = [1, 2, 3, 4];
    for version in 0..6 {
        let (hash, _) = hash_name(b"hello", version, &seed);
        assert_eq!(hash & 1, 0);
        assert_ne!(hash, 0xFFFF_FFFE);
    }
    // Signed and unsigned differ only past ASCII.
    assert_eq!(hash_name(b"abc", 1, &seed), hash_name(b"abc", 4, &seed));
    assert_ne!(hash_name("é".as_bytes(), 1, &seed), hash_name("é".as_bytes(), 4, &seed));
    // A long name takes more than one round.
    assert_ne!(hash_name(&[b'x'; 40], 1, &seed), hash_name(&[b'x'; 33], 1, &seed));
    assert_ne!(hash_name(&[b'x'; 20], 2, &seed), hash_name(&[b'x'; 17], 2, &seed));
}
