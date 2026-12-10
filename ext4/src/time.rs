//! An inode's times: 32 bits of seconds, and - in an inode big enough -
//! 32 more bits, two of them extending the seconds past 2038 and thirty
//! the nanoseconds.

/// A time: seconds since 1970 (before it, negative) and nanoseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time {
    pub seconds: i64,
    pub nanoseconds: u32,
}

impl Time {
    /// From the inode's seconds field and, if it has one, its extra field.
    pub(crate) fn from_inode(seconds: u32, extra: Option<u32>) -> Time {
        let base = i64::from(seconds as i32);
        match extra {
            None => Time { seconds: base, nanoseconds: 0 },
            Some(extra) => Time {
                // The two epoch bits add 2^32 seconds each.
                seconds: base + (i64::from(extra & 3) << 32),
                nanoseconds: (extra >> 2).min(999_999_999),
            },
        }
    }

    /// Nanoseconds since 1970; 0 for a time before it.
    pub fn as_nanoseconds(&self) -> u64 {
        if self.seconds < 0 {
            return 0;
        }
        (self.seconds as u64).saturating_mul(1_000_000_000).saturating_add(u64::from(self.nanoseconds))
    }
}
