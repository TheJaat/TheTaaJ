//! A package checked as its bytes go by (J99): for a reader that cannot
//! hold the whole of it - packagefs, which shows a package's files
//! without ever unpacking it, and a package of clang is 100 MB.
//!
//! `open` takes all of a package at once. `Check` takes it in pieces,
//! in order, and keeps only the front - the header, the manifest and
//! the table, TABLE_MAX at most - while it works out the SHA-256 the
//! signature signs. `finish` then does what `open` does, in its order:
//! the signature first, against the keys trusted, and only then the
//! front read, with the same checks. What it gives is an `Index`: where
//! each file's bytes are in the package, so that a reader can fetch
//! them when asked.
//!
//! One check of `open`'s is not made: the SHA-256 of each file's bytes.
//! The signature covers those bytes and the table's hashes of them
//! together, so a package that passes here was made as it is by a
//! trusted key - and `build`, the only maker, writes the hashes right.
//! A reader that wants a file's own check has its hash in the index.

use alloc::string::String;
use alloc::vec::Vec;

use crypto::sha2::Sha256;
use crypto::{Hash, Suite};

use crate::signature::{self, Policy, PublicKey, Refused, BLOCK};
use crate::{data_length, table, Error, Header, Kind, Reader, CONTEXT, FILES_MAX, HEADER_MAX, MANIFEST_MAX, MAGIC, PATH_MAX};

/// The most bytes before the first file's: the magic, the header, the
/// manifest and a table of FILES_MAX lines of the longest paths.
pub const FRONT_MAX: usize = MAGIC.len() + 4 + HEADER_MAX + 4 + MANIFEST_MAX + 4 + FILES_MAX * (1 + 2 + 2 + PATH_MAX + 8 + 32);

/// A file of a package, found: where its bytes are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub kind: Kind,
    pub mode: u16,
    pub path: String,
    /// Where its bytes start, from the package's first byte.
    pub offset: u64,
    /// How many: a file's size, a link's target's length, 0 for a
    /// directory.
    pub size: u64,
    /// The SHA-256 of its bytes (zeros for a directory).
    pub hash: [u8; 32],
}

/// A package, checked: what `open` gives, with each file's bytes left
/// where they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    pub header: Header,
    pub manifest: String,
    pub files: Vec<File>,
    /// The public key that signed it.
    pub signer: PublicKey,
}

/// A package being checked.
pub struct Check {
    digest: Sha256,
    /// The first FRONT_MAX bytes, or all of them if there are fewer.
    front: Vec<u8>,
    seen: u64,
    signed: u64,
}

impl Check {
    /// For a package `length` bytes long whose last BLOCK bytes are
    /// `tail`: they say how long its signature block is (version 1 or 2,
    /// docs/signatures.md) - the block `finish` is given; `update` the
    /// rest.
    pub fn new(length: u64, tail: &[u8]) -> Result<Check, Error> {
        if length < BLOCK as u64 {
            return Err(Error::Signature(Refused::Unsigned));
        }
        let signed = signature::signed_length(length, tail).map_err(Error::Signature)?;
        Ok(Check { digest: Sha256::new(), front: Vec::new(), seen: 0, signed })
    }

    /// How many bytes `update` is to be given in all: everything before
    /// the signature block.
    pub fn signed(&self) -> u64 {
        self.signed
    }

    /// How many it has been given so far.
    pub fn seen(&self) -> u64 {
        self.seen
    }

    /// The next of the package's bytes, in order. Any past `signed()`
    /// are not taken.
    pub fn update(&mut self, bytes: &[u8]) {
        let left = self.signed - self.seen;
        let bytes = &bytes[..usize::try_from(left).map_or(bytes.len(), |left| left.min(bytes.len()))];
        self.digest.update(bytes);
        let keep = FRONT_MAX.saturating_sub(self.front.len()).min(bytes.len());
        self.front.extend_from_slice(&bytes[..keep]);
        self.seen += bytes.len() as u64;
    }

    /// The package checked, given its signature `block`: the signature
    /// against `trusted` under `policy`, then everything before the
    /// files' bytes, as `open` checks them. Truncated if `update` was not
    /// given all of `signed()`.
    pub fn finish<S: Suite>(self, block: &[u8], trusted: &[PublicKey], policy: Policy) -> Result<Index, Error> {
        if self.seen != self.signed {
            return Err(Error::Truncated);
        }
        let mut digest = [0u8; 32];
        self.digest.finish_into(&mut digest);
        let signer = signature::check_block::<S>(CONTEXT, &digest, block, trusted, policy).map_err(Error::Signature)?;
        let mut reader = Reader { bytes: &self.front };
        // FRONT_MAX is the most every field may be, added up, so a table
        // the format allows is never cut off by it: what table() refuses
        // here, open refuses the same way. (It once answered TooBig for
        // Truncated past FRONT_MAX - reached only by a table whose sizes
        // add up past u64, where open says Truncated; full-test-fixes-1.)
        let (header, manifest, rows) = table(&mut reader)?;
        let start = (self.front.len() - reader.bytes.len()) as u64;
        if data_length(&rows)? != self.signed - start {
            return Err(Error::Truncated);
        }
        let mut offset = start;
        let mut files = Vec::with_capacity(rows.len());
        for (kind, mode, path, size, hash) in rows {
            files.push(File { kind, mode, path: String::from(path), offset, size, hash });
            offset += size;
        }
        Ok(Index { header, manifest: String::from(manifest), files, signer })
    }
}

