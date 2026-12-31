//! Hibernation's image on the disk (K245): its layout and its checks -
//! no machine and no cipher in it (the sealing is passed in), tested on
//! the host. `hibernate` writes it from the kernel's snapshot
//! (HIBERNATE_SNAPSHOT) and checks it on the next boot.
//!
//! The file, `var/hibernate`:
//!   - a header of `HEADER` bytes: "TAAJHIBR", the version, the
//!     Argon2id salt and its cost, how many pages, the machine's frames,
//!     and a tag over all of it (sealed with nothing to encrypt, the
//!     header as associated data);
//!   - in the same page, sealed (version 2, power-4): the kernel's
//!     resume words - where it goes on from, its page tables, its
//!     text's hash, the clock, and (k245-smp-1) its CPUs' count and
//!     APIC ids (kernel64::hibernate's `Resume`; eight words since
//!     then, six before: an older image's fail their seal and it is not
//!     resumed). They say where the kernel is in memory, which the disk
//!     should not;
//!   - one record a page: its frame's number (8 bytes), the page sealed
//!     (ChaCha20-Poly1305: encrypted, `PAGE` bytes), its tag (16).
//!
//! Version 3 (hibernate-key-1): the key from the keyring instead -
//! keyd's HKDF-SHA256 of the ring's master key, the salt and the label
//! LABEL (agreed with TheJat-WSL, mailbox 106 and their 20). The header
//! says which (`Source`, byte 52) and the label's version (byte 53), and
//! its tag covers both and the label itself: a keyring image changed to
//! say "passphrase" fails its check, and one is never opened with a
//! passphrase (`Header::opens_with`). Version 2 (a passphrase) still
//! reads as before.
//!
//! Version 4 (k245-user-1): the key from one user's own ring (users-4),
//! keyd's HibernateUser - an image of that user's session, which only
//! their log-in opens. Byte 52 says so (3), and bytes 54 to 58 hold the
//! user's number, covered by the tag as the rest: an image changed to
//! name another user, or the system ring, fails its check before any key
//! could open it. The number says only that someone was logged in, which
//! /var/session on the same disk says anyway.
//!
//! The key is the user's passphrase through Argon2id with a fresh salt
//! each image: nothing that opens it is on the disk (as K183's swap,
//! whose key is never stored - but a hibernated machine's must be found
//! again after the power was off, so it is asked for). Each record's
//! nonce is its place (never used twice with one key: one salt, one
//! image), and its associated data the magic, its place, its frame and
//! the count - a record moved, swapped, taken from another image or cut
//! off fails its check.

//!
//! Versions 5, 6 and 7 (keyd-lock-1, MaK-WSL's salt2, mail 609): 2, 3
//! and 4 with a second salt. Each image draws a fresh random `salt2`,
//! kept in the header's page after the resume words' tag (`SALT2_AT`)
//! and covered by the header's tag and the resume words' seal; the
//! image's key is HKDF-SHA256(K, salt2, "taaj hibernate image v<N>"),
//! K being what versions 2 to 4 sealed with directly (the passphrase's
//! Argon2id, keyd's key). No two images share a key then - a retry, a
//! second image under one key keyd kept at a screen lock, an image made
//! again after a resume - so a record's nonce, its place, is never used
//! twice under one key. Images of versions 2 to 4 are not resumed
//! (`old_version` says what they are).
//!
//! Version 8 (k180-hib-1, K180's hibernate part): a user's image made
//! while their ring is locked with their screen. keyd keeps no key then,
//! only the public halves of an X25519 and an ML-KEM-768 key pair made
//! from its K_lock (keyring::HeldHibernate); `hibernate` seals the
//! image's K to them, and the header's page carries what opens it with
//! the private halves - the ephemeral X25519 public key, then ML-KEM's
//! ciphertext (`LOCK` bytes at `LOCK_AT`, after salt2), covered by the
//! header's tag and the resume words' seal. K is
//! keyring::hibernate_unseal's, from K_lock again (the ring unlocked by
//! the password) and these bytes; the image's key is HKDF(K, salt2) as
//! for 5 to 7. Otherwise version 7: byte 52 says 3, bytes 54 to 58 the
//! user. Images of versions 5 to 7 are read as before.

/// The page size images are made with (x86: the only snapshots).
pub const PAGE: usize = 4096;
pub const MAGIC: [u8; 8] = *b"TAAJHIBR";
/// A passphrase's image (version 2 before salt2).
pub const VERSION: u32 = 5;
/// A keyring image's version (hibernate-key-1; 3 before salt2).
pub const VERSION_KEYRING: u32 = 6;
/// A user's ring's image (k245-user-1; 4 before salt2).
pub const VERSION_USER: u32 = 7;
/// A user's ring's image made while it was locked with their screen,
/// its K sealed to the lock's public halves (k180-hib-1).
pub const VERSION_USER_LOCK: u32 = 8;
/// The versions before salt2: not resumed (`old_version`).
pub const OLD_VERSIONS: [u32; 3] = [2, 3, 4];
/// keyd's HKDF label for the hibernate key: HKDF's info is this, then
/// the image's salt.
pub const LABEL: &[u8] = b"taaj hibernate v1";
pub const LABEL_VERSION: u8 = 1;

/// Where the image's key comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Argon2id of a passphrase (version 2).
    Passphrase,
    /// keyd's HKDF of the system ring's master key (version 3).
    Keyring,
    /// keyd's HKDF of user N's own ring's master key (version 4).
    User(u32),
}

impl Source {
    fn byte(self) -> u8 {
        match self {
            Source::Passphrase => 1,
            Source::Keyring => 2,
            Source::User(_) => 3,
        }
    }

