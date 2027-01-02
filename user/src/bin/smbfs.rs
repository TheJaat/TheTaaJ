//! smbfs - SMB shares as files (smb-1, K302; docs/design/smb.md): a
//! file service whose root, /mnt/smb in the namespace of every program
//! given it (`taaj::MOUNTS`), holds a directory per mount, each holding
//! its share: /mnt/smb/NAME/SHARE/... Shares are mounted on "smb.admin"
//! (idl/smb.idl, the `smb` command), each over a TCP connection of its
//! own through the network service, by the `smb` crate: SMB 3.1.1 alone,
//! NTLMv2, every message encrypted (or, with `sign-only` and a server
//! that cannot encrypt, signed).
//!
//! Its startup handles:
//!
//!   0  the channel requests arrive on (smb.in)
//!   1  the channel read-only requests arrive on (smb.look.in)
//!   2  the channel to the registry, for "net"
//!   3  smb.admin's requests (smb.admin.in)
//!
//! What it holds: those, and the network service - nothing of the disk,
//! no keyring. A share's password is held only while its session is
//! being set up, on the mount's thread, then wiped.
//!
//! A mount runs on a thread of its own (the connection, NEGOTIATE, two
//! SESSION_SETUPs, TREE_CONNECT: up to about 40 s), the loop serving
//! files meanwhile; its end comes back on a channel of the loop's own
//! (`Admin`'s last). File requests run on the loop, each with one budget
//! of 8 s with the server for all its exchanges (`REQUEST_MS`, set at its
//! first Store call, cleared by `Extra::request`) - under the 10 s a
//! client waits - and a mount whose server answered three times in
//! a row only after 4 s is taken down ("too slow"). A mount that is down
//! answers every request at once with DiskError (EIO) until it is
//! unmounted.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use fileserver::protocol::{FileMeta, Kind, Status};
use fileserver::{StatAll, Store};
use protocols::smb::{Answer, Mount, Mounts, Unmount};
use smb::client::{cipher_name, signing_name, Link, Options, Session, CIPHERS};
use smb::wire::{self, access, status as nt, FileId, Info};
use taaj::net::{Family, Ip, Net, TcpStream};
use taaj::services::Services;
use taaj::sync::Mutex;
use taaj::{println, Handle};

#[path = "common/serve.rs"]
mod serve;

taaj::program!(main);

/// Statuses (idl/smb.idl).
const OK: u8 = 0;
const NOT_FOUND: u8 = 1;
const WRONG_PASSWORD: u8 = 2;
const FAILED: u8 = 3;
const UNSUPPORTED: u8 = 4;
const REFUSED: u8 = 5;
const BUSY: u8 = 6;

/// The most mounts at once.
const MOUNTS_MAX: usize = 16;
/// Handles kept open per mount, and how long one may sit idle.
const HANDLES_MAX: usize = 16;
const HANDLE_IDLE_TICKS: u64 = 500;
/// How long a read-ahead buffer and a listing are believed.
const READ_AHEAD_TICKS: u64 = 100;
const LISTING_TICKS: u64 = 200;
/// How long one request may take in all, every exchange inside it
/// together (`Session::limit`): under the 10 s a client waits
/// (ANSWER_WAIT), and the loop serves everyone else.
const REQUEST_MS: u64 = 8000;
/// How often the timer thread wakes the loop, so handles idle too long
/// are closed even when nothing more is asked (in ticks).
const TIMER_TICKS: u64 = 200;
/// The paths whose stamp this service moved on itself, per mount.
const TOUCHED_MAX: usize = 64;
/// Handles whose CLOSE waits for the timer (`Share::unclosed`).
const UNCLOSED_MAX: usize = 64;
/// FILETIME's 1970.
const EPOCH_1970: u64 = 116_444_736_000_000_000;

/// The connection, as the session runs over it: deadlines in ms.
struct TcpLink {
    /// None once closed (`Link::close`: the session went down).
    stream: Option<TcpStream>,
}

fn ticks_of(ms: u64) -> u64 {
    ms.div_ceil(1000 / abi::TICKS_PER_SECOND)
}

impl Link for TcpLink {
    fn send(&mut self, data: &[u8], deadline: u64) -> smb::Result<()> {
        // Never a write that waits without end: what the service takes
        // now, then a wait for room until the deadline.
        let stream = self.stream.as_mut().ok_or(smb::Error::Closed)?;
        let mut rest = data;
        while !rest.is_empty() {
            let went = stream.try_write(rest).map_err(|_| smb::Error::Closed)?;
            rest = &rest[went..];
            if rest.is_empty() {
                break;
            }
            if went == 0 {
                let entry = [[stream.channel(), stream.write_wait()]];
                match taaj::object_wait_for(&entry, Some(ticks_of(deadline))) {
                    Ok(Some(_)) => {}
                    Ok(None) => return Err(smb::Error::TimedOut),
                    Err(_) => return Err(smb::Error::Closed),
                }
            }
        }
        Ok(())
    }

    fn receive(&mut self, out: &mut [u8], deadline: u64) -> smb::Result<usize> {
        let stream = self.stream.as_mut().ok_or(smb::Error::Closed)?;
        match stream.read_until(out, ticks_of(deadline)) {
            Ok(Some(n)) => Ok(n),
            Ok(None) => Err(smb::Error::TimedOut),
            Err(_) => Err(smb::Error::Closed),
        }
    }

