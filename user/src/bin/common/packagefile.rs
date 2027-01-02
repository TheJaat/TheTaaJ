//! A package file checked where it lies (J99): shared by the packages
//! service, which shows the packages in use, and `pkg`, which adds
//! them - so that both take the same packages as good.

use alloc::string::String;
use alloc::vec::Vec;

use crypto::Chosen;
use fileserver::protocol::READ_MAX;
use pkg::signature::{Policy, PublicKey, BLOCK, BLOCK_MAX};
use pkg::stream::{Check, Index};
use taaj::files::{File, Files};

/// Exactly `out.len()` bytes of `file` from `offset`.
pub fn read_exactly(file: &File, offset: u64, out: &mut [u8]) -> Result<(), String> {
    let mut done = 0;
    while done < out.len() {
        let n = file.read_at(offset + done as u64, &mut out[done..]).map_err(|error| String::from(error.describe()))?;
        if n == 0 {
            return Err(String::from("shorter than it was a moment ago"));
        }
        done += n;
    }
    Ok(())
}

/// What packages are checked against: the keys trusted, and which
/// signatures are taken (pkgsig-pq-1).
pub struct Trust {
    pub keys: Vec<PublicKey>,
    pub policy: Policy,
}

/// The package in `file`, `size` bytes, checked against `trust`: its
/// last bytes first, which say how long its signature block is; then
/// all of it read once, a piece at a time, never all held (pkg::stream).
pub fn check(file: &File, size: u64, trust: &Trust) -> Result<Index, String> {
    let mut tail = [0u8; BLOCK];
    if size >= BLOCK as u64 {
        read_exactly(file, size - BLOCK as u64, &mut tail)?;
    }
    let mut check = Check::new(size, &tail).map_err(|error| alloc::format!("{error}"))?;
    let mut piece = alloc::vec![0u8; READ_MAX];
    while check.seen() < check.signed() {
        let want = usize::try_from(check.signed() - check.seen()).map_or(READ_MAX, |left| left.min(READ_MAX));
        let n = file.read_at(check.seen(), &mut piece[..want]).map_err(|error| String::from(error.describe()))?;
        if n == 0 {
            return Err(String::from("shorter than it was a moment ago"));
        }
        check.update(&piece[..n]);
    }
    let mut block = [0u8; BLOCK_MAX];
    let block = &mut block[..(size - check.signed()) as usize];
    read_exactly(file, check.signed(), block)?;
    check.finish::<Chosen>(block, &trust.keys, trust.policy).map_err(|error| alloc::format!("{error}"))
}

/// The keys trusted - each file in `packages/trusted` whose name ends
/// ".pub" and that is a public key of either kind - and the policy in
/// `packages/policy`. `root` is "" or "/": how `files` names the disk's
/// root. The same keys signed programs are checked against (K106,
/// taaj::signed::trusted).
pub fn trusted(files: &Files, root: &str) -> Trust {
    let (keys, policy) = taaj::signed::trusted(files, root);
    Trust { keys, policy }
}

/// What signed a package checked by [`check_either`].
#[allow(dead_code)] // pkg's and softwared's (through pkgops); the Software window's own program reads packages only (mak-hand-1)
pub enum Signer {
    /// A key the system trusts (`trusted`): a system package.
    System,
    /// A publisher's key (publishers-1): that publisher's name, and when
    /// its key stops being taken (seconds since 1970), if it does.
    #[allow(dead_code)] // pkg needs only the name; the packages service the end too
    Publisher(String, Option<u64>),
}

/// The package in `file` checked against the system's keys first, then,
/// if they did not sign it, against the publishers' taken now - never
/// the two together (a publisher's hybrid key sharing the system's
/// Ed25519 half must not turn the system's Ed25519 signatures into
/// refusals), and a publisher's only with hybrid signatures. A package
/// no key signed: why, as the system's check says it.
#[allow(dead_code)] // as Signer
pub fn check_either(file: &File, size: u64, system: &Trust, publishers: &taaj::signed::Publishers) -> Result<(Index, Signer), String> {
    let why = match check(file, size, system) {
        Ok(index) => return Ok((index, Signer::System)),
        Err(why) => why,
    };
    if publishers.taken.is_empty() {
        return Err(why);
    }
    let theirs = Trust { keys: publishers.keys(), policy: Policy::RequireHybrid };
    let index = check(file, size, &theirs).map_err(|_| why)?;
    let publisher = publishers.by_key(&index.signer).ok_or_else(|| String::from("signed by a publisher no longer trusted"))?;
    let signer = Signer::Publisher(publisher.name.clone(), publisher.deadline());
    Ok((index, signer))
}

/// The bytes of apps/NAME.entry in a checked package, if it has the
/// file: at most one byte more than an entry may be, so a longer one is
/// refused as too long.
#[allow(dead_code)] // as Signer
pub fn entry_bytes(file: &File, index: &Index) -> Result<Option<Vec<u8>>, String> {
    let path = alloc::format!("apps/{}.entry", index.header.name);
    let Some(entry) = index.files.iter().find(|entry| entry.path == path) else { return Ok(None) };
    let length = usize::try_from(entry.size).unwrap_or(usize::MAX).min(pkg::publishers::ENTRY_MAX + 1);
    let mut bytes = alloc::vec![0u8; length];
    read_exactly(file, entry.offset, &mut bytes)?;
    Ok(Some(bytes))
}

/// The names a package's menu entries show (every `apps/*.entry` in
/// it, read as pkg::publishers::entry_shown reads them), lower-cased:
/// a system package's, which no publisher's entry may take
/// (publishers-1's second review). An entry that cannot be read shows
/// nothing.
#[allow(dead_code)] // the packages service's, not pkg's
pub fn entries_shown(file: &File, index: &Index) -> Vec<String> {
    let mut shown = Vec::new();
    for entry in index.files.iter().filter(|entry| entry.kind == pkg::Kind::File && entry.path.starts_with("apps/") && entry.path.ends_with(".entry")) {
        let mut bytes = alloc::vec![0u8; usize::try_from(entry.size).unwrap_or(usize::MAX).min(pkg::publishers::ENTRY_MAX)];
        if read_exactly(file, entry.offset, &mut bytes).is_ok() {
            shown.extend(pkg::publishers::entry_shown(&bytes).map(|name| name.to_lowercase()));
        }
    }
    shown
}
