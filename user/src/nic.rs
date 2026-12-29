//! A network card: the client side of its driver's protocol
//! (`abi::nic`).
//!
//! Whole Ethernet frames, out and in. Sending is a message or two and
//! no answer. Receiving is a channel of this program's own, handed to
//! the driver once (`listen`): every frame of the types asked for that
//! the card takes in for this machine arrives on it from then on.
//!
//! One program *sends* on a channel to the driver at a time: the
//! driver puts the pieces of a frame together in the order they
//! arrive, whoever sent them.
//!
//! Or, with `listen_ring` (K54), both ways through shared rings: memory
//! this program and the driver map, with no message for a frame - only
//! a doorbell, when the other side has said it sleeps. The same
//! `send` and `Frames` either way.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use abi::nic::{self, Assembler, Fed, Stats};
use ring::{Consumer, Producer};

use crate::{Error, Handle};

// The driver's layout and the ring crate's agree.
const _: () = assert!(nic::RING_HEADER == ring::HEADER);
const _: () = assert!(nic::RING_OUT + ring::size(nic::RING_CAPACITY) == nic::RING_MEMORY);
const _: () = assert!(ring::record_max(nic::RING_CAPACITY) >= nic::Hint::SIZE + nic::SEGMENTED_LARGE);
// The further rings to send through (K203 step 5): each a ring's size,
// 64-aligned, after the first two.
const _: () = assert!(nic::RING_SEND_SIZE == ring::size(nic::RING_CAPACITY));
const _: () = assert!(nic::ring_send_at(0) == nic::RING_MEMORY && nic::RING_MEMORY % 64 == 0 && nic::RING_SEND_SIZE % 64 == 0);
const _: () = assert!(nic::RING_SENDS_AT % 4 == 0 && nic::RING_SENDS_AT + 4 <= nic::RING_IN && nic::RING_SENDS_AT != nic::RING_TAKEN_AT);
// The further receive rings and the steering words (K228): 4-aligned,
// apart, before RING_IN; each ring a ring's size, 64-aligned.
const _: () = assert!(nic::RING_RECEIVES_AT % 4 == 0 && nic::RING_STEER_AT % 4 == 0 && nic::RING_STEERED_AT % 4 == 0 && nic::RING_STEERED_AT + 4 <= nic::RING_IN);
const _: () = assert!(nic::ring_receive_at(0, 0) == nic::RING_MEMORY && nic::RSS_KEY == ::net::toeplitz::KEY && nic::RSS_TABLE == ::net::toeplitz::TABLE);
// The larger rings (net-fast-2) laid out as the ring crate lays them,
// and the word that asks for them in the header.
const _: () = assert!(nic::ring_out(nic::RING_CAPACITY_LARGE) + ring::size(nic::RING_CAPACITY_LARGE) == nic::RING_MEMORY_LARGE);
const _: () = assert!(nic::ring_size(nic::RING_CAPACITY_LARGE) == ring::size(nic::RING_CAPACITY_LARGE) && ring::record_max(nic::RING_CAPACITY_LARGE) >= nic::Hint::SIZE + nic::SEGMENTED_LARGE);
const _: () = assert!(nic::RING_CAPACITY_AT % 4 == 0 && nic::RING_STEERED_AT + 4 <= nic::RING_CAPACITY_AT && nic::RING_CAPACITY_AT + 4 <= nic::RING_IN);

/// The rings' memory, mapped here: unmapped when the last of the two
/// sides of this program (the `Nic`, the `Frames`) lets go of it.
struct Mapping(*mut u8);

// SAFETY: the pointer is only ever unmapped, once, on drop; the rings
// in the memory are reached through their own Producer and Consumer.
unsafe impl Send for Mapping {}
// SAFETY: as above: nothing is reached through a shared `Mapping`.
unsafe impl Sync for Mapping {}

impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = crate::memory_unmap(self.0);
    }
}

/// Why the driver did not do what it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NicError {
    /// The driver answered with this status.
    Refused(u8),
    Unreachable(Error),
}

impl NicError {
    pub fn describe(self) -> &'static str {
        match self {
            NicError::Refused(_) => "the network card's driver did not understand",
            NicError::Unreachable(Error::PeerClosed) => "no network card (or its driver stopped)",
            NicError::Unreachable(Error::TimedOut) => "the network card's driver is not answering",
            NicError::Unreachable(_) => "the network card's driver cannot be reached",
        }
    }
}