    fn close(&mut self) {
        // Dropped: the channel closed, the network service ends the
        // connection.
        self.stream = None;
    }

    fn now(&mut self) -> u64 {
        taaj::ticks() * (1000 / abi::TICKS_PER_SECOND)
    }

    fn random(&mut self, out: &mut [u8]) {
        // No randomness is no session: a salt or challenge of zeros
        // would repeat.
        if taaj::random(out).is_err() {
            panic!("smbfs: no randomness from the kernel");
        }
    }

    fn filetime(&mut self) -> u64 {
        match taaj::realtime_ns() {
            0 => 0,
            ns => ns / 100 + EPOCH_1970,
        }
    }
}

/// A file or directory held open.
struct Held {
    path: String,
    id: FileId,
    writable: bool,
    /// Its size as last known (the open's, then our writes').
    size: u64,
    used: u64,
}

/// One mounted share.
struct Share {
    name: String,
    server: String,
    port: u16,
    share: String,
    user: String,
    session: Session<TcpLink>,
    held: Vec<Held>,
    /// (path, offset, bytes, when).
    ahead: Option<(String, u64, Vec<u8>, u64)>,
    /// (directory, entries sorted, when).
    listing: Option<(String, Vec<wire::Entry>, u64)>,
    /// Whether its going down was logged.
    said_down: bool,
    /// Listing names left out, as last logged.
    said_skipped: u64,
    /// (path, FILETIME) of this service's own changes: a stamp is never
    /// below it. A server may hold back LastWriteTime while a handle is
    /// open (Windows does), and smbfs keeps handles open - a client that
    /// caches by stamp would read stale bytes.
    touched: Vec<(String, u64)>,
    /// Handles whose CLOSE was refused because the request's time ran
    /// out before it began (the session up): closed at the timer's next
    /// tick (`close_owed`), not left open on the server - some hold DELETE.
    unclosed: Vec<FileId>,
}

fn status_of(error: &smb::Error) -> Status {
    match error {
        smb::Error::Status(code) => match *code {
            nt::NO_SUCH_FILE | nt::OBJECT_NAME_NOT_FOUND | nt::OBJECT_PATH_NOT_FOUND | nt::BAD_NETWORK_NAME => Status::NotFound,
            nt::OBJECT_NAME_COLLISION => Status::Exists,
            nt::OBJECT_NAME_INVALID => Status::BadName,
            nt::ACCESS_DENIED => Status::NotPermitted,
            nt::SHARING_VIOLATION | nt::DELETE_PENDING => Status::Busy,
            nt::FILE_IS_A_DIRECTORY => Status::IsDirectory,
            nt::NOT_A_DIRECTORY => Status::NotDirectory,
            nt::DIRECTORY_NOT_EMPTY => Status::NotEmpty,
            nt::DISK_FULL => Status::Full,
            nt::MEDIA_WRITE_PROTECTED => Status::ReadOnly,
            nt::NOT_SUPPORTED => Status::NotSupported,
            // A symbolic link, junction or DFS referral: never followed.
            nt::STOPPED_ON_SYMLINK | nt::PATH_NOT_COVERED => Status::NotSupported,
            _ => Status::DiskError,
        },
        smb::Error::BadName => Status::BadName,
        smb::Error::TooBig => Status::TooBig,
        _ => Status::DiskError,
    }
}

fn kind_of(info: &Info) -> Kind {
    if info.is_directory() { Kind::Directory } else { Kind::File }
}

fn ns_of(filetime: u64) -> u64 {
    filetime.saturating_sub(EPOCH_1970).saturating_mul(100)
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// Whether two paths in a share name the same file: SMB servers fold
/// case (ASCII's at least), so the handle cache and `let_go` do too.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn under(path: &str, top: &str) -> bool {
    top.is_empty() || same(path, top) || (path.len() > top.len() && path.is_char_boundary(top.len()) && same(&path[..top.len()], top) && path.as_bytes()[top.len()] == b'/')
}

impl Share {
    /// A handle closed, or kept to close later if this request's time
    /// ran out first (`unclosed`). Any other failure: the session is down
    /// (its handles gone with it) or the server said no (nothing to do).
    fn close(&mut self, id: FileId) {
        if let Err(smb::Error::TimedOut) = self.session.close(&id) {
            if self.session.down().is_none() {
                if self.unclosed.len() < UNCLOSED_MAX {
                    self.unclosed.push(id);
                } else {
                    println!("[smbfs] {}: over {UNCLOSED_MAX} handles wait to be closed; one is left open on the server until `smb unmount {}`", self.name, self.name);
                }
            }
        }
    }

    /// This service changed `path`: its stamp from now on at least now.
    fn touched(&mut self, path: &str) {
        let now = TcpLink::filetime_now();
        if let Some(entry) = self.touched.iter_mut().find(|(p, _)| same(p, path)) {
            entry.1 = entry.1.max(now);
            return;
        }
        if self.touched.len() >= TOUCHED_MAX {
            self.touched.remove(0);
        }
        self.touched.push((path.to_string(), now));
    }

