//! Constant time: comparing and choosing without a branch on a secret.

/// Whether `a` and `b` are the same, in a time that depends only on
/// their lengths: every byte is looked at, whatever differs first. For
/// tags and signatures, where an early "no" would tell an attacker how
/// many of the first bytes were right.
pub fn equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let difference = a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y));
    // Through black_box, so the compiler cannot turn the fold back into
    // a loop that stops at the first difference.
    core::hint::black_box(difference) == 0
}

/// All ones if `bit` is 1, all zeros if 0.
pub(crate) fn mask64(bit: u64) -> u64 {
    0u64.wrapping_sub(core::hint::black_box(bit) & 1)
}

/// Zeros over `secret`, in writes the compiler may not leave out as
/// unused (it could drop plain ones, the buffer being dead after).
#[allow(unsafe_code)]
pub fn wipe(secret: &mut [u8]) {
    for byte in secret.iter_mut() {
        // SAFETY: `byte` is a valid, aligned, exclusive reference.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_and_wipe() {
        assert!(equal(b"abc", b"abc"));
        assert!(!equal(b"abc", b"abd"));
        assert!(!equal(b"abc", b"ab"));
        assert!(equal(b"", b""));
        let mut secret = [7u8; 9];
        wipe(&mut secret);
        assert_eq!(secret, [0; 9]);
        assert_eq!(mask64(1), u64::MAX);
        assert_eq!(mask64(0), 0);
    }
}