/// What the card says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub address: [u8; nic::ADDRESS],
    pub link_up: bool,
    /// What the card does itself: abi::nic's OFFLOAD_ bits (K58).
    pub offloads: u8,
}

pub struct Nic {
    requests: Handle,
    /// A frame's first piece went out and its last did not: the driver
    /// must be told to forget it before the next frame begins.
    torn: bool,
    /// The ring frames are sent through, once `listen_ring` set it up.
    out: Option<(Producer, Arc<Mapping>)>,
    /// Frames handed to the driver.
    sent: u64,
    /// Frames handed to it through further rings (`SendRing`, K203 step
    /// 5), counted by the threads that send through them.
    sent_more: Arc<AtomicU64>,
}

const REPLY_MAX: usize = 1 + Stats::SIZE;

impl Nic {
    pub fn new(requests: Handle) -> Nic {
        Nic { requests, torn: false, out: None, sent: 0, sent_more: Arc::new(AtomicU64::new(0)) }
    }

    /// One exchange; returns the payload length (after the status).
    fn call(&self, request: &[u8], reply: &mut [u8; REPLY_MAX]) -> Result<usize, NicError> {
        let (answer, theirs) = crate::channel_create().map_err(NicError::Unreachable)?;
        let sent = crate::send(self.requests, request, &[theirs]);
        if sent.is_err() {
            let _ = crate::close(theirs);
        }
        let deadline = crate::ticks() + crate::ANSWER_WAIT;
        let received = sent.and_then(|()| crate::receive_until(answer, reply, &mut [], deadline));
        let _ = crate::close(answer);
        match received.map_err(NicError::Unreachable)? {
            (0, _) => Err(NicError::Refused(nic::BAD_REQUEST)),
            (n, _) if reply[0] == nic::OK => Ok(n - 1),
            _ => Err(NicError::Refused(reply[0])),
        }
    }

    pub fn info(&self) -> Result<Info, NicError> {
        let mut reply = [0u8; REPLY_MAX];
        match self.call(&[nic::INFO], &mut reply)? {
            nic::INFO_SIZE => {
                let mut address = [0u8; nic::ADDRESS];
                address.copy_from_slice(&reply[1..=nic::ADDRESS]);
                Ok(Info { address, link_up: reply[1 + nic::ADDRESS] != 0, offloads: reply[2 + nic::ADDRESS] })
            }
            _ => Err(NicError::Refused(nic::BAD_REQUEST)),
        }
    }

    /// INFO asked without waiting (net-usb-1): `ask_info` sends it and gives
    /// the channel its answer comes on, to be waited on with others;
    /// `info_answer` reads it when it has come. A driver that answers only
    /// once its card is there (usbnet) is then asked without holding up
    /// whoever asks.
    pub fn ask_info(&self) -> Result<Handle, Error> {
        let (answer, theirs) = crate::channel_create()?;
        if let Err(error) = crate::send(self.requests, &[nic::INFO], &[theirs]) {
            let _ = (crate::close(answer), crate::close(theirs));
            return Err(error);
        }
        Ok(answer)
    }

    /// The answer to `ask_info` on `answer`, if it has come: Ok(None) if
    /// not yet; the card's Info; or an error - the request refused, or
    /// dropped unanswered (PeerClosed). The channel is closed once there
    /// is an answer or an error.
    pub fn info_answer(answer: Handle) -> Result<Option<Info>, NicError> {
        let mut reply = [0u8; REPLY_MAX];
        let received = match crate::receive_until(answer, &mut reply, &mut [], 0) {
            Err(Error::TimedOut) => return Ok(None),
            other => other,
        };
        let _ = crate::close(answer);
        match received.map_err(NicError::Unreachable)? {
            (length, _) if length == 1 + nic::INFO_SIZE && reply[0] == nic::OK => {
                let mut address = [0u8; nic::ADDRESS];
                address.copy_from_slice(&reply[1..=nic::ADDRESS]);
                Ok(Some(Info { address, link_up: reply[1 + nic::ADDRESS] != 0, offloads: reply[2 + nic::ADDRESS] }))
            }
            (length, _) if length > 0 && reply[0] != nic::OK => Err(NicError::Refused(reply[0])),
            _ => Err(NicError::Refused(nic::BAD_REQUEST)),
        }
    }

