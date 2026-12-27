//! The network card service: the card protocol (`abi::nic`), served.
//!
//! Every network card driver answers the same requests on the same
//! channel, so that the network stack - and the card's tests - cannot
//! tell which driver is behind it: `nic` for a virtio card, `e1000` for
//! an Intel one. What differs is only how frames get between the wire
//! and memory; that is a driver's `Card`. Everything else lives here,
//! once:
//!
//!   - who listens for which kind of frame (`abi::nic::Listeners`), and
//!     handing each arriving frame to its listener, in pieces;
//!   - assembling a frame to send from a client's pieces;
//!   - the questions (INFO, STATS) and the watchdog's test (STALL);
//!   - waiting: for the card's interrupt, for a client, or - with no
//!     interrupt - a tick at a time.
//!
//! What this service knows about a frame is its first six bytes - who
//! it is for - and the two that say what kind of thing is in it. A
//! frame for another card is dropped here (an emulated virtio card
//! hands over everything on the wire). The kind decides who gets it:
//! the network stack listens for IPv4 and ARP, the card's test for its
//! own kind, without either disturbing the other.
//!
//! No listener is ever waited for. A frame that arrives when no one
//! listens, or when the listener's queue is full, is dropped and
//! counted: the next one may be for someone who is keeping up. A
//! network loses frames anyway, and everything built on one copes.
//!
//! The card is waited for: while it has no room for another frame, no
//! more requests are read. They stay in the channel, and when that is
//! full the client is told so (QueueFull) - the client that sends
//! faster than the wire takes is the one that waits.
//!
//! A listener may instead take its frames through shared rings (K54,
//! LISTEN_RING): memory both map, a ring of the frames it gets and one
//! of the frames it sends, and no message for a frame - only a doorbell,
//! when the other side has said it sleeps. A ring that is full drops
//! the frame, as a full channel does; one to send waits in its ring
//! while the card has no room, as pieces wait in the channel. A
//! listener whose threads each send (net's shards, K203 step 5) brings
//! further rings of frames to send in the same memory, one a thread:
//! the k-th's frames go out on the card's queue pair k
//! (`Card::send_on_pair`).

use core::sync::atomic::{AtomicU32, Ordering};

use abi::nic::{self, Assembler, Fed, Hint, Listeners, Stats};
use ring::{Consumer, Producer};

use crate::{println, Error, Handle};

