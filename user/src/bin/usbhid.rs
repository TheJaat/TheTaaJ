//! usbhid - the class driver for USB keyboards and mice (K78).
//!
//! `usb`, the bus driver, has the controller and enumerates what is
//! plugged in; each boot keyboard and mouse it finds it hands here
//! (`usb::class`), with every report the device sends. This program
//! makes of them what `usb` itself did before K78:
//!
//!   - a keyboard's reports become key presses and releases
//!     (`input::usb::BootKeyboard`), then the same set-1 scancodes the
//!     PS/2 keyboard sends, through the same decoder - so the layout,
//!     Shift and Ctrl are the PS/2 keyboard's - and the terminal bytes go
//!     to the keys' channel, as kbd's and hid's do. A held key repeats
//!     here (a USB keyboard does not repeat by itself);
//!   - a mouse's reports go to the display as pointer reports.
//!
//! A bug here costs this program a restart (init's), not the controller,
//! the stick or anything else on the bus. Started again, it says `Hello`
//! and the bus hands it every keyboard and mouse there is once more.
//!
//! Startup handles, from init:
//!   0  the channel to usb (send and receive)
//!   1  the keys' channel (send only)
//!   2  the display's channel: pointer reports (send only)
//!   3  pings from init (abi::PING)

#![no_std]
#![no_main]

use abi::display::Pointer;
use input::pointer::Report;
use input::usb::{boot_mouse, BootKeyboard, Repeat};
use input::{evdev, terminal_bytes, Decoder};
use taaj::{keys, println, Error, Handle};
use usb::class::{Message, Place, What, MESSAGE_MAX};

taaj::program!(main);

/// Keyboards and mice at once: more than a machine has USB ports for.
const FUNCTIONS: usize = 32;

/// A keyboard or a mouse of a device the bus handed over.
struct Function {
    slot: u8,
    dci: u8,
    keyboard: Option<(BootKeyboard, Decoder, Repeat)>,
}

struct Driver {
    link: Handle,
    functions: [Option<Function>; FUNCTIONS],
    /// Where the keys go - held, not dropped, when their reader's queue
    /// is full (K?-lost-key).
    keys: keys::Out,
    pointer_out: Handle,
}

impl Driver {
    fn message(&mut self, message: Message) {
        match message {
            // The bus (re)started, or answers our Hello: what follows is
            // all there is.
            Message::Welcome { .. } => self.functions = [const { None }; FUNCTIONS],
            Message::Attached(device) => {
                let (dci, keyboard) = match device.what {
                    What::Keyboard { dci, .. } => (dci, true),
                    What::Mouse { dci, .. } => (dci, false),
                    What::Stick(_) => return,
                };
                // Said once it is this program's: what is typed from
                // here on arrives (tests wait for this line, not for
                // usb's, which comes before the hand-over).
                let kind = if keyboard { "keys" } else { "movements" };
                println!("[usbhid] port {}: {kind} from {:04x}:{:04x}", Place(device.port, device.route), device.vendor, device.product);
                let function = Function {
                    slot: device.slot,
                    dci,
                    keyboard: keyboard.then(|| (BootKeyboard::new(), Decoder::new(), Repeat::new())),
                };
                match self.functions.iter_mut().find(|f| f.is_none()) {
                    Some(free) => *free = Some(function),
                    None => println!("[usbhid] slot {}: more keyboards and mice than {FUNCTIONS} - not driven", device.slot),
                }
            }
            Message::Detached { slot } => {
                for function in &mut self.functions {
                    if function.as_ref().is_some_and(|f| f.slot == slot) {
                        *function = None;
                    }
                }
            }
            Message::Report { slot, dci, length, data } => {
                let Some(function) = self.functions.iter_mut().flatten().find(|f| f.slot == slot && f.dci == dci) else { return };
                let data = &data[..usize::from(length)];
                match &mut function.keyboard {
                    Some((keyboard, decoder, repeat)) => {
                        let n = data.len().min(8);
                        let out = &mut self.keys;
                        let link = self.link;
                        keyboard.feed(&data[..n], |code, pressed| {
                            // Ctrl+Alt+SysRq (K222): the kernel's state dump.
                            // Only a holder of an interrupt may ask for it,
                            // and the bus driver holds the controller's: it
                            // is asked (class::Message::Dump).
                            if code == input::evdev::KEY_SYSRQ && decoder.control_held() && decoder.alt_held() {
                                if pressed {
                                    println!("[usbhid] Ctrl+Alt+SysRq: the kernel's state, asked of usb");
                                    let mut message = [0u8; MESSAGE_MAX];
                                    let length = Message::Dump.encode(&mut message);
                                    let _ = taaj::send(link, &message[..length], &[]);
                                }
                                return;
                            }
                            press(decoder, out, true, code, pressed)
                        });
                        repeat.held(keyboard.held(), taaj::ticks());
                    }
                    None => {
                        if let Some(Report::Relative { dx, dy, buttons, wheel }) = boot_mouse(data) {
                            let message = Pointer { absolute: false, x: dx, y: dy, buttons, wheel: wheel.clamp(-128, 127) as i8 };
                            let _ = taaj::send(self.pointer_out, &message.to_message(), &[]);
                        }
                    }
                }
            }
            // Requests, and answers to them, are usbstorage's.
            Message::Hello { .. } | Message::Bulk { .. } | Message::ClearStall { .. } | Message::Reset { .. } | Message::Done { .. } | Message::Dump => {}
        }
    }