    /// Whether the key comes from a keyring (the system's or a user's):
    /// keyd's label then, and no Argon2id.
    pub fn from_keyring(self) -> bool {
        self != Source::Passphrase
    }
}
/// An older version's image (before salt2), for the message that says
/// why it is not resumed: None if it is no such image.
pub fn old_version(bytes: &[u8]) -> Option<u32> {
    let b = bytes.get(..HEADER_USED)?;
    let version = u32::from_le_bytes(b[8..12].try_into().unwrap());
    (b[..8] == MAGIC && OLD_VERSIONS.contains(&version)).then_some(version)
}

/// The kernel's resume words in the header (kernel64::hibernate's
/// header words 6 to 13; 6 to 11 before k245-smp-1 added the CPUs').
pub const RESUME_WORDS: usize = 8;
/// Where they are, sealed, and their tag after them.
const RESUME_AT: usize = HEADER_USED + TAG;
const RESUME_BYTES: usize = RESUME_WORDS * 8;
/// The header's bytes on the disk: one page, its first `HEADER_USED`
/// meaningful.
pub const HEADER: usize = PAGE;
const HEADER_USED: usize = 64;
/// salt2's place in the header's page, after the resume words' tag.
const SALT2_AT: usize = RESUME_AT + RESUME_BYTES + TAG;
/// What a version 8 header carries for its K (k180-hib-1): the
/// ephemeral X25519 public key (32 bytes), then ML-KEM-768's ciphertext
/// (1088) - keyring::LOCK_SEALED, which `hibernate` checks is the same.
pub const LOCK: usize = 32 + 1088;
/// Its place in the header's page, after salt2.
const LOCK_AT: usize = SALT2_AT + 16;
pub const TAG: usize = 16;
/// A record's bytes.
pub const RECORD: usize = 8 + PAGE + TAG;

/// What the header says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub salt: [u8; 16],
    /// Argon2id's memory (KiB) and passes.
    pub memory_kib: u32,
    pub passes: u32,
    pub count: u64,
    pub frames: u64,
    /// Where its key comes from (hibernate-key-1): Keyring has no
    /// Argon2id cost (`memory_kib`, `passes` 0).
    pub source: Source,
    /// This image's own salt for its key (keyd-lock-1, MaK's salt2):
    /// the image's key is HKDF-SHA256(K, salt2) - `image_info`.
    pub salt2: [u8; 16],
    /// What its K was sealed to the lock's public halves with
    /// (k180-hib-1, version 8): only a user's image has it - for any
    /// other source it is neither written nor covered nor read.
    pub lock: Option<[u8; LOCK]>,
}

/// What seals and opens (ChaCha20-Poly1305, keyed, in the program;
/// something simpler in the tests).
pub trait Sealer {
    fn seal(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; TAG];
    fn open(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; TAG]) -> bool;
}

/// Record `index`'s nonce; the header's is all ones.
pub fn nonce(index: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..8].copy_from_slice(&index.to_le_bytes());
    n
}

const HEADER_NONCE: [u8; 12] = [0xff; 12];
/// The resume words' nonce: neither a record's (whose last four bytes
/// are 0) nor the header's.
const RESUME_NONCE: [u8; 12] = [0xfe; 12];

/// A record's associated data: the image's salt (one per image - a
/// record of another image made with the same passphrase does not
/// open in this one), its place, its frame, the count.
pub fn aad(salt: &[u8; 16], index: u64, frame: u64, count: u64) -> [u8; 48] {
    let mut a = [0u8; 48];
    a[..8].copy_from_slice(&MAGIC);
    a[8..24].copy_from_slice(salt);
    a[24..32].copy_from_slice(&index.to_le_bytes());
    a[32..40].copy_from_slice(&frame.to_le_bytes());
    a[40..].copy_from_slice(&count.to_le_bytes());
    a
}

impl Header {
    fn body(&self) -> [u8; HEADER_USED] {
        let mut b = [0u8; HEADER_USED];
        b[..8].copy_from_slice(&MAGIC);
        b[8..12].copy_from_slice(&self.version().to_le_bytes());
        b[12..28].copy_from_slice(&self.salt);
        b[28..32].copy_from_slice(&self.memory_kib.to_le_bytes());
        b[32..36].copy_from_slice(&self.passes.to_le_bytes());
        b[36..44].copy_from_slice(&self.count.to_le_bytes());
        b[44..52].copy_from_slice(&self.frames.to_le_bytes());
        if self.source.from_keyring() {
            b[52] = self.source.byte();
            b[53] = LABEL_VERSION;
        }
        if let Source::User(user) = self.source {
            b[54..58].copy_from_slice(&user.to_le_bytes());
        }
        b
    }

    /// What the header's tag and the resume words' cover: the body,
    /// salt2, for a keyring image the label too, and for version 8 what
    /// its K was sealed with (`lock`).
    fn covered(&self) -> ([u8; HEADER_USED + 16 + LABEL.len() + LOCK], usize) {
        let mut a = [0u8; HEADER_USED + 16 + LABEL.len() + LOCK];
        a[..HEADER_USED].copy_from_slice(&self.body());
        a[HEADER_USED..HEADER_USED + 16].copy_from_slice(&self.salt2);
        if !self.source.from_keyring() {
            return (a, HEADER_USED + 16);
        }
        let labelled = HEADER_USED + 16 + LABEL.len();
        a[HEADER_USED + 16..labelled].copy_from_slice(LABEL);
        match self.sealed_lock() {
            Some(lock) => {
                a[labelled..].copy_from_slice(lock);
                (a, a.len())
            }
            None => (a, labelled),
        }
    }

