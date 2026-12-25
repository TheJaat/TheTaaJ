//! A USB microphone's packets, from the bus driver's side (usb-mic-1,
//! K240).
//!
//! A microphone sends a packet every interval (1 ms at full speed) on
//! its isochronous IN endpoint: the frames it recorded in that time -
//! 48 at 48 kHz, 44 or 45 at 44.1 kHz, one more or less now and then
//! from a microphone running on its own clock. The host asks for each
//! packet with a TRB of its own (`Controller::queue_isoch_in`), and the
//! controller answers each with an event saying how many bytes did not
//! come: so each packet's length is known, and said to the class driver
//! (`Message::Heard`), which reads the packet from its place in the
//! sound buffer (`audio::record_place`).
//!
//! `Listener` keeps the packets asked for - a few milliseconds' worth
//! (`audio::record_queued`), the next asked for as each comes - and
//! numbers them from the recording's start, so the class driver can
//! tell a packet it was not told of (a `Heard` that could not be sent)
//! from one that came empty. A packet the controller could not read in
//! its interval (Missed Service), or whose event never came while later
//! ones did, is said as 0 bytes: silence in the recording, counted.
//!
//! Everything here is tested on the host against the simulated
//! controller (`tests/`): QEMU's `usb-audio` is a speaker only, so no
//! microphone has been booted.

use crate::audio::{self, HEARD_MAX, RECORD_QUEUED_MAX};
use crate::class::Message;
use crate::device::Microphone;
use crate::xhci::{code, Bus, Controller, Failure};

/// A microphone's recording, as the bus driver keeps it.
#[derive(Clone, Copy, Debug)]
pub struct Listener {
    pub slot: u8,
    pub dci: u8,
    /// The bytes asked for in each packet (`audio::record_packet`).
    pub packet: usize,
    /// How many are kept asked for (`audio::record_queued`).
    queued_most: usize,
    /// The packets asked for, oldest first: each one's TRB and number.
    queue: [(u64, u32); RECORD_QUEUED_MAX],
    head: usize,
    queued: usize,
    /// The next packet's number.
    next: u32,
    /// Packets heard and not yet said: the first one's number, and each
    /// one's length.
    from: u32,
    lengths: [u16; HEARD_MAX],
    count: usize,
    /// Recording: each packet heard is followed by the next asked for.
    pub on: bool,
    /// Since the microphone was set up: packets heard with something in
    /// them, and packets not heard (missed, or with an error).
    pub heard: u64,
    pub missed: u64,
}

impl Listener {
    /// The microphone's, as `device` set it up; None if its packets
    /// have no place in the record area.
    pub fn of(slot: u8, microphone: &Microphone, interval_us: u32) -> Option<Listener> {
        audio::record_places(microphone.packet)?;
        let queued_most = audio::record_queued(interval_us, microphone.packet);
        (queued_most >= 2).then_some(Listener {
            slot,
            dci: microphone.dci,
            packet: microphone.packet,
            queued_most,
            queue: [(0, 0); RECORD_QUEUED_MAX],
            head: 0,
            queued: 0,
            next: 0,
            from: 0,
            lengths: [0; HEARD_MAX],
            count: 0,
            on: false,
            heard: 0,
            missed: 0,
        })
    }

    /// How many packets are asked for and not yet heard.
    pub fn queued(&self) -> usize {
        self.queued
    }

    /// The number the next packet asked for will have.
    pub fn next(&self) -> u32 {
        self.next
    }

    /// Starts recording: packets asked for into the sound buffer, whose
    /// physical address is `buffer`. Returns the number of the first
    /// packet of this recording - what was asked for before (a recording
    /// stopped and not yet drained) is told of with its own numbers, and
    /// the class driver passes over those before this one.
    pub fn start<B: Bus>(&mut self, controller: &mut Controller<B>, buffer: u64) -> Result<u32, Failure> {
        self.on = true;
        let first = self.next;
        self.fill(controller, buffer)?;
        Ok(first)
    }

    /// Stops recording: nothing more asked for. What is asked for still
    /// comes (it is told of, and the class driver passes over it).
    /// True if nothing is in flight - the microphone's streaming
    /// setting may be left at once.
    pub fn stop(&mut self) -> bool {
        self.on = false;
        self.queued == 0
    }

    /// Asks for packets until `queued_most` are in flight.
    fn fill<B: Bus>(&mut self, controller: &mut Controller<B>, buffer: u64) -> Result<(), Failure> {
        while self.on && self.queued < self.queued_most {
            let Some(place) = audio::record_place(self.next, self.packet) else { return Err(Failure::Code(0)) };
            let trb = controller.queue_isoch_in(self.slot, self.dci, buffer + place as u64, self.packet)?;
            self.queue[(self.head + self.queued) % RECORD_QUEUED_MAX] = (trb, self.next);
            self.queued += 1;
            self.next = self.next.wrapping_add(1);
        }
        Ok(())
    }

    /// One packet's length kept to be said; said (`tell`) once
    /// HEARD_MAX are kept. The packets come here in the order of their
    /// numbers, one after another - numbered as they are asked for, and
    /// taken off the front of the queue - so what is kept is a run.
    fn keep(&mut self, number: u32, length: u16, tell: &mut impl FnMut(Message)) {
        if self.count == 0 {
            self.from = number;
        }
        self.lengths[self.count] = length;
        self.count += 1;
        if length == 0 {
            self.missed += 1;
        } else {
            self.heard += 1;
        }
        if self.count == HEARD_MAX {
            self.flush(tell);
        }
    }

    /// What is kept said now.
    pub fn flush(&mut self, tell: &mut impl FnMut(Message)) {
        if self.count == 0 {
            return;
        }
        let mut lengths = [0u16; HEARD_MAX];
        lengths[..self.count].copy_from_slice(&self.lengths[..self.count]);
        tell(Message::Heard { slot: self.slot, packet: self.from, count: self.count as u8, lengths });
        self.count = 0;
    }

    /// The controller's event for TRB `trb` of this endpoint: the packet
    /// it names heard (`remaining` bytes of it not come) - and any asked
    /// for before it whose events did not come, as not heard - then the
    /// next asked for, while recording. An event for a TRB not asked for
    /// (a controller may say Missed Service without one, then go on to
    /// the next) changes nothing. Returns true once nothing is in flight
    /// and recording has stopped: the streaming setting may be left.
    pub fn event<B: Bus>(&mut self, controller: &mut Controller<B>, buffer: u64, trb: u64, completion: u8, remaining: u32, tell: &mut impl FnMut(Message)) -> bool {
        let found = (0..self.queued).find(|&n| self.queue[(self.head + n) % RECORD_QUEUED_MAX].0 == trb);
        if let Some(index) = found {
            for n in 0..=index {
                let (_, number) = self.queue[(self.head + n) % RECORD_QUEUED_MAX];
                let length = if n < index {
                    0
                } else {
                    match completion {
                        code::SUCCESS | code::SHORT_PACKET => self.packet.saturating_sub(remaining as usize),
                        _ => 0,
                    }
                };
                self.keep(number, u16::try_from(length).unwrap_or(0), tell);
            }
            self.head = (self.head + index + 1) % RECORD_QUEUED_MAX;
            self.queued -= index + 1;
        }
        if self.on {
            // A ring the controller would not take more on: the packets
            // already asked for still come, and the next event asks again.
            let _ = self.fill(controller, buffer);
        } else if self.queued == 0 {
            self.flush(tell);
            return found.is_some();
        }
        false
    }
}