    /// Held keys whose time to repeat has come; and when to look next.
    fn repeat(&mut self) -> Option<u64> {
        let now = taaj::ticks();
        let mut next: Option<u64> = None;
        for function in self.functions.iter_mut().flatten() {
            let Some((_, decoder, repeat)) = &mut function.keyboard else { continue };
            if let Some(code) = repeat.due(now) {
                // A repeat: bytes again, for the serial terminal, but no
                // new key event - with a display, the display repeats
                // held keys itself (K116) and drops these bytes.
                press(decoder, &mut self.keys, false, code, true);
            }
            if let Some(at) = repeat.next() {
                next = Some(next.map_or(at, |n| n.min(at)));
            }
        }
        next
    }
}

/// One key going down or up: through the PS/2 decoder, out as terminal
/// bytes - and, if `events` (not a repeat), as the key itself for
/// windows (K42).
fn press(decoder: &mut Decoder, out: &mut keys::Out, events: bool, code: u16, pressed: bool) {
    let Some((bytes, length)) = evdev::scancode(code, pressed) else { return };
    for &byte in &bytes[..length] {
        let Some(event) = decoder.feed(byte) else { continue };
        if events {
            out.code(code, event.pressed);
        }
        if let Some(text) = terminal_bytes(event, decoder.control_held(), decoder.alt_held()) {
            // A reader that lags gets its keys later (held), not never.
            out.bytes(text.as_bytes());
        }
    }
}

fn main() -> i64 {
    let (Some(link), Some(keys_out), Some(pointer_out)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[usbhid] started without its channels");
        return 1;
    };
    let mut pings = taaj::startup_handle(3);
    let mut out = [0u8; MESSAGE_MAX];
    // A number of this life's own: the Welcome that answers it ends
    // what was meant for the last one.
    let nonce = (taaj::ticks() as u32) | 1;
    let n = Message::Hello { nonce }.encode(&mut out);
    if taaj::send(link, &out[..n], &[]).is_err() {
        println!("[usbhid] usb is not there");
        return 2;
    }
    let keys = keys::Out::new("usbhid", keys_out, Some(pointer_out));
    let mut driver = Driver { link, functions: [const { None }; FUNCTIONS], keys, pointer_out };
    // Until Welcome, what comes was meant for this program's last life.
    let mut welcomed = false;

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        driver.keys.flush();
        let repeat_at = driver.repeat();
        let mut waiting = [driver.link, 0];
        let length = match pings {
            Some(channel) => {
                waiting[1] = channel;
                2
            }
            None => 1,
        };
        // Keys held: the next tick, to try them again.
        let until = if driver.keys.waiting() { Some(taaj::ticks() + 1) } else { repeat_at };
        let ready = match until {
            Some(at) => taaj::object_wait_until(&waiting[..length], at),
            None => taaj::object_wait(&waiting[..length]).map(Some),
        };
        match ready {
            Ok(Some(0)) => match taaj::receive(driver.link, &mut message, &mut handles) {
                Ok((n, given)) => {
                    for &handle in &handles[..given] {
                        let _ = taaj::close(handle);
                    }
                    if let Some(m) = Message::decode(&message[..n]) {
                        welcomed |= m == Message::Welcome { nonce };
                        if welcomed {
                            driver.message(m);
                        }
                    }
                }
                Err(Error::PeerClosed) => return 0,
                Err(_) => return 3,
            },
            Ok(Some(_)) => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Ok(None) => {}
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}