    pub fn stats(&self) -> Result<Stats, NicError> {
        let mut reply = [0u8; REPLY_MAX];
        let length = self.call(&[nic::STATS], &mut reply)?;
        Stats::from_bytes(&reply[1..1 + length]).ok_or(NicError::Refused(nic::BAD_REQUEST))
    }

    /// The groups whose frames the card takes from now on (K36), as
    /// well as this card's own and everyone's: IPv6's.
    pub fn groups(&self, groups: &[[u8; nic::ADDRESS]]) -> Result<(), NicError> {
        let mut request = [0u8; 1 + nic::GROUPS_MAX * nic::ADDRESS];
        request[0] = nic::GROUPS;
        let count = groups.len().min(nic::GROUPS_MAX);
        for (bytes, group) in request[1..].chunks_exact_mut(nic::ADDRESS).zip(&groups[..count]) {
            bytes.copy_from_slice(group);
        }
        let mut reply = [0u8; REPLY_MAX];
        self.call(&request[..1 + count * nic::ADDRESS], &mut reply).map(|_| ())
    }

    /// A request as raw bytes, answered or not - for checking what the
    /// driver makes of wrong ones.
    pub fn raw(&self, request: &[u8]) -> Result<(), NicError> {
        let mut reply = [0u8; REPLY_MAX];
        self.call(request, &mut reply).map(|_| ())
    }

    /// A message as raw bytes with no handle: a piece of a frame, or
    /// something that is not one.
    pub fn raw_piece(&self, message: &[u8]) -> Result<(), Error> {
        crate::send(self.requests, message, &[])
    }

    /// From now on every frame of these types (the two bytes after
    /// the addresses; at most `nic::LISTEN_TYPES_MAX`) that the card
    /// receives for this machine comes to the returned `Frames` - and
    /// no longer to whoever asked for them before. With no types: every
    /// frame of a type nobody asked for. When this returns, the driver
    /// is listening for them.
    pub fn listen(&self, types: &[u16]) -> Result<Frames, Error> {
        let mut request = [0u8; 1 + 2 * nic::LISTEN_TYPES_MAX];
        request[0] = nic::LISTEN;
        let count = types.len().min(nic::LISTEN_TYPES_MAX);
        for (bytes, kind) in request[1..].as_chunks_mut::<2>().0.iter_mut().zip(&types[..count]) {
            *bytes = kind.to_be_bytes();
        }
        let (ours, theirs) = crate::channel_create()?;
        match crate::send(self.requests, &request[..1 + 2 * count], &[theirs]) {
            Ok(()) => {
                let frames = Frames { channel: ours, way: Way::Messages(Assembler::new(), alloc::vec![0; abi::MESSAGE_MAX as usize]) };
                // LISTEN has no answer, so by itself it says nothing of
                // *when* the driver has taken it in. A question after
                // it does: the driver reads its requests in order. A
                // frame that arrives once this returns is not missed.
                match self.info() {
                    Ok(_) => Ok(frames),
                    Err(NicError::Unreachable(error)) => Err(error),
                    Err(NicError::Refused(_)) => Err(Error::InvalidArgument),
                }
            }
            Err(error) => {
                let _ = (crate::close(ours), crate::close(theirs));
                Err(error)
            }
        }
    }

    /// As `listen`, with both ways through shared rings (K54): the
    /// frames received come to the returned `Frames` from a ring, and
    /// `send` puts frames in the other. A driver that does not take
    /// rings: `listen`'s messages, both ways, as before.
    pub fn listen_ring(&mut self, types: &[u16]) -> Result<Frames, Error> {
        self.listen_ring_with(types, 0).map(|(frames, _)| frames)
    }

    /// As `listen_ring`, with up to `more` further rings to send through
    /// (K203 step 5; RING_SENDS_MAX at most), one for each thread that
    /// sends: as many as the driver took, perhaps none (an older driver,
    /// or one with messages only). The k-th's frames go out on the
    /// card's queue pair k.
    pub fn listen_ring_with(&mut self, types: &[u16], more: usize) -> Result<(Frames, Vec<SendRing>), Error> {
        self.listen_rings(types, more, 0, None, false).map(|listened| (listened.frames, listened.sends))
    }

