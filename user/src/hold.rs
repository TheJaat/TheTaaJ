//! A service's hold (K146): its clients' channels, left with init, and
//! taken back when the service is started again.
//!
//! A client's open file is a channel whose receiving end is in the file
//! service. When the service ended, that end went with it, and the
//! client's file was gone - though the file was still on the disk. With
//! a hold, the service leaves a copy of each such end with init (and a
//! few bytes saying what it is), forgets it when the client is done, and
//! a service started again takes them all back and goes on serving them:
//! the client never knows.
//!
//! The hold is the startup handle right after the service's crash record
//! (K148: `grant crashes read write`, then `grant hold send receive`).
//! Its protocol is keeper's (abi::keeper), answered by init.

use crate::{Error, Handle};
use abi::keeper::{FORGET, KEEP, LIST, OK, TAKE};
use alloc::string::String;
use alloc::vec::Vec;
use servicefile::backlog::{Op, Owed, Try};

/// A keep owed: its bytes and the copies of its handles.
type Payload = (Vec<u8>, Vec<Handle>);

/// The keeps and forgets init's queue had no room for (keeper-leak-1):
/// sent again in order before the hold's next request, and at their time
/// by the service's loop (`flush_owed`, `owed_deadline`). Dropped, a
/// forget left init's record - and keeper a copy of the client's channel -
/// for ever, and a keep lost the record at the next restart. One list a
/// process, as a process has one hold: every `Hold` found shares it (fs
/// finds it twice: its lock's keeps and the served tree's).
static OWED: crate::sync::Mutex<Owed<Payload>> = crate::sync::Mutex::new(Owed::new());

/// A keep refused for the owed list's bounds was said; said again once
/// the list has emptied.
static REFUSED_SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// A keep whose handle could not be copied was said; said again once a
/// keep has gone through (accept-keep-1: a caller that tries again, as
/// net does each second, says it once, not once a try). One flag for the
/// process, not one a name: another name's failure meanwhile is not said
/// either.
static COPY_FAILED_SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Overwrites `bytes` (a disk's key may be among what is kept).
fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: a plain write through a valid &mut u8; volatile so the
        // compiler does not drop it as dead before the memory is freed.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
}

/// A keep's payload let go: its bytes wiped, and its handle copies
/// closed unless they went with the message.
fn let_go((mut data, copies): Payload, sent: bool) {
    wipe(&mut data);
    if !sent {
        for copy in copies {
            let _ = crate::close(copy);
        }
    }
}

pub struct Hold {
    channel: Handle,
}

/// How a keep or forget was dealt with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Put {
    /// Sent, or owed and sent when init has room.
    Done,
    /// Refused: too many keeps owed, or init's end gone.
    Refused,
}

impl Hold {
    /// This service's hold, if it was given one: the channel right after
    /// its crash record.
    pub fn find() -> Option<Hold> {
        let page = (0..abi::SPAWN_HANDLES_MAX).find(|&n| crate::startup_handle(n).is_some_and(|handle| crate::memory_size(handle) == Ok(crate::page_size())))?;
        // Never the channel to the registry (k286-2): a service whose heap
        // may be swapped is given it after its file's own handles, and
        // one with a crash record but no hold would find it here - and
        // send the registry its hold's requests.
        if crate::names_at() == Some(page + 1) {
            return None;
        }
        let channel = crate::startup_handle(page + 1).filter(|&handle| crate::memory_size(handle).is_err())?;
        Some(Hold { channel })
    }

    /// The channel itself, for a service that cannot wait for init's
    /// answers (the registry: init may be waiting for it).
    pub fn channel(&self) -> Handle {
        self.channel
    }

    fn send_op(&self, name: &str, op: &Op<Payload>) -> Try {
        let sent = match op {
            Op::Keep((data, copies)) => self.request(KEEP, name, data, copies),
            Op::Forget => self.request(FORGET, name, &[], &[]),
        };
        match sent {
            Ok(()) => Try::Sent,
            Err(Error::QueueFull) => Try::Full,
            Err(_) => Try::Failed,
        }
    }

    fn flush_locked(&self, owed: &mut Owed<Payload>) {
        if owed.is_empty() {
            return;
        }
        for (sent, payload) in owed.flush(crate::ticks(), |name, op| self.send_op(name, op)) {
            let_go(payload, sent);
        }
        if owed.is_empty() {
            REFUSED_SAID.store(false, core::sync::atomic::Ordering::Relaxed);
        }
    }