/// A network card, as a driver drives it.
pub trait Card {
    /// Its Ethernet address.
    fn address(&self) -> [u8; nic::ADDRESS];
    /// Whether it has a link: a cable, and something at the other end.
    fn link_up(&mut self) -> bool;
    /// Every frame the card has received since the last call, in order,
    /// to `pass` - the frame (without anything the card puts in front
    /// of it), or None for one that could not be used, and whether the
    /// card checked its checksums and found them right (K58). Each
    /// buffer goes back to the card after `pass` has seen it.
    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool));
    /// Puts `frame` (FRAME_MIN to FRAME_MAX bytes: checked before this
    /// is called) on the wire, filled up to WIRE_MIN. False if the card
    /// has no room.
    fn send(&mut self, frame: &[u8]) -> bool;
    /// What the card does itself (abi::nic's OFFLOAD_ bits, K58).
    fn offloads(&self) -> u8 {
        0
    }
    /// As `send`, with a HINT (K58): the checksum the card is to finish,
    /// and perhaps the segment it is to cut up (a frame of up to
    /// SEGMENTED_MAX then, or SEGMENTED_LARGE through the rings to a card
    /// that says OFFLOAD_SEGMENT_LARGE). A card that cannot: the checksum finished
    /// here, in software, and a segment refused - the client was told
    /// what the card does, and should not have sent one.
    fn send_hinted(&mut self, frame: &[u8], hint: Hint) -> bool {
        if hint.segment != 0 || frame.len() > nic::FRAME_MAX {
            return false;
        }
        let mut copy = [0u8; nic::FRAME_MAX];
        copy[..frame.len()].copy_from_slice(frame);
        hint.finish(&mut copy[..frame.len()]) && self.send(&copy[..frame.len()])
    }
    /// As `send` or `send_hinted`, on the card's queue pair `pair`
    /// (modulo its pairs) - a frame from a client's further ring of
    /// frames to send (K203 step 5: a ring a thread, a pair a ring). A
    /// card with one queue: `send` or `send_hinted`.
    fn send_on_pair(&mut self, pair: usize, frame: &[u8], hint: Option<Hint>) -> bool {
        let _ = pair;
        match hint {
            Some(hint) => self.send_hinted(frame, hint),
            None => self.send(frame),
        }
    }
    /// Takes back what the card has finished sending.
    fn take_sent(&mut self);

    /// The groups whose frames the card is to take (K36). A card that
    /// takes every frame on the wire (virtio's) need do nothing: the
    /// driver keeps back those of other groups itself.
    fn set_groups(&mut self, groups: &[[u8; nic::ADDRESS]]) {
        let _ = groups;
    }
    /// True if the card has no room for another frame - and then, if it
    /// interrupts, it has been asked to say when it has.
    fn transmit_full(&mut self) -> bool;
    /// After an interrupt: tells the card it was seen.
    fn interrupt_seen(&mut self);
    /// Why the card will send nothing more, if it will not
    /// (virtio-reset-1): asked only once it has kept every transmit
    /// buffer for GONE_WRONG_AFTER, and then at most that often - a
    /// virtio card's NEEDS_RESET, which QEMU sets when a buffer it was
    /// given is one it refuses, and after which it stops its queue for
    /// good. The service then ends (`device::DEVICE_BROKEN`), and init
    /// starts the driver afresh, which starts the card over. None: as
    /// far as it can tell, it is only busy.
    fn gone_wrong(&mut self) -> Option<&'static str> {
        None
    }
    /// Whether the card is put to sleep when its service ends (K83,
    /// m7-power-1): then the service catches SIGTERM (`service stop`,
    /// shutdown) and, at that or when no clients are left, calls
    /// `sleep` before it returns.
    fn sleeps_at_end(&self) -> bool {
        false
    }
    /// The card made quiet and put in a low-power state, as the service
    /// ends: what was done, for the log.
    fn sleep(&mut self) -> alloc::string::String {
        alloc::string::String::new()
    }

    /// Runtime power management (K83, big-pm-1): ticks without a frame
    /// in or out before the card is put to sleep while the service runs
    /// (`idle_sleep`); 0, the default, for never.
    fn idle_after(&self) -> u64 {
        0
    }
    /// Whether the card holds nothing a client gave it to send - only
    /// then is it put to sleep.
    fn idle_now(&mut self) -> bool {
        true
    }
    /// The card quieted and put in a low-power state (D3hot), the
    /// service still running: what was done (`IdleSleep`).
    fn idle_sleep(&mut self) -> IdleSleep {
        IdleSleep::Refused(alloc::string::String::from("it does not sleep while running"))
    }
    /// The card back in D0 and set up again for a use - its interrupts
    /// as before, the groups `groups` taken (K36) - and its link waited
    /// for: what was done, or why it could not be (the service then
    /// ends, DEVICE_BROKEN, and init starts the driver afresh).
    fn idle_wake(&mut self, groups: &[[u8; nic::ADDRESS]]) -> Result<alloc::string::String, alloc::string::String> {
        let _ = groups;
        Err(alloc::string::String::from("it does not sleep while running"))
    }
}

/// What `Card::idle_sleep` did (K83, big-pm-1).
pub enum IdleSleep {
    /// Asleep: what was done, for the log.
    Asleep(alloc::string::String),
    /// It cannot sleep, and is as it was (set up again): why. It is not
    /// asked again.
    Refused(alloc::string::String),
    /// It could not sleep and would not start again: why. The service
    /// ends (DEVICE_BROKEN), as for a card that will not wake.
    Broken(alloc::string::String),
}

/// K83 (big-pm-1): the card back from its runtime sleep, for `why` - or
/// the code the service ends with, if it would not come back.
fn idle_wake(card: &mut impl Card, name: &str, idle: &mut devices::runtime_pm::Idle, groups: &[[u8; nic::ADDRESS]], why: &str) -> Result<(), i64> {
    match card.idle_wake(groups) {
        Ok(what) => {
            idle.woke(crate::ticks());
            println!("[{name}] woken by {why}: {what} (wake {})", idle.wakes);
            Ok(())
        }
        Err(what) => {
            println!("[{name}] the card would not wake: {what}; ending, to be started afresh");
            Err(crate::device::DEVICE_BROKEN)
        }
    }
}

/// How long the card must have had no room to send before it is asked
/// whether it has gone wrong (`Card::gone_wrong`), and how often after:
/// a second. Its status is a register read - an exit to the hypervisor
/// on a VM - not made while frames go out.
pub const GONE_WRONG_AFTER: u64 = abi::TICKS_PER_SECOND;

/// A listener's rings (K54): the frames it gets, and the frames it sends.
struct Rings {
    /// The listener: its channel, where the doorbells go.
    who: Handle,
    memory: Handle,
    base: *mut u8,
    frames_in: Producer,
    frames_out: Consumer,
    /// The further rings of frames to send (K203 step 5), the k-th's
    /// frames for queue pair k.
    sends: alloc::vec::Vec<Consumer>,
}

