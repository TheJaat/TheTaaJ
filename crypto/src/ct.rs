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

/// All ones if `bit` is 1, all zeros if 0 - a mask the optimizer
/// cannot see through. Hiding only `bit` is not enough: from `bit & 1`
/// LLVM still knows the mask is 0 or all ones, turns `mask & x` back into
/// a choice, and the x86 backend makes the choice a branch - on the
/// secret bit. K179 found exactly that in the X25519 ladder and Ed25519's
/// scalar multiplication (`test ..., 1; jne`), and dudect saw it in the
/// time. So the mask itself goes through black_box.
pub(crate) fn mask64(bit: u64) -> u64 {
    core::hint::black_box(0u64.wrapping_sub(bit & 1))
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

/// The same, for words (key schedules and states kept as numbers).
#[allow(unsafe_code)]
pub fn wipe_words(secret: &mut [u64]) {
    for word in secret.iter_mut() {
        // SAFETY: `word` is a valid, aligned, exclusive reference.
        unsafe { core::ptr::write_volatile(word, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// The same, for a 128-bit value (GHASH's H and Y).
#[allow(unsafe_code)]
pub fn wipe_u128(secret: &mut u128) {
    // SAFETY: `secret` is a valid, aligned, exclusive reference.
    unsafe { core::ptr::write_volatile(secret, 0) };
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// Any value overwritten with `zero` the same way: arrays of words,
/// states. (`zero` is passed: big arrays have no Default.)
#[allow(unsafe_code)]
pub fn wipe_value<T>(secret: &mut T, zero: T) {
    // SAFETY: `secret` is a valid, aligned, exclusive reference.
    unsafe { core::ptr::write_volatile(secret, zero) };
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