    /// The keeps and forgets owed, sent as far as init's queue has room:
    /// before any request, and at their time (`owed_deadline`) by a
    /// service that waits on other things.
    pub fn flush_owed(&self) {
        self.flush_locked(&mut OWED.lock());
    }

    /// When the keeps and forgets owed are to be tried again, if any are.
    pub fn owed_deadline(&self) -> Option<u64> {
        OWED.lock().deadline()
    }

    /// Everything owed sent before this service ends (accept-keep-1):
    /// waiting for room in init's queue until tick `until`. How many keeps
    /// and forgets are still owed then - lost with the process, as is
    /// anything owed when a service crashes or is killed. A keep lost is
    /// a record left behind its service's state: the network service's
    /// count of a listener's connections wanted, lower than its program's,
    /// and a program waiting in accept after the restart waited for ever.
    /// The lock held throughout: another thread's keep meanwhile waits,
    /// and is not sent ahead of what is owed. `last`: the process ends
    /// now, and the owed list stays locked until it has - a keep another
    /// thread makes after the settle (net's shard threads run on until
    /// the exit) waits for ever, rather than being owed and lost with the
    /// process (the review); the calling thread, too, must make no keep,
    /// forget, take or list after it, or it waits on itself. What is
    /// still owed is not wiped: the kernel
    /// frees the process's pages with it.
    pub fn settle_owed(&self, until: u64, last: bool) -> usize {
        let mut owed = OWED.lock();
        let channel = self.channel;
        let (_, done) = owed.settle(crate::ticks, |name, op| self.send_op(name, op), |moved| {
            // Nothing moved though the queue was said to have room: a
            // tick before the next try, not a spin (the review).
            if !moved {
                crate::sleep(1);
            }
            crate::ticks() < until && crate::wait_writable(channel, Some(until)).unwrap_or(false)
        });
        for (sent, payload) in done {
            let_go(payload, sent);
        }
        if owed.is_empty() {
            REFUSED_SAID.store(false, core::sync::atomic::Ordering::Relaxed);
        }
        let left = owed.len();
        if last {
            core::mem::forget(owed);
        }
        left
    }

    /// `op` under `name`: sent at once if nothing is owed and init has
    /// room, else owed - behind what is owed, in place of anything owed
    /// under the name (the last asked is what keeper must end with). All
    /// under the one lock, so two threads' keep and forget of a name go
    /// in the order they asked.
    fn put(&self, name: &str, op: Op<Payload>) -> Put {
        let mut owed = OWED.lock();
        self.flush_locked(&mut owed);
        if owed.is_empty() {
            match self.send_op(name, &op) {
                Try::Sent => {
                    if let Op::Keep(payload) = op {
                        let_go(payload, true);
                    }
                    return Put::Done;
                }
                Try::Failed => {
                    if let Op::Keep(payload) = op {
                        let_go(payload, false);
                    }
                    return Put::Refused;
                }
                Try::Full => {}
            }
        }
        let handles = match &op {
            Op::Keep((_, copies)) => copies.len(),
            Op::Forget => 0,
        };
        match owed.owe(name, op, handles, crate::ticks()) {
            Ok(replaced) => {
                if let Some(payload) = replaced {
                    let_go(payload, false);
                }
                Put::Done
            }
            Err(payload) => {
                let_go(payload, false);
                Put::Refused
            }
        }
    }

    fn request(&self, op: u8, name: &str, data: &[u8], handles: &[Handle]) -> Result<(), Error> {
        let length = u8::try_from(name.len()).map_err(|_| Error::InvalidArgument)?;
        let mut message = alloc::vec![op, length];
        message.extend_from_slice(name.as_bytes());
        message.extend_from_slice(data);
        let sent = crate::send(self.channel, &message, handles);
        wipe(&mut message);
        sent
    }

    /// Copies of `handles`, or None (every copy made closed) if one
    /// could not be made.
    fn copies(handles: &[Handle]) -> Result<Vec<Handle>, Error> {
        let mut copies: Vec<Handle> = Vec::with_capacity(handles.len());
        for &handle in handles {
            match crate::duplicate(handle, crate::rights_of(handle)) {
                Ok(copy) => copies.push(copy),
                Err(error) => {
                    for copy in copies {
                        let _ = crate::close(copy);
                    }
                    return Err(error);
                }
            }
        }
        Ok(copies)
    }