impl Rings {
    /// The rings in `memory`, mapped and said taken (RING_TAKEN) - or
    /// None, and the memory let go, if it is not RING_MEMORY bytes of
    /// fresh rings.
    fn take(who: Handle, memory: Handle) -> Option<Rings> {
        let size = crate::memory_size(memory).unwrap_or(0);
        let big_enough = size >= nic::RING_MEMORY as u64;
        // Further rings to send through (K203 step 5): as many as fit
        // whole, RING_SENDS_MAX at most.
        let more = (size.saturating_sub(nic::RING_MEMORY as u64) / nic::RING_SEND_SIZE as u64).min(nic::RING_SENDS_MAX as u64) as usize;
        let base = if big_enough { crate::memory_map(memory, true).ok() } else { None };
        let Some(base) = base else {
            let _ = crate::close(memory);
            return None;
        };
        // SAFETY: the mapping is RING_MEMORY bytes or more (its size,
        // above), page-aligned, and kept until `release`. RING_TAKEN_AT
        // is 4-aligned, and both sides reach that word only atomically.
        let taken = unsafe { &*(base.add(nic::RING_TAKEN_AT) as *const AtomicU32) };
        // SAFETY: as RING_TAKEN_AT's: 4-aligned, inside, only atomic.
        let sends_taken = unsafe { &*(base.add(nic::RING_SENDS_AT) as *const AtomicU32) };
        // SAFETY: each further ring's `ring::size(RING_CAPACITY)` bytes at
        // `ring_send_at(k)` (64-aligned) lie inside the mapping, for k
        // below `more` (from its size, above); this driver is their one
        // consumer, as for RING_OUT.
        let sends: Option<alloc::vec::Vec<Consumer>> = (0..more).map(|k| unsafe { Consumer::new(base.add(nic::ring_send_at(k)), nic::RING_CAPACITY) }).collect();
        // SAFETY: RING_IN and RING_OUT are 64-aligned, and each ring's
        // `ring::size(RING_CAPACITY)` bytes lie inside the mapping (the
        // layout's sums, RING_MEMORY at most). This driver is the one
        // producer of the frames in, and the one consumer of those out:
        // the client's channel is its own, and a second LISTEN_RING
        // brings another memory object.
        let rings = unsafe {
            Producer::new(base.add(nic::RING_IN), nic::RING_CAPACITY).zip(Consumer::new(base.add(nic::RING_OUT), nic::RING_CAPACITY))
        };
        match rings {
            // Fresh: never taken before (a client's mistake, or a test).
            Some((frames_in, frames_out)) if taken.load(Ordering::Acquire) == 0 && sends.is_some() => {
                let sends = sends.unwrap_or_default();
                // (Said before RING_TAKEN, which the client reads first.)
                sends_taken.store(sends.len() as u32, Ordering::Release);
                taken.store(nic::RING_TAKEN, Ordering::Release);
                Some(Rings { who, memory, base, frames_in, frames_out, sends })
            }
            _ => {
                let _ = crate::memory_unmap(base);
                let _ = crate::close(memory);
                None
            }
        }
    }

    /// The memory let go: unmapped and closed. (The channel is the
    /// listener's, closed with it.)
    fn release(self) {
        let _ = crate::memory_unmap(self.base);
        let _ = crate::close(self.memory);
    }
}

/// What the service keeps besides the card.
struct Service {
    stats: Stats,
    /// Who gets the frames that arrive: by the type of each.
    listeners: Listeners<Handle, { nic::LISTENERS_MAX }>,
    /// The listeners that take their frames through rings (K54).
    rings: [Option<Rings>; nic::LISTENERS_MAX],
    /// The frame a client is sending, as its pieces arrive.
    outgoing: Assembler,
    /// A frame to send, out of a ring: its hint's bytes and the frame.
    from_ring: alloc::vec::Vec<u8>,
    /// Frames to send until the driver dies in one (K82), 0 for never.
    crash_in: u64,
    /// The groups whose frames are taken (K36).
    groups: alloc::vec::Vec<[u8; nic::ADDRESS]>,
    /// The longest frame the card hands over: FRAME_MAX, or JOINED_MAX
    /// for a card that joins segments (K228 step 3, OFFLOAD_JOINED).
    longest: usize,
}

// A joined frame fits one record of a listener's ring (K228 step 3).
const _: () = assert!(ring::record_max(nic::RING_CAPACITY) >= nic::JOINED_MAX);

/// Sends one whole frame a client gave, from its pieces or its ring.
/// True if it was the frame the driver is to die in (K82, CRASH): it is
/// not sent, and the caller dies.
fn send_frame(stats: &mut Stats, crash_in: &mut u64, card: &mut impl Card, frame: &[u8], hint: Option<Hint>) -> bool {
    send_frame_on(stats, crash_in, card, None, frame, hint)
}