    /// The stamp: the server's, or this service's own change if that is
    /// later - only while it is (the server caught up: the entry goes)
    /// and while this service still holds the file open (closed, the
    /// server's LastWriteTime is the truth, and a clock of ours ahead of
    /// the server's must not hide other clients' changes).
    fn stamp_of(&mut self, path: &str, info: &Info) -> u64 {
        let server = info.last_write.max(info.change);
        let held = self.held.iter().any(|held| same(&held.path, path));
        match self.touched.iter().position(|(p, _)| same(p, path)) {
            Some(n) if held && self.touched[n].1 > server => self.touched[n].1,
            Some(n) => {
                self.touched.remove(n);
                server
            }
            None => server,
        }
    }

    fn check(&self) -> Result<(), Status> {
        match self.session.down() {
            Some(_) => Err(Status::DiskError),
            None => Ok(()),
        }
    }

    /// Handles idle too long closed: at each request, and at each wake of
    /// the timer thread (`Admin`'s third channel), so a handle is not
    /// kept open on the server when nothing more is asked.
    fn expire(&mut self) {
        let now = taaj::ticks();
        let mut n = 0;
        while n < self.held.len() {
            if now.saturating_sub(self.held[n].used) > HANDLE_IDLE_TICKS {
                let held = self.held.swap_remove(n);
                self.close(held.id);
            } else {
                n += 1;
            }
        }
        if self.ahead.as_ref().is_some_and(|(_, _, _, at)| now.saturating_sub(*at) > READ_AHEAD_TICKS) {
            self.ahead = None;
        }
        if self.listing.as_ref().is_some_and(|(_, _, at)| now.saturating_sub(*at) > LISTING_TICKS) {
            self.listing = None;
        }
    }

    /// What requests before could not close (`unclosed`): at the timer's
    /// ticks only, so a client's request never pays for them.
    fn close_owed(&mut self) {
        while let Some(id) = self.unclosed.pop() {
            if let Err(smb::Error::TimedOut) = self.session.close(&id) {
                if self.session.down().is_none() {
                    self.unclosed.push(id);
                }
                break;
            }
        }
    }

    /// Every handle at or under `path` closed, and what is cached of it
    /// forgotten: before it is removed, renamed or cut.
    fn let_go(&mut self, path: &str) {
        let mut n = 0;
        while n < self.held.len() {
            if under(&self.held[n].path, path) {
                let held = self.held.swap_remove(n);
                self.close(held.id);
            } else {
                n += 1;
            }
        }
        if self.ahead.as_ref().is_some_and(|(p, ..)| under(p, path)) {
            self.ahead = None;
        }
        self.listing = None;
    }

    /// A handle on the file `path`, to write if `write` (the file made
    /// then if it is not there).
    fn handle(&mut self, path: &str, write: bool) -> Result<usize, smb::Error> {
        let now = taaj::ticks();
        if let Some(n) = self.held.iter().position(|held| same(&held.path, path) && (held.writable || !write)) {
            self.held[n].used = now;
            return Ok(n);
        }
        if let Some(n) = self.held.iter().position(|held| same(&held.path, path)) {
            let held = self.held.swap_remove(n);
            self.close(held.id);
        }
        if self.held.len() >= HANDLES_MAX {
            let oldest = (0..self.held.len()).min_by_key(|&n| self.held[n].used).unwrap_or(0);
            let held = self.held.swap_remove(oldest);
            self.close(held.id);
        }
        let (want, disposition) = if write {
            (access::READ_DATA | access::WRITE_DATA | access::APPEND_DATA | access::READ_ATTRIBUTES | access::WRITE_ATTRIBUTES, wire::FILE_OPEN_IF)
        } else {
            (access::READ_DATA | access::READ_ATTRIBUTES, wire::FILE_OPEN)
        };
        let (id, info) = self.session.open(path, want, disposition, wire::FILE_NON_DIRECTORY_FILE)?;
        self.held.push(Held { path: path.to_string(), id, writable: write, size: info.end_of_file, used: now });
        Ok(self.held.len() - 1)
    }

    fn info(&mut self, path: &str) -> Result<Info, smb::Error> {
        if path.is_empty() {
            let (id, info) = self.session.open("", access::READ_ATTRIBUTES, wire::FILE_OPEN, wire::FILE_DIRECTORY_FILE)?;
            self.close(id);
            return Ok(info);
        }
        if let Some((dir, entries, _)) = &self.listing {
            if dir == parent_of(path) {
                let leaf = path.rsplit('/').next().unwrap_or(path);
                if let Ok(n) = entries.binary_search_by(|entry| entry.name.as_str().cmp(leaf)) {
                    return Ok(entries[n].info);
                }
            }
        }
        let (id, info) = self.session.open(path, access::READ_ATTRIBUTES, wire::FILE_OPEN, 0)?;
        self.close(id);
        Ok(info)
    }

