//! Byte order: PCI's registers, and virtio's rings and structures, are
//! little-endian whatever the CPU's order. A driver reads a device's
//! structure from bytes with these, never by casting a pointer.

/// The u16 at `offset` of `bytes`, little-endian; None past the end.
pub fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(offset..offset.checked_add(2)?)?.try_into().ok()?))
}

/// The u32 at `offset`, little-endian; None past the end.
pub fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?))
}

/// The u64 at `offset`, little-endian; None past the end.
pub fn u64_at(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(offset..offset.checked_add(8)?)?.try_into().ok()?))
}

/// Writes `value` at `offset`, little-endian; false past the end.
pub fn put_u16(bytes: &mut [u8], offset: usize, value: u16) -> bool {
    put(bytes, offset, &value.to_le_bytes())
}

pub fn put_u32(bytes: &mut [u8], offset: usize, value: u32) -> bool {
    put(bytes, offset, &value.to_le_bytes())
}

pub fn put_u64(bytes: &mut [u8], offset: usize, value: u64) -> bool {
    put(bytes, offset, &value.to_le_bytes())
}

fn put(bytes: &mut [u8], offset: usize, value: &[u8]) -> bool {
    match offset.checked_add(value.len()).and_then(|end| bytes.get_mut(offset..end)) {
        Some(place) => {
            place.copy_from_slice(value);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn little_endian_and_bounded() {
        let mut bytes = [0u8; 8];
        assert!(put_u32(&mut bytes, 2, 0x1122_3344));
        assert_eq!(bytes, [0, 0, 0x44, 0x33, 0x22, 0x11, 0, 0]);
        assert_eq!(u32_at(&bytes, 2), Some(0x1122_3344));
        assert_eq!(u16_at(&bytes, 2), Some(0x3344));
        assert_eq!(u64_at(&bytes, 1), None);
        assert!(!put_u16(&mut bytes, 7, 1));
        assert_eq!(u16_at(&bytes, usize::MAX), None);
        assert!(!put_u64(&mut bytes, usize::MAX, 1));
    }
}
