//! btsim - a simulated Bluetooth radio, with two LE keyboards behind it,
//! in usbbt's place (bt-sim-1). QEMU has no Bluetooth device, so a boot
//! test of pairing and typing (bt-sim64-test) runs this instead of
//! usbbt: init starts it only when the kernel's command line says
//! `btsim` (btsim.service), and then usbbt is not started.
//!
//! To btd it is a transport like usbbt: the same link (`bluetooth::link`),
//! a `Radio` announced, HCI commands and ACL packets in, events and ACL
//! packets out. Behind it is `bluetooth::sim`: a controller, and two
//! keyboards with their security managers and GATT servers -
//! C2:54:61:61:4A:01, which shows a passkey and types once paired, goes
//! away and comes back; and C2:54:61:61:4A:02, Just Works only, which
//! types as soon as it is encrypted (and must never be listened to).
//! Behind it too, two classic keyboards (bt-classic-hid-1): 00:54:61:61:4A:03,
//! which types the passkey the host shows and then its line over the HID
//! profile, and 00:54:61:61:4A:04, Just Works only, which opens its own
//! interrupt channel to the host and types (and must be refused).
//! And a headset (k219-a2dp-1), 00:54:61:61:4A:05, Just Works, its class
//! audio: an A2DP sink that says what it heard (`[btsim] headset ...:
//! heard N SBC frames ..., level L`).
//! What a keyboard does is said on the log: `[btsim] passkey NNNNNN` is
//! the six digits it "shows", for the test to type at `bt pair`'s prompt.
//! The lines it types are not said: the test looks for the shell's.
//!
//! Startup handles, from init:
//!   0  the link to btd (usbbt's, "usbbt.hci")
//!   1  pings from init (abi::PING)

#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use bluetooth::link::{self, Kind};
use bluetooth::sim::{self, Note, Out, Radio};
use bluetooth::smp;
use taaj::{println, Error, Handle};

taaj::program!(main);

/// The radio's number on the link.
const RADIO: u8 = 0;
/// Messages kept for btd while its channel is full, at most: past it
/// they are dropped, and said.
const UNSENT_MAX: usize = 256;
/// After this many connections of one keyboard, only every hundredth is
/// said (a host that reconnects it over and over fills no log).
const SAID_CONNECTIONS: u32 = 3;

fn ms() -> u64 {
    taaj::ticks() * 10
}

fn address(a: &smp::Address) -> bluetooth::Address {
    bluetooth::Address(a.bytes)
}

/// The link to btd, with what it has not taken yet.
struct Btd {
    link: Handle,
    unsent: VecDeque<Vec<u8>>,
    dropped: u32,
}

impl Btd {
    fn send(&mut self, message: &link::Message) {
        let mut out = [0u8; link::MESSAGE_MAX];
        let n = message.encode(&mut out);
        if self.unsent.len() >= UNSENT_MAX {
            self.dropped += 1;
            if self.dropped == 1 || self.dropped.is_multiple_of(100) {
                println!("[btsim] btd is not taking packets: {} dropped so far", self.dropped);
            }
            return;
        }
        self.unsent.push_back(out[..n].to_vec());
        self.flush();
    }

    /// What waits, in order, as far as btd's channel takes it.
    fn flush(&mut self) {
        while let Some(bytes) = self.unsent.front() {
            match taaj::send(self.link, bytes, &[]) {
                Ok(()) => {
                    self.unsent.pop_front();
                }
                Err(Error::QueueFull) => return,
                // Gone: the system is going down.
                Err(_) => {
                    self.unsent.clear();
                    return;
                }
            }
        }
    }

    fn announce(&mut self) {
        self.send(&link::Message::Radio { radio: RADIO, vendor: sim::VENDOR, product: sim::PRODUCT, port: 0, route: 0 });
    }
}

/// What the radio says: to btd, or to the log.
struct Said<'a> {
    btd: &'a mut Btd,
    connections: &'a mut [u32; sim::DEVICES],
}