    fn listing(&mut self, directory: &str) -> Result<&[wire::Entry], smb::Error> {
        let fresh = self.listing.as_ref().is_some_and(|(dir, _, _)| dir == directory);
        if !fresh {
            let (id, _) = self.session.open(directory, access::LIST_DIRECTORY | access::READ_ATTRIBUTES, wire::FILE_OPEN, wire::FILE_DIRECTORY_FILE)?;
            let listed = self.session.list(&id);
            self.close(id);
            let mut entries = listed?;
            // In name order, each name once (Store::list's contract;
            // SMB's listings are in the server's order).
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            entries.dedup_by(|a, b| a.name == b.name);
            self.listing = Some((directory.to_string(), entries, taaj::ticks()));
        }
        Ok(self.listing.as_ref().map(|(_, entries, _)| entries.as_slice()).unwrap_or(&[]))
    }

    fn read(&mut self, path: &str, mut offset: u64, out: &mut [u8]) -> Result<usize, smb::Error> {
        let mut done = 0;
        while done < out.len() {
            if let Some((p, at, bytes, _)) = &self.ahead {
                if same(p, path) && offset >= *at && offset < *at + bytes.len() as u64 {
                    let from = (offset - at) as usize;
                    let n = (bytes.len() - from).min(out.len() - done);
                    out[done..done + n].copy_from_slice(&bytes[from..from + n]);
                    done += n;
                    offset += n as u64;
                    continue;
                }
            }
            let n = self.handle(path, false)?;
            let id = self.held[n].id;
            // A whole read's worth (the session caps it at the server's
            // MaxRead): what is not asked for now is kept for the next.
            let want = smb::client::IO_MAX;
            let bytes = self.session.read(&id, offset, want)?;
            if bytes.is_empty() {
                break;
            }
            self.ahead = Some((path.to_string(), offset, bytes, taaj::ticks()));
        }
        Ok(done)
    }

    fn write(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<u64, smb::Error> {
        let n = self.handle(path, true)?;
        let id = self.held[n].id;
        let mut at = if offset == fileserver::protocol::APPEND { self.held[n].size } else { offset };
        if self.ahead.as_ref().is_some_and(|(p, ..)| same(p, path)) {
            self.ahead = None;
        }
        self.listing = None;
        let start = at;
        let mut rest = data;
        let mut result = Ok(());
        while !rest.is_empty() {
            let piece = &rest[..rest.len().min(self.session.max_write as usize)];
            match self.session.write(&id, at, piece) {
                // Nothing taken, and no error said: full, as far as the
                // caller can tell - never a short write reported whole.
                Ok(0) => result = Err(smb::Error::Status(nt::DISK_FULL)),
                Ok(went) => {
                    at += went as u64;
                    rest = &rest[went..];
                    continue;
                }
                Err(error) => result = Err(error),
            }
            break;
        }
        // What did land counts, even when the rest failed: the size and
        // the stamp move for it (the error is still the answer).
        if at > start {
            self.touched(path);
            if let Some(held) = self.held.get_mut(n).filter(|held| held.id == id) {
                held.size = held.size.max(at);
            }
        }
        result?;
        Ok(self.held[n].size)
    }
}

/// The root: a directory per mount, each holding its share.
struct Shares {
    shares: Vec<Share>,
    /// When the piece of work being served must be done with the
    /// servers (ms, `now_ms`): one end for every mount it touches, so k
    /// silent servers hold the loop 8 s, not k times 8 s. Set at its
    /// first call to a share, cleared by `Extra::request`.
    piece_end: Option<u64>,
}

/// The clock the sessions keep time by (`TcpLink::now`).
fn now_ms() -> u64 {
    taaj::ticks() * (1000 / abi::TICKS_PER_SECOND)
}

/// Where a path is: the root, a mount's directory, or in a share.
enum Place<'a> {
    Root,
    Mount(usize),
    In(usize, &'a str),
}

impl Shares {
    /// Share `n`'s session limited to what is left of this piece's time
    /// (`piece_end`).
    fn budget(&mut self, n: usize) {
        if !self.shares[n].session.limited() {
            let now = now_ms();
            let end = *self.piece_end.get_or_insert(now + REQUEST_MS);
            self.shares[n].session.limit(end.saturating_sub(now));
        }
    }

    fn place<'a>(&self, path: &'a str) -> Result<Place<'a>, Status> {
        if path.is_empty() {
            return Ok(Place::Root);
        }
        let (name, rest) = path.split_once('/').unwrap_or((path, ""));
        let n = self.shares.iter().position(|share| share.name == name).ok_or(Status::NotFound)?;
        if rest.is_empty() {
            return Ok(Place::Mount(n));
        }
        let (share, inside) = rest.split_once('/').unwrap_or((rest, ""));
        if !share.eq_ignore_ascii_case(&self.shares[n].share) {
            return Err(Status::NotFound);
        }
        self.shares[n].check()?;
        Ok(Place::In(n, inside))
    }

    /// The share `path` is in, ready (its idle handles closed), and the
    /// path in it. Changes above a share are ReadOnly.
    fn share<'a>(&mut self, path: &'a str) -> Result<(&mut Share, &'a str), Status> {
        match self.place(path)? {
            Place::In(n, inside) => {
                // One budget for the client's whole request, however many
                // Store calls it makes (stat then read, say): set at the
                // first, cleared as the next piece of work begins
                // (`Admin::request`).
                self.budget(n);
                let share = &mut self.shares[n];
                share.expire();
                Ok((share, inside))
            }
            _ => Err(Status::ReadOnly),
        }
    }

    fn stamp_in(&mut self, path: &str, info: &Info) -> u64 {
        match self.place(path) {
            Ok(Place::In(n, inside)) => {
                let inside = inside.to_string();
                self.shares[n].stamp_of(&inside, info)
            }
            _ => info.last_write.max(info.change),
        }
    }

    fn stat_of(&mut self, path: &str) -> Result<(Kind, u64, Info), Status> {
        match self.place(path)? {
            Place::Root | Place::Mount(_) => Ok((Kind::Directory, 0, Info::default())),
            Place::In(..) => {
                let (share, inside) = self.share(path)?;
                let info = share.info(inside).map_err(|e| status_of(&e))?;
                Ok((kind_of(&info), if info.is_directory() { 0 } else { info.end_of_file }, info))
            }
        }
    }
}

