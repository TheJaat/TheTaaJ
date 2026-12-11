//! The two checksums ext4 keeps: CRC32C (metadata_csum), and the older
//! CRC16 of group descriptors (gdt_csum, "uninit_bg").

/// CRC32C (Castagnoli, reflected), as Linux's crc32c_le: from `seed`,
/// with no final inversion - ext4 starts its chains from !0 and goes on
/// from where a chain left off.
pub fn crc32c(seed: u32, bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = table32();
    let mut crc = seed;
    for &byte in bytes {
        crc = TABLE[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc
}

const fn table32() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut crc = n as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0x82F6_3B78 } else { crc >> 1 };
            bit += 1;
        }
        table[n] = crc;
        n += 1;
    }
    table
}

/// CRC16 (the polynomial 0x8005, reflected), as Linux's crc16: from
/// `seed`.
pub fn crc16(seed: u16, bytes: &[u8]) -> u16 {
    const TABLE: [u16; 256] = table16();
    let mut crc = seed;
    for &byte in bytes {
        crc = (crc >> 8) ^ TABLE[((crc ^ u16::from(byte)) & 0xFF) as usize];
    }
    crc
}

const fn table16() -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut n = 0;
    while n < 256 {
        let mut crc = n as u16;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
            bit += 1;
        }
        table[n] = crc;
        n += 1;
    }
    table
}
