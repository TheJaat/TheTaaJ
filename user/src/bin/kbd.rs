//! The PS/2 keyboard and mouse driver - in user mode.
//!
//! init starts it with exactly what it needs, as startup handles:
//!   1  the controller's interrupt line (it may wait on it, nothing
//!      more): the keyboard's and the mouse's, which share it
//!   2  I/O port 0x60, the 8042 controller's data port
//!   3  I/O port 0x64, its status/command port
//!   4  a channel to send terminal bytes on (send only)
//!   5  pings from init (abi::PING)
//!   6  the display's channel, to send the mouse's movements on (send
//!      only; abi::display::POINTER)
//! None of them can be duplicated or passed on.
//!
//! It sets the controller up, then loops: wait for the interrupt, read
//! the waiting bytes, and sort them by the controller's status - bit 5
//! says a byte is the mouse's. The keyboard's are decoded into key
//! presses (the `input` crate) and each sent as terminal bytes; the
//! mouse's into movements (`input::pointer`), each sent to the display.
//! If it crashes, the kernel survives, and init starts a new one.
//!
//! F12 is a deliberate bug - the driver reads address 0 - so that the
//! crash and the restart can be tested (and seen).
//!
//! Ctrl+Alt+SysRq (K222) asks the kernel to print every CPU's and every
//! thread's state to the serial line and the log (KERNEL_DUMP) - here,
//! as soon as the key is decoded, before it is sent anywhere: a frozen
//! display or window manager does not stop it. The key goes no further.
//!
//! The 8042: status bit 0 says a byte is waiting at 0x60; bit 1 says the
//! controller has not yet taken the last byte written.

#![no_std]
#![no_main]

use abi::display::Pointer;
use input::pointer::{Ps2Format, Ps2Mouse, Report};
use input::{terminal_bytes, Decoder, Key};
use taaj::port::{in8, out8};
use taaj::{keys, println};

taaj::program!(main);

const DATA: u16 = 0x60;
/// SysRq's scancode (set 1), as Print Screen is sent with Alt held.
const SYSRQ: u8 = 0x54;
const STATUS: u16 = 0x64;
const COMMAND: u16 = 0x64;

const OUTPUT_FULL: u8 = 1 << 0;
const INPUT_FULL: u8 = 1 << 1;

const READ_CONFIG: u8 = 0x20;
const WRITE_CONFIG: u8 = 0x60;
const DISABLE_PORT_2: u8 = 0xA7;
const DISABLE_PORT_1: u8 = 0xAD;
const ENABLE_PORT_1: u8 = 0xAE;

const CONFIG_PORT_1_INTERRUPT: u8 = 1 << 0;
const CONFIG_PORT_2_INTERRUPT: u8 = 1 << 1;
const CONFIG_PORT_1_CLOCK_OFF: u8 = 1 << 4;
const CONFIG_PORT_2_CLOCK_OFF: u8 = 1 << 5;
const CONFIG_TRANSLATION: u8 = 1 << 6;

/// In the status: the byte waiting at 0x60 is from the second port -
/// the mouse.
const FROM_MOUSE: u8 = 1 << 5;
const ENABLE_PORT_2: u8 = 0xA8;
/// "The next byte written to 0x60 is for the mouse, not the keyboard."
const TO_MOUSE: u8 = 0xD4;
/// Mouse commands, and its answer to each.
const MOUSE_DEFAULTS: u8 = 0xF6;
const MOUSE_REPORT: u8 = 0xF4;
const MOUSE_SAMPLE_RATE: u8 = 0xF3;
const MOUSE_GET_ID: u8 = 0xF2;
const MOUSE_ACK: u8 = 0xFA;

/// A missing controller never sets its status bits; give up after this
/// many polls instead of hanging.
const PATIENCE: u32 = 100_000;

/// Most key bytes kept from before the driver's loop runs (`Early`).
const EARLY_MAX: usize = 128;

fn wait_writable() -> bool {
    // SAFETY: reading the status port has no side effects.
    (0..PATIENCE).any(|_| unsafe { in8(STATUS) } & INPUT_FULL == 0)
}