impl Store for Shares {
    /// Nothing to commit: each request is answered as soon as it is done,
    /// never held back while the loop serves the others waiting (each up
    /// to 8 s) to share a commit - that would put a client past its 10 s.
    fn holds_changes(&self) -> bool {
        false
    }

    /// No streams (STREAM_OUT, STREAM_IN): they have no answers, so a
    /// write the server failed - or one cut short by a request's time -
    /// would be bytes lost with the writer told nothing, and a read cut
    /// short an end of file. Streams are what libc's posix_spawn gives a
    /// C program as its fd 0-2 on a file (file actions, or such an fd
    /// passed on): refused at the open instead (NotSupported). The
    /// shell's redirects, `cp`, `cat`, editors and libc's
    /// open/read/write use requests, each answered, and work. This also
    /// keeps stream turns - each its own time with the server - off the
    /// loop (code review 7).
    fn streams(&self) -> bool {
        false
    }

    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        match self.place(directory)? {
            Place::Root => {
                let mut names: Vec<&str> = self.shares.iter().map(|share| share.name.as_str()).collect();
                names.sort();
                for name in names.into_iter().skip(from) {
                    if !each(name, Kind::Directory, 0) {
                        break;
                    }
                }
                Ok(())
            }
            Place::Mount(n) => {
                if from == 0 {
                    each(&self.shares[n].share, Kind::Directory, 0);
                }
                Ok(())
            }
            Place::In(..) => {
                let (share, inside) = self.share(directory)?;
                let entries = share.listing(inside).map_err(|e| status_of(&e))?;
                for entry in entries.iter().skip(from) {
                    let size = if entry.info.is_directory() { 0 } else { entry.info.end_of_file };
                    if !each(&entry.name, kind_of(&entry.info), size) {
                        break;
                    }
                }
                Ok(())
            }
        }
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        self.stat_of(path).map(|(kind, size, _)| (kind, size))
    }

    fn stat_all(&mut self, path: &str, _follow: bool) -> Result<StatAll, Status> {
        // One CREATE, not four (the default's stat, stamp, time, meta).
        let (kind, size, info) = self.stat_of(path)?;
        let stamp = self.stamp_in(path, &info);
        Ok(StatAll { kind, size, stamp, time: ns_of(info.last_write), meta: FileMeta::default_for(kind), file: 0 })
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        // Grows as the server's clock does (the design's Store table),
        // and with this service's own changes (`Share::touched`).
        let (_, _, info) = self.stat_of(path)?;
        Ok(self.stamp_in(path, &info))
    }

    fn time(&mut self, path: &str) -> Result<u64, Status> {
        self.stat_of(path).map(|(_, _, info)| ns_of(info.last_write))
    }

    fn touch(&mut self, name: &str) -> Result<(), Status> {
        let (share, inside) = self.share(name)?;
        let now = TcpLink::filetime_now();
        if now == 0 {
            // No clock: 0 would mean "leave the time as it is" to SMB.
            return Err(Status::NotSupported);
        }
        let (id, _) = share.session.open(inside, access::WRITE_ATTRIBUTES, wire::FILE_OPEN, 0).map_err(|e| status_of(&e))?;
        let set = share.session.set_info(&id, wire::FILE_BASIC_INFORMATION, &wire::basic_information_write_time(now));
        share.close(id);
        share.listing = None;
        share.touched(inside);
        set.map_err(|e| status_of(&e))
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        let (share, inside) = self.share(path)?;
        if inside.is_empty() {
            return Err(Status::Exists);
        }
        share.listing = None;
        let (id, _) = share.session.open(inside, access::READ_ATTRIBUTES, wire::FILE_CREATE, wire::FILE_DIRECTORY_FILE).map_err(|e| status_of(&e))?;
        share.close(id);
        Ok(())
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        let (share, inside) = self.share(name).map_err(|status| if status == Status::ReadOnly { Status::IsDirectory } else { status })?;
        share.read(inside, offset, out).map_err(|e| status_of(&e))
    }

    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        let (share, inside) = self.share(name)?;
        if inside.is_empty() {
            return Err(Status::IsDirectory);
        }
        share.write(inside, offset, data).map_err(|e| status_of(&e))
    }

    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        let (share, inside) = self.share(name)?;
        if inside.is_empty() {
            return Err(Status::IsDirectory);
        }
        share.ahead = None;
        share.listing = None;
        let n = share.handle(inside, true).map_err(|e| status_of(&e))?;
        let id = share.held[n].id;
        share.session.truncate(&id, length).map_err(|e| status_of(&e))?;
        share.held[n].size = length;
        share.touched(inside);
        Ok(())
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        let (share, inside) = self.share(name)?;
        if inside.is_empty() {
            return Err(Status::ReadOnly);
        }
        share.let_go(inside);
        let (id, _) = share.session.open(inside, access::DELETE | access::READ_ATTRIBUTES, wire::FILE_OPEN, 0).map_err(|e| status_of(&e))?;
        // The disposition set, not DELETE_ON_CLOSE: a directory not
        // empty is refused here, where CLOSE would not say.
        let set = share.session.set_info(&id, wire::FILE_DISPOSITION_INFORMATION, &[1]);
        share.close(id);
        set.map_err(|e| status_of(&e))
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        let (from_mount, from_in) = match self.place(from)? {
            Place::In(n, inside) => (n, inside),
            _ => return Err(Status::ReadOnly),
        };
        let (to_mount, to_in) = match self.place(to) {
            Ok(Place::In(n, inside)) => (n, inside),
            Ok(_) => return Err(Status::ReadOnly),
            Err(status) => return Err(status),
        };
        if from_mount != to_mount {
            // Another share, or another server: C's EXDEV, so `mv`
            // copies.
            return Err(Status::CrossMount);
        }
        if from_in.is_empty() || to_in.is_empty() {
            return Err(Status::ReadOnly);
        }
        self.budget(from_mount);
        let share = &mut self.shares[from_mount];
        share.expire();
        share.let_go(from_in);
        share.let_go(to_in);
        let (id, _) = share.session.open(from_in, access::DELETE | access::READ_ATTRIBUTES, wire::FILE_OPEN, 0).map_err(|e| status_of(&e))?;
        let renamed = share.session.rename(&id, to_in);
        share.close(id);
        renamed.map_err(|e| status_of(&e))
    }

    fn sync(&mut self) -> Result<(), Status> {
        let mut result = Ok(());
        // One request's time across every share, not 8 s each (a share
        // reached with under EXCHANGE_MIN_MS left is refused, and stays up).
        for n in 0..self.shares.len() {
            if self.shares[n].session.down().is_some() {
                continue;
            }
            self.budget(n);
            let share = &mut self.shares[n];
            let ids: Vec<FileId> = share.held.iter().filter(|held| held.writable).map(|held| held.id).collect();
            for id in ids {
                if let Err(error) = share.session.flush(&id) {
                    result = Err(status_of(&error));
                }
            }
        }
        result
    }
}

