//! What the file service leaves in its hold (K146) for each paged object
//! it made (J29 part 2, k88-restart-1), so that the service started
//! again can give the object a new pager: beside the object's pager
//! handle, the version of the file held for it (`Store::held_version`),
//! where the object is in the file, its size, and the file's path. Kept
//! here, apart from the service, to be tested on the host.

use alloc::string::String;
use alloc::vec::Vec;

/// A paged object's record in the hold ("pager.ID").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptPager {
    /// `Store::held_version`'s bytes: at most 255.
    pub version: Vec<u8>,
    /// Where in the file the object starts.
    pub offset: u64,
    /// How many of its bytes are the file's (the rest zeros).
    pub file_bytes: u64,
    /// The object's size, whole pages.
    pub size: u64,
    pub path: String,
}

impl KeptPager {
    /// The version's length (a byte) and bytes, three u64s
    /// (little-endian), then the path. None if the version is longer
    /// than a byte can say.
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        let length = u8::try_from(self.version.len()).ok()?;
        let mut out = alloc::vec![length];
        out.extend_from_slice(&self.version);
        for word in [self.offset, self.file_bytes, self.size] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(self.path.as_bytes());
        Some(out)
    }

    /// From `to_bytes`'s bytes; None if they are not a record.
    pub fn from_bytes(bytes: &[u8]) -> Option<KeptPager> {
        let (&length, rest) = bytes.split_first()?;
        let (version, rest) = rest.split_at_checked(usize::from(length))?;
        let (words, path) = rest.split_at_checked(24)?;
        let word = |at: usize| u64::from_le_bytes(words[at..at + 8].try_into().unwrap_or([0; 8]));
        let path = core::str::from_utf8(path).ok()?;
        if path.is_empty() {
            return None;
        }
        Some(KeptPager { version: version.to_vec(), offset: word(0), file_bytes: word(8), size: word(16), path: String::from(path) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> KeptPager {
        KeptPager { version: (1..=16).collect(), offset: 4096, file_bytes: 6 << 20, size: (6 << 20) + 8192, path: String::from("bin/rustc") }
    }

    #[test]
    fn a_record_comes_back_as_it_was_kept() {
        let kept = record();
        let bytes = kept.to_bytes().unwrap();
        assert_eq!(bytes.len(), 1 + 16 + 24 + "bin/rustc".len());
        assert_eq!(KeptPager::from_bytes(&bytes), Some(kept.clone()));
        let empty = KeptPager { version: Vec::new(), ..kept.clone() };
        assert_eq!(KeptPager::from_bytes(&empty.to_bytes().unwrap()), Some(empty));
        let long = KeptPager { version: alloc::vec![7; 255], ..kept.clone() };
        assert_eq!(KeptPager::from_bytes(&long.to_bytes().unwrap()), Some(long));
        assert_eq!(KeptPager { version: alloc::vec![7; 256], ..kept }.to_bytes(), None, "longer than a byte says");
    }

    #[test]
    fn what_is_not_a_record_is_none() {
        let bytes = record().to_bytes().unwrap();
        assert_eq!(KeptPager::from_bytes(&[]), None);
        assert_eq!(KeptPager::from_bytes(&bytes[..1 + 16 + 24]), None, "no path");
        assert_eq!(KeptPager::from_bytes(&bytes[..1 + 16 + 23]), None, "a word short");
        assert_eq!(KeptPager::from_bytes(&bytes[..10]), None, "the version cut");
        let mut bad = bytes.clone();
        *bad.last_mut().unwrap() = 0xff;
        assert_eq!(KeptPager::from_bytes(&bad), None, "a path not UTF-8");
        let mut longer = bytes;
        longer[0] = 17;
        let read = KeptPager::from_bytes(&longer).unwrap();
        assert_ne!(read, record(), "a length that says one more takes a byte of the words");
    }
}