fn wait_readable() -> bool {
    // SAFETY: as above.
    (0..PATIENCE).any(|_| unsafe { in8(STATUS) } & OUTPUT_FULL != 0)
}

fn command(byte: u8) -> bool {
    if !wait_writable() {
        return false;
    }
    // SAFETY: a documented 8042 command, sent when it is ready.
    unsafe { out8(COMMAND, byte) };
    true
}

/// The 8042's translation from scancode set 2 to set 1, as the
/// controller does it with CONFIG_TRANSLATION on (the IBM AT's table,
/// QEMU's `translate_table`): a set 2 byte below 0x88 is looked up here;
/// one from 0x88 up (0xE0, 0xE1, the keyboard's answers) is passed on as
/// it is; 0xF0 (a release) is dropped, and sets bit 7 of the next byte.
const SET2_TO_SET1: [u8; 0x88] = [
    0xff, 0x43, 0x41, 0x3f, 0x3d, 0x3b, 0x3c, 0x58, 0x64, 0x44, 0x42, 0x40, 0x3e, 0x0f, 0x29, 0x59, //
    0x65, 0x38, 0x2a, 0x70, 0x1d, 0x10, 0x02, 0x5a, 0x66, 0x71, 0x2c, 0x1f, 0x1e, 0x11, 0x03, 0x5b, //
    0x67, 0x2e, 0x2d, 0x20, 0x12, 0x05, 0x04, 0x5c, 0x68, 0x39, 0x2f, 0x21, 0x14, 0x13, 0x06, 0x5d, //
    0x69, 0x31, 0x30, 0x23, 0x22, 0x15, 0x07, 0x5e, 0x6a, 0x72, 0x32, 0x24, 0x16, 0x08, 0x09, 0x5f, //
    0x6b, 0x33, 0x25, 0x17, 0x18, 0x0b, 0x0a, 0x60, 0x6c, 0x34, 0x35, 0x26, 0x27, 0x19, 0x0c, 0x61, //
    0x6d, 0x73, 0x28, 0x74, 0x1a, 0x0d, 0x62, 0x6e, 0x3a, 0x36, 0x1c, 0x1b, 0x75, 0x2b, 0x63, 0x76, //
    0x55, 0x56, 0x77, 0x78, 0x79, 0x7a, 0x0e, 0x7b, 0x7c, 0x4f, 0x7d, 0x4b, 0x47, 0x7e, 0x7f, 0x6f, //
    0x52, 0x53, 0x50, 0x4c, 0x4d, 0x48, 0x01, 0x45, 0x57, 0x4e, 0x51, 0x4a, 0x37, 0x49, 0x46, 0x54, //
    0x80, 0x81, 0x82, 0x41, 0x54, 0x85, 0x86, 0x87,
];

/// Set 2 bytes turned into set 1, as the controller would have: the
/// release prefix waiting for its key across calls.
struct Untranslated {
    released: bool,
}

impl Untranslated {
    fn feed(&mut self, byte: u8) -> Option<u8> {
        if byte == 0xF0 {
            self.released = true;
            return None;
        }
        let set1 = SET2_TO_SET1.get(usize::from(byte)).copied().unwrap_or(byte);
        Some(if core::mem::take(&mut self.released) { set1 | 0x80 } else { set1 })
    }
}

/// Polls with no byte from the keyboard after which what it had queued
/// is taken to be all read (`take_untranslated`). A byte a keyboard
/// sends takes about a millisecond on the wire, a status read a
/// microsecond or more: some milliseconds of quiet.
const QUIET_POLLS: u32 = 5_000;