    /// As `listen_ring_with`, with `receives` further rings of frames
    /// received (K228, k228-rest-1; RING_RECEIVES_MAX at most), one for
    /// each thread that receives - each with a doorbell channel of its
    /// own, as a `Frames` of its own: a TCP segment the card took in on
    /// queue pair p comes to the p mod (rings taken)-th, everything else
    /// to the first `Frames`. `steer`: the key the card is to steer
    /// connections by over them (RSS), if it can. A driver that takes no
    /// further receive rings (an older one): as `listen_ring_with`.
    /// `large`: rings of RING_CAPACITY_LARGE bytes each (net-fast-2), if
    /// the driver lays them out so; else of RING_CAPACITY.
    pub fn listen_rings(&mut self, types: &[u16], more: usize, receives: usize, steer: Option<&[u8; nic::RSS_KEY]>, large: bool) -> Result<Listened, Error> {
        let receives = receives.min(nic::RING_RECEIVES_MAX);
        // An error too goes on to the smaller rings: the larger memory
        // (some 4 MiB a card, zeroed) may be what could not be made.
        if large {
            if let Ok(Some(listened)) = self.listen_rings_once(types, more, receives, steer, nic::RING_CAPACITY_LARGE) {
                return Ok(listened);
            }
        }
        match self.listen_rings_once(types, more, receives, steer, nic::RING_CAPACITY)? {
            Some(listened) => Ok(listened),
            // Refused with further receive rings: asked again without.
            None if receives > 0 => match self.listen_rings_once(types, more, 0, None, nic::RING_CAPACITY)? {
                Some(listened) => Ok(listened),
                None => self.listen_messages(types),
            },
            None => self.listen_messages(types),
        }
    }

    /// A driver without rings closed both: messages, then.
    fn listen_messages(&mut self, types: &[u16]) -> Result<Listened, Error> {
        self.out = None;
        self.listen(types).map(|frames| Listened { frames, sends: Vec::new(), receives: Vec::new(), steered: false, capacity: 0 })
    }