impl Said<'_> {
    fn out(&mut self, o: Out) {
        match o {
            Out::Event(bytes) => self.packet(Kind::Event, bytes),
            Out::Acl(bytes) => self.packet(Kind::Acl, bytes),
            Out::Note(note) => self.note(note),
        }
    }

    fn packet(&mut self, kind: Kind, bytes: &[u8]) {
        match link::Message::packet(RADIO, kind, bytes) {
            Some(message) => self.btd.send(&message),
            None => println!("[btsim] a packet that is not one was not sent ({} bytes)", bytes.len()),
        }
    }

    fn note(&mut self, note: Note) {
        let device = |d: usize| address(&sim::ALL[d].address);
        // A keyboard reconnected over and over: its lines after the first
        // few connections are not said.
        let quiet = |connections: &[u32; sim::DEVICES], d: usize| connections[d] > SAID_CONNECTIONS;
        match note {
            Note::NobodyThere { address: a } => println!("[btsim] a connection asked for {}: nobody here has that address", address(&a)),
            Note::Connected { device: d, handle } => {
                self.connections[d] += 1;
                let n = self.connections[d];
                if n <= SAID_CONNECTIONS {
                    println!("[btsim] keyboard {}: connected, link {handle:#x}", device(d));
                } else if n.is_multiple_of(100) {
                    println!("[btsim] keyboard {}: connected {n} times", device(d));
                }
            }
            Note::Passkey { device: d, value } => println!("[btsim] passkey {value:06}: shown by the keyboard {}", device(d)),
            Note::Paired { device: d, authenticated } => println!(
                "[btsim] keyboard {}: paired ({}), bonded",
                device(d),
                if authenticated { "passkey entry" } else { "Just Works" }
            ),
            Note::PairingFailed { device: d, reason } => println!("[btsim] keyboard {}: its pairing failed ({reason:#04x})", device(d)),
            Note::Encrypted { device: d, .. } if quiet(self.connections, d) => {}
            Note::Encrypted { device: d, bonded } => println!(
                "[btsim] keyboard {}: encrypted with {}",
                device(d),
                if bonded { "its bond's key" } else { "its pairing's key" }
            ),
            Note::WrongKey { device: d } => println!("[btsim] keyboard {}: asked to encrypt with a key it does not have: refused", device(d)),
            Note::Notifications { device: d, on } => {
                println!("[btsim] keyboard {}: input report notifications {}", device(d), if on { "on" } else { "off" })
            }
            Note::Insecure { device: d, .. } if quiet(self.connections, d) => {}
            Note::Insecure { device: d, handle } => {
                println!("[btsim] keyboard {}: attribute {handle} refused: the link is not secure enough", device(d))
            }
            Note::Typing { device: d } if quiet(self.connections, d) => {}
            Note::Typing { device: d } => println!("[btsim] keyboard {}: typing its line", device(d)),
            Note::Typed { device: d, reports } => println!("[btsim] keyboard {}: typed ({reports} reports)", device(d)),
            Note::Disconnected { device: d, .. } if quiet(self.connections, d) => {}
            Note::Disconnected { device: d, reason } => println!("[btsim] keyboard {}: the host closed the link ({reason:#04x})", device(d)),
            Note::Dropped { device: d, handle } => {
                println!("[btsim] keyboard {}: goes away (link {handle:#x} dropped, {:#04x}); advertises in {} ms", device(d), sim::DROP_REASON, sim::AWAY_MS)
            }
            Note::Advertised { device: d } if quiet(self.connections, d) => {}
            Note::Advertised { device: d } => println!("[btsim] keyboard {}: advertising", device(d)),
            note => classic_note(note),
        }
    }
}

/// A classic keyboard's note, said (bt-classic-hid-1).
fn classic_note(note: Note) {
    let device = |d: usize| sim::CLASSIC_ALL[d].address;
    match note {
        Note::ClassicConnected { device: d, handle } => println!("[btsim] classic keyboard {}: connected, link {handle:#x}", device(d)),
        Note::ClassicPasskey { device: d, value } => println!("[btsim] classic keyboard {}: types the passkey {value:06} the host shows", device(d)),
        Note::ClassicPaired { device: d, authenticated } => println!(
            "[btsim] classic keyboard {}: paired ({}), bonded",
            device(d),
            if authenticated { "passkey entry, key type 8" } else { "Just Works, key type 7" }
        ),
        Note::ClassicPairingFailed { device: d, reason } => println!("[btsim] classic keyboard {}: its pairing failed ({reason:#04x})", device(d)),
        Note::ClassicWrongKey { device: d } => println!("[btsim] classic keyboard {}: given a key it does not have: refused", device(d)),
        Note::ClassicEncrypted { device: d } => println!("[btsim] classic keyboard {}: encrypted (AES-CCM, 16 bytes)", device(d)),
        Note::ClassicChannel { device: d, psm, result: 0 } => println!("[btsim] classic keyboard {}: the host asked for PSM {psm:#06x}: granted", device(d)),
        Note::ClassicChannel { device: d, psm, result } => println!("[btsim] classic keyboard {}: the host asked for PSM {psm:#06x}: refused ({result})", device(d)),
        Note::ClassicOpen { device: d, psm } => println!("[btsim] classic keyboard {}: channel to PSM {psm:#06x} open", device(d)),
        Note::ClassicClosed { device: d, psm } => println!("[btsim] classic keyboard {}: channel to PSM {psm:#06x} closed by the host", device(d)),
        Note::ClassicRefused { device: d, psm, result } => {
            println!("[btsim] classic keyboard {}: its own channel to PSM {psm:#06x} refused by the host ({result})", device(d))
        }
        Note::ClassicSdp { device: d, offset } => println!("[btsim] classic keyboard {}: its SDP record sent from byte {offset}", device(d)),
        Note::ClassicProtocol { device: d, boot } => println!("[btsim] classic keyboard {}: the {} protocol set", device(d), if boot { "boot" } else { "report" }),
        Note::ClassicTyping { device: d } => println!("[btsim] classic keyboard {}: typing its line", device(d)),
        Note::ClassicTyped { device: d, reports } => println!("[btsim] classic keyboard {}: typed ({reports} reports)", device(d)),
        Note::ClassicDisconnected { device: d, reason } => println!("[btsim] classic keyboard {}: the host closed the link ({reason:#04x})", device(d)),
        Note::ClassicGoesAway { device: d, handle } => println!("[btsim] classic keyboard {}: goes away (link {handle:#x} dropped, 0x13); pages the host in {} ms", device(d), sim::CLASSIC_PAGE_MS),
        Note::ClassicPages { device: d, scanning: true } => println!("[btsim] classic keyboard {}: pages the host", device(d)),
        Note::ClassicPages { device: d, scanning: false } => println!("[btsim] classic keyboard {}: pages the host, which does not page scan: not heard", device(d)),
        Note::ClassicRejected { device: d, reason } => println!("[btsim] classic keyboard {}: its connection rejected by the host ({reason:#04x})", device(d)),
        Note::ClassicBack { device: d, handle } => println!("[btsim] classic keyboard {}: back on link {handle:#x}, authenticated with its bond's key, encrypted (AES-CCM, 16 bytes)", device(d)),
        Note::ClassicAsks { device: d, psm } => println!("[btsim] classic keyboard {}: asks the host for PSM {psm:#06x}", device(d)),
        // The headset (k219-a2dp-1).
        Note::Audio { device: d, event } => println!("[btsim] headset {}: AVDTP {event:?}", device(d)),
        Note::Heard { device: d, frames, lost, bad, level } => {
            println!("[btsim] headset {}: heard {frames} SBC frames ({lost} packets lost, {bad} not read), level {level}", device(d))
        }
        _ => {}
    }
}