/// Keys queued while the controller did not translate, taken in set 2
/// and kept, in set 1, in `early`.
///
/// The controller translates a byte as the keyboard sends it, not as it
/// is read (QEMU: as it is queued, `ps2_put_keycode`). Translation is
/// off after a reset - a cold start before the firmware sets it, and an
/// S3 wake, where the firmware's resume path does not set the
/// controller up again and QEMU resets it. Keys pressed between the
/// wake and this driver's start (it is restarted at every wake) wait in
/// set 2 - read once translation was on, they were set 1 nonsense:
/// suspend64-test's `uptime` typed just after the wake arrived as
/// "zJJJ..." (t's set 2 code is set 1's z, e's is j, m's is Caps Lock,
/// and with no set 1 release the j repeated). So they are read before
/// translation is turned on, and translated here.
fn take_untranslated(early: &mut Early) {
    if !command(ENABLE_PORT_1) {
        return;
    }
    let mut untranslated = Untranslated { released: false };
    let mut quiet = 0;
    while quiet < QUIET_POLLS {
        // SAFETY: the status port has no side effects.
        let status = unsafe { in8(STATUS) };
        if status & OUTPUT_FULL == 0 {
            quiet += 1;
            continue;
        }
        quiet = 0;
        // SAFETY: the status says a byte is there; reading it takes it.
        let byte = unsafe { in8(DATA) };
        // The mouse's port is off: a byte from it is a stale one.
        if status & FROM_MOUSE == 0 {
            if let Some(byte) = untranslated.feed(byte) {
                early.keep(byte);
            }
        }
    }
    let _ = command(DISABLE_PORT_1);
}

/// Sets the controller up for keyboard interrupts in scancode set 1,
/// and the mouse's if `mouse`. False if no controller answers. Keys the
/// keyboard queued untranslated are kept in `early` (`take_untranslated`).
fn init_controller(mouse: bool, early: &mut Early) -> bool {
    // Quiet both ports while reconfiguring, and drop any stale byte.
    if !command(DISABLE_PORT_1) || !command(DISABLE_PORT_2) {
        return false;
    }
    // SAFETY: the controller's status port; reading it has no side effects.
    while unsafe { in8(STATUS) } & OUTPUT_FULL != 0 {
        // SAFETY: draining the data port only discards bytes.
        let _ = unsafe { in8(DATA) };
    }
    if !command(READ_CONFIG) || !wait_readable() {
        return false;
    }
    // SAFETY: the controller has answered READ_CONFIG.
    let mut config = unsafe { in8(DATA) };
    if config & CONFIG_TRANSLATION == 0 {
        take_untranslated(early);
    }
    config |= CONFIG_PORT_1_INTERRUPT | CONFIG_TRANSLATION;
    config &= !(CONFIG_PORT_2_INTERRUPT | CONFIG_PORT_1_CLOCK_OFF);
    if mouse {
        config |= CONFIG_PORT_2_INTERRUPT;
        config &= !CONFIG_PORT_2_CLOCK_OFF;
    }
    if !command(WRITE_CONFIG) || !wait_writable() {
        return false;
    }
    // SAFETY: the configuration byte WRITE_CONFIG asks for.
    unsafe { out8(DATA, config) };
    command(ENABLE_PORT_1) && (!mouse || command(ENABLE_PORT_2))
}

/// Keys pressed while the mouse was being set up, or queued untranslated
/// before the driver started (`take_untranslated`): kept, to be decoded
/// once the driver's loop runs. A few at most - setting up takes
/// milliseconds, and what waits from before the start is what was typed
/// in the moment the driver was away - and any beyond that are lost.
struct Early {
    bytes: [u8; EARLY_MAX],
    count: usize,
}

impl Early {
    fn keep(&mut self, byte: u8) {
        if let Some(slot) = self.bytes.get_mut(self.count) {
            *slot = byte;
            self.count += 1;
        }
    }
}

/// One command to the mouse, and its acknowledgement. False if it does
/// not answer - there is no mouse.
///
/// The controller has one byte to give at a time, from either device.
/// A key pressed just now is a byte in front of the mouse's answer, and
/// the answer comes only once that byte is read: so every byte is read,
/// and the keyboard's are kept (`early`), not mistaken for no answer.
fn tell_mouse(byte: u8, early: &mut Early) -> bool {
    if !command(TO_MOUSE) || !wait_writable() {
        return false;
    }
    // SAFETY: the byte TO_MOUSE announced, sent when the controller is ready.
    unsafe { out8(DATA, byte) };
    for _ in 0..32 {
        if !wait_readable() {
            return false;
        }
        // SAFETY: the status says a byte is there; reading it takes it.
        let (status, data) = unsafe { (in8(STATUS), in8(DATA)) };
        if status & FROM_MOUSE == 0 {
            early.keep(data);
        } else {
            return data == MOUSE_ACK;
        }
    }
    false
}