impl TcpLink {
    fn filetime_now() -> u64 {
        match taaj::realtime_ns() {
            0 => 0,
            ns => ns / 100 + EPOCH_1970,
        }
    }
}

// ---------------------------------------------------------------------
// smb.admin: mounting on a thread, unmounting, listing.

/// What a mount asked for, the thread's to use.
struct Asked {
    server: String,
    port: u16,
    share: String,
    name: String,
    user: String,
    domain: String,
    sign_only: bool,
    password: Vec<u8>,
}

/// The password wiped however an `Asked` ends - used, or dropped with a
/// thread that could not be started.
impl Drop for Asked {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.password);
    }
}

/// What a mount's thread leaves: the share, or the status and why.
enum Made {
    Running,
    Done(Result<Share, (u8, String)>),
}

struct Admin {
    /// The timer's turn: which mount it visits first.
    turn: usize,
    /// smb.admin's channel, then `done`'s receiving end, then the timer
    /// thread's.
    channels: [Handle; 3],
    done_sending: Handle,
    /// The network service's channel (each mount's thread makes its
    /// own `Net` on it).
    net: Option<Handle>,
    /// The mount under way: its thread, its place, its reply channel,
    /// and the name it will have.
    running: Option<(taaj::thread::JoinHandle, Arc<Mutex<Made>>, Handle, String)>,
}

fn answer(to: Handle, status: u8, text: &str) {
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let mut text = text;
    let room = reply.len() - 8;
    if text.len() > room {
        let mut cut = room;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text = &text[..cut];
    }
    if let Some(n) = (Answer { status, text }).encode(&mut reply) {
        let _ = taaj::send(to, &reply[..n], &[]);
    }
    let _ = taaj::close(to);
}

/// The mount's name for `server` when none is given: IPv6's ':' made
/// '-', then checked as a path part.
fn default_name(server: &str) -> String {
    server.replace(':', "-")
}