    /// One LISTEN_RING, of rings of `capacity` bytes (RING_CAPACITY or
    /// RING_CAPACITY_LARGE): None if the driver did not take the rings,
    /// or laid them out at another size.
    fn listen_rings_once(&mut self, types: &[u16], more: usize, receives: usize, steer: Option<&[u8; nic::RSS_KEY]>, capacity: usize) -> Result<Option<Listened>, Error> {
        let more = more.min(nic::RING_SENDS_MAX);
        let large = capacity == nic::RING_CAPACITY_LARGE;
        let (capacity, asked_capacity, said_taken) = if large { (capacity, capacity as u32, nic::RING_TAKEN_LARGE) } else { (nic::RING_CAPACITY, 0, nic::RING_TAKEN) };
        let memory = crate::memory_create(nic::ring_receive_at_of(capacity, more, receives) as u64)?;
        let base = match crate::memory_map(memory, true) {
            Ok(base) => base,
            Err(error) => {
                let _ = crate::close(memory);
                return Err(error);
            }
        };
        let mapping = Arc::new(Mapping(base));
        // The rings' size asked (net-fast-2), written before the driver
        // has the memory.
        // SAFETY: a header word, 4-aligned (checked above), inside the
        // fresh mapping; nobody else has the memory yet.
        unsafe { (*(base.add(nic::RING_CAPACITY_AT) as *const AtomicU32)).store(asked_capacity, Ordering::Relaxed) };
        // Steering asked (K228): over the receive rings, by `steer`'s key
        // - written before the driver has the memory.
        if let (Some(key), 2..) = (steer, receives) {
            // SAFETY: the header's words and the key's bytes, inside the
            // fresh mapping (RING_STEERED_AT + 4 <= RING_IN, checked
            // above); nobody else has the memory yet.
            unsafe {
                (*(base.add(nic::RING_STEER_AT) as *const AtomicU32)).store(receives as u32, Ordering::Relaxed);
                core::ptr::copy_nonoverlapping(key.as_ptr(), base.add(nic::RING_KEY_AT), nic::RSS_KEY);
            }
        }
        // A doorbell channel for each further receive ring: ours to wait
        // on, theirs for the driver.
        let mut bells: Vec<(Handle, Handle)> = Vec::new();
        for _ in 0..receives {
            match crate::channel_create() {
                Ok(pair) => bells.push(pair),
                Err(error) => {
                    for (ours, theirs) in bells {
                        let _ = (crate::close(ours), crate::close(theirs));
                    }
                    let _ = crate::close(memory);
                    return Err(error);
                }
            }
        }
        let close_bells = |bells: &[(Handle, Handle)]| {
            for &(ours, _) in bells {
                let _ = crate::close(ours);
            }
        };
        let mut request = [0u8; 1 + 2 * nic::LISTEN_TYPES_MAX];
        request[0] = nic::LISTEN_RING;
        let count = types.len().min(nic::LISTEN_TYPES_MAX);
        for (bytes, kind) in request[1..].as_chunks_mut::<2>().0.iter_mut().zip(&types[..count]) {
            *bytes = kind.to_be_bytes();
        }
        let (ours, theirs) = match crate::channel_create() {
            Ok(pair) => pair,
            Err(error) => {
                for &(ours, theirs) in &bells {
                    let _ = (crate::close(ours), crate::close(theirs));
                }
                let _ = crate::close(memory);
                return Err(error);
            }
        };
        // The memory and the bells' far ends go to the driver; the
        // mapping here keeps the memory.
        let mut handed = alloc::vec![theirs, memory];
        handed.extend(bells.iter().map(|&(_, theirs)| theirs));
        if let Err(error) = crate::send(self.requests, &request[..1 + 2 * count], &handed) {
            for handle in handed {
                let _ = crate::close(handle);
            }
            let _ = crate::close(ours);
            close_bells(&bells);
            return Err(error);
        }
        // As listen's: the answer to a question after it says the
        // driver has taken the request in - and set RING_TAKEN, if it
        // took the rings.
        match self.info() {
            Ok(_) => {}
            Err(NicError::Unreachable(error)) => {
                let _ = crate::close(ours);
                close_bells(&bells);
                return Err(error);
            }
            Err(NicError::Refused(_)) => {
                let _ = crate::close(ours);
                close_bells(&bells);
                return Err(Error::InvalidArgument);
            }
        }
        // SAFETY: the mapping is `ring_memory(capacity)` bytes or more,
        // page-aligned, and kept by `mapping` while either side here uses
        // it; the word is 4-aligned and only ever reached atomically.
        let taken = unsafe { &*(base.add(nic::RING_TAKEN_AT) as *const AtomicU32) };
        if taken.load(Ordering::Acquire) != said_taken {
            // A driver without rings - or without further receive rings -
            // closed what it was given; one that laid them out at another
            // size than asked (an older driver, net-fast-2) has them, and
            // lets them go as this channel closes.
            let _ = crate::close(ours);
            close_bells(&bells);
            return Ok(None);
        }
        // SAFETY: as RING_TAKEN_AT's word: 4-aligned, inside, atomic.
        let sends_taken = unsafe { &*(base.add(nic::RING_SENDS_AT) as *const AtomicU32) };
        let took = (sends_taken.load(Ordering::Acquire) as usize).min(more);
        // SAFETY: RING_IN and `ring_out(capacity)` are 64-aligned, and the
        // rings' bytes inside the mapping (abi::nic's layout, checked
        // against the ring crate's above, for both sizes). This program is the one consumer of
        // the frames in and the one producer of those out: the rings
        // are new, and the old ones' (a listen before) are let go here.
        let rings = unsafe { Consumer::new(base.add(nic::RING_IN), capacity).zip(Producer::new(base.add(nic::ring_out(capacity)), capacity)) };
        let Some((frames_in, frames_out)) = rings else {
            let _ = crate::close(ours);
            close_bells(&bells);
            return Err(Error::InvalidArgument);
        };
        // SAFETY: as RING_TAKEN_AT's words: 4-aligned, inside, atomic.
        let (receives_taken, steered) = unsafe { (&*(base.add(nic::RING_RECEIVES_AT) as *const AtomicU32), &*(base.add(nic::RING_STEERED_AT) as *const AtomicU32)) };
        let took_receives = (receives_taken.load(Ordering::Acquire) as usize).min(receives);
        let steered = steered.load(Ordering::Acquire) == 1;
        let mut further = Vec::new();
        for (j, &(bell, _)) in bells.iter().enumerate() {
            // SAFETY: each further receive ring the driver took lies at
            // `ring_receive_at_of(capacity, more, j)`, 64-aligned, inside the memory
            // made above for `receives` of them; this program is its one
            // consumer (the `Frames` is handed to one thread).
            let consumer = if j < took_receives { unsafe { Consumer::new(base.add(nic::ring_receive_at_of(capacity, more, j)), capacity) } } else { None };
            match consumer {
                Some(frames_in) => further.push(Frames { channel: bell, way: Way::Ring { frames_in, _mapping: Arc::clone(&mapping) } }),
                None => {
                    let _ = crate::close(bell);
                }
            }
        }
        // SAFETY: each further ring the driver took lies at
        // `ring_send_at_of(capacity, k)`, 64-aligned, inside the memory made above for
        // `more` of them; this program is its one producer (the
        // `SendRing` is handed to one thread).
        let sends: Option<Vec<SendRing>> = (0..took)
            .map(|k| {
                // SAFETY: as said above - ring k at `ring_send_at_of(capacity, k)`, inside
                // the memory made for `more` rings, 64-aligned; one producer.
                let producer = unsafe { Producer::new(base.add(nic::ring_send_at_of(capacity, k)), capacity) }?;
                Some(SendRing { producer, requests: self.requests, sent: Arc::clone(&self.sent_more), _mapping: Arc::clone(&mapping) })
            })
            .collect();
        // Frames sent from now on go to the new driver's ring, and a
        // frame half sent in pieces to the old one is forgotten.
        self.out = Some((frames_out, Arc::clone(&mapping)));
        self.torn = false;
        let frames = Frames { channel: ours, way: Way::Ring { frames_in, _mapping: mapping } };
        Ok(Some(Listened { frames, sends: sends.unwrap_or_default(), receives: further, steered: steered && took_receives >= 2, capacity }))
    }

