//! Random bytes, for what stays random in either mode: new volume ids,
//! GPT GUIDs, encrypted volumes' keys, salts and nonces, pkgtool's keys
//! and its hedged ML-DSA signing (selfbuild-5, J97/J25).
//!
//! On the host, /dev/urandom, read as the tools always read it. On
//! TheTaaJ (`x86_64-unknown-taaj`, J15's std), the C library's getrandom
//! (sys/random.h), which asks the kernel and never blocks once the
//! system has started - the source TheTaaJ's std itself uses
//! (ports/rust/std-taaj.patch). TheTaaJ has a /dev/urandom too, but it
//! is the dev service's (J65): a round trip through the file service for
//! each read, and there only where /dev is. std's own random source is
//! not used: it is unstable (`std::random`), and the host's build stays
//! on stable Rust, its bytes as before.

use std::io;

/// `out` filled with random bytes from the system.
#[cfg(not(target_os = "taaj"))]
pub fn fill(out: &mut [u8]) -> io::Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom").and_then(|mut random| random.read_exact(out))
}

/// `out` filled with random bytes from the system: getrandom, as often
/// as it takes (it may give fewer than asked for; it says so).
#[cfg(target_os = "taaj")]
pub fn fill(out: &mut [u8]) -> io::Result<()> {
    extern "C" {
        fn getrandom(buffer: *mut u8, length: usize, flags: u32) -> isize;
    }
    let mut filled = 0;
    while filled < out.len() {
        let rest = &mut out[filled..];
        // SAFETY: the pointer and length are `rest`'s own, a live,
        // writable slice of ours; getrandom writes no more than that.
        let got = unsafe { getrandom(rest.as_mut_ptr(), rest.len(), 0) };
        match usize::try_from(got) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(n) => filled += n,
            Err(_) => {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn two_fills_differ_and_every_byte_is_written() {
        let (mut a, mut b) = ([0u8; 64], [0u8; 64]);
        super::fill(&mut a).unwrap();
        super::fill(&mut b).unwrap();
        assert_ne!(a, b, "64 random bytes twice the same");
        assert_ne!(a, [0; 64]);
        super::fill(&mut []).unwrap();
    }
}
