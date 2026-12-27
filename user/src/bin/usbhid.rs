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
//!   - a mouse's reports go to the display as pointer reports;
//!   - any other HID device with an interrupt endpoint (a tablet, a
//!     touchscreen, a mouse without the boot protocol) comes with its
//!     report descriptor (usb-hid-report-1): read here with the `hid`
//!     crate, bounded, as the device's own untrusted words - an absolute
//!     pointer's reports go to the display as positions on 0..=0x7FFF,
//!     clamped to the range the descriptor gave (an empty range is not
//!     driven), a relative one's as movements. Anything else is said
//!     and not driven.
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
//!   4  the channels to the other USB controllers' usb (K76), as 0 is:
//!      one per place after the first, up to controllers::MOST (K76
//!      step 2: as many as the device table drives, `each usb 2` in
//!      usbhid.service); closed at their other end where there is none

#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use hid::report::{self as hid_report, Descriptor, Frames, Pointing};

use abi::display::{Pointer, Touch};
use input::pointer::Report;
use input::usb::{boot_mouse, BootKeyboard, Repeat};
use input::{evdev, terminal_bytes, Decoder};
use taaj::{keys, println, Error, Handle};
use usb::class::{controllers, Message, Place, What, MESSAGE_MAX};

taaj::program!(main);

/// Keyboards and mice at once: more than a machine has USB ports for.
const FUNCTIONS: usize = 32;

// The display's absolute range is the hid crate's.
const _: () = assert!(hid_report::ABSOLUTE_MAX == abi::display::ABSOLUTE_MAX);
// And a touchscreen's frame holds as many fingers as the display's.
const _: () = assert!(hid_report::FRAME_FINGERS == abi::display::TOUCH_MAX);

/// A keyboard or a mouse of a device the bus handed over.
struct Function {
    slot: u8,
    dci: u8,
    keyboard: Option<(BootKeyboard, Decoder, Repeat)>,
    /// A report-protocol device's descriptor, read, and what it is.
    described: Option<(Box<Descriptor>, Pointing)>,
    /// A touchscreen's fingers, collected into frames (usb-touch-1).
    frames: Option<Box<Frames>>,
    /// A mouse's buttons, as last told.
    buttons: u8,
}

impl Function {
    /// It is gone: its keys and buttons that were down come up. Told of
    /// the downs alone, the display repeated a held key until the next
    /// one, and dropped that key's next press as one more repeat - an
    /// Enter lost, in usbtwo64-test's first run.
    fn let_go(&mut self, keys: &mut keys::Out, pointer_out: Handle) {
        if let Some((keyboard, decoder, _)) = &mut self.keyboard {
            keyboard.let_go(|code, pressed| press(decoder, keys, true, code, pressed));
        }
        if self.buttons != 0 {
            let message = Pointer { absolute: false, x: 0, y: 0, buttons: 0, wheel: 0 };
            let _ = taaj::send(pointer_out, &message.to_message(), &[]);
        }
    }
}

/// A report descriptor lent by usb: `length` bytes at the start of the
/// page `memory`, copied out and read. Why not, if it cannot be.
fn read_descriptor(memory: Option<Handle>, length: u16) -> Result<(Box<Descriptor>, Pointing), &'static str> {
    let memory = memory.ok_or("its report descriptor did not come")?;
    let length = usize::from(length);
    if length == 0 || length > hid_report::DESCRIPTOR_MAX {
        return Err("its report descriptor is longer than allowed");
    }
    let size = taaj::memory_size(memory).map_err(|_| "its report descriptor is not memory")? as usize;
    if size < length {
        return Err("its report descriptor is shorter than said");
    }
    let base = taaj::memory_map(memory, false).map_err(|_| "its report descriptor could not be mapped")?;
    let mut bytes = [0u8; hid_report::DESCRIPTOR_MAX];
    // SAFETY: mapped for reading, at least `length` bytes (checked); the
    // bytes are copied out before anything else looks at them, so a
    // writer elsewhere could change only what is not read.
    unsafe { core::ptr::copy_nonoverlapping(base, bytes.as_mut_ptr(), length) };
    let _ = taaj::memory_unmap(base);
    let descriptor = Descriptor::parse(&bytes[..length]).map_err(|_| "its report descriptor is not one this reads")?;
    let pointing = hid_report::pointing(&descriptor);
    Ok((Box::new(descriptor), pointing))
}

