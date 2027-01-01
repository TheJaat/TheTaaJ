//! Asking the registry for services, by name.
//!
//! A program that needs services is given one channel: to the
//! registry. `lookup("files")` sends the name on it and gets back a
//! handle - a copy, made for this program, of the channel the file
//! service answers on. What names exist on that channel was decided by
//! whoever handed it over (the `registry` crate says how); a name that
//! is not there for this program is `NotFound`, whoever else may have
//! it.
//!
//! One exchange per lookup, as with the file service: the request
//! carries the sending end of a new channel, and the answer comes back
//! on that.

use alloc::string::String;
use alloc::vec::Vec;

use registry::protocol::{Request, NOT_FOUND, OK};

use crate::message_buffer::MessageBuffer;
use crate::{Error, Handle};

/// Why a service could not be had.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ServiceError {
    /// The registry answered: there is no such service - for you.
    NotFound,
    /// The registry could not be asked, or did not answer.
    Unreachable(Error),
}

impl ServiceError {
    pub fn describe(self) -> &'static str {
        match self {
            ServiceError::NotFound => "no such service",
            ServiceError::Unreachable(Error::TimedOut) => "the registry is not answering",
            ServiceError::Unreachable(_) => "the registry cannot be reached",
        }
    }
}

pub struct Services {
    registry: Handle,
}

impl Services {
    /// `registry` is this program's channel to the registry.
    pub fn new(registry: Handle) -> Services {
        Services { registry }
    }

    /// The channel itself: to hand down to a program this one starts,
    /// which then has the same names as this one, and no more.
    pub fn handle(&self) -> Handle {
        self.registry
    }

    /// One exchange: the reply's length (status byte included), and
    /// the handle that came with it, if one did.
    ///
    /// A registry that ended with the request in hand answers nothing,
    /// and the answer's channel closes: asked again, of the next one
    /// (registry-hold-1). Twice: a request that ends the registry each
    /// time is refused by it the third (K148).
    fn call(&self, request: Request, reply: &mut [u8]) -> Result<(usize, Option<Handle>), ServiceError> {
        for _ in 0..2 {
            match self.call_once(&request, reply) {
                Err(ServiceError::Unreachable(Error::PeerClosed)) => {}
                answered => return answered,
            }
        }
        self.call_once(&request, reply)
    }

    fn call_once(&self, request: &Request, reply: &mut [u8]) -> Result<(usize, Option<Handle>), ServiceError> {
        let mut message = MessageBuffer::zeroed();
        self.call_once_in(request, reply, &mut message[..])
    }

    /// `call_once`, the request written into `message`.
    fn call_once_in(&self, request: &Request, reply: &mut [u8], message: &mut [u8]) -> Result<(usize, Option<Handle>), ServiceError> {
        // A name too long to ask for is a name nothing has.
        let length = request.encode(message).ok_or(ServiceError::NotFound)?;
        let (answer, theirs) = crate::channel_create().map_err(ServiceError::Unreachable)?;
        let sent = crate::send(self.registry, &message[..length], &[theirs]);
        if sent.is_err() {
            let _ = crate::close(theirs); // not sent: still ours
        }
        // The wait has a limit, and it is a long one: while the
        // registry is being replaced the request waits in the channel,
        // and the new registry answers it.
        let deadline = crate::ticks() + crate::ANSWER_WAIT;
        let mut handles = [0u64; 1];
        let received = sent.and_then(|()| crate::receive_until(answer, reply, &mut handles, deadline));
        let _ = crate::close(answer);
        let (length, count) = received.map_err(ServiceError::Unreachable)?;
        Ok((length, (count == 1).then_some(handles[0])))
    }

    /// The service called `name`: a handle to it, which is the
    /// caller's to keep, and to close.
    pub fn lookup(&self, name: &str) -> Result<Handle, ServiceError> {
        let mut reply = [0u8; 8];
        match self.call(Request::Lookup(name), &mut reply)? {
            (1.., Some(handle)) if reply[0] == OK => Ok(handle),
            (length, handle) => {
                // Anything else that brought a handle: not wanted.
                if let Some(handle) = handle {
                    let _ = crate::close(handle);
                }
                match (length, reply[0]) {
                    (1.., NOT_FOUND) => Err(ServiceError::NotFound),
                    _ => Err(ServiceError::Unreachable(Error::InvalidArgument)),
                }
            }
        }
    }

    /// `lookup` with no 16 KiB buffer on the stack - a name of at most
    /// 64 bytes - for a caller with little stack to spare: the heap, which
    /// asks for "swap" from inside an allocation (K208). Asked once (the
    /// registry's replacement is not waited through).
    pub fn lookup_short(&self, name: &str) -> Result<Handle, ServiceError> {
        let mut message = [0u8; 96];
        let mut reply = [0u8; 8];
        match self.call_once_in(&Request::Lookup(name), &mut reply, &mut message)? {
            (1.., Some(handle)) if reply[0] == OK => Ok(handle),
            (length, handle) => {
                if let Some(handle) = handle {
                    let _ = crate::close(handle);
                }
                match (length, reply[0]) {
                    (1.., NOT_FOUND) => Err(ServiceError::NotFound),
                    _ => Err(ServiceError::Unreachable(Error::InvalidArgument)),
                }
            }
        }
    }