/// A mount, on its thread: the server found, the connection made, the
/// session set up. The password wiped whatever happens.
fn mount(net_channel: Handle, asked: Asked) -> Result<Share, (u8, String)> {
    let outcome = (|| {
        let net = Net::new(net_channel);
        let address = match Ip::parse(&asked.server) {
            Some(ip) => ip,
            None => match net.resolve_family(&asked.server, None, Family::Both) {
                Ok(found) if !found.is_empty() => found[0],
                _ => return Err((FAILED, format!("cannot find {}", asked.server))),
            },
        };
        let stream = net.tcp_connect(address, asked.port).map_err(|error| (FAILED, format!("cannot connect to {}:{}: {}", asked.server, asked.port, error.describe())))?;
        let password = core::str::from_utf8(&asked.password).map_err(|_| (REFUSED, "the password is not UTF-8".to_string()))?;
        let options = Options { server: &asked.server, share: &asked.share, user: &asked.user, domain: &asked.domain, password, allow_unencrypted: asked.sign_only, ciphers: &CIPHERS };
        let session = Session::connect(TcpLink { stream: Some(stream) }, &options).map_err(|error| {
            let status = match &error {
                smb::Error::LoggedOff(_) => WRONG_PASSWORD,
                smb::Error::Status(nt::BAD_NETWORK_NAME) => NOT_FOUND,
                smb::Error::Unsupported(_) => UNSUPPORTED,
                _ => FAILED,
            };
            (status, format!("{}:{}: {}", asked.server, asked.port, error.describe()))
        })?;
        Ok(session)
    })();
    let session = outcome?;
    let (name, server, share, user) = (asked.name.clone(), asked.server.clone(), asked.share.clone(), asked.user.clone());
    let port = asked.port;
    // The password wiped now (Asked's Drop), before the share is handed
    // to the loop.
    drop(asked);
    Ok(Share { name, server, port, share, user, session, held: Vec::new(), ahead: None, listing: None, said_down: false, said_skipped: 0, touched: Vec::new(), unclosed: Vec::new() })
}

fn describe(share: &Share) -> String {
    let security = if share.session.encrypted() { format!("encrypted with {}", cipher_name(share.session.cipher)) } else { format!("signed with {} (not encrypted)", signing_name(share.session.signing)) };
    let state = match share.session.down() {
        Some(why) => format!("down: {why}"),
        None => "up".to_string(),
    };
    format!("{}  //{}:{}/{}  as {}  SMB 3.1.1, {}  {}", share.name, share.server, share.port, share.share, share.user, security, state)
}

impl Admin {
    fn start(&mut self, shares: &mut Shares, request: Mount, reply: Handle) {
        if self.running.is_some() {
            return answer(reply, BUSY, "a mount is being made: try again when it is done");
        }
        let Some(net) = &self.net else {
            return answer(reply, FAILED, "smbfs was given no network");
        };
        let name = if request.name.is_empty() { default_name(request.server) } else { request.name.to_string() };
        let checks = [
            smb::name::check_component(&name).is_ok(),
            // The server and share each as one name: parsed back whole,
            // nothing more in them (a '/' or '\\' would make another).
            smb::name::parse(&format!("//{}/{}", request.server, request.share)).is_ok_and(|place| place.server == request.server && place.share == request.share && place.path.is_empty()),
            !request.user.is_empty() && request.user.len() <= smb::name::USER_MAX && !request.user.chars().any(|c| c.is_control()),
            request.domain.len() <= smb::name::USER_MAX && !request.domain.chars().any(|c| c.is_control()),
            !request.password.is_empty() && request.password.len() <= 256,
        ];
        if checks.iter().any(|ok| !ok) {
            return answer(reply, REFUSED, "a server, share, name, user or password this service does not take");
        }
        if shares.shares.iter().any(|share| share.name == name) {
            return answer(reply, REFUSED, &format!("{name} is mounted already: unmount it first"));
        }
        if shares.shares.len() >= MOUNTS_MAX {
            return answer(reply, REFUSED, "as many shares as smbfs mounts at once");
        }
        let asked = Asked {
            server: request.server.to_string(),
            port: if request.port == 0 { 445 } else { request.port },
            share: request.share.to_string(),
            name: name.clone(),
            user: request.user.to_string(),
            domain: request.domain.to_string(),
            sign_only: request.flags & 1 != 0,
            password: request.password.to_vec(),
        };
        let place = Arc::new(Mutex::new(Made::Running));
        let theirs = place.clone();
        let (net_channel, sending) = (*net, self.done_sending);
        // 256 KiB: the session's buffers beside the stack's frames.
        match taaj::thread::spawn_with(256 * 1024, move || {
            let made = mount(net_channel, asked);
            *theirs.lock() = Made::Done(made);
            let _ = taaj::send(sending, &[1], &[]);
        }) {
            Ok(thread) => self.running = Some((thread, place, reply, name)),
            Err(_) => answer(reply, FAILED, "no thread for the mount"),
        }
    }

    fn finish(&mut self, shares: &mut Shares) {
        let Some((thread, place, reply, name)) = self.running.take() else { return };
        thread.join();
        let made = core::mem::replace(&mut *place.lock(), Made::Running);
        match made {
            Made::Done(Ok(share)) => {
                let line = describe(&share);
                println!("[smbfs] mounted //{}:{}/{} at /mnt/smb/{}/{} ({})", share.server, share.port, share.share, share.name, share.share, if share.session.encrypted() { cipher_name(share.session.cipher) } else { "signed only" });
                shares.shares.push(share);
                answer(reply, OK, &format!("{line}\n"));
            }
            Made::Done(Err((status, why))) => {
                println!("[smbfs] {name} not mounted: {why}");
                answer(reply, status, &format!("{why}\n"));
            }
            Made::Running => answer(reply, FAILED, "the mount's thread ended without a word"),
        }
    }
}

impl serve::Extra<Shares> for Admin {
    fn channels(&self) -> &[Handle] {
        &self.channels
    }

