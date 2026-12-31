//! TaajFS, in Rust - the host tool's library.
//!
//! The format and the volume are the `taajfs` crate, shared with the
//! file service inside TheTaaJ, so the tool and the OS read and write
//! disks with the same code. This adds what only the host needs:
//!
//!   device  - an image file as a block device
//!   dump    - an independent reader that reports what is on disk
//!   fsck    - the whole volume checked, and repaired (taajfs::check)
//!   pool    - pools on member images: `pool:a,b`, mkpool (fs-pool-1)
//!   sealed  - encrypted volumes: the key file, keyd's wrapping (K184)
//!   repro   - the reproducible mode: fixed clock, seeded ids (repro-2)
//!   random  - random bytes: /dev/urandom, or getrandom on TheTaaJ
//!
//! `format` and `volume` are re-exported, so the tool's code and tests
//! name them as before.

pub mod device;
pub mod dump;
pub mod fsck;
pub mod pool;
pub mod random;
pub mod repro;
pub mod sealed;

pub use taajfs::{format, volume};