    /// Sends one frame: destination, source, type, payload - 14 to
    /// 1514 bytes. No answer comes. QueueFull if the driver is not
    /// keeping up: the frame was not sent, and may be offered again.
    pub fn send(&mut self, frame: &[u8]) -> Result<(), Error> {
        self.send_hinted(frame, None)
    }

    /// As `send`, with a HINT for the card (K58): its checksum is the
    /// card's to finish, and perhaps the segment (up to SEGMENTED_MAX
    /// bytes then - or SEGMENTED_LARGE through the rings, K228 step 2:
    /// `takes_large`) the card's to cut up - only what `info` says the
    /// card does.
    pub fn send_hinted(&mut self, frame: &[u8], hint: Option<nic::Hint>) -> Result<(), Error> {
        let sent = self.push(frame, hint);
        if sent.is_ok() {
            self.sent += 1;
        }
        sent
    }

    /// Whether a segment of up to SEGMENTED_LARGE bytes may be sent to
    /// this card (K228 step 2): its `offloads` (from `info`) say it takes
    /// them, and frames go to it through the rings - through messages a
    /// segment stays SEGMENTED_MAX, and a driver started again may not
    /// have taken the rings.
    pub fn takes_large(&self, offloads: u8) -> bool {
        let segments = nic::OFFLOAD_SEGMENT | nic::OFFLOAD_SEGMENT_LARGE;
        self.out.is_some() && offloads & segments == segments
    }

    /// The frames handed to the driver so far (K209: what `netinfo`
    /// shows as an interface's frames out).
    pub fn sent(&self) -> u64 {
        self.sent + self.sent_more.load(Ordering::Relaxed)
    }

    fn push(&mut self, frame: &[u8], hint: Option<nic::Hint>) -> Result<(), Error> {
        if let Some((ring, _)) = &mut self.out {
            return push_ring(ring, self.requests, frame, hint);
        }
        // Longer than a driver takes in messages: refused before any
        // piece goes (K228 step 2: only the rings carry SEGMENTED_LARGE).
        if frame.len() > nic::SEGMENTED_MAX {
            return Err(Error::InvalidArgument);
        }
        if self.torn {
            crate::send(self.requests, &[nic::DROP], &[])?;
            self.torn = false;
        }
        if let Some(hint) = hint {
            crate::send(self.requests, &hint.to_message(), &[])?;
        }
        // A frame in PIECE_MAX pieces, a buffer for one on the stack; a
        // segment the card cuts up in pieces as big as a message (K58),
        // its buffer on the heap: never MESSAGE_MAX on the stack of every
        // frame's send (MaK-WSL's bug 13: small stacks).
        let mut small = [0u8; 1 + nic::PIECE_MAX];
        let mut big = alloc::vec::Vec::new();
        let (message, most): (&mut [u8], usize) = if frame.len() > nic::FRAME_MAX {
            big.resize(abi::MESSAGE_MAX as usize, 0);
            (&mut big, abi::MESSAGE_MAX as usize - 1)
        } else {
            (&mut small, nic::PIECE_MAX)
        };
        for (n, (op, piece)) in nic::split_by(frame, most).enumerate() {
            message[0] = op;
            message[1..=piece.len()].copy_from_slice(piece);
            if let Err(error) = crate::send(self.requests, &message[..=piece.len()], &[]) {
                // Pieces already gone (the hint among them) are no frame
                // without this one.
                self.torn = n > 0 || hint.is_some();
                return Err(error);
            }
        }
        Ok(())
    }
}