/// As `send_frame`, on queue pair `pair` if one is named (K203 step 5).
fn send_frame_on(stats: &mut Stats, crash_in: &mut u64, card: &mut impl Card, pair: Option<usize>, frame: &[u8], hint: Option<Hint>) -> bool {
    if *crash_in > 0 {
        *crash_in -= 1;
        if *crash_in == 0 {
            return true;
        }
    }
    let fits = match hint {
        Some(_) => frame.len() >= nic::FRAME_MIN,
        None => (nic::FRAME_MIN..=nic::FRAME_MAX).contains(&frame.len()),
    };
    let sent = fits
        && match (pair, hint) {
            (Some(pair), hint) => card.send_on_pair(pair, frame, hint),
            (None, Some(hint)) => card.send_hinted(frame, hint),
            (None, None) => card.send(frame),
        };
    if sent {
        stats.sent += 1;
    } else {
        stats.refused += 1;
    }
    false
}

/// How a ring of frames to send was left by `drain`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Drained {
    /// Empty, or the card full.
    Done,
    /// The frame the driver is to die in (K82).
    Die,
    /// Its positions are wrong: not to be trusted.
    Broken,
}

/// Sends the frames in `ring` while the card has room: on queue pair
/// `pair` (a further ring, K203 step 5), or None for the pair each
/// frame's connection hashes to (RING_OUT).
fn drain(ring: &mut Consumer, pair: Option<usize>, from_ring: &mut [u8], stats: &mut Stats, crash_in: &mut u64, card: &mut impl Card) -> Drained {
    while !card.transmit_full() {
        let (tag, length) = match ring.next(from_ring) {
            Ok(Some(record)) => record,
            Ok(None) => break,
            Err(ring::Error::TooLong) => {
                stats.refused += 1;
                continue;
            }
            Err(_) => return Drained::Broken,
        };
        let record = &from_ring[..length];
        let (hint, frame) = if tag & nic::RING_HINTED != 0 && length >= Hint::SIZE {
            let mut message = [nic::HINT; 1 + Hint::SIZE];
            message[1..].copy_from_slice(&record[..Hint::SIZE]);
            (Hint::from_message(&message), &record[Hint::SIZE..])
        } else {
            (None, record)
        };
        if send_frame_on(stats, crash_in, card, pair, frame, hint) {
            return Drained::Die;
        }
    }
    Drained::Done
}

/// Lets go of `who`'s rings, if it had any.
fn release_rings(rings: &mut [Option<Rings>], who: Handle) {
    for slot in rings {
        if slot.as_ref().is_some_and(|r| r.who == who) {
            if let Some(r) = slot.take() {
                r.release();
            }
        }
    }
}

impl Service {
    /// One frame from the card: passed on, or dropped and counted.
    fn arrived(&mut self, frame: Option<&[u8]>, checked: bool, address: &[u8; nic::ADDRESS]) {
        self.stats.received += 1;
        match frame {
            Some(frame) if (nic::FRAME_MIN..=self.longest).contains(&frame.len()) => {
                if nic::for_us(frame, address) || frame.get(..nic::ADDRESS).is_some_and(|to| self.groups.iter().any(|group| to == group)) {
                    self.pass_on(frame, checked);
                } else {
                    self.stats.not_ours += 1;
                }
            }
            // Not a frame at all: nothing to pass on.
            _ => self.stats.dropped += 1,
        }
    }