    /// Keeps copies of `handles`, and `data`, under `name`; whatever was
    /// kept under it before is let go. With no room in init's queue it is
    /// owed and sent when there is (keeper-leak-1); said only if it never
    /// can be.
    pub fn keep(&self, name: &str, data: &[u8], handles: &[Handle]) {
        let _ = self.keep_checked(name, data, handles);
    }

    /// `keep`, saying whether it was kept or owed: false if a handle could
    /// not be copied, too many keeps are owed, or init's end is gone -
    /// nothing is kept then, for a caller that tries again later
    /// (small-term-1: the terminal's history rooms).
    pub fn keep_checked(&self, name: &str, data: &[u8], handles: &[Handle]) -> bool {
        let Ok(copies) = Hold::copies(handles) else {
            if !COPY_FAILED_SAID.swap(true, core::sync::atomic::Ordering::Relaxed) {
                crate::println!("[hold] {name} could not be kept: a handle could not be copied (and any more like it not said until a keep goes through)");
            }
            return false;
        };
        COPY_FAILED_SAID.store(false, core::sync::atomic::Ordering::Relaxed);
        if self.put(name, Op::Keep((data.to_vec(), copies))) == Put::Refused {
            // Once until the owed list is empty again: a burst refused is
            // one line, not one a keep.
            if !REFUSED_SAID.swap(true, core::sync::atomic::Ordering::Relaxed) {
                crate::println!("[hold] {name} could not be kept: init's queue stayed full, and as many keeps as may wait wait already (and any more refused until they are sent)");
            }
            return false;
        }
        true
    }

    /// Lets go of what is kept under `name` - now, or, if init's queue has
    /// no room, as soon as it has (keeper-leak-1): owed, in order, never
    /// dropped.
    pub fn forget(&self, name: &str) {
        let _ = self.put(name, Op::Forget);
    }

    /// Whether a keep or forget of `name` is owed.
    pub fn owes(&self, name: &str) -> bool {
        OWED.lock().owed(name).is_some()
    }

    /// `forget`, saying why not (QueueFull: init's queue had no room),
    /// for a caller that sends it again later itself (hold-rekeep-1: the
    /// file service's `fileserver::held`: its open nodes, and the last
    /// life's watches and live queries let go at a start). Not through
    /// the owed list: the caller keeps its own, in order, and its names
    /// are never sent through `keep` or `forget` ("node.N"; the last
    /// life's "watch.N" and "live.N", whose numbers this life does not
    /// use again - `ids_past`).
    pub fn try_forget(&self, name: &str) -> Result<(), Error> {
        self.request(FORGET, name, &[], &[])
    }

    /// `keep`, quietly, saying why not: the error if a handle could not
    /// be copied or init refused the request (QueueFull: its queue had no
    /// room) - nothing is kept then, every copy closed. For a caller that
    /// sends it again later and says so once, by names only it uses
    /// (`try_forget`).
    pub fn try_keep(&self, name: &str, data: &[u8], handles: &[Handle]) -> Result<(), Error> {
        let copies = Hold::copies(handles)?;
        let sent = self.request(KEEP, name, data, &copies);
        if sent.is_err() {
            for copy in copies {
                let _ = crate::close(copy);
            }
        }
        sent
    }

    /// A TAKE or LIST sent, waiting for room in init's queue up to
    /// ANSWER_WAIT (keeper-leak-1: init serves the holds in turn, and
    /// none while keeper's queue is full).
    fn ask(&self, op: u8, name: &str, until: u64) -> Result<(), Error> {
        loop {
            match self.request(op, name, &[], &[]) {
                Err(Error::QueueFull) if crate::ticks() < until => {
                    if !crate::wait_writable(self.channel, Some(until)).unwrap_or(false) {
                        return Err(Error::QueueFull);
                    }
                }
                sent => return sent,
            }
        }
    }