    /// `lock`, if this header is one that carries it: a user's image.
    fn sealed_lock(&self) -> Option<&[u8; LOCK]> {
        match self.source {
            Source::User(_) => self.lock.as_ref(),
            _ => None,
        }
    }

    /// HKDF's info for this image's key: "taaj hibernate image v" and
    /// its version's digit.
    pub fn image_info(&self) -> [u8; 23] {
        let mut info = *b"taaj hibernate image v0";
        info[22] = b'0' + self.version() as u8;
        info
    }

    fn version(&self) -> u32 {
        match self.source {
            Source::Passphrase => VERSION,
            Source::Keyring => VERSION_KEYRING,
            Source::User(_) if self.lock.is_some() => VERSION_USER_LOCK,
            Source::User(_) => VERSION_USER,
        }
    }

    /// Whether a key from `source` may open this image: only its own.
    /// A keyring image is never opened with a passphrase (no downgrade),
    /// nor a passphrase image with the keyring; a user's image only with
    /// that user's ring - never the system's, nor another user's.
    pub fn opens_with(&self, source: Source) -> bool {
        self.source == source
    }

    /// The header's bytes, its tag in them (the sealer's key already
    /// made from the salt in it).
    pub fn encode(&self, sealer: &impl Sealer) -> [u8; HEADER] {
        self.encode_resume(sealer, &[0; RESUME_WORDS])
    }

    /// `encode`, with the kernel's resume words sealed in it.
    pub fn encode_resume(&self, sealer: &impl Sealer, resume: &[u64; RESUME_WORDS]) -> [u8; HEADER] {
        let mut out = [0u8; HEADER];
        let (covered, n) = self.covered();
        let body = &covered[..n];
        out[..HEADER_USED].copy_from_slice(&covered[..HEADER_USED]);
        let tag = sealer.seal(&HEADER_NONCE, body, &mut []);
        out[HEADER_USED..HEADER_USED + TAG].copy_from_slice(&tag);
        let mut words = [0u8; RESUME_BYTES];
        for (bytes, word) in words.chunks_exact_mut(8).zip(resume) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        let tag = sealer.seal(&RESUME_NONCE, body, &mut words);
        out[RESUME_AT..RESUME_AT + RESUME_BYTES].copy_from_slice(&words);
        out[RESUME_AT + RESUME_BYTES..RESUME_AT + RESUME_BYTES + TAG].copy_from_slice(&tag);
        out[SALT2_AT..SALT2_AT + 16].copy_from_slice(&self.salt2);
        if let Some(lock) = self.sealed_lock() {
            out[LOCK_AT..LOCK_AT + LOCK].copy_from_slice(lock);
        }
        out
    }

    /// The kernel's resume words, opened: None if their seal fails (a
    /// wrong key, or changed).
    pub fn resume(&self, bytes: &[u8], sealer: &impl Sealer) -> Option<[u64; RESUME_WORDS]> {
        let mut words: [u8; RESUME_BYTES] = bytes.get(RESUME_AT..RESUME_AT + RESUME_BYTES)?.try_into().ok()?;
        let tag: [u8; TAG] = bytes.get(RESUME_AT + RESUME_BYTES..RESUME_AT + RESUME_BYTES + TAG)?.try_into().ok()?;
        let (covered, n) = self.covered();
        if !sealer.open(&RESUME_NONCE, &covered[..n], &mut words, &tag) {
            return None;
        }
        let mut out = [0u64; RESUME_WORDS];
        for (word, bytes) in out.iter_mut().zip(words.chunks_exact(8)) {
            *word = u64::from_le_bytes(bytes.try_into().unwrap());
        }
        Some(out)
    }

    /// Whose image it is, from the header's first HEADER_USED bytes
    /// alone (its magic, version and source); None for anything else.
    fn peek_source(bytes: &[u8]) -> Option<Source> {
        let b = bytes.get(..HEADER_USED)?;
        let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        if b[..8] != MAGIC {
            return None;
        }
        Some(match (word(8), b[52], b[53]) {
            (VERSION, _, _) => Source::Passphrase,
            (VERSION_KEYRING, 2, LABEL_VERSION) => Source::Keyring,
            (VERSION_USER | VERSION_USER_LOCK, 3, LABEL_VERSION) => Source::User(word(54)),
            _ => return None,
        })
    }

    /// What the header says, before its tag can be checked (the salt
    /// and cost are needed to make the key): None if it is not one.
    pub fn peek(bytes: &[u8]) -> Option<Header> {
        let b = bytes.get(..HEADER_USED)?;
        let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let long = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        let source = Self::peek_source(b)?;
        let salt2 = bytes.get(SALT2_AT..SALT2_AT + 16)?.try_into().unwrap();
        // Version 8's sealed K (k180-hib-1): its bytes must be there.
        let lock = match word(8) {
            VERSION_USER_LOCK => Some(bytes.get(LOCK_AT..LOCK_AT + LOCK)?.try_into().unwrap()),
            _ => None,
        };
        Some(Header { salt: b[12..28].try_into().unwrap(), memory_kib: word(28), passes: word(32), count: long(36), frames: long(44), source, salt2, lock })
    }

    /// Its tag checked with the key made from it: a wrong passphrase,
    /// or a header changed, says no here.
    pub fn verify(&self, bytes: &[u8], sealer: &impl Sealer) -> bool {
        let Some(tag) = bytes.get(HEADER_USED..HEADER_USED + TAG) else { return false };
        let (covered, n) = self.covered();
        sealer.open(&HEADER_NONCE, &covered[..n], &mut [], tag.try_into().unwrap())
    }

    /// The file's whole length.
    pub fn file_bytes(&self) -> u64 {
        HEADER as u64 + self.count * RECORD as u64
    }
}