    /// Sends `frame` to whoever listens for frames of its type - its
    /// last piece CHECKED, if the card checked it (K58).
    fn pass_on(&mut self, frame: &[u8], checked: bool) {
        let Some(listener) = nic::frame_type(frame).and_then(|kind| self.listeners.find(kind)) else {
            self.stats.dropped += 1;
            return;
        };
        let to = listener.who;
        let rings = self.rings.iter_mut().flatten().find(|r| r.who == to);
        // A joined segment (K228 step 3) goes only through the rings: in
        // messages a frame is FRAME_MAX at most.
        if rings.is_none() && frame.len() > nic::FRAME_MAX {
            self.stats.dropped += 1;
            return;
        }
        if let Some(rings) = rings {
            let tag = if checked { nic::RING_CHECKED } else { 0 };
            let outcome = match rings.frames_in.push(tag, &[frame]) {
                Ok(()) if rings.frames_in.wake_needed() => match crate::send(to, &[nic::RING_READY], &[]) {
                    // A full channel holds doorbells enough already.
                    Ok(()) | Err(Error::QueueFull) => Ok(()),
                    Err(error) => Err(error),
                },
                Ok(()) => Ok(()),
                Err(ring::Error::Full) => Err(Error::QueueFull),
                // Too long cannot be (JOINED_MAX at most here, which a
                // record holds); broken: the listener's mistake, and the
                // end of it.
                Err(_) => Err(Error::PeerClosed),
            };
            match outcome {
                Ok(()) => self.stats.delivered += 1,
                Err(Error::QueueFull) => self.stats.dropped += 1,
                Err(_) => {
                    self.stats.dropped += 1;
                    self.listeners.remove(to);
                    release_rings(&mut self.rings, to);
                    let _ = crate::close(to);
                }
            }
            return;
        }
        // A frame of FRAME_MAX at most, in PIECE_MAX pieces (`nic::split`):
        // a piece's buffer, not a message's, on the stack of every frame
        // passed on (MaK-WSL's bug 13).
        let mut message = [0u8; 1 + nic::PIECE_MAX];
        let mut send = |op: u8, piece: &[u8]| {
            message[0] = op;
            message[1..=piece.len()].copy_from_slice(piece);
            crate::send(to, &message[..=piece.len()], &[])
        };
        let mut outcome = Ok(());
        if listener.torn {
            outcome = send(nic::DROP, &[]);
            listener.torn = outcome.is_err();
        }
        if outcome.is_ok() {
            for (n, (op, piece)) in nic::split(frame).enumerate() {
                // The card checked it (K58): said by the last piece.
                let op = if op == nic::LAST && checked { nic::CHECKED } else { op };
                outcome = send(op, piece);
                if outcome.is_err() {
                    listener.torn = n > 0;
                    break;
                }
            }
        }
        match outcome {
            Ok(()) => self.stats.delivered += 1,
            Err(Error::QueueFull) => self.stats.dropped += 1,
            // Gone (or a channel that cannot be sent on): nobody
            // listens any more.
            Err(_) => {
                self.stats.dropped += 1;
                self.listeners.remove(to);
                let _ = crate::close(to);
            }
        }
    }

    /// One message with no handle: a piece of a frame to send. True if
    /// that made the frame the driver is to die in (K82, CRASH): it is
    /// not sent, and the caller dies.
    fn piece(&mut self, card: &mut impl Card, message: &[u8]) -> bool {
        let (fed, hint, _) = self.outgoing.feed_with(message);
        match fed {
            Fed::Frame(whole) => send_frame(&mut self.stats, &mut self.crash_in, card, whole, hint),
            Fed::More => false,
            Fed::TooLong | Fed::NotAFrame => {
                self.stats.refused += 1;
                false
            }
        }
    }

    /// The frames waiting in the listeners' rings (K54), sent while the
    /// card has room: each listener's RING_OUT, and its further rings
    /// (K203 step 5), each on its queue pair. True if one was the frame
    /// to die in (K82).
    fn send_from_rings(&mut self, card: &mut impl Card) -> bool {
        for slot in &mut self.rings {
            let Some(rings) = slot else { continue };
            let mut drained = drain(&mut rings.frames_out, None, &mut self.from_ring, &mut self.stats, &mut self.crash_in, card);
            for (k, ring) in rings.sends.iter_mut().enumerate() {
                if drained != Drained::Done {
                    break;
                }
                drained = drain(ring, Some(k), &mut self.from_ring, &mut self.stats, &mut self.crash_in, card);
            }
            match drained {
                Drained::Done => {}
                Drained::Die => return true,
                // The client's mistake: its rings are given up, and it
                // is a listener no longer (it finds its channel closed,
                // and asks again).
                Drained::Broken => {
                    let who = rings.who;
                    self.listeners.remove(who);
                    if let Some(r) = slot.take() {
                        r.release();
                    }
                    let _ = crate::close(who);
                }
            }
        }
        false
    }

    /// Whether a ring holds a frame to send; if none does, each has
    /// been told this driver sleeps - a client that writes rings.
    fn rings_sleep(&self) -> bool {
        let mut asleep = true;
        for rings in self.rings.iter().flatten() {
            asleep &= rings.frames_out.sleep();
            for ring in &rings.sends {
                asleep &= ring.sleep();
            }
        }
        if !asleep {
            self.rings_awake();
        }
        asleep
    }

    /// Whether a listener's ring holds a frame to send (K83: one wakes a
    /// sleeping card).
    fn rings_pending(&self) -> bool {
        self.rings.iter().flatten().any(|rings| rings.frames_out.pending())
    }

    fn rings_awake(&self) {
        for rings in self.rings.iter().flatten() {
            rings.frames_out.awake();
            for ring in &rings.sends {
                ring.awake();
            }
        }
    }