    /// Answers left from an earlier TAKE or LIST read and dropped (their
    /// handles closed), before a new one is asked: the protocol has no
    /// request ids, and an answer that came after its wait gave up - or
    /// after the service before this one was killed waiting - would be
    /// read as the next one's (k109key-2). init sends nothing else here.
    fn drain(&self) {
        let mut stale = [0u8; 1 + abi::keeper::DATA_MAX];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        while let Ok((_, count)) = crate::receive_until(self.channel, &mut stale, &mut handles, crate::ticks()) {
            for &handle in &handles[..count] {
                let _ = crate::close(handle);
            }
        }
    }

    /// What is kept under `name`: its bytes and copies of its handles.
    /// None both when nothing is and when init did not answer: for
    /// callers to whom the two are the same (`take_answered` tells them
    /// apart).
    pub fn take(&self, name: &str) -> Option<(Vec<u8>, Vec<Handle>)> {
        self.take_answered(name).ok().flatten()
    }

    /// `take`, with init's "nothing is kept under it" (Ok(None)) told
    /// apart from no answer: the request not sent (init's queue full), no
    /// answer within ANSWER_WAIT, or one that is neither (Err) - for a
    /// caller that must not take "not asked" for "not there" (fs's table
    /// of changes, j115-rest-1).
    pub fn take_answered(&self, name: &str) -> Result<Option<(Vec<u8>, Vec<Handle>)>, Error> {
        // A name owed: what is owed is what is kept, for this service.
        {
            let mut owed = OWED.lock();
            self.flush_locked(&mut owed);
            match owed.owed(name) {
                Some(Op::Forget) => return Ok(None),
                // A copy of its bytes, the caller's - as init's answer's
                // would be; not wiped here, as an answer is not. (The one
                // secret kept, fs's disk key, is never taken here:
                // `reopen_kept` asks for a log-in while it is owed.)
                Some(Op::Keep((data, copies))) => {
                    return match Hold::copies(copies) {
                        Ok(handles) => Ok(Some((data.clone(), handles))),
                        // Not "nothing kept": said, and an Err for
                        // `take_answered`'s callers.
                        Err(error) => {
                            crate::println!("[hold] {name} is owed, but its handles could not be copied for its take ({error:?})");
                            Err(error)
                        }
                    };
                }
                None => {}
            }
        }
        self.drain();
        let until = crate::ticks() + crate::ANSWER_WAIT;
        self.ask(TAKE, name, until)?;
        let mut reply = [0u8; 1 + abi::keeper::DATA_MAX];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, count) = crate::receive_until(self.channel, &mut reply, &mut handles, until)?;
        match abi::keeper::taken(reply.get(..n).and_then(|reply| reply.first()).copied()) {
            Some(true) => Ok(Some((reply[1..n].to_vec(), handles[..count].to_vec()))),
            // Nothing kept (NONE); or not known - init could not ask
            // keeper (FAILED), or an answer that is neither: an Err.
            known => {
                for &handle in &handles[..count] {
                    let _ = crate::close(handle);
                }
                known.map(|_| None).ok_or(Error::InvalidArgument)
            }
        }
    }

    /// The names kept that begin with `prefix`. Empty both when there
    /// are none and when init did not answer (`list_answered` tells them
    /// apart).
    pub fn list(&self, prefix: &str) -> Vec<String> {
        self.list_answered(prefix).unwrap_or_default()
    }

    /// `list`, with no answer (as `take_answered` says it) an Err.
    pub fn list_answered(&self, prefix: &str) -> Result<Vec<String>, Error> {
        self.flush_owed();
        self.drain();
        let until = crate::ticks() + crate::ANSWER_WAIT;
        self.ask(LIST, prefix, until)?;
        let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        match crate::receive_until(self.channel, &mut reply, &mut [], until)? {
            // What is owed as it will be: not the names whose forgets are
            // owed, and the names whose keeps are.
            (n, _) if n >= 1 && reply[0] == OK => {
                let owed = OWED.lock();
                let mut names: Vec<String> = core::str::from_utf8(&reply[1..n]).unwrap_or("").lines().filter(|name| owed.owed(name).is_none()).map(String::from).collect();
                names.extend(owed.iter().filter(|(name, op)| matches!(op, Op::Keep(_)) && name.starts_with(prefix)).map(|(name, _)| String::from(name)));
                Ok(names)
            }
            _ => Err(Error::InvalidArgument),
        }
    }
}