/// The next byte from the mouse (keys that come meanwhile are kept).
fn mouse_byte(early: &mut Early) -> Option<u8> {
    for _ in 0..32 {
        if !wait_readable() {
            return None;
        }
        // SAFETY: the status says a byte is there; reading it takes it.
        let (status, data) = unsafe { (in8(STATUS), in8(DATA)) };
        if status & FROM_MOUSE == 0 {
            early.keep(data);
        } else {
            return Some(data);
        }
    }
    None
}

/// A "knock": three sample rates in a row, which a mouse with a wheel
/// takes as a request to switch to its longer packets (K46).
fn knock(rates: [u8; 3], early: &mut Early) -> bool {
    rates.iter().all(|&rate| tell_mouse(MOUSE_SAMPLE_RATE, early) && tell_mouse(rate, early))
}

/// What the mouse says it is (its ID): 0 a plain one, 3 with a wheel, 4
/// with a wheel and two more buttons.
fn mouse_id(early: &mut Early) -> Option<u8> {
    if tell_mouse(MOUSE_GET_ID, early) { mouse_byte(early) } else { None }
}

/// Sets the mouse to its defaults, asks for its wheel and side buttons
/// (K46), and asks it to report movement. The packets it will send, or
/// None if it did not answer.
///
/// The knocks are the IntelliMouse ones: 200, 100, 80 asks for the
/// wheel (ID 3); then 200, 200, 80 for two more buttons too (ID 4). A
/// mouse that knows neither ignores the rates, and still says 0.
fn start_mouse(early: &mut Early) -> Option<Ps2Format> {
    if !tell_mouse(MOUSE_DEFAULTS, early) {
        return None;
    }
    let mut id = if knock([200, 100, 80], early) { mouse_id(early).unwrap_or(0) } else { 0 };
    if id == 3 && knock([200, 200, 80], early) {
        id = mouse_id(early).unwrap_or(id);
    }
    tell_mouse(MOUSE_REPORT, early).then(|| Ps2Format::from_id(id))
}