    /// Answers one request that came with a reply channel; returns the
    /// reply's length in `reply`.
    ///
    /// `asleep`: the card is in its runtime sleep (K83, big-pm-1), with
    /// the link it had going there - said for INFO, its registers not
    /// read (they do not answer in D3hot), and groups kept for its wake.
    fn answer(&mut self, card: &mut impl Card, request: &[u8], reply: &mut [u8], asleep: Option<bool>) -> usize {
        match request {
            [nic::INFO] => {
                reply[0] = nic::OK;
                reply[1..=nic::ADDRESS].copy_from_slice(&card.address());
                reply[1 + nic::ADDRESS] = u8::from(asleep.unwrap_or_else(|| card.link_up()));
                reply[2 + nic::ADDRESS] = card.offloads();
                1 + nic::INFO_SIZE
            }
            [nic::STATS] => {
                reply[0] = nic::OK;
                reply[1..=Stats::SIZE].copy_from_slice(&self.stats.to_bytes());
                1 + Stats::SIZE
            }
            [nic::GROUPS, groups @ ..] => {
                let (groups, rest) = groups.as_chunks::<{ nic::ADDRESS }>();
                if !rest.is_empty() || groups.len() > nic::GROUPS_MAX || !groups.iter().all(nic::is_group) {
                    reply[0] = nic::BAD_REQUEST;
                    return 1;
                }
                self.groups = groups.to_vec();
                if asleep.is_none() {
                    card.set_groups(groups);
                }
                reply[0] = nic::OK;
                1
            }
            _ => {
                reply[0] = nic::BAD_REQUEST;
                1
            }
        }
    }
}

/// The test of a driver killed mid-I/O (K82): a frame whole and not
/// sent, frames before it perhaps still in the card's ring, no goodbye.
/// init restarts the driver; the stack's frames meanwhile are lost, as
/// on any wire, and TCP sends them again.
fn die_mid_send(name: &str) -> ! {
    println!("[{name}] dying mid-send, as asked: a frame not sent");
    // SAFETY: none - this is the test: a driver that faults mid-I/O.
    // Address 0 is never mapped.
    unsafe { core::ptr::read_volatile(core::ptr::null::<u8>()) };
    unreachable!("address 0 was read")
}

/// A stop-aware wait's answer as a plain wait's: SIGTERM as nothing
/// ready (the loop then sees `stop::asked`).
fn stopped(waited: Result<crate::stop::Waited, Error>) -> Result<Option<usize>, Error> {
    match waited? {
        crate::stop::Waited::Ready(n) => Ok(Some(n)),
        crate::stop::Waited::TimedOut | crate::stop::Waited::Stop => Ok(None),
    }
}

/// An Ethernet address, written the usual way.
pub struct Address(pub [u8; nic::ADDRESS]);

impl core::fmt::Display for Address {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        let a = self.0;
        write!(f, "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", a[0], a[1], a[2], a[3], a[4], a[5])
    }
}

/// Serves `card` on `requests` until no clients are left (0) or
/// something fails (6). `interrupt`: the card's, if it has one - else
/// it is polled, a tick at a time. `name` is the driver's, for its log
/// lines.
pub fn serve(card: &mut impl Card, name: &str, requests: Handle, interrupt: Option<Handle>) -> i64 {
    serve_lines(card, name, requests, interrupt.as_slice())
}

/// The most interrupt lines a card has here (K79): receive, transmit,
/// and the rest. (What e1000 asks for.)
pub const LINES_MAX: usize = 3;

/// The most lines `serve_lines` waits on (K228 step 4): a virtio card
/// with several queue pairs has an MSI-X entry for each queue - nic's
/// PAIRS_MOST pairs, two each.
pub const LINES_MOST: usize = 8;