struct Driver {
    /// The channel to each controller's usb (K76); None: no such one.
    links: [Option<Handle>; controllers::MOST],
    functions: [Option<Function>; FUNCTIONS],
    /// Where the keys go - held, not dropped, when their reader's queue
    /// is full (K?-lost-key).
    keys: keys::Out,
    pointer_out: Handle,
}

impl Driver {
    /// `from`: which controller's usb it came from. `handles`: what came
    /// with the message - a report device's descriptor - closed by the
    /// caller afterwards.
    fn message(&mut self, from: usize, message: Message, handles: &[Handle]) {
        match message {
            // A bus (re)started, or answers our Hello: what follows is
            // all there is on it. The other's devices are as they were.
            Message::Welcome { .. } => {
                for function in &mut self.functions {
                    if let Some(mut gone) = function.take_if(|f| controllers::of(f.slot) == from) {
                        gone.let_go(&mut self.keys, self.pointer_out);
                    }
                }
            }
            Message::Attached(device) => {
                let place = Place(device.port, device.route);
                let (dci, keyboard, described) = match device.what {
                    What::Keyboard { dci, .. } => (dci, true, None),
                    What::Mouse { dci, .. } => (dci, false, None),
                    What::Report { dci, length, .. } => match read_descriptor(handles.first().copied(), length) {
                        Ok((d, Pointing::Neither)) => {
                            drop(d);
                            println!("[usbhid] port {place}: {:04x}:{:04x} is no pointer this drives - not driven", device.vendor, device.product);
                            return;
                        }
                        Ok(read) => (dci, false, Some(read)),
                        Err(why) => {
                            println!("[usbhid] port {place}: {:04x}:{:04x} - not driven: {why}", device.vendor, device.product);
                            return;
                        }
                    },
                    What::Stick(_) | What::Serial { .. } | What::Network { .. } | What::Radio { .. } | What::Speaker(_) | What::Microphone(_) => return,
                };
                // Said once it is this program's: what is typed from
                // here on arrives (tests wait for this line, not for
                // usb's, which comes before the hand-over).
                let kind = match (keyboard, &described) {
                    (true, _) => "keys",
                    (false, Some((_, Pointing::Touchscreen))) => "fingers",
                    (false, Some((_, Pointing::Absolute))) => "positions",
                    (false, _) => "movements",
                };
                println!("[usbhid] port {place}: {kind} from {:04x}:{:04x}", device.vendor, device.product);
                let frames = matches!(described, Some((_, Pointing::Touchscreen))).then(|| Box::new(Frames::new()));
                let function = Function {
                    frames,
                    slot: device.slot,
                    dci,
                    keyboard: keyboard.then(|| (BootKeyboard::new(), Decoder::new(), Repeat::new())),
                    described,
                    buttons: 0,
                };
                match self.functions.iter_mut().find(|f| f.is_none()) {
                    Some(free) => *free = Some(function),
                    None => println!("[usbhid] slot {}: more keyboards and mice than {FUNCTIONS} - not driven", device.slot),
                }
            }
            Message::Detached { slot } => {
                for function in &mut self.functions {
                    if let Some(mut gone) = function.take_if(|f| f.slot == slot) {
                        gone.let_go(&mut self.keys, self.pointer_out);
                    }
                }
            }
            Message::Report { slot, dci, length, data } => {
                let Some(function) = self.functions.iter_mut().flatten().find(|f| f.slot == slot && f.dci == dci) else { return };
                let data = &data[..usize::from(length)];
                if let Some((descriptor, pointing)) = &function.described {
                    // A touchscreen: its fingers, as frames, to the
                    // display - which makes clicks, drags and the wheel
                    // of them (gui::gesture), as it does for virtio's.
                    // No POINTER messages: the display moves the pointer.
                    if let (Pointing::Touchscreen, Some(frames)) = (pointing, function.frames.as_mut()) {
                        if let Some(frame) = hid_report::touchscreen(descriptor, data).and_then(|t| frames.feed(&t)) {
                            let mut touch = Touch::default();
                            for &(number, x, y) in frame.fingers() {
                                touch.push(number, x, y);
                            }
                            let (message, n) = touch.to_message();
                            let _ = taaj::send(self.pointer_out, &message[..n], &[]);
                        }
                        return;
                    }
                    let message = match pointing {
                        Pointing::Absolute => hid_report::absolute(descriptor, data)
                            .map(|a| Pointer { absolute: true, x: a.x, y: a.y, buttons: a.buttons, wheel: a.wheel.clamp(-128, 127) as i8 }),
                        _ => hid_report::pointer(descriptor, data).map(|(buttons, dx, dy, wheel)| Pointer {
                            absolute: false,
                            x: dx,
                            y: dy,
                            buttons,
                            wheel: wheel.clamp(-128, 127) as i8,
                        }),
                    };
                    if let Some(message) = message {
                        function.buttons = message.buttons;
                        let _ = taaj::send(self.pointer_out, &message.to_message(), &[]);
                    }
                    return;
                }
                match &mut function.keyboard {
                    Some((keyboard, decoder, repeat)) => {
                        let n = data.len().min(8);
                        let out = &mut self.keys;
                        // Its own controller's usb holds an interrupt.
                        let link = self.links[controllers::of(slot)];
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
                                    if let Some(link) = link {
                                        let _ = taaj::send(link, &message[..length], &[]);
                                    }
                                }
                                return;
                            }
                            press(decoder, out, true, code, pressed)
                        });
                        repeat.held(keyboard.held(), taaj::ticks());
                    }
                    None => {
                        if let Some(Report::Relative { dx, dy, buttons, wheel }) = boot_mouse(data) {
                            function.buttons = buttons;
                            let message = Pointer { absolute: false, x: dx, y: dy, buttons, wheel: wheel.clamp(-128, 127) as i8 };
                            let _ = taaj::send(self.pointer_out, &message.to_message(), &[]);
                        }
                    }
                }
            }
            // Requests, and answers to them, are usbstorage's, usbserial's
            // usbnet's and usbbt's; frames are usbnet's, ACL packets usbbt's;
            // isochronous batches usbaudio's. Dump is usbhid's own, to usb.
            Message::Hello { .. }
            | Message::Bulk { .. }
            | Message::Lend { .. }
            | Message::BulkLent { .. }
            | Message::Unlend { .. }
            | Message::ClearStall { .. }
            | Message::Reset { .. }
            | Message::Iso { .. }
            | Message::Feedback { .. }
            | Message::Listen { .. }
            | Message::Heard { .. }
            | Message::Done { .. }
            | Message::SerialOut { .. }
            | Message::NetIn { .. }
            | Message::NetOut { .. }
            | Message::NetDropped { .. }
            | Message::Command { .. }
            | Message::AclIn { .. }
            | Message::AclOut { .. }
            | Message::Dump => {}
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
    // The other controllers', where there are (K76; from handle 4, one
    // per place after the first - K76 step 2): init closed the other end
    // where there is none.
    let links: [Option<Handle>; controllers::MOST] = core::array::from_fn(|number| {
        if number == 0 {
            Some(link)
        } else {
            taaj::startup_handle(3 + number as u64).filter(|&link| taaj::send(link, &out[..n], &[]).is_ok())
        }
    });
    let mut keys = keys::Out::new("usbhid", abi::display::KEY_FROM_USB, keys_out, Some(pointer_out));
    // What a life before this one left held down is up (K285): its
    // keyboards' ups were lost with it (`Function::let_go` is for a
    // keyboard unplugged while this driver runs).
    keys.keys_up();
    let mut driver = Driver { links, functions: [const { None }; FUNCTIONS], keys, pointer_out };
    // Until Welcome, what comes was meant for this program's last life:
    // from each usb on its own.
    let mut welcomed = [false; controllers::MOST];

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        driver.keys.flush();
        let repeat_at = driver.repeat();
        // The controllers' channels, then init's pings.
        let mut waiting = [0; controllers::MOST + 1];
        let mut whose = [0; controllers::MOST];
        let mut length = 0;
        for (number, link) in driver.links.iter().enumerate() {
            if let Some(link) = *link {
                (waiting[length], whose[length]) = (link, number);
                length += 1;
            }
        }
        let buses = length;
        if let Some(channel) = pings {
            waiting[length] = channel;
            length += 1;
        }
        // Keys held: the next tick, to try them again.
        let until = if driver.keys.waiting() { Some(taaj::ticks() + 1) } else { repeat_at };
        let ready = match until {
            Some(at) => taaj::object_wait_until(&waiting[..length], at),
            None => taaj::object_wait(&waiting[..length]).map(Some),
        };
        match ready {
            Ok(Some(which)) if which < buses => match taaj::receive(waiting[which], &mut message, &mut handles) {
                Ok((n, given)) => {
                    let from = whose[which];
                    if let Some(m) = Message::decode(&message[..n]).and_then(|m| m.from_controller(from)) {
                        welcomed[from] |= m == Message::Welcome { nonce };
                        if welcomed[from] {
                            driver.message(from, m, &handles[..given]);
                        }
                    }
                    for &handle in &handles[..given] {
                        let _ = taaj::close(handle);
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