/// A package held whole, checked as `Check` would: for tests, and for
/// a reader that has it all anyway.
pub fn index<S: Suite>(bytes: &[u8], trusted: &[PublicKey], policy: Policy) -> Result<Index, Error> {
    let tail = &bytes[bytes.len().saturating_sub(BLOCK)..];
    let mut check = Check::new(bytes.len() as u64, tail)?;
    let signed = check.signed() as usize;
    check.update(&bytes[..signed]);
    check.finish::<S>(&bytes[signed..], trusted, policy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signature::BLOCK_HYBRID;
    use crate::{build, open, Entry, Need, Signer, Version};
    use crypto::Ours;

    /// A hybrid key's (pkgsig-pq-1): its block is BLOCK_HYBRID long, and
    /// the tail says so.
    const SEED: [u8; 64] = [5; 64];
    const HYBRID: Policy = Policy::RequireHybrid;

    fn key() -> Signer {
        Signer::from_seed::<Ours>(&SEED).unwrap()
    }

    /// Made once: an ML-DSA key generation each time would cost the
    /// debug build's tests more than all they check.
    fn public() -> PublicKey {
        static PUBLIC: std::sync::OnceLock<PublicKey> = std::sync::OnceLock::new();
        PUBLIC.get_or_init(|| key().public::<Ours>()).clone()
    }

    fn tail(bytes: &[u8]) -> &[u8] {
        &bytes[bytes.len().saturating_sub(BLOCK)..]
    }

    fn header(name: &str) -> Header {
        Header { name: String::from(name), version: Version { major: 1, minor: 0, patch: 0 }, summary: String::new(), needs: Vec::new() }
    }

    fn sample() -> Vec<u8> {
        let big: Vec<u8> = (0..70_000u32).map(|n| (n * 7 % 251) as u8).collect();
        let files = [
            Entry { kind: Kind::Directory, mode: 0o755, path: "bin", bytes: b"" },
            Entry { kind: Kind::File, mode: 0o755, path: "bin/hello", bytes: b"\x7fELF hello" },
            Entry { kind: Kind::Link, mode: 0o777, path: "bin/hi", bytes: b"hello" },
            Entry { kind: Kind::File, mode: 0o644, path: "share/hello/big", bytes: &big },
            Entry { kind: Kind::File, mode: 0o600, path: "share/hello/empty", bytes: b"" },
        ];
        let header = Header { needs: alloc::vec![Need { name: String::from("libc"), least: None }], ..header("hello") };
        build::<Ours>(&header, "uses net\n", &files, &key(), &[0; 32]).unwrap()
    }

    /// Fed in pieces of `piece` bytes, as a reader of a file would.
    fn in_pieces(bytes: &[u8], piece: usize, trusted: &[PublicKey]) -> Result<Index, Error> {
        let mut check = Check::new(bytes.len() as u64, tail(bytes))?;
        let signed = check.signed() as usize;
        for chunk in bytes[..signed].chunks(piece) {
            check.update(chunk);
        }
        check.finish::<Ours>(&bytes[signed..], trusted, HYBRID)
    }

    #[test]
    fn the_same_as_open() {
        let bytes = sample();
        let package = open::<Ours>(&bytes, &[public()], HYBRID).unwrap();
        for piece in [1, 7, 4096, bytes.len()] {
            let index = in_pieces(&bytes, piece, &[public()]).unwrap();
            assert_eq!(index.header, package.header);
            assert_eq!(index.manifest, package.manifest);
            assert_eq!(index.signer, public());
            assert_eq!(index.files.len(), package.files.len());
            for (file, entry) in index.files.iter().zip(&package.files) {
                assert_eq!((file.kind, file.mode, file.path.as_str()), (entry.kind, entry.mode, entry.path));
                // Where the index says, the bytes `open` gave.
                let at = file.offset as usize;
                assert_eq!(&bytes[at..at + file.size as usize], entry.bytes, "{}", file.path);
            }
        }
    }

    #[test]
    fn refused_as_open_refuses() {
        let bytes = sample();
        // Every byte changed in turn: the header, the table, a file's
        // bytes, the signature block - each refused, as `open` does.
        let block = bytes.len() - BLOCK_HYBRID;
        for at in (0..bytes.len()).step_by(97).chain((block..bytes.len() - BLOCK).step_by(331)).chain(bytes.len() - BLOCK..bytes.len()) {
            let mut changed = bytes.clone();
            changed[at] ^= 0x20;
            assert_eq!(index::<Ours>(&changed, &[public()], HYBRID).err(), open::<Ours>(&changed, &[public()], HYBRID).err(), "byte {at}");
            assert!(index::<Ours>(&changed, &[public()], HYBRID).is_err(), "byte {at}");
        }
        assert_eq!(index::<Ours>(&bytes, &[], HYBRID), Err(Error::Signature(Refused::UntrustedKey)));
        assert_eq!(index::<Ours>(&bytes[..bytes.len() - 1], &[public()], HYBRID), Err(Error::Signature(Refused::Unsigned)));
        assert_eq!(index::<Ours>(b"short", &[public()], HYBRID), Err(Error::Signature(Refused::Unsigned)));
    }

    #[test]
    fn signed_but_wrong_inside() {
        // Signed by the trusted key, wrong after: the same answer as
        // open's, the signature passing first.
        let sign = |unsigned: &[u8]| {
            let mut out = unsigned.to_vec();
            out.extend_from_slice(&signature::sign::<Ours>(CONTEXT, unsigned, &key(), &[0; 32]));
            out
        };
        let good = sample();
        let unsigned = &good[..good.len() - BLOCK_HYBRID];
        // One byte of files more, or less, than the table says.
        let mut longer = unsigned.to_vec();
        longer.push(0);
        let shorter = &unsigned[..unsigned.len() - 1];
        for bytes in [sign(&longer), sign(shorter), sign(b"TAAJPKG0 and the rest"), sign(b"")] {
            assert_eq!(index::<Ours>(&bytes, &[public()], HYBRID).err(), open::<Ours>(&bytes, &[public()], HYBRID).err());
            assert!(index::<Ours>(&bytes, &[public()], HYBRID).is_err());
        }
    }

    #[test]
    fn not_given_it_all() {
        let bytes = sample();
        let mut check = Check::new(bytes.len() as u64, tail(&bytes)).unwrap();
        check.update(&bytes[..100]);
        assert_eq!(check.seen(), 100);
        assert_eq!(check.finish::<Ours>(&bytes[bytes.len() - BLOCK_HYBRID..], &[public()], HYBRID), Err(Error::Truncated));
        // Given more than it signs: the rest is not taken.
        let mut check = Check::new(bytes.len() as u64, tail(&bytes)).unwrap();
        check.update(&bytes);
        assert_eq!(check.seen(), check.signed());
        assert!(check.finish::<Ours>(&bytes[bytes.len() - BLOCK_HYBRID..], &[public()], HYBRID).is_ok());
    }

    #[test]
    fn a_front_too_big() {
        // A header that says its manifest is longer than any may be is
        // refused as open refuses it; a front past FRONT_MAX cannot be
        // made by a table this format allows.
        assert!(FRONT_MAX > HEADER_MAX + MANIFEST_MAX);
        let mut unsigned = MAGIC.to_vec();
        let text = "package a\nversion 1.0.0\n";
        unsigned.extend_from_slice(&(text.len() as u32).to_le_bytes());
        unsigned.extend_from_slice(text.as_bytes());
        unsigned.extend_from_slice(&((MANIFEST_MAX + 1) as u32).to_le_bytes());
        unsigned.extend_from_slice(&alloc::vec![b'x'; MANIFEST_MAX + 1]);
        let mut bytes = unsigned.clone();
        bytes.extend_from_slice(&signature::sign::<Ours>(CONTEXT, &unsigned, &key(), &[0; 32]));
        assert_eq!(index::<Ours>(&bytes, &[public()], HYBRID), Err(Error::TooBig));
        assert_eq!(open::<Ours>(&bytes, &[public()], HYBRID).err(), Some(Error::TooBig));
    }

    #[test]
    fn sizes_past_u64_past_front_max() {
        // Two files whose sizes add up past u64, and more bytes than
        // FRONT_MAX after them: refused as open refuses it.
        let mut unsigned = MAGIC.to_vec();
        let text = "package a\nversion 1.0.0\n";
        unsigned.extend_from_slice(&(text.len() as u32).to_le_bytes());
        unsigned.extend_from_slice(text.as_bytes());
        unsigned.extend_from_slice(&0u32.to_le_bytes());
        unsigned.extend_from_slice(&2u32.to_le_bytes());
        for (path, size) in [("a", u64::MAX), ("b", 1)] {
            unsigned.push(1);
            unsigned.extend_from_slice(&0o644u16.to_le_bytes());
            unsigned.extend_from_slice(&(path.len() as u16).to_le_bytes());
            unsigned.extend_from_slice(path.as_bytes());
            unsigned.extend_from_slice(&size.to_le_bytes());
            unsigned.extend_from_slice(&[0; 32]);
        }
        unsigned.resize(FRONT_MAX + 100, 0);
        let mut bytes = unsigned.clone();
        bytes.extend_from_slice(&signature::sign::<Ours>(CONTEXT, &unsigned, &key(), &[0; 32]));
        assert_eq!(open::<Ours>(&bytes, &[public()], HYBRID).err(), Some(Error::Truncated));
        assert_eq!(index::<Ours>(&bytes, &[public()], HYBRID), Err(Error::Truncated));
    }
}