/// As `serve`, for a card with several interrupt lines (K79: MSI-X
/// entries, each raised on a CPU of its own - receive on one, transmit
/// on another). Any of them is handled the same way: taken, the card
/// told, and both rings looked at.
pub fn serve_lines(card: &mut impl Card, name: &str, requests: Handle, lines: &[Handle]) -> i64 {
    assert!(lines.len() <= LINES_MOST);
    // What is waited on: the lines, then the requests.
    let mut watched = [0 as Handle; LINES_MOST + 1];
    watched[..lines.len()].copy_from_slice(lines);
    watched[lines.len()] = requests;
    let both = &watched[..=lines.len()];
    let mut service = Service {
        stats: Stats::default(),
        listeners: Listeners::new(),
        rings: core::array::from_fn(|_| None),
        outgoing: Assembler::new(),
        // A card that takes segments of SEGMENTED_LARGE through the
        // rings (K228 step 2) reads them whole; others SEGMENTED_MAX (a
        // longer record is refused, as ring::Error::TooLong).
        from_ring: alloc::vec![0; Hint::SIZE + if card.offloads() & nic::OFFLOAD_SEGMENT_LARGE != 0 { nic::SEGMENTED_LARGE } else { nic::SEGMENTED_MAX }],
        crash_in: 0,
        groups: alloc::vec::Vec::new(),
        longest: if card.offloads() & nic::OFFLOAD_JOINED != 0 { nic::JOINED_MAX } else { nic::FRAME_MAX },
    };
    let address = card.address();
    // On the heap (MaK-WSL's bug 13): 32 KiB off the service's stack.
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    // When to ask whether a card with no room to send has gone wrong
    // (virtio-reset-1).
    let mut stuck = virtio::Stuck::new(GONE_WRONG_AFTER);
    // K83 (m7-power-1): a card that sleeps at its end hears SIGTERM - its
    // waits below end with Stop then, and the card is put to sleep.
    let sleeps = card.sleeps_at_end() && crate::stop::catch() && crate::stop::serve_here();
    // K83 (big-pm-1): runtime power management - the card put to sleep
    // when no frame went in or out for its idle time, woken by the next
    // frame a client sends. `seen`: frames in and out so far, to tell a
    // use; `link`: the link it had going to sleep, INFO's answer then.
    let mut idle = devices::runtime_pm::Idle::new(card.idle_after(), crate::ticks());
    let mut seen = 0u64;
    let mut link = false;
    loop {
        // Asleep, with a frame to send in a client's ring: woken first.
        if idle.asleep() && service.rings_pending() {
            if let Err(code) = idle_wake(card, name, &mut idle, &service.groups, "a frame to send (a ring)") {
                return code;
            }
        }
        // While asleep its registers do not answer: nothing to look at.
        if !idle.asleep() {
            // What the card has done since the last look, first: frames
            // in, send buffers back. Before waiting again the card must
            // have been looked at *after* the interrupt was answered.
            card.receive(&mut |frame, checked| service.arrived(frame, checked, &address));
            card.take_sent();
            // And what the clients with rings have to send (K54).
            if service.send_from_rings(card) {
                die_mid_send(name);
            }
            if idle.enabled() {
                let now = crate::ticks();
                let count = service.stats.received.wrapping_add(service.stats.sent);
                if count != seen {
                    seen = count;
                    idle.used(now);
                }
                let busy = !card.idle_now();
                if idle.due(now, busy) {
                    link = card.link_up();
                    match card.idle_sleep() {
                        IdleSleep::Asleep(what) => {
                            idle.slept();
                            println!("[{name}] idle for {} s: {what} (sleep {})", card.idle_after() / abi::TICKS_PER_SECOND, idle.sleeps);
                        }
                        IdleSleep::Refused(why) => {
                            // Set up again by the driver: its groups too.
                            card.set_groups(&service.groups);
                            idle.give_up();
                            println!("[{name}] idle, but the card cannot sleep: {why} - not asked again");
                        }
                        IdleSleep::Broken(why) => {
                            println!("[{name}] the card could not sleep and will not start again: {why}; ending, to be started afresh");
                            return crate::device::DEVICE_BROKEN;
                        }
                    }
                } else if busy {
                    // Its time up with frames still held (a link down):
                    // looked at again a while later, not every tick.
                    idle.held(now, abi::TICKS_PER_SECOND);
                }
            }
        }

        // The card, or a client - or the card alone, while it has no
        // room for another frame to send. Without an interrupt the
        // card is asked again each tick (it polls): slower, and correct.
        // With room, and frames still in a ring (written since the
        // look above): the card and the clients only if they are ready
        // now, and round again.
        let full = !idle.asleep() && card.transmit_full();
        // The clock read only while full: not on every frame's turn.
        if stuck.ask(if full { crate::ticks() } else { 0 }, full) {
            if let Some(why) = card.gone_wrong() {
                println!("[{name}] the card will send nothing more: {why}; ending, to be started afresh");
                return crate::device::DEVICE_BROKEN;
            }
        }
        let pending = !full && !service.rings_sleep();
        // Awake with an idle time: woken at its end, to put it to sleep
        // (a tick on at least: a card still sending is looked at again).
        let until = idle.deadline().map(|at| at.max(crate::ticks() + 1));
        let ready = match lines {
            [_, ..] if pending => crate::poll(both),
            [] if pending => crate::poll(&[requests, requests]),
            // At most GONE_WRONG_AFTER: then the card is asked whether
            // it has gone wrong, above (virtio-reset-1) - a card that
            // stopped its queue raises nothing, and this waited for ever.
            [_, ..] if full && sleeps => stopped(crate::stop::wait_until(lines, crate::ticks() + GONE_WRONG_AFTER)),
            [_, ..] if full => crate::object_wait_until(lines, crate::ticks() + GONE_WRONG_AFTER),
            [_, ..] if sleeps => stopped(match until {
                Some(at) => crate::stop::wait_until(both, at),
                None => crate::stop::wait(both),
            }),
            [_, ..] => match until {
                Some(at) => crate::object_wait_until(both, at),
                None => crate::object_wait(both).map(Some),
            },
            [] if full => {
                crate::sleep(1);
                Ok(None)
            }
            [] if sleeps => stopped(crate::stop::wait_until(&[requests, requests], crate::ticks() + 1)),
            [] => crate::object_wait_until(&[requests, requests], crate::ticks() + 1),
        };
        service.rings_awake();
        if sleeps && crate::stop::asked() {
            println!("[{name}] stopping (SIGTERM): {}", if idle.asleep() { alloc::string::String::from("the card asleep already (idle)") } else { card.sleep() });
            return 0;
        }
        match ready {
            Ok(Some(n)) if n < lines.len() => {
                // Taken, so that the next one can come; answered, so
                // that the card lets go of its line. The card is looked
                // at above.
                if crate::interrupt_wait(lines[n]).is_err() {
                    return 6;
                }
                // (Asleep: another device's, on a shared pin.)
                if !idle.asleep() {
                    card.interrupt_seen();
                }
                continue;
            }
            Ok(Some(_)) => {}
            Ok(None) => continue,
            Err(_) => return 6,
        }

        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, count) = match crate::receive(requests, &mut message, &mut handles) {
            Ok(received) => received,
            Err(Error::PeerClosed) => {
                // No clients left, and none can come.
                if sleeps {
                    println!("[{name}] no clients left: {}", if idle.asleep() { alloc::string::String::from("the card asleep already (idle)") } else { card.sleep() });
                }
                return 0;
            }
            Err(error) => {
                println!("[{name}] cannot receive: {error:?}");
                return 6;
            }
        };
        let request = &message[..n];
        match (request.first().copied(), count) {
            // A doorbell (K54): frames to send in a ring - sent above,
            // the next time round.
            (Some(nic::RING_SEND), 0) if n == 1 => {}
            // A piece of a frame to send: no handle, no answer.
            (_, 0) => {
                if idle.asleep() {
                    if let Err(code) = idle_wake(card, name, &mut idle, &service.groups, "a frame to send") {
                        return code;
                    }
                }
                if service.piece(card, request) {
                    die_mid_send(name);
                }
            }
            // A new listener: for the frame types it names, in place
            // of whoever listened for them. (Closing a channel is how a
            // listener is told that it is one no longer.)
            (Some(nic::LISTEN), 1) => match nic::listen_types(&request[1..]) {
                Some((types, count)) => {
                    let rings = &mut service.rings;
                    service.listeners.add(handles[0], &types[..count], |ended| {
                        release_rings(rings, ended);
                        let _ = crate::close(ended);
                    });
                }
                None => {
                    let _ = crate::close(handles[0]);
                }
            },
            // A new listener with rings (K54): as LISTEN, its frames
            // through the memory it brought. Rings that cannot be taken:
            // both handles closed, and the client listens with messages.
            (Some(nic::LISTEN_RING), 2) => {
                let taken = match nic::listen_types(&request[1..]) {
                    Some(types) => Rings::take(handles[0], handles[1]).map(|rings| (types, rings)),
                    None => {
                        let _ = crate::close(handles[1]);
                        None
                    }
                };
                match taken {
                    Some(((types, count), rings)) => match service.rings.iter().position(Option::is_none) {
                        Some(free) => {
                            service.rings[free] = Some(rings);
                            let slots = &mut service.rings;
                            service.listeners.add(handles[0], &types[..count], |ended| {
                                release_rings(slots, ended);
                                let _ = crate::close(ended);
                            });
                        }
                        // (No room: there are as many as listeners.)
                        None => {
                            rings.release();
                            let _ = crate::close(handles[0]);
                        }
                    },
                    None => {
                        let _ = crate::close(handles[0]);
                    }
                }
            }
            // A question, with the channel to answer on.
            (_, 1) => {
                // The test of a driver that has stopped: answered first.
                let mut stall = 0;
                if n == 9 && request[0] == nic::STALL {
                    stall = u64::from_le_bytes(request[1..9].try_into().unwrap_or([0; 8]));
                }
                let length = if (1..=abi::STALL_MAX).contains(&stall) {
                    reply[0] = nic::OK;
                    1
                } else if let Some(frames) = nic::crash_count(request) {
                    service.crash_in = frames;
                    println!("[{name}] asked to die in the middle of sending frame {frames} from now");
                    reply[0] = nic::OK;
                    1
                } else {
                    stall = 0;
                    service.answer(card, request, &mut reply, idle.asleep().then_some(link))
                };
                let _ = crate::send(handles[0], &reply[..length], &[]);
                let _ = crate::close(handles[0]);
                if stall > 0 {
                    println!("[{name}] asked to stall: doing nothing for {stall} ticks");
                    crate::sleep(stall);
                    println!("[{name}] working again");
                }
            }
            // Anything else: not a request.
            _ => {
                for &handle in &handles[..count] {
                    let _ = crate::close(handle);
                }
            }
        }
    }
}