fn main() -> i64 {
    let (Some(interrupt), Some(data_port), Some(status_port), Some(output)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[kbd] no capabilities - nothing to drive");
        return 1;
    };
    if taaj::ioports_enable(data_port).is_err() || taaj::ioports_enable(status_port).is_err() {
        return 2;
    }
    // Pings from init, if it watches this driver (abi::PING); and where
    // the mouse's movements go, if anywhere.
    let mut pings = taaj::startup_handle(4);
    let pointer_out = taaj::startup_handle(5);
    // The mouse is set up only for someone to tell; and the controller
    // set up again without it if it does not answer.
    let mut mouse = pointer_out.is_some();
    let mut early = Early { bytes: [0; EARLY_MAX], count: 0 };
    if !init_controller(mouse, &mut early) {
        println!("[kbd] no PS/2 controller answered");
        return 3;
    }
    let mut format = Ps2Format::Plain;
    if mouse {
        match start_mouse(&mut early) {
            Some(answered) => format = answered,
            None => {
                mouse = false;
                if !init_controller(false, &mut early) {
                    println!("[kbd] no PS/2 controller answered");
                    return 3;
                }
            }
        }
    }
    // (The test scripts wait for this line's start before typing.)
    println!(
        "[kbd] PS/2 keyboard ready (driver in ring 3, process {}){}",
        taaj::process_id(),
        match (mouse, format) {
            (false, _) => "",
            (true, Ps2Format::Plain) => "; the mouse too",
            (true, Ps2Format::Wheel) => "; the mouse too, with a wheel",
            (true, Ps2Format::Explorer) => "; the mouse too, with a wheel and five buttons",
        }
    );

    let mut decoder = Decoder::new();
    let mut packets = Ps2Mouse::with_format(format);
    // Where the keys go - held, not dropped, when their reader's queue
    // is full (K?-lost-key).
    let mut out = keys::Out::new("kbd", abi::display::KEY_FROM_PS2, output, pointer_out);
    // What a life before this one left held down is up (K285).
    out.keys_up();
    let mut early = early.bytes.into_iter().take(early.count);
    loop {
        // Keys that did not fit before, first: older keys go first.
        out.flush();
        // Everything waiting first: the interrupt may have fired before
        // this driver started, or several times while it was busy. (And
        // before that, the keys pressed while the mouse was set up.)
        // SAFETY: status has no side effects; data is read only when full.
        loop {
            let (status, byte) = match early.next() {
                Some(byte) => (OUTPUT_FULL, byte),
                None => {
                    // SAFETY: the status port has no side effects.
                    let status = unsafe { in8(STATUS) };
                    if status & OUTPUT_FULL == 0 {
                        break;
                    }
                    // SAFETY: the data port, read only when the status says it is full.
                    (status, unsafe { in8(DATA) })
                }
            };
            if status & FROM_MOUSE != 0 {
                if let (Some(Report::Relative { dx, dy, buttons, wheel }), Some(out)) = (packets.feed(byte), pointer_out) {
                    let wheel = wheel.clamp(-128, 127) as i8;
                    let message = Pointer { absolute: false, x: dx, y: dy, buttons, wheel }.to_message();
                    // A display that lags loses movements, not the driver.
                    let _ = taaj::send(out, &message, &[]);
                }
                continue;
            }
            let Some(event) = decoder.feed(byte) else { continue };
            // SysRq: scancode 0x54, which a keyboard sends for Print Screen
            // while Alt is held (and QEMU's `sysrq` always). With Ctrl and
            // Alt: the kernel's state dump (K222); neither its press nor its
            // release is passed on.
            if event.key == Key::Unknown(SYSRQ) && decoder.control_held() && decoder.alt_held() {
                if event.pressed {
                    println!("[kbd] Ctrl+Alt+SysRq: the kernel's state, to the serial line and the log");
                    if let Err(error) = taaj::kernel_dump(interrupt) {
                        println!("[kbd] the kernel would not dump its state: {error:?}");
                    }
                }
                continue;
            }
            // The key itself, to the display, for a window that wants keys
            // and not bytes (K42) - Shift alone, a key going up.
            if let code @ 1.. = decoder.code() {
                out.code(code, event.pressed);
            }
            if event.pressed && event.key == Key::Function(12) {
                println!("[kbd] F12: simulating a driver bug - reading address 0");
                // SAFETY: none - this is the bug.
                return unsafe { core::ptr::read_volatile(core::ptr::null::<i64>()) };
            }
            if event.pressed && event.key == Key::Function(11) {
                println!("[kbd] F11: simulating a driver bug - looping forever");
                loop {
                    core::hint::spin_loop();
                }
            }
            let Some(bytes) = terminal_bytes(event, decoder.control_held(), decoder.alt_held()) else { continue };
            // A reader that lags gets its keys later (held), not never.
            out.bytes(bytes.as_bytes());
            if out.gone() {
                return 0; // nobody listening any more
            }
        }
        // A key, or init asking whether this loop still turns - or, with
        // keys held, the next tick, to try them again.
        if pings.is_some() || out.waiting() {
            let mut waited = [interrupt; 2];
            let count = match pings {
                Some(channel) => {
                    waited[1] = channel;
                    2
                }
                None => 1,
            };
            let deadline = if out.waiting() { taaj::ticks() + 1 } else { u64::MAX };
            match taaj::object_wait_until(&waited[..count], deadline) {
                Ok(Some(0)) => {}
                // The tick: the held keys are tried at the top.
                Ok(None) => continue,
                Ok(Some(_)) => {
                    if let Some(channel) = pings {
                        if !taaj::answer_pings(channel) {
                            pings = None;
                        }
                    }
                    continue;
                }
                Err(_) => return 5,
            }
        }
        // Pending (or there is nothing else to wait for): takes it.
        if taaj::interrupt_wait(interrupt).is_err() {
            return 5;
        }
    }
}
