//! softwared: the Software window's changes (K236, appstore-1;
//! docs/design/software-window.md), served on "software.admin"
//! (idl/software.idl) - an administrator's name alone
//! (`taaj::session::ADMIN_ONLY`): no user's session, no SSH session and
//! no package's program is given it.
//!
//! The window holds no right to change the packages: it asks here, and
//! this checks every request itself. Each is a change `pkg` can make,
//! made with `pkg`'s own code (common/pkgops.rs) under the packages'
//! lock - one change at a time, with `pkg` too - and bound to what the
//! window showed:
//!
//! - the kept index, by its SHA-256 (`index`): refreshed since, refused;
//! - every package fetched, at its version (`names`): the service works
//!   out what it would fetch (`repo::with_needs`, from the list in use
//!   now) and refuses unless it is exactly that - so no need someone
//!   removed meanwhile is fetched with permissions the page never
//!   showed; an Install never updates a package in use;
//! - the versions an Update replaces (`from`), and the set an update
//!   kept (`set`, the SHA-256 of `active.previous`) for Keep and Go back.
//!
//! And every package fetched must be described by the repository's
//! `details` - signed by the index's own key, bound to that index - and
//! hold to it: its checked manifest gives exactly the names described,
//! its files carry exactly the kinds described. Checked on the bytes in
//! their final place in /packages, before anything is put in use. There
//! is no "install anyway": no request for it, no code for it.
//!
//! What it holds: the disk's files, whole (`files`), and the network
//! (`net`) if the machine has it - what `pkg` holds when an
//! administrator runs it. It listens on nothing; it fetches only when
//! asked, from the one kept source (/packages/source).
//!
//! It answers on each request's own channel as it goes (PROGRESS), never
//! waiting on a window that does not read - a PROGRESS that does not fit
//! is dropped - and waits a little for the last answer's room.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use fileserver::protocol::Status;
use pkg::details::{self, Details};
use pkg::repo::{self, Listed};
use pkg::{grants, switch, valid_name, Version};
use protocols::software as proto;
use taaj::files::{FileError, Files};
use taaj::{println, Handle};

#[path = "common/packagefile.rs"]
mod packagefile;

#[path = "common/https.rs"]
mod https;

#[path = "common/pkgdisk.rs"]
mod pkgdisk;
use pkgdisk::at_root;

#[path = "common/pkgops.rs"]
mod pkgops;
use pkgops::{Failure, Patience, Report};

taaj::program!(main);

const OK: u8 = 0;
const PROGRESS: u8 = 1;
const FAILED: u8 = 2;
const UNREACHABLE: u8 = 3;
const REFUSED: u8 = 4;
const BAD: u8 = 5;

/// The most packages a request names.
const NAMES_MAX: usize = 64;
/// How long a change waits for another's lock (pkg's, at the shell):
/// then FAILED. pkgboot waits as long at a start.
const LOCK_PATIENCE: u64 = 600;
/// How long the last answer waits for room on a window's channel.
const LAST_PATIENCE_SECONDS: u64 = 2;
/// The room an answer's text has (the message's, less the numbers).
const TEXT_MAX: usize = 8 * 1024;

/// A request's answers: PROGRESS as it goes, then one last.
struct Answer {
    channel: Option<Handle>,
    /// What was said, for the last answer's text.
    said: String,
}

impl Answer {
    fn send(&self, status: u8, done: u64, total: u64, text: &str) -> bool {
        let Some(channel) = self.channel else { return false };
        let text = cut(text, TEXT_MAX);
        let mut out = alloc::vec![0u8; text.len() + 32];
        let Some(n) = (proto::Answer { status, done, total, text }).encode(&mut out) else { return false };
        taaj::send(channel, &out[..n], &[]).is_ok()
    }

    /// The last answer: waited for a little if the channel is full, then
    /// the channel closed.
    fn last(mut self, status: u8, text: &str) {
        if let Some(channel) = self.channel {
            let deadline = taaj::ticks() + LAST_PATIENCE_SECONDS * abi::TICKS_PER_SECOND;
            while !self.send(status, 0, 0, text) {
                if !matches!(taaj::wait_writable(channel, Some(deadline)), Ok(true)) {
                    break;
                }
            }
            let _ = taaj::close(channel);
            self.channel = None;
        }
    }