    /// A new, narrower namespace, to hand to a program: a channel to
    /// the registry on which only `names` exist. Each is a name the
    /// program will ask for, and the name here that it is to mean -
    /// `("files", "files.look")` gives a program "files" that can only
    /// read. NotFound if one of them cannot be found here: nothing can
    /// be handed on that the giver does not have. `label` says whose
    /// it is, for the registry's log.
    ///
    /// The namespace lasts as long as someone holds the channel.
    pub fn narrow(&self, label: &str, names: &[(&str, &str)]) -> Result<Handle, ServiceError> {
        let mut reply = [0u8; 8];
        match self.call(Request::Narrow { label, names: names.to_vec() }, &mut reply)? {
            (1.., Some(handle)) if reply[0] == OK => Ok(handle),
            (length, handle) => {
                if let Some(handle) = handle {
                    let _ = crate::close(handle);
                }
                match (length, reply[0]) {
                    (1.., NOT_FOUND) => Err(ServiceError::NotFound),
                    _ => Err(ServiceError::Unreachable(Error::InvalidArgument)),
                }
            }
        }
    }

    /// A new namespace with handles in it (GIVE, K108): a user's session.
    /// `given` are names it is to have, each meaning the handle beside
    /// it - a view of the files, say - and `names` are narrowed from
    /// this one as `narrow`'s are. Only `login`'s namespace may ask
    /// (init made it with "registry.give" in it); NotFound otherwise, or
    /// if a name cannot be found here or a handle may not be given.
    ///
    /// The handles are always moved: the registry's if sent, whatever
    /// the answer, and closed here if not. So it is asked once, not
    /// again of a registry started anew as other requests are.
    pub fn give(&self, label: &str, given: &[(&str, Handle)], names: &[(&str, &str)]) -> Result<Handle, ServiceError> {
        let handed: Vec<Handle> = given.iter().map(|&(_, handle)| handle).collect();
        let close_handed = || {
            for &handle in &handed {
                let _ = crate::close(handle);
            }
        };
        let mut message = MessageBuffer::zeroed();
        let request = Request::Give { label, given: given.iter().map(|&(name, _)| name).collect(), names: names.to_vec() };
        let Some(length) = request.encode(&mut message[..]) else {
            close_handed();
            return Err(ServiceError::NotFound);
        };
        let (answer, theirs) = match crate::channel_create() {
            Ok(ends) => ends,
            Err(error) => {
                close_handed();
                return Err(ServiceError::Unreachable(error));
            }
        };
        let handles: Vec<Handle> = core::iter::once(theirs).chain(handed.iter().copied()).collect();
        let sent = crate::send(self.registry, &message[..length], &handles);
        if sent.is_err() {
            let _ = crate::close(theirs); // not sent: still ours
            close_handed();
        }
        let deadline = crate::ticks() + crate::ANSWER_WAIT;
        let mut reply = [0u8; 8];
        let mut handle = [0u64; 1];
        let received = sent.and_then(|()| crate::receive_until(answer, &mut reply, &mut handle, deadline));
        let _ = crate::close(answer);
        match received.map_err(ServiceError::Unreachable)? {
            (1.., 1) if reply[0] == OK => Ok(handle[0]),
            (length, count) => {
                if count == 1 {
                    let _ = crate::close(handle[0]);
                }
                match (length, reply[0]) {
                    (1.., NOT_FOUND) => Err(ServiceError::NotFound),
                    _ => Err(ServiceError::Unreachable(Error::InvalidArgument)),
                }
            }
        }
    }

    /// The names a lookup would find.
    pub fn list(&self) -> Result<Vec<String>, ServiceError> {
        let mut reply = MessageBuffer::zeroed();
        match self.call(Request::List, &mut reply[..])? {
            (length @ 1.., None) if reply[0] == OK => Ok(abi::arguments::decode(&reply[1..length])
                .map(|name| String::from_utf8_lossy(name).into_owned())
                .collect()),
            (_, handle) => {
                if let Some(handle) = handle {
                    let _ = crate::close(handle);
                }
                Err(ServiceError::Unreachable(Error::InvalidArgument))
            }
        }
    }

    /// A test: asks the registry to end, as if it had failed. No reply
    /// comes - init notices, and starts another.
    pub fn crash(&self) -> Result<(), ServiceError> {
        let mut message = [0u8; 1];
        let length = Request::Crash.encode(&mut message).ok_or(ServiceError::NotFound)?;
        crate::send(self.registry, &message[..length], &[]).map_err(ServiceError::Unreachable)
    }
}
