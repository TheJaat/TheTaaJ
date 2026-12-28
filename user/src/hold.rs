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
use servicefile::backlog::{Forgets, Try};

pub struct Hold {
    channel: Handle,
    /// The forgets init's queue had no room for, sent again in order
    /// before the next request, and by `flush_forgets` (keeper-leak-1):
    /// dropped, init kept the record - and keeper a copy of the client's
    /// channel - for ever.
    owed: crate::sync::Mutex<Forgets>,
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
        Some(Hold { channel, owed: crate::sync::Mutex::new(Forgets::new()) })
    }

    /// The channel itself, for a service that cannot wait for init's
    /// answers (the registry: init may be waiting for it).
    pub fn channel(&self) -> Handle {
        self.channel
    }

    /// The forgets owed, sent as far as init's queue has room: before any
    /// request, so none goes ahead of them, and at their time
    /// (`forgets_deadline`) by a service that waits on other things.
    pub fn flush_forgets(&self) {
        if self.owed.lock().is_empty() {
            return;
        }
        self.owed.lock().flush(crate::ticks(), |name| match self.request(FORGET, name, &[], &[]) {
            Ok(()) => Try::Sent,
            Err(Error::QueueFull) => Try::Full,
            Err(_) => Try::Failed,
        });
    }

    /// When the forgets owed are to be tried again, if any are.
    pub fn forgets_deadline(&self) -> Option<u64> {
        self.owed.lock().deadline()
    }

    /// A KEEP of `name` sent: it replaces whatever was kept under it, so
    /// an older forget of it still owed is not sent after it.
    fn kept(&self, name: &str) {
        self.owed.lock().kept(name);
    }

    fn request(&self, op: u8, name: &str, data: &[u8], handles: &[Handle]) -> Result<(), Error> {
        let length = u8::try_from(name.len()).map_err(|_| Error::InvalidArgument)?;
        let mut message = alloc::vec![op, length];
        message.extend_from_slice(name.as_bytes());
        message.extend_from_slice(data);
        crate::send(self.channel, &message, handles)
    }

    /// Keeps copies of `handles`, and `data`, under `name`; whatever was
    /// kept under it before is let go.
    pub fn keep(&self, name: &str, data: &[u8], handles: &[Handle]) {
        self.flush_forgets();
        let copies: Vec<Handle> = handles.iter().filter_map(|&handle| crate::duplicate(handle, crate::rights_of(handle)).ok()).collect();
        if self.request(KEEP, name, data, &copies).is_ok() {
            self.kept(name);
        } else {
            // Said, not dropped without a word (e1000-64-tcp-test, the
            // full test of 2026-12-16: net's keeps refused, QueueFull).
            crate::println!("[hold] {name} could not be kept: init's queue is full");
            for copy in copies {
                let _ = crate::close(copy);
            }
        }
    }

    /// `keep`, saying whether it was: false if init's queue was full or
    /// a handle could not be copied (nothing is kept then), for a caller
    /// that tries again later (small-term-1: the terminal's history
    /// rooms).
    pub fn keep_checked(&self, name: &str, data: &[u8], handles: &[Handle]) -> bool {
        self.flush_forgets();
        let copies: Vec<Handle> = handles.iter().filter_map(|&handle| crate::duplicate(handle, crate::rights_of(handle)).ok()).collect();
        if copies.len() != handles.len() {
            crate::println!("[hold] {name} could not be kept: a handle could not be copied");
            for copy in copies {
                let _ = crate::close(copy);
            }
            return false;
        }
        if self.request(KEEP, name, data, &copies).is_err() {
            crate::println!("[hold] {name} could not be kept: init's queue is full; asked again later");
            for copy in copies {
                let _ = crate::close(copy);
            }
            return false;
        }
        self.kept(name);
        true
    }

    /// Lets go of what is kept under `name` - now, or, if init's queue has
    /// no room, as soon as it has (keeper-leak-1): owed, in order, never
    /// dropped.
    pub fn forget(&self, name: &str) {
        self.flush_forgets();
        let mut owed = self.owed.lock();
        if owed.is_empty() {
            match self.request(FORGET, name, &[], &[]) {
                Err(Error::QueueFull) => {}
                _ => return,
            }
        }
        owed.owe(name, crate::ticks());
    }

    /// `forget`, saying why not (QueueFull: init's queue had no room),
    /// for a caller that sends it again later (hold-rekeep-1).
    pub fn try_forget(&self, name: &str) -> Result<(), Error> {
        self.request(FORGET, name, &[], &[])
    }

    /// `keep`, quietly, saying why not: the error if a handle could not
    /// be copied or init refused the request (QueueFull: its queue had no
    /// room) - nothing is kept then, every copy closed. For a caller that
    /// sends it again later and says so once (hold-rekeep-1: the file
    /// service's open nodes, `fileserver::held`).
    pub fn try_keep(&self, name: &str, data: &[u8], handles: &[Handle]) -> Result<(), Error> {
        let mut copies: Vec<Handle> = Vec::with_capacity(handles.len());
        let mut sent = Ok(());
        for &handle in handles {
            match crate::duplicate(handle, crate::rights_of(handle)) {
                Ok(copy) => copies.push(copy),
                Err(error) => {
                    sent = Err(error);
                    break;
                }
            }
        }
        if sent.is_ok() {
            sent = self.request(KEEP, name, data, &copies);
        }
        if sent.is_ok() {
            self.kept(name);
        } else {
            for copy in copies {
                let _ = crate::close(copy);
            }
        }
        sent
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
        // A name whose forget is owed has nothing kept, for this service.
        self.flush_forgets();
        if self.owed.lock().owes(name) {
            return Ok(None);
        }
        self.drain();
        self.request(TAKE, name, &[], &[])?;
        let mut reply = [0u8; 1 + abi::keeper::DATA_MAX];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, count) = crate::receive_until(self.channel, &mut reply, &mut handles, crate::ticks() + crate::ANSWER_WAIT)?;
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
        self.flush_forgets();
        self.drain();
        self.request(LIST, prefix, &[], &[])?;
        let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        match crate::receive_until(self.channel, &mut reply, &mut [], crate::ticks() + crate::ANSWER_WAIT)? {
            // Not the names whose forgets are still owed.
            (n, _) if n >= 1 && reply[0] == OK => {
                let owed = self.owed.lock();
                Ok(core::str::from_utf8(&reply[1..n]).unwrap_or("").lines().filter(|name| !owed.owes(name)).map(String::from).collect())
            }
            _ => Err(Error::InvalidArgument),
        }
    }
}
