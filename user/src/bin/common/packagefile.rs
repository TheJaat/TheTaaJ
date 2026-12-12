//! A package file checked where it lies (J99): shared by the packages
//! service, which shows the packages in use, and `pkg`, which adds
//! them - so that both take the same packages as good.

use alloc::string::String;
use alloc::vec::Vec;

use crypto::Audited;
use fileserver::protocol::{Kind, Status, READ_MAX};
use pkg::active;
use pkg::signature::{Policy, PublicKey, BLOCK, BLOCK_MAX};
use pkg::stream::{Check, Index};
use taaj::files::{File, FileError, Files};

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
    check.finish::<Audited>(block, &trust.keys, trust.policy).map_err(|error| alloc::format!("{error}"))
}

/// The keys trusted - each file in `packages/trusted` whose name ends
/// ".pub" and that is a public key of either kind - and the policy in
/// `packages/policy`. `root` is "" or "/": how `files` names the disk's
/// root.
pub fn trusted(files: &Files, root: &str) -> Trust {
    let directory = alloc::format!("{root}{}", active::TRUSTED);
    let mut names = Vec::new();
    let _ = files.list(&directory, |name, kind, size| {
        let length = usize::try_from(size).unwrap_or(0);
        if kind == Kind::File && [pkg::signature::PUBLIC, pkg::signature::PUBLIC_HYBRID].contains(&length) && name.ends_with(".pub") {
            names.push(String::from(name));
        }
    });
    let mut keys = Vec::new();
    for name in names {
        let mut key = Vec::new();
        if files.read(&alloc::format!("{directory}/{name}"), |bytes| key.extend_from_slice(bytes)).is_ok() {
            if let Some(key) = PublicKey::from_bytes(&key) {
                keys.push(key);
            }
        }
    }
    let mut text = Vec::new();
    // No file: the default. A file that cannot be read: as one not
    // understood - only hybrid - not loosened by a failure.
    let policy = match files.read(&alloc::format!("{root}{}", active::POLICY), |bytes| text.extend_from_slice(bytes)) {
        Ok(_) => active::policy(Some(&text)),
        Err(FileError::Refused(Status::NotFound)) => active::policy(None),
        Err(_) => Policy::RequireHybrid,
    };
    Trust { keys, policy }
}