    fn failed(self, failure: Failure) {
        let status = match failure {
            Failure::Unreachable(_) => UNREACHABLE,
            Failure::Refused(_) => REFUSED,
            Failure::Failed(_) => FAILED,
        };
        let text = alloc::format!("{failure}");
        println!("[softwared] not done: {text}");
        self.last(status, &text);
    }
}

impl Report for Answer {
    fn say(&mut self, line: &str) {
        println!("[softwared] {line}");
        if self.said.len() + line.len() < TEXT_MAX {
            self.said.push_str(line);
            self.said.push('\n');
        }
        // Said as it goes too: the window's status line.
        let _ = self.send(PROGRESS, 0, 0, line);
    }

    fn warn(&mut self, line: &str) {
        self.say(line);
    }

    fn progress(&mut self, step: &str, done: u64, total: u64) {
        // Dropped if the window is not reading: never waited for.
        let _ = self.send(PROGRESS, done, total, step);
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(channel) = self.channel.take() {
            let _ = taaj::close(channel);
        }
    }
}

/// `text` cut to at most `max` bytes, at a character's start.
fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// "NAME X.Y.Z NAME X.Y.Z ...": the pairs, or None if not that - a name
/// not allowed, a version not X.Y.Z, a name twice, none, or too many.
fn pairs(text: &str) -> Option<Vec<(String, Version)>> {
    let words: Vec<&str> = text.split(' ').collect();
    if words.len() % 2 != 0 || words.is_empty() || words.len() / 2 > NAMES_MAX {
        return None;
    }
    let mut pairs: Vec<(String, Version)> = Vec::new();
    for pair in words.chunks(2) {
        let version = Version::parse(pair[1])?;
        if !valid_name(pair[0]) || pairs.iter().any(|(name, _)| name == pair[0]) {
            return None;
        }
        pairs.push((String::from(pair[0]), version));
    }
    Some(pairs)
}