    /// Each piece of clients' work its own 8 s with the server: set at its
    /// first Store call (`Shares::share`), cleared here.
    fn request(&mut self, shares: &mut Shares) {
        shares.piece_end = None;
        for share in &mut shares.shares {
            share.session.unlimit();
        }
    }

    /// A mount that went down in the requests just served is said once:
    /// it answers DiskError from now on, until it is unmounted.
    fn between(&mut self, shares: &mut Shares) {
        shares.piece_end = None;
        for share in &mut shares.shares {
            // The requests just served are answered: the next one has its
            // own 8 s.
            share.session.unlimit();
            if let (Some(why), false) = (share.session.down(), share.said_down) {
                share.said_down = true;
                share.held.clear();
                share.unclosed.clear();
                share.ahead = None;
                share.listing = None;
                println!("[smbfs] {} (//{}:{}/{}) is down: {why} - its files answer an I/O error until `smb unmount {}`", share.name, share.server, share.port, share.share, share.name);
            }
            if share.session.skipped > share.said_skipped {
                share.said_skipped = share.session.skipped;
                println!("[smbfs] {}: {} names in listings left out so far (not UTF-16, over 255 bytes, or with a character this client does not take)", share.name, share.said_skipped);
            }
        }
    }

    fn served(&mut self, shares: &mut Shares, index: usize, message: &[u8], handles: &[Handle]) -> bool {
        if index == 1 {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
            self.finish(shares);
            return false;
        }
        if index == 2 {
            // The timer: idle handles closed, within one request's time
            // for all the shares together (N silent servers must not hold
            // the loop N times 8 s). A share reached with too little left
            // is refused before any exchange and stays up; the start
            // moves on at each tick, so each is first in its turn.
            let count = shares.shares.len();
            self.turn = self.turn.wrapping_add(1);
            shares.piece_end = None;
            for k in 0..count {
                let n = (self.turn + k) % count;
                let share = &shares.shares[n];
                if share.session.down().is_some() || (share.held.is_empty() && share.unclosed.is_empty()) {
                    continue;
                }
                shares.budget(n);
                let share = &mut shares.shares[n];
                share.close_owed();
                share.expire();
                share.session.unlimit();
            }
            shares.piece_end = None;
            return false;
        }
        let Some(&reply) = handles.first() else { return false };
        for &extra in &handles[1..] {
            let _ = taaj::close(extra);
        }
        if let Some(request) = Mount::decode(message) {
            self.start(shares, request, reply);
        } else if let Some(request) = Unmount::decode(message) {
            match shares.shares.iter().position(|share| share.name == request.name) {
                Some(n) => {
                    let mut share = shares.shares.remove(n);
                    // A courtesy to the server: a few seconds at most.
                    share.session.limit(3000);
                    for held in core::mem::take(&mut share.held) {
                        let _ = share.session.close(&held.id);
                    }
                    share.session.end();
                    println!("[smbfs] unmounted {}", share.name);
                    answer(reply, OK, "");
                }
                None => answer(reply, NOT_FOUND, &format!("nothing is mounted as {}\n", request.name)),
            }
        } else if Mounts::decode(message).is_some() {
            let mut text = String::new();
            for share in &shares.shares {
                text.push_str(&describe(share));
                text.push('\n');
            }
            if let Some((.., name)) = &self.running {
                text.push_str(&format!("{name}  being mounted\n"));
            }
            answer(reply, OK, &text);
        } else {
            answer(reply, REFUSED, "not a request of the smb protocol");
        }
        false
    }
}

fn main() -> i64 {
    let (Some(requests), Some(admin)) = (taaj::startup_handle(0), taaj::startup_handle(3)) else {
        println!("[smbfs] started without its channels");
        return 1;
    };
    let look = taaj::startup_handle(1);
    let net = taaj::startup_handle(2).map(Services::new).and_then(|services| services.lookup("net").ok());
    if net.is_none() {
        println!("[smbfs] no network service: nothing can be mounted");
    }
    let Ok((done_sending, done_receiving)) = taaj::channel_create() else {
        println!("[smbfs] no channel for the mounts' threads");
        return 1;
    };
    // The timer thread: a byte every 2 s, so the loop closes idle handles
    // with nothing else to wake it. Without one, they are closed at the
    // next request only.
    let timer = match taaj::channel_create() {
        Ok((sending, receiving)) => {
            let ticking = taaj::thread::spawn_with(16 * 1024, move || loop {
                taaj::sleep(TIMER_TICKS);
                // A full queue is a loop busy with requests (which close
                // idle handles themselves): only a closed one ends it.
                if matches!(taaj::send(sending, &[0], &[]), Err(taaj::Error::PeerClosed)) {
                    break;
                }
            });
            // Left running for the service's life (never joined).
            if ticking.is_err() {
                println!("[smbfs] no timer thread: idle handles are closed at the next request");
            }
            receiving
        }
        Err(_) => 0,
    };
    let mut admin = Admin { channels: [admin, done_receiving, timer], done_sending, net, running: None, turn: 0 };
    let mut shares = Shares { shares: Vec::new(), piece_end: None };
    println!("[smbfs] ready: SMB 3.1.1 shares at /mnt/smb (smb mount)");
    let code = serve::serve_extra("smbfs", &mut shares, requests, look, None, Some(&mut admin as &mut dyn serve::Extra<Shares>), false);
    code
}