/// Whose log-in an image waits for (K245, k220-k245-1): the user whose
/// own ring sealed it (version 4), from the file's first bytes - for the
/// log-in's screen to say so. None for an image that is not a user's (a
/// passphrase's, the system ring's) and for bytes that are no image.
/// What the header says is not checked here (no key is at hand): it is
/// only told, and only the ring it names can open the image.
pub fn waits_for(first: &[u8]) -> Option<u32> {
    // The source alone, from the header's first HEADER_USED bytes: never
    // salt2, further in its page (keyd-lock-1), which a reader of the
    // first bytes does not have (stack-night-2).
    match Header::peek_source(first)? {
        Source::User(user) => Some(user),
        _ => None,
    }
}

/// Where a resume that can never succeed puts the image (review of
/// k220-k245-1): out of /var/hibernate - where it would hold every other
/// user's hibernation off ("holds ann's session") and keep the log-in
/// saying it is resumed at their log-in - but kept, for its owner.
pub const FAILED: &str = "var/hibernate.failed";

/// Why a resume did not happen, as far as what to do with the image
/// goes: tried again at the next boot, or put aside for good (FAILED).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotResumed {
    /// Nothing to resume: no image, or bytes that are none.
    NoImage,
    /// Not this run's to open: a passphrase's image at boot - left alone.
    NotOurs,
    /// Could go away: keyd not answering, the user not logged in yet, no
    /// memory now, a read that failed, the other CPUs not stopping.
    ForNow,
    /// Never will: the key is not the image's or its header was changed,
    /// its length is not its header's, a page fails its seal, its kernel
    /// words fail their check, it was made with other CPUs, or the
    /// kernel refused it (another kernel, other memory).
    ForGood,
}

impl NotResumed {
    /// Whether the image must leave /var/hibernate (to FAILED).
    pub fn set_aside(self) -> bool {
        self == NotResumed::ForGood
    }
}

/// Record `index` (frame `frame`, the page in `page`, encrypted in
/// place) into `out`.
/// Where an image is written (hibernate-key-1): its file, as the file
/// service offers it - each call one commit, on the disk before it
/// returns (TaajFS's copy-on-write), but a call cut short by a power
/// cut may leave any part of its bytes written.
pub trait Out {
    /// The file's contents replaced by `data`.
    fn replace(&mut self, data: &[u8]) -> bool;
    /// `data` written from `at` on.
    fn write_at(&mut self, at: u64, data: &[u8]) -> bool;
}

/// An image being written, in the one order that leaves either the whole
/// new image or none at all, wherever it is cut - by a power cut, or
/// init killing a run that took too long:
///
/// 1. `begin`: the file replaced by a header of zeros, which `peek`
///    refuses - the old image, if there was one, is gone first, so no
///    later cut can leave its header in front of the new body.
/// 2. `body`: the records, each after the last.
/// 3. `finish`: the real header, last, over the zeros. Until every byte
///    of it is there, its tag (or the resume words' seal, which follow
///    it) does not check; and once it is, the body before it is whole.
///
/// A file cut short is refused as well (its length is not the header's),
/// and each record has its own seal.
pub struct Writing {
    at: u64,
}

impl Writing {
    pub fn begin(out: &mut impl Out) -> Option<Writing> {
        out.replace(&[0; HEADER]).then_some(Writing { at: HEADER as u64 })
    }

    pub fn body(&mut self, out: &mut impl Out, records: &[u8]) -> bool {
        let written = out.write_at(self.at, records);
        self.at += records.len() as u64;
        written
    }

    pub fn finish(self, out: &mut impl Out, header: &[u8; HEADER]) -> bool {
        out.write_at(0, header)
    }
}

pub fn seal_record(header: &Header, index: u64, frame: u64, page: &[u8], sealer: &impl Sealer, out: &mut [u8; RECORD]) {
    out[..8].copy_from_slice(&frame.to_le_bytes());
    out[8..8 + PAGE].copy_from_slice(page);
    let tag = sealer.seal(&nonce(index), &aad(&header.salt, index, frame, header.count), &mut out[8..8 + PAGE]);
    out[8 + PAGE..].copy_from_slice(&tag);
}

/// Why a record fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    /// Its seal does not open: changed, moved, or another image's.
    Seal,
    /// Its frame is not past the one before (the snapshot's are in
    /// order) or not in the machine.
    Frame,
}