/// 64 lowercase hex digits: the SHA-256 they write.
fn digest(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// The same packages at the same versions, whatever the order.
fn same(a: &[(String, Version)], b: &[(String, Version)]) -> bool {
    a.len() == b.len() && a.iter().all(|pair| b.contains(pair))
}

/// The kept details, as those of `kept` - or why there are none to hold
/// a package to (then nothing is installed from the window).
/// With `shown`, they must be the ones the window's page was made of
/// (their SHA-256): what the person pressed on is what a package is held
/// to, not words taken since (code review round 1).
fn kept_details(files: &Files, kept: &pkgops::Checked, shown: Option<&str>) -> Result<Details, Failure> {
    let bytes = pkgops::read_at_most(files, &at_root(details::KEPT), details::DETAILS_MAX).map_err(|_| Failure::Refused(String::from("the repository has not described its programs: install them with pkg fetch at the shell")))?;
    if let Some(shown) = shown {
        let shown = digest(shown).ok_or_else(|| Failure::Refused(String::from("not a SHA-256 of the details")))?;
        if crypto::sha2::sha256(&bytes) != shown {
            return Err(Failure::Refused(String::from("The descriptions changed: look again")));
        }
    }
    let trust = packagefile::trusted(files, "/");
    details::of::<crypto::Chosen>(&bytes, &trust.keys, trust.policy, &kept.index, &kept.digest, &kept.signer).map_err(|why| Failure::Refused(alloc::format!("the repository's descriptions: {why}: Refresh")))
}

/// What a fetched package must be to be put in use: described, at its
/// version, and holding to the description - the names its checked
/// manifest gives (`grants::given`, the starters' rule) and the kinds
/// its files carry (`details::carries`).
fn holds_to(details: &Details, package: &pkg::stream::Index) -> Result<(), String> {
    let header = &package.header;
    let described = details.find(&header.name).filter(|d| d.version == header.version).ok_or_else(|| alloc::format!("{} {}: the repository has not described it", header.name, header.version))?;
    let (uses, refused) = match servicefile::manifest(&package.manifest) {
        Ok(uses) => grants::given(&uses),
        Err(_) => (Vec::new(), true),
    };
    if refused || uses != described.uses {
        return Err(alloc::format!("{} {}: it asks for other than the repository says it does - not installed", header.name, header.version));
    }
    let carries = details::carries(package.files.iter().map(|file| file.path.as_str()));
    if carries != described.carries {
        return Err(alloc::format!("{} {}: its files are other than the repository says they are - not installed", header.name, header.version));
    }
    Ok(())
}

/// The kept index, checked again, if it is the one the window showed.
fn the_index_shown(files: &Files, shown: &str) -> Result<pkgops::Checked, Failure> {
    let shown = digest(shown).ok_or_else(|| Failure::Refused(String::from("not an index's SHA-256")))?;
    let kept = pkgops::kept(files)?;
    if kept.digest != shown {
        return Err(Failure::Refused(String::from("The list of programs changed: look again")));
    }
    Ok(kept)
}

/// What fetching `names`' packages would bring, worked out here: it must
/// be exactly `names` (every package the window listed, at its version).
fn exactly(kept: &pkgops::Checked, list: &pkg::active::Active, names: &[(String, Version)]) -> Result<Vec<Listed>, Failure> {
    let only: Vec<String> = names.iter().map(|(name, _)| name.clone()).collect();
    let wanted = repo::with_needs(&kept.index, list, &only).map_err(Failure::Failed)?;
    let worked_out: Vec<(String, Version)> = wanted.iter().map(|l| (l.name.clone(), l.version)).collect();
    if !same(&worked_out, names) {
        return Err(Failure::Refused(String::from("What would be installed changed since it was shown: look again")));
    }
    Ok(wanted)
}

fn refresh(files: &Files, answer: &mut Answer) -> Result<(), Failure> {
    // The source read under the lock (design review round 6): read
    // before it, a `pkg update NEW` in between would be undone by `take`
    // writing the old one back.
    let _lock = pkgops::lock(files, Patience::Seconds(LOCK_PATIENCE), answer)?;
    let source = pkgops::source(files, None).map_err(|_| Failure::Failed(String::from("no repository is set: pkg update SOURCE at the shell sets one")))?;
    let taken = pkgops::take(files, &source, answer)?;
    let path = at_root(details::KEPT);
    let refused = match pkgops::get_whole(files, &source, details::FILE, details::DETAILS_MAX) {
        Ok(bytes) => {
            let trust = packagefile::trusted(files, "/");
            match details::of::<crypto::Chosen>(&bytes, &trust.keys, trust.policy, &taken.index, &taken.digest, &taken.signer) {
                Ok(read) => {
                    pkgops::put_whole(files, &path, &bytes)?;
                    answer.say(&alloc::format!("{} programs described", read.packages.len()));
                    return Ok(());
                }
                Err(why) => alloc::format!("the repository's descriptions were refused: {why}"),
            }
        }
        Err(failure) => alloc::format!("the repository's descriptions could not be had: {failure}"),
    };
    // The kept details let go only if they are not this index's: a
    // passing failure leaves good ones.
    if kept_details(files, &taken, None).is_err() {
        match files.remove(&path) {
            Ok(()) | Err(FileError::Refused(Status::NotFound)) => {}
            Err(error) => answer.warn(&alloc::format!("{path}: {}", error.describe())),
        }
    }
    answer.say(&refused);
    Ok(())
}

fn install(files: &Files, index: &str, described: &str, names: &[(String, Version)], answer: &mut Answer) -> Result<(), Failure> {
    let _lock = pkgops::lock(files, Patience::Seconds(LOCK_PATIENCE), answer)?;
    let kept = the_index_shown(files, index)?;
    let list = pkgops::read_list(files)?;
    if let Some((name, _)) = names.iter().find(|(name, _)| list.version(name).is_some()) {
        return Err(Failure::Refused(alloc::format!("{name} is in use already: an install does not update it")));
    }
    // The set worked out from the system's packages only, as `pkg fetch`
    // does (publishers-1: a publisher's package never meets a system
    // package's need), so that what is checked here is what is fetched
    // (mak-hand-1, from its review). The window works its set out from
    // every package in use (pkg::catalog knows nothing of publishers):
    // where a publisher's package holds a need's name the two differ,
    // and the install is refused as changed ("look again") - never
    // fetched unshown. Telling the window which are publishers' is left
    // to a branch of its own.
    let system = pkgops::system_only(&list, &pkgops::published_in_use(files, &list));
    let wanted = exactly(&kept, &system, names)?;
    let details = kept_details(files, &kept, Some(described))?;
    let source = pkgops::source(files, None)?;
    pkgops::fetch_and_add(files, &source, &wanted, false, Some(&|package| holds_to(&details, package)), answer)
}

fn remove(files: &Files, names: &[(String, Version)], answer: &mut Answer) -> Result<(), Failure> {
    let _lock = pkgops::lock(files, Patience::Seconds(LOCK_PATIENCE), answer)?;
    let list = pkgops::read_list(files)?;
    if let Some((name, version)) = names.iter().find(|(name, version)| list.version(name) != Some(*version)) {
        return Err(Failure::Refused(alloc::format!("{name} {version} is not in use: look again")));
    }
    let only: Vec<String> = names.iter().map(|(name, _)| name.clone()).collect();
    pkgops::remove(files, &only, answer)
}

fn update(files: &Files, index: &str, described: &str, from: &[(String, Version)], names: &[(String, Version)], answer: &mut Answer) -> Result<(), Failure> {
    let _lock = pkgops::lock(files, Patience::Seconds(LOCK_PATIENCE), answer)?;
    let kept = the_index_shown(files, index)?;
    let list = pkgops::read_list(files)?;
    // What it replaces is what the window showed in use; each named in
    // use is in `from`, and newer.
    if let Some((name, version)) = from.iter().find(|(name, version)| list.version(name) != Some(*version)) {
        return Err(Failure::Refused(alloc::format!("{name} {version} is no longer the version in use: look again")));
    }
    for (name, version) in names {
        if let Some(have) = list.version(name) {
            match from.iter().find(|(there, _)| there == name) {
                Some(_) if *version > have => {}
                _ => return Err(Failure::Refused(alloc::format!("{name} {version}: not an update of the {have} shown in use: look again"))),
            }
        }
    }
    if from.iter().any(|(name, _)| !names.iter().any(|(there, _)| there == name)) {
        return Err(Failure::Refused(String::from("an update names a version it replaces, but not the new one")));
    }
    // From the system's packages only, as pkgops::apply_update works out
    // what it fetches (publishers-1's `system_only`): else a need a
    // publisher's package held passed here and apply_update fetched the
    // system's package of that name unshown (mak-hand-1's review). As at
    // install, the window's set may then differ, and it is refused.
    let system = pkgops::system_only(&list, &pkgops::published_in_use(files, &list));
    exactly(&kept, &system, names)?;
    let details = kept_details(files, &kept, Some(described))?;
    let source = pkgops::source(files, None)?;
    let only: Vec<String> = names.iter().map(|(name, _)| name.clone()).collect();
    pkgops::apply_update(files, &source, &kept, &only, Some(&|package| holds_to(&details, package)), answer)
}

/// The set an update kept, if it is the one the window showed.
fn the_set_shown(files: &Files, shown: &str) -> Result<(), Failure> {
    let shown = digest(shown).ok_or_else(|| Failure::Refused(String::from("not a set's SHA-256")))?;
    let kept = pkgops::read_at_most(files, &at_root(switch::PREVIOUS), 1024 * 1024).map_err(|_| Failure::Refused(String::from("no update is kept: look again")))?;
    if crypto::sha2::sha256(&kept) != shown {
        return Err(Failure::Refused(String::from("The update kept changed since it was shown: look again")));
    }
    Ok(())
}

fn confirm(files: &Files, set: &str, answer: &mut Answer) -> Result<(), Failure> {
    let _lock = pkgops::lock(files, Patience::Seconds(LOCK_PATIENCE), answer)?;
    the_set_shown(files, set)?;
    pkgops::confirm(files, answer)
}

fn rollback(files: &Files, set: &str, answer: &mut Answer) -> Result<(), Failure> {
    let _lock = pkgops::lock(files, Patience::Seconds(LOCK_PATIENCE), answer)?;
    the_set_shown(files, set)?;
    pkgops::rollback(files, answer)
}

/// One request: decoded, done, answered.
fn serve(files: &Files, message: &[u8], channel: Option<Handle>) {
    let mut answer = Answer { channel, said: String::new() };
    let Some(request) = proto::Request::decode(message) else {
        return answer.last(BAD, "not a request of this protocol");
    };
    let bad = |answer: Answer| answer.last(BAD, "a name, version or SHA-256 not well formed");
    // A request that waited in the queue (softwared busy with another, or
    // stopped) while its window gave up - its wait for a word has an end,
    // catalog::QUIET_SECONDS - is not carried out: nobody would be told
    // of it. The first word says it started; its channel closed, it is
    // dropped. (Once started, a change is finished whatever the window
    // does: each is whole or not at all.)
    if !matches!(request, proto::Request::Version(_)) && answer.channel.is_some() && !answer.send(PROGRESS, 0, 0, "started") {
        println!("[softwared] the window gave up waiting: its request dropped, nothing done");
        return;
    }
    let kind = match &request {
        proto::Request::Version(_) => "Version",
        proto::Request::Refresh(_) => "Refresh",
        proto::Request::Install(_) => "Install",
        proto::Request::Remove(_) => "Remove",
        proto::Request::Update(_) => "Update",
        proto::Request::Confirm(_) => "Confirm",
        proto::Request::Rollback(_) => "Rollback",
    };
    println!("[softwared] started: {kind}");
    let done = match request {
        proto::Request::Version(_) => {
            if let Some(channel) = answer.channel.take() {
                let mut out = [0u8; 3];
                out[1..].copy_from_slice(&proto::VERSION.to_le_bytes());
                let _ = taaj::send(channel, &out, &[]);
                let _ = taaj::close(channel);
            }
            return;
        }
        proto::Request::Refresh(_) => refresh(files, &mut answer),
        proto::Request::Install(request) => match pairs(request.names) {
            Some(names) => install(files, request.index, request.details, &names, &mut answer),
            None => return bad(answer),
        },
        proto::Request::Remove(request) => match pairs(request.names) {
            Some(names) => remove(files, &names, &mut answer),
            None => return bad(answer),
        },
        proto::Request::Update(request) => match (pairs(request.from), pairs(request.names)) {
            (Some(from), Some(names)) => update(files, request.index, request.details, &from, &names, &mut answer),
            _ => return bad(answer),
        },
        proto::Request::Confirm(request) => confirm(files, request.set, &mut answer),
        proto::Request::Rollback(request) => rollback(files, request.set, &mut answer),
    };
    match done {
        Ok(()) => {
            let said = core::mem::take(&mut answer.said);
            answer.last(OK, said.trim_end());
        }
        Err(failure) => answer.failed(failure),
    }
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[softwared] started without its request channel");
        return 1;
    };
    // A service's names come by position, after its request channel
    // (`grant names send`, the second grant): not flagged, as a
    // program's are, so neither taaj::file_service nor Net::find sees
    // them (the first boot's "started without the disk's files").
    let Some(names) = taaj::startup_handle(1) else {
        println!("[softwared] started without its names");
        return 1;
    };
    let Some(files) = taaj::services::Services::new(names).lookup("files").ok().map(Files::new) else {
        println!("[softwared] started without the disk's files");
        return 1;
    };
    https::set_names(names);
    // Nothing looked at, nor the lock taken, as it starts: pkgboot may be
    // putting a start's set back at this moment, and a lock held here
    // made it wait a second while the shell ran (update64-test's sixth
    // boot). An update's record left by a change cut off is let go by
    // the next update (pkgops::apply_update's tidy), as pkg's is.
    println!("[softwared] ready: software.admin");
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        match taaj::receive(requests, &mut message, &mut handles) {
            Ok((n, given)) => {
                for &extra in handles.iter().take(given).skip(1) {
                    let _ = taaj::close(extra);
                }
                // Every request carries its answer's channel (the IDL):
                // one without is dropped, not served - a change no one
                // hears the end of is made by no one (code review round 1).
                if given == 0 {
                    println!("[softwared] a request with no channel for its answer: dropped");
                    continue;
                }
                serve(&files, &message[..n], Some(handles[0]));
            }
            Err(taaj::Error::PeerClosed) => return 0,
            Err(_) => taaj::sleep(abi::TICKS_PER_SECOND / 10),
        }
    }
}