/// What `Nic::listen_rings` gives: the frames, the further rings to
/// send through and the further rings of frames received (K203 step 5,
/// K228), as many of each as the driver took, and whether the card now
/// steers each connection's frames to one of those (RSS). And each
/// ring's size (RING_CAPACITY or RING_CAPACITY_LARGE; 0 with messages).
pub struct Listened {
    pub frames: Frames,
    pub sends: Vec<SendRing>,
    pub receives: Vec<Frames>,
    pub steered: bool,
    pub capacity: usize,
}

/// One frame into a ring of frames to send (K54), with its hint, and
/// the driver's doorbell rung if it said it sleeps.
fn push_ring(ring: &mut Producer, requests: Handle, frame: &[u8], hint: Option<nic::Hint>) -> Result<(), Error> {
    let hinted = hint.map(|hint| hint.to_message());
    let pushed = match &hinted {
        Some(message) => ring.push(nic::RING_HINTED, &[&message[1..], frame]),
        None => ring.push(0, &[frame]),
    };
    match pushed {
        Ok(()) => {
            if ring.wake_needed() {
                // A full channel holds doorbells enough already.
                match crate::send(requests, &[nic::RING_SEND], &[]) {
                    Ok(()) | Err(Error::QueueFull) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        }
        Err(ring::Error::Full) => Err(Error::QueueFull),
        Err(ring::Error::TooLong) => Err(Error::InvalidArgument),
        // The driver's position is wrong: the ring is not to be
        // trusted - frames are lost until the driver is listened to
        // again.
        Err(ring::Error::Broken) => Err(Error::PeerClosed),
    }
}

/// A further ring of frames to send (K203 step 5): one thread's own, so
/// that the threads that send never share a ring or a lock. Its frames
/// go out on the card's queue pair of its number. Kept until the
/// listener's next `listen_ring_with`, or the driver's end: then frames
/// pushed are lost (the ring fills, QueueFull), as on any wire.
pub struct SendRing {
    producer: Producer,
    requests: Handle,
    sent: Arc<AtomicU64>,
    _mapping: Arc<Mapping>,
}

impl SendRing {
    /// As `Nic::send_hinted`, through this ring.
    pub fn send_hinted(&mut self, frame: &[u8], hint: Option<nic::Hint>) -> Result<(), Error> {
        let sent = push_ring(&mut self.producer, self.requests, frame, hint);
        if sent.is_ok() {
            self.sent.fetch_add(1, Ordering::Relaxed);
        }
        sent
    }
}

/// The frames the card receives, as they arrive.
pub struct Frames {
    channel: Handle,
    way: Way,
}

/// How they arrive: in pieces in messages, or whole through a ring (K54),
/// the channel only for doorbells.
enum Way {
    /// The assembler, and the buffer each piece is received into - on the
    /// heap, once (MaK-WSL's bug 13): a receive buffer as big as a
    /// message, never on the stack of every frame's read.
    Messages(Assembler, alloc::vec::Vec<u8>),
    Ring { frames_in: Consumer, _mapping: Arc<Mapping> },
}

impl Frames {
    /// The channel the frames arrive on, to wait on together with
    /// other things (`object_wait`).
    pub fn channel(&self) -> Handle {
        self.channel
    }

    /// The next frame, copied to the start of `frame`; its length. None
    /// if none has come by tick `deadline`. PeerClosed: the driver has
    /// stopped, or someone else listens now.
    pub fn next_until(&mut self, frame: &mut [u8; nic::FRAME_MAX], deadline: u64) -> Result<Option<usize>, Error> {
        Ok(self.next_checked_until(frame, deadline)?.map(|(length, _)| length))
    }

    /// Whether a frame may be read now without waiting: a message (or
    /// the driver gone), or one in the ring. To wait on `channel` with
    /// other things, ask `sleep` first.
    pub fn ready(&self) -> bool {
        let Way::Ring { frames_in, .. } = &self.way else {
            return matches!(crate::poll(&[self.channel]), Ok(Some(_)));
        };
        // Doorbells only wake: taken off the channel here, so that one
        // left over neither counts as a frame nor wakes a wait later.
        let mut doorbell = [0u8; 8];
        loop {
            if frames_in.pending() {
                return true;
            }
            if !matches!(crate::poll(&[self.channel]), Ok(Some(_))) {
                return false;
            }
            if crate::receive(self.channel, &mut doorbell, &mut []).is_err() {
                // The driver gone: `next_checked_until` says so.
                return true;
            }
        }
    }

    /// Whether a frame is in the ring (K54) - no system call: what comes
    /// on the channel (a doorbell, the driver gone) is for whoever waits
    /// on it to see. Never for frames in messages.
    pub fn pending(&self) -> bool {
        match &self.way {
            Way::Ring { frames_in, .. } => frames_in.pending(),
            Way::Messages(..) => false,
        }
    }

    /// Before waiting on `channel` (with other things): false if a frame
    /// is already in the ring - do not wait. True: wait; the driver rings
    /// the doorbell for the next. `awake` after the wait, either way.
    pub fn sleep(&self) -> bool {
        match &self.way {
            Way::Ring { frames_in, .. } => frames_in.sleep(),
            Way::Messages(..) => true,
        }
    }

    pub fn awake(&self) {
        if let Way::Ring { frames_in, .. } = &self.way {
            frames_in.awake();
        }
    }

    /// Whether the frames come through rings (K54).
    pub fn ringed(&self) -> bool {
        matches!(self.way, Way::Ring { .. })
    }

    /// As `next_until`, and whether the card checked the frame's
    /// checksums and found them right (K58: CHECKED). Into `frame`, of
    /// any length: through the rings a frame as long as it holds - up to
    /// JOINED_MAX from a card that joins segments (K228 step 3), longer
    /// ones skipped; through messages FRAME_MAX at most.
    pub fn next_checked_until(&mut self, frame: &mut [u8], deadline: u64) -> Result<Option<(usize, bool)>, Error> {
        let (assembler, message) = match &mut self.way {
            Way::Messages(assembler, message) => (assembler, message),
            Way::Ring { frames_in, .. } => return next_from_ring(frames_in, self.channel, frame, deadline),
        };
        loop {
            let n = match crate::receive_until(self.channel, message, &mut [], deadline) {
                Ok((n, _)) => n,
                Err(Error::TimedOut) => return Ok(None),
                Err(error) => return Err(error),
            };
            // (A frame too long is the driver's mistake, not a frame.)
            if let (Fed::Frame(whole), _, checked) = assembler.feed_with(&message[..n]) {
                if whole.len() <= nic::FRAME_MAX {
                    if let Some(room) = frame.get_mut(..whole.len()) {
                        room.copy_from_slice(whole);
                        return Ok(Some((whole.len(), checked)));
                    }
                }
            }
        }
    }
}

/// The next frame from the ring (K54), waiting until `deadline` for the
/// doorbell if there is none. PeerClosed: the driver has gone - or its
/// ring is not to be trusted, which comes to the same: listen again.
fn next_from_ring(frames_in: &mut Consumer, channel: Handle, frame: &mut [u8], deadline: u64) -> Result<Option<(usize, bool)>, Error> {
    let mut doorbell = [0u8; 8];
    loop {
        match frames_in.next(frame) {
            Ok(Some((tag, length))) => return Ok(Some((length, tag & nic::RING_CHECKED != 0))),
            Ok(None) => {}
            // (Longer than the room: the driver's mistake, or a joined
            // segment for a listener with a frame's room - skipped.)
            Err(ring::Error::TooLong) => continue,
            Err(_) => return Err(Error::PeerClosed),
        }
        // A doorbell, or the driver gone: seen without waiting.
        if matches!(crate::poll(&[channel]), Ok(Some(_))) {
            crate::receive(channel, &mut doorbell, &mut [])?;
            continue;
        }
        if !frames_in.sleep() {
            continue;
        }
        let rung = crate::receive_until(channel, &mut doorbell, &mut [], deadline);
        frames_in.awake();
        match rung {
            Ok(_) => {}
            Err(Error::TimedOut) => return Ok(None),
            Err(error) => return Err(error),
        }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        let _ = crate::close(self.channel);
    }
}