fn random(out: &mut [u8]) {
    if taaj::random(out).is_err() {
        panic!("btsim: no random bytes from the kernel: no pairing without them");
    }
}

fn main() -> i64 {
    let Some(channel) = taaj::startup_handle(0) else {
        println!("[btsim] started without its link to btd");
        return 1;
    };
    let mut pings = taaj::startup_handle(1);
    let mut btd = Btd { link: channel, unsent: VecDeque::new(), dropped: 0 };
    let mut connections = [0u32; sim::DEVICES];
    let mut radio = Box::new(Radio::default());
    println!(
        "[btsim] a simulated Bluetooth radio {} (the kernel's `btsim`): keyboards {} (shows a passkey) and {} (Just Works only); classic keyboards {} (types the passkey shown; goes away after typing, and comes back) and {} (Just Works only)",
        bluetooth::Address(sim::RADIO_ADDRESS),
        address(&sim::PASSKEY_KEYBOARD.address),
        address(&sim::JUST_WORKS_KEYBOARD.address),
        sim::CLASSIC_KEYBOARD.address,
        sim::CLASSIC_JUST_WORKS.address
    );
    let nonce = (taaj::ticks() as u32) | 1;
    btd.send(&link::Message::Hello { nonce });
    btd.announce();
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        btd.flush();
        radio.tick(ms(), &mut |o| Said { btd: &mut btd, connections: &mut connections }.out(o));
        // A tick at most: the keyboards' typing and timeouts run on time.
        let waiting = pings.map_or([channel, channel], |p| [channel, p]);
        match taaj::object_wait_until(&waiting, taaj::ticks() + 1) {
            Ok(Some(1)) if pings.is_some() => {
                if !pings.is_some_and(taaj::answer_pings) {
                    pings = None;
                }
                continue;
            }
            Ok(_) => {}
            Err(_) => return 0,
        }
        while matches!(taaj::poll(&[channel]), Ok(Some(_))) {
            let got = match taaj::receive(channel, &mut message, &mut handles) {
                Ok((got, given)) => {
                    for &handle in &handles[..given] {
                        let _ = taaj::close(handle);
                    }
                    got
                }
                // btd's end closed: the system is going down.
                Err(Error::PeerClosed) => return 0,
                Err(_) => return 3,
            };
            let Some(m) = link::Message::decode(&message[..got]) else { continue };
            let now = ms();
            match m {
                // btd started again: the radio is announced again.
                link::Message::Hello { .. } => btd.announce(),
                link::Message::Packet { radio: RADIO, kind, .. } => {
                    let Some((_, _, bytes)) = m.bytes() else { continue };
                    let mut out = |o: Out| Said { btd: &mut btd, connections: &mut connections }.out(o);
                    match kind {
                        Kind::Command => radio.command(bytes, now, &mut random, &mut out),
                        Kind::Acl => radio.acl(bytes, now, &mut random, &mut out),
                        Kind::Event => {}
                    }
                }
                link::Message::Packet { radio: other, kind, .. } => {
                    btd.send(&link::Message::Undelivered { radio: other, kind });
                }
                _ => {}
            }
        }
    }
}
