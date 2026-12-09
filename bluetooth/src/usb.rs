//! HCI over USB (Core, volume 4, part B): what the driver program
//! (`usbbt`) has of a radio is a `Pipe` - commands sent as the class
//! request to its interface, the event endpoint's packets as they come -
//! and `Hci` makes a `Transport` of it, putting each event together from
//! its packets. Tested on the host with a simulated pipe (`tests`): the
//! program's own logic, with only the channel to `usb` left out.

use crate::{Assembler, Event, Transport, EVENT_MAX};

/// The most one event packet is: the endpoint's size (16 or 64 bytes,
/// as radios' are), as `usb` reports it.
pub const PACKET_MAX: usize = 64;

/// The radio as the driver program reaches it through `usb`.
pub trait Pipe {
    /// Sends an HCI command (the class request): false if it failed.
    fn command(&mut self, bytes: &[u8]) -> bool;
    /// The next packet from the event endpoint, if one has come.
    fn packet(&mut self, into: &mut [u8; PACKET_MAX]) -> Option<usize>;
    fn pause(&mut self);
    fn ticks(&mut self) -> u64;
}

/// A `Transport` over a `Pipe`.
pub struct Hci<P: Pipe> {
    pub pipe: P,
    assembler: Assembler,
}

impl<P: Pipe> Hci<P> {
    pub fn new(pipe: P) -> Hci<P> {
        Hci { pipe, assembler: Assembler::new() }
    }
}

impl<P: Pipe> Transport for Hci<P> {
    fn command(&mut self, bytes: &[u8]) -> bool {
        self.pipe.command(bytes)
    }

    fn event(&mut self, into: &mut [u8; EVENT_MAX]) -> Option<usize> {
        let mut packet = [0u8; PACKET_MAX];
        loop {
            let n = self.pipe.packet(&mut packet)?;
            if self.assembler.push(&packet[..n]).is_some() {
                let Some(Event { code, parameters }) = self.assembler.event() else { continue };
                into[0] = code;
                into[1] = parameters.len() as u8;
                into[2..2 + parameters.len()].copy_from_slice(parameters);
                return Some(2 + parameters.len());
            }
        }
    }

    fn pause(&mut self) {
        self.pipe.pause()
    }

    fn ticks(&mut self) -> u64 {
        self.pipe.ticks()
    }
}