/// Record `index` opened: its frame, its page decrypted in `record`.
pub fn open_record(index: u64, header: &Header, record: &mut [u8; RECORD], sealer: &impl Sealer, last_frame: Option<u64>) -> Result<u64, Bad> {
    let frame = u64::from_le_bytes(record[..8].try_into().unwrap());
    let tag: [u8; TAG] = record[8 + PAGE..].try_into().unwrap();
    if !sealer.open(&nonce(index), &aad(&header.salt, index, frame, header.count), &mut record[8..8 + PAGE], &tag) {
        return Err(Bad::Seal);
    }
    if frame >= header.frames || last_frame.is_some_and(|last| frame <= last) {
        return Err(Bad::Frame);
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    /// A stand-in cipher: XOR with a keystream of the key and nonce, and
    /// a tag that is a keyed sum over everything. Not secure - the
    /// program's is ChaCha20-Poly1305 - but it fails as a real one does.
    struct Toy(u8);

    impl Toy {
        fn tag(&self, nonce: &[u8; 12], aad: &[u8], data: &[u8]) -> [u8; TAG] {
            let mut t = [self.0; TAG];
            for (i, b) in nonce.iter().chain(aad).chain(data).enumerate() {
                t[i % TAG] = t[i % TAG].wrapping_mul(31).wrapping_add(*b ^ self.0);
            }
            t
        }
        fn stream(&self, nonce: &[u8; 12], data: &mut [u8]) {
            for (i, b) in data.iter_mut().enumerate() {
                *b ^= self.0 ^ nonce[i % 12] ^ (i as u8);
            }
        }
    }

    impl Sealer for Toy {
        fn seal(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; TAG] {
            self.stream(nonce, data);
            self.tag(nonce, aad, data)
        }
        fn open(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; TAG]) -> bool {
            if self.tag(nonce, aad, data) != *tag {
                return false;
            }
            self.stream(nonce, data);
            true
        }
    }

    fn image(key: u8, frames: &[u64]) -> (Header, Vec<u8>) {
        image_salted(key, [7; 16], frames)
    }

    fn image_salted(key: u8, salt: [u8; 16], frames: &[u64]) -> (Header, Vec<u8>) {
        let header = Header { salt, memory_kib: 8192, passes: 1, count: frames.len() as u64, frames: 1 << 16, source: Source::Passphrase, salt2: [6; 16], lock: None };
        let mut file = header.encode(&Toy(key)).to_vec();
        for (i, &f) in frames.iter().enumerate() {
            let page = [f as u8; PAGE];
            let mut r = [0u8; RECORD];
            seal_record(&header, i as u64, f, &page, &Toy(key), &mut r);
            assert_ne!(&r[8..8 + PAGE], &page[..], "encrypted");
            file.extend_from_slice(&r);
        }
        (header, file)
    }

    fn check(file: &[u8], key: u8) -> Result<u64, &'static str> {
        let header = Header::peek(file).ok_or("no header")?;
        if !header.verify(file, &Toy(key)) {
            return Err("header");
        }
        if file.len() as u64 != header.file_bytes() {
            return Err("length");
        }
        let mut last = None;
        for i in 0..header.count {
            let at = HEADER + i as usize * RECORD;
            let mut r: [u8; RECORD] = file[at..at + RECORD].try_into().unwrap();
            let frame = open_record(i, &header, &mut r, &Toy(key), last).map_err(|_| "record")?;
            if r[8..8 + PAGE].iter().any(|&b| b != frame as u8) {
                return Err("contents");
            }
            last = Some(frame);
        }
        Ok(header.count)
    }

    /// A file written by `Writing`, every call kept as it came.
    #[derive(Default)]
    struct Calls(Vec<(Option<u64>, Vec<u8>)>);

    impl Out for Calls {
        fn replace(&mut self, data: &[u8]) -> bool {
            self.0.push((None, data.to_vec()));
            true
        }
        fn write_at(&mut self, at: u64, data: &[u8]) -> bool {
            self.0.push((Some(at), data.to_vec()));
            true
        }
    }

    /// `file` after `calls`, the last of them cut after `bytes` of its
    /// data - as a power cut might leave it.
    fn after(mut file: Vec<u8>, calls: &[(Option<u64>, Vec<u8>)], bytes: usize) -> Vec<u8> {
        for (n, (at, data)) in calls.iter().enumerate() {
            let data = if n + 1 == calls.len() { &data[..bytes] } else { &data[..] };
            let at = match at {
                None => {
                    file.clear();
                    0
                }
                Some(at) => *at as usize,
            };
            if file.len() < at + data.len() {
                file.resize(at + data.len(), 0);
            }
            file[at..at + data.len()].copy_from_slice(data);
        }
        file
    }

    #[test]
    fn an_image_cut_anywhere_while_written_is_no_image_never_a_torn_one() {
        // On the disk before: an older image, with the same key.
        let (_, old) = image(9, &[256, 300]);
        assert_eq!(check(&old, 9), Ok(2));
        // The new one, written as hibernate writes it.
        let (header, new) = image(9, &[256, 257, 300, 4000]);
        let resume = [5u64; RESUME_WORDS];
        let first: [u8; HEADER] = header.encode_resume(&Toy(9), &resume);
        let mut calls = Calls::default();
        let mut writing = Writing::begin(&mut calls).unwrap();
        for records in new[HEADER..].chunks(2 * RECORD) {
            assert!(writing.body(&mut calls, records));
        }
        assert!(writing.finish(&mut calls, &first));
        assert_eq!(calls.0.last().unwrap().0, Some(0), "the header is written last");
        let whole = after(old.clone(), &calls.0, first.len());
        assert_eq!(check(&whole, 9), Ok(4));
        assert_eq!(Header::peek(&whole).unwrap().resume(&whole, &Toy(9)), Some(resume));
        // Cut in every call, at its start, after one byte, halfway, one
        // byte short - and in the header's call, at every byte: never
        // the old image, never a part of the new one taken as whole.
        for n in 1..=calls.0.len() {
            let length = calls.0[n - 1].1.len();
            let cuts: Vec<usize> = if n == calls.0.len() { (0..length).collect() } else { [0, 1, length / 2, length - 1].into() };
            for bytes in cuts {
                let file = after(old.clone(), &calls.0[..n], bytes);
                // Taken only if it is the whole new image: past the
                // header's last used byte, the rest of its page is the
                // zeros `begin` put there already.
                let taken = check(&file, 9).is_ok() && Header::peek(&file).unwrap().resume(&file, &Toy(9)).is_some();
                assert!(!taken || file == whole, "cut in call {n} of {} after {bytes} bytes: taken as an image", calls.0.len());
                assert!(!taken || n == calls.0.len(), "an image before its header was written");
            }
        }
    }

    #[test]
    fn an_image_is_read_back_whole() {
        let (header, file) = image(9, &[256, 257, 300, 4000]);
        assert_eq!(file.len() as u64, header.file_bytes());
        assert_eq!(Header::peek(&file), Some(header));
        assert_eq!(check(&file, 9), Ok(4));
        assert_eq!(check(&image(9, &[]).1, 9), Ok(0));
    }

    #[test]
    fn a_wrong_key_a_change_a_move_or_a_cut_is_found() {
        let (_, file) = image(9, &[256, 257, 300, 4000]);
        assert_eq!(check(&file, 10), Err("header"), "another passphrase");
        let mut changed = file.clone();
        changed[HEADER + RECORD + 100] ^= 1;
        assert_eq!(check(&changed, 9), Err("record"));
        let mut header_changed = file.clone();
        header_changed[40] ^= 1; // the count
        assert_eq!(check(&header_changed, 9), Err("header"));
        // Two records swapped: each in the other's place.
        let mut swapped = file.clone();
        let (a, b) = (HEADER, HEADER + RECORD);
        let first = swapped[a..a + RECORD].to_vec();
        swapped.copy_within(b..b + RECORD, a);
        swapped[b..b + RECORD].copy_from_slice(&first);
        assert_eq!(check(&swapped, 9), Err("record"));
        assert_eq!(check(&file[..file.len() - RECORD], 9), Err("length"), "cut short");
        // A record from another image, at the same place, sealed with
        // the same key (the toy's key does not come from the salt, as
        // the real one does - so only the salt in the record's
        // associated data tells them apart).
        let (_, other) = image_salted(9, [8; 16], &[256, 258, 300, 4000]);
        let mut mixed = file.clone();
        mixed[HEADER + RECORD..HEADER + 2 * RECORD].copy_from_slice(&other[HEADER + RECORD..HEADER + 2 * RECORD]);
        assert_eq!(check(&mixed, 9), Err("record"));
        assert_eq!(Header::peek(b"not an image at all, not at all, no, not one bit, nor a header"), None);
    }

    #[test]
    fn a_users_image_names_them_and_opens_only_with_their_ring() {
        // k245-user-1: version 4, user 1001's ring.
        let header = Header { salt: [4; 16], memory_kib: 0, passes: 0, count: 1, frames: 1 << 16, source: Source::User(1001), salt2: [6; 16], lock: None };
        let words = [1, 2, 3, 4, 5, 6, 7, 8];
        let bytes = header.encode_resume(&Toy(7), &words);
        assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), VERSION_USER);
        assert_eq!((bytes[52], bytes[53]), (3, LABEL_VERSION));
        assert_eq!(u32::from_le_bytes(bytes[54..58].try_into().unwrap()), 1001);
        let read = Header::peek(&bytes).unwrap();
        assert_eq!(read, header);
        assert!(read.verify(&bytes, &Toy(7)) && read.resume(&bytes, &Toy(7)) == Some(words));
        // Only that user's ring: not another user's, not the system's,
        // not a passphrase.
        assert!(read.opens_with(Source::User(1001)));
        for other in [Source::User(1002), Source::User(0), Source::Keyring, Source::Passphrase] {
            assert!(!read.opens_with(other), "{other:?}");
        }
        assert!(Source::User(1001).from_keyring() && Source::Keyring.from_keyring() && !Source::Passphrase.from_keyring());
        // The number changed to another user's: read as theirs, but the
        // tag (made over user 1001's number) fails with any key.
        let mut theirs = bytes;
        theirs[54] ^= 3;
        let as_other = Header::peek(&theirs).unwrap();
        assert_eq!(as_other.source, Source::User(1001 ^ 3));
        assert!(!as_other.verify(&theirs, &Toy(7)) && as_other.resume(&theirs, &Toy(7)).is_none());
        // Made to say "the system ring" (version 3, byte 2): its tag fails.
        let mut system = bytes;
        system[8] = VERSION_KEYRING as u8;
        system[52] = 2;
        let as_system = Header::peek(&system).unwrap();
        assert_eq!(as_system.source, Source::Keyring);
        assert!(!as_system.verify(&system, &Toy(7)));
        // Version 4 with another source byte, or another label version:
        // not an image.
        let mut odd = bytes;
        odd[52] = 2;
        assert_eq!(Header::peek(&odd), None);
        let mut odd = bytes;
        odd[53] = LABEL_VERSION + 1;
        assert_eq!(Header::peek(&odd), None);
        // The same image's records: sealed and opened as any other.
        let mut record = [0u8; RECORD];
        seal_record(&header, 0, 77, &[0x5a; PAGE], &Toy(7), &mut record);
        assert_eq!(open_record(0, &read, &mut record, &Toy(7), None), Ok(77));
    }

    #[test]
    fn a_keyring_image_says_so_and_is_never_opened_with_a_passphrase() {
        let header = Header { salt: [3; 16], memory_kib: 0, passes: 0, count: 1, frames: 1 << 16, source: Source::Keyring, salt2: [6; 16], lock: None };
        let words = [9, 8, 7, 6, 5, 4, 3, 2];
        let bytes = header.encode_resume(&Toy(5), &words);
        assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), VERSION_KEYRING);
        assert_eq!((bytes[52], bytes[53]), (2, LABEL_VERSION));
        let read = Header::peek(&bytes).unwrap();
        assert_eq!(read, header);
        assert!(read.verify(&bytes, &Toy(5)) && read.resume(&bytes, &Toy(5)) == Some(words));
        assert!(read.opens_with(Source::Keyring) && !read.opens_with(Source::Passphrase), "no downgrade");
        assert_ne!(Source::Passphrase.byte(), Source::Keyring.byte());
        // The source byte changed to "passphrase": not read as version 3,
        // and as a whole changed header (version 2 too), its tag fails.
        let mut down = bytes;
        down[52] = 1;
        assert_eq!(Header::peek(&down), None);
        down[8] = VERSION as u8;
        let as_v2 = Header::peek(&down).unwrap();
        assert_eq!(as_v2.source, Source::Passphrase);
        assert!(!as_v2.verify(&down, &Toy(5)), "the tag covered the source and the label");
        // An unknown label version is not an image this reads.
        let mut later = bytes;
        later[53] = 2;
        assert_eq!(Header::peek(&later), None);
        // The label is covered: the same body sealed without it differs.
        let passphrase = Header { source: Source::Passphrase, ..header };
        assert_ne!(passphrase.encode(&Toy(5))[HEADER_USED..HEADER_USED + TAG], bytes[HEADER_USED..HEADER_USED + TAG]);
        assert!(passphrase.opens_with(Source::Passphrase) && !passphrase.opens_with(Source::Keyring));
    }

    #[test]
    fn the_resume_words_are_sealed_in_the_header() {
        let (header, _) = image(7, &[300, 301]);
        let words = [1, 2, 3, u64::MAX, 5, 6, 2, 8];
        let bytes = header.encode_resume(&Toy(7), &words);
        assert_eq!(header.resume(&bytes, &Toy(7)), Some(words));
        assert_eq!(header.resume(&bytes, &Toy(8)), None, "another key");
        // Not in the clear on the disk.
        assert!(!bytes.windows(8).any(|w| w == u64::MAX.to_le_bytes()));
        let mut changed = bytes;
        changed[RESUME_AT + 3] ^= 1;
        assert_eq!(header.resume(&changed, &Toy(7)), None, "a word changed");
        // The header's own tag still checks: the words do not touch it.
        assert!(header.verify(&bytes, &Toy(7)));
        assert_ne!(RESUME_NONCE, nonce(u64::MAX));
    }

    /// keyd-lock-1's third review (MaK's salt2, mail 609): each image
    /// has its own salt2 in its header, covered by the tag and the resume
    /// words' seal; the version says so (5, 6, 7), and an image of the
    /// versions before (2, 3, 4) is not read - only said to be one.
    #[test]
    fn an_image_carries_its_own_salt2_and_older_images_are_refused() {
        for (source, version) in [(Source::Passphrase, VERSION), (Source::Keyring, VERSION_KEYRING), (Source::User(1001), VERSION_USER)] {
            let header = Header { salt: [3; 16], memory_kib: 0, passes: 0, count: 1, frames: 1 << 16, source, salt2: [0x5c; 16], lock: None };
            let words = [1, 2, 3, 4, 5, 6, 7, 8];
            let bytes = header.encode_resume(&Toy(5), &words);
            assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), version);
            assert!(version >= 5, "{source:?}: the salt2 versions are new ones");
            assert_eq!(&bytes[SALT2_AT..SALT2_AT + 16], &[0x5c; 16]);
            let read = Header::peek(&bytes).unwrap();
            assert_eq!(read.salt2, [0x5c; 16]);
            assert!(read.verify(&bytes, &Toy(5)) && read.resume(&bytes, &Toy(5)) == Some(words));
            assert_eq!(&read.image_info()[..], alloc_info(version).as_slice());
            assert_eq!(old_version(&bytes), None, "a current image is not an old one");
            // salt2 changed: its tag and the resume words fail.
            let mut changed = bytes;
            changed[SALT2_AT] ^= 1;
            let as_changed = Header::peek(&changed).unwrap();
            assert!(!as_changed.verify(&changed, &Toy(5)) && as_changed.resume(&changed, &Toy(5)).is_none());
            // Made to say an older version: not read, said to be old.
            let mut old = bytes;
            old[8..12].copy_from_slice(&(version - 3).to_le_bytes());
            assert_eq!(Header::peek(&old), None);
            assert_eq!(old_version(&old), Some(version - 3));
        }
        assert_eq!(old_version(&[0; HEADER]), None, "zeros (an image being written) are no old image");
        assert_eq!(old_version(b"TAAJHIBR"), None, "too short");
    }

    fn alloc_info(version: u32) -> Vec<u8> {
        let mut info = b"taaj hibernate image v".to_vec();
        info.push(b'0' + version as u8);
        info
    }

    /// k180-hib-1: a user's image made while their screen was locked
    /// (version 8) carries what its K was sealed with, after salt2, and
    /// it is covered as the rest: changed anywhere, cut off, or the
    /// version made 7 (or a 7 made 8), and the tag fails or it is no
    /// image. Only a user's image carries it.
    #[test]
    fn a_locked_users_image_carries_its_sealed_k_covered_by_the_tag() {
        let lock: [u8; LOCK] = core::array::from_fn(|i| (i * 7 + 1) as u8);
        let header = Header { salt: [4; 16], memory_kib: 0, passes: 0, count: 1, frames: 1 << 16, source: Source::User(1001), salt2: [6; 16], lock: Some(lock) };
        let words = [1, 2, 3, 4, 5, 6, 7, 8];
        let bytes = header.encode_resume(&Toy(7), &words);
        assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), VERSION_USER_LOCK);
        assert_eq!((bytes[52], bytes[53]), (3, LABEL_VERSION));
        assert_eq!(&bytes[LOCK_AT..LOCK_AT + LOCK], &lock[..]);
        assert!(LOCK_AT + LOCK <= HEADER && LOCK_AT >= SALT2_AT + 16, "in the header's page, after salt2");
        let read = Header::peek(&bytes).unwrap();
        assert_eq!(read, header);
        assert!(read.verify(&bytes, &Toy(7)) && read.resume(&bytes, &Toy(7)) == Some(words));
        assert_eq!(&read.image_info()[..], alloc_info(VERSION_USER_LOCK).as_slice());
        assert_eq!(waits_for(&bytes), Some(1001), "the log-in still says whose");
        assert!(read.opens_with(Source::User(1001)) && !read.opens_with(Source::User(1002)));
        // Any byte of it changed: read with the change, refused by the tag
        // and the resume words' seal.
        for at in 0..LOCK {
            let mut changed = bytes;
            changed[LOCK_AT + at] ^= 0x10;
            let as_changed = Header::peek(&changed).unwrap();
            assert_ne!(as_changed.lock, Some(lock));
            assert!(!as_changed.verify(&changed, &Toy(7)) && as_changed.resume(&changed, &Toy(7)).is_none(), "byte {at}");
        }
        // Cut before its end: no image.
        assert_eq!(Header::peek(&bytes[..LOCK_AT + LOCK - 1]), None);
        assert!(Header::peek(&bytes[..LOCK_AT + LOCK]).is_some());
        // Made to say version 7: read without it, and the tag fails.
        let mut seven = bytes;
        seven[8..12].copy_from_slice(&VERSION_USER.to_le_bytes());
        let as_seven = Header::peek(&seven).unwrap();
        assert_eq!(as_seven.lock, None);
        assert!(!as_seven.verify(&seven, &Toy(7)));
        // A version 7 image made to say 8: the zeros after salt2 read as
        // its sealed K, and the tag fails.
        let plain = Header { lock: None, ..header };
        let mut eight = plain.encode(&Toy(7));
        assert_eq!(u32::from_le_bytes(eight[8..12].try_into().unwrap()), VERSION_USER);
        assert!(eight[LOCK_AT..LOCK_AT + LOCK].iter().all(|&b| b == 0), "nothing written there for 7");
        eight[8..12].copy_from_slice(&VERSION_USER_LOCK.to_le_bytes());
        let as_eight = Header::peek(&eight).unwrap();
        assert_eq!(as_eight.lock, Some([0; LOCK]));
        assert!(!as_eight.verify(&eight, &Toy(7)));
        // Version 8 with another source byte: no image.
        let mut odd = bytes;
        odd[52] = 2;
        assert_eq!(Header::peek(&odd), None);
        // A lock on a passphrase's or the system ring's header: not theirs
        // to carry - the version, the bytes and the tag are as without it.
        for source in [Source::Passphrase, Source::Keyring] {
            let with = Header { source, ..header };
            let without = Header { source, lock: None, ..header };
            assert_eq!(with.encode_resume(&Toy(7), &words), without.encode_resume(&Toy(7), &words), "{source:?}");
            assert_eq!(with.image_info(), without.image_info());
        }
        // Its records: sealed and opened as any other.
        let mut record = [0u8; RECORD];
        seal_record(&header, 0, 77, &[0x5a; PAGE], &Toy(7), &mut record);
        assert_eq!(open_record(0, &read, &mut record, &Toy(7), None), Ok(77));
    }

    #[test]
    fn the_log_in_is_told_whose_image_waits() {
        let header = Header { salt: [3; 16], memory_kib: 0, passes: 0, count: 1, frames: 1000, source: Source::User(1000), salt2: [4; 16], lock: None };
        let bytes = header.encode(&Toy(2));
        assert_eq!(waits_for(&bytes), Some(1000));
        assert_eq!(waits_for(&bytes[..HEADER_USED]), Some(1000), "the header's first bytes are enough");
        assert_eq!(waits_for(&bytes[..HEADER_USED - 1]), None, "cut short");
        assert_eq!(waits_for(&Header { source: Source::User(1001), ..header }.encode(&Toy(2))), Some(1001));
        assert_eq!(waits_for(&Header { source: Source::Keyring, ..header }.encode(&Toy(2))), None, "the system ring's");
        assert_eq!(waits_for(&Header { source: Source::Passphrase, ..header }.encode(&Toy(2))), None, "a passphrase's");
        let mut other = bytes;
        other[0] ^= 1;
        assert_eq!(waits_for(&other), None, "not an image");
        assert_eq!(waits_for(&[]), None);
    }

    /// review of k220-k245-1, bug 5: only a resume that can never work
    /// takes the image out of /var/hibernate, where `waits_for` would
    /// otherwise keep naming its user to every other one.
    #[test]
    fn only_a_resume_that_never_can_puts_the_image_aside() {
        assert!(NotResumed::ForGood.set_aside());
        for kept in [NotResumed::NoImage, NotResumed::NotOurs, NotResumed::ForNow] {
            assert!(!kept.set_aside(), "{kept:?}");
        }
        assert_ne!(FAILED, "var/hibernate");
        assert!(FAILED.starts_with("var/hibernate."), "beside the image, on the same volume: a rename");
    }

    #[test]
    fn frames_must_be_in_order_and_in_the_machine() {
        let header = Header { salt: [0; 16], memory_kib: 8, passes: 1, count: 2, frames: 1000, source: Source::Passphrase, salt2: [6; 16], lock: None };
        let mut r = [0u8; RECORD];
        seal_record(&header, 1, 500, &[0; PAGE], &Toy(1), &mut r);
        assert_eq!(open_record(1, &header, &mut r.clone(), &Toy(1), Some(500)), Err(Bad::Frame));
        assert_eq!(open_record(1, &header, &mut r.clone(), &Toy(1), Some(499)), Ok(500));
        seal_record(&header, 1, 1000, &[0; PAGE], &Toy(1), &mut r);
        assert_eq!(open_record(1, &header, &mut r, &Toy(1), None), Err(Bad::Frame));
    }
}
