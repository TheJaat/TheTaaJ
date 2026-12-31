//! The serial port's driver: the keyboard and the screen of a machine
//! that has neither - in user mode.
//!
//! QEMU's AArch64 machine, started without a window, has one way in and
//! out: a serial port, an Arm PL011. RISC-V's `virt` (K169) has a
//! 16550 instead - the PC's kind, its registers in memory, a byte each -
//! and the same driver speaks to it (`Port`, by the CPU: each machine
//! QEMU makes for one has the one kind). The 32-bit PC (K175, k175-5b-2)
//! has the PC's own: COM1, a 16550 at I/O port 0x3F8, its ports handed
//! over instead of memory. What is typed at the terminal on
//! its other end arrives there a byte at a time; what the system says
//! leaves through it. So one program does here what two do on the PC -
//! `kbd` and `display` - and speaks both their protocols, so that init,
//! the shell and every program are the same on both machines.
//!
//! Startup handles, from init:
//!   1  the port's interrupt line (it may wait on it, nothing more)
//!   2  the memory its registers are in (on the 32-bit PC, its ports)
//!   3  a channel to send terminal bytes on - the keys
//!   4  a channel of display messages (abi::display): TEXT to show,
//!      SIZE to answer (K44), MODE and READ for the line discipline
//!      (K?-line-discipline)
//!   5  a channel of pings from init (abi::PING)
//!
//! In: the port interrupts when bytes have arrived. They are read out,
//! turned into what a keyboard would have sent (`input::serial` - Enter
//! is a carriage return on the wire, and escape sequences are kept
//! whole), and passed through the line discipline (`input::discipline`,
//! as `term` does where there is a screen): shown here as they are
//! typed, and sent on as whole lines - or each key as it comes, if whoever
//! has the screen asked for that (MODE). If whoever reads the keys is
//! not keeping up,
//! the bytes are left in the port, which then stops taking more: the
//! far end waits. A keyboard's driver has to drop keys; this one never
//! does.
//!
//! Out: this driver does not write to the port. The kernel does: its
//! log goes out of the same port, and two writers of one transmit
//! register would lose each other's bytes. Text for the screen is
//! handed to the kernel's log instead (`debug_write`). On this machine
//! the log *is* the screen.
//!
//! F12 and F11 are deliberate bugs, as in `kbd`: the driver reads
//! address 0, or loops for ever - so that the crash, the hang and the
//! restart can be tested.

#![no_std]
#![no_main]

use input::discipline::{Discipline, PIECE_MAX};
use input::held::{Held, Sent};
// SEQUENCE_WAIT: how long an ESC is held for the rest of its sequence,
// in ticks - shared with the SSH pty (pty-2).
use input::serial::{Decoder, Input, SEQUENCE_WAIT};
use taaj::{println, Error, Handle};

taaj::program!(main);

#[cfg(not(any(target_arch = "riscv64", target_arch = "riscv32", target_arch = "mips64", target_arch = "x86", target_arch = "s390x", target_arch = "sparc64", target_arch = "powerpc64")))]
use pl011::Port;
#[cfg(any(target_arch = "riscv64", target_arch = "riscv32", target_arch = "mips64", target_arch = "x86", target_arch = "sparc64"))]
use ns16550::Port;
#[cfg(any(target_arch = "s390x", target_arch = "powerpc64"))]
use sclp::Port;

/// Where the port's registers start in the page given: at its start on
/// RISC-V's `virt`; on MIPS64's Malta (K173, k173-4) the PC's COM1, ISA
/// port 0x3f8, in the page of the ISA window the kernel hands over; on
/// SPARC64's sun4u (k173-5) the EBus's 16550 at 0x3f8 of its 8 KiB page.
/// MIPS64 has two boards (k173-8): `registers_at` chooses.
/// (None on the 32-bit PC, s390x and PowerPC64: ports, or a handle.)
#[cfg(not(any(target_arch = "mips64", target_arch = "sparc64", target_arch = "x86", target_arch = "s390x", target_arch = "powerpc64")))]
const REGISTERS_AT: usize = 0;
#[cfg(any(target_arch = "mips64", target_arch = "sparc64"))]
const REGISTERS_AT: usize = 0x3F8;

/// MIPS64 (k173-8): QEMU's loongson3-virt - and a real Loongson-3 - has
/// its 16550 at 0x1fe001e0, 0x1e0 of its page, where Malta has COM1 at
/// 0x3f8 of the ISA window's. Told apart by the 16550's scratch
/// register, written and read back at 0x1e0: Malta answers there from
/// its unused ISA ports (all ones, writes lost), so 0x1e0 is tried
/// first; on loongson3-virt nothing is at 0x3f8 of the page.
#[cfg(target_arch = "mips64")]
fn registers_at(page: *mut u8) -> usize {
    const LOONGSON: usize = 0x1E0;
    const SCRATCH: usize = 7;
    let mut found = true;
    for value in [0x5A, 0xA5] {
        // SAFETY: inside the page mapped - a 16550's scratch register
        // on loongson3-virt, an unused ISA port on Malta.
        unsafe {
            page.add(LOONGSON + SCRATCH).write_volatile(value);
            found &= page.add(LOONGSON + SCRATCH).read_volatile() == value;
        }
    }
    if found { LOONGSON } else { REGISTERS_AT }
}

/// How soon a key is offered again to a reader that had no room.
const RETRY_WAIT: u64 = 1;

/// After how many interrupts the driver says that they arrive.
const INTERRUPTS_SAID: u32 = 8;

/// An Arm PL011 (AArch64's QEMU machine).
#[cfg(not(any(target_arch = "riscv64", target_arch = "riscv32", target_arch = "mips64", target_arch = "x86", target_arch = "s390x", target_arch = "sparc64", target_arch = "powerpc64")))]
mod pl011 {
    // The PL011's registers, as byte offsets; each 32 bits.
    const DATA: usize = 0x00;
    const FLAGS: usize = 0x18;
    const INTERRUPT_CLEAR: usize = 0x44;

    /// Flag: nothing has arrived that has not been read.
    const RECEIVE_EMPTY: u32 = 1 << 4;
    /// Interrupt: bytes have sat in the receive queue for a while without
    /// reaching the mark. Without this one a single typed letter would
    /// wait for more to arrive.
    const RECEIVE_TIMEOUT: u32 = 1 << 6;

    pub struct Port(*mut u32);

    impl Port {
        fn read(&self, register: usize) -> u32 {
            // SAFETY: a register of the PL011 this process was given, inside
            // the page it mapped. Volatile: reading the data register takes
            // a byte out of the queue.
            unsafe { self.0.byte_add(register).read_volatile() }
        }

        fn write(&self, register: usize, value: u32) {
            // SAFETY: as for `read`.
            unsafe { self.0.byte_add(register).write_volatile(value) }
        }

        /// The next byte that has arrived, if any.
        pub fn next(&self) -> Option<u8> {
            (self.read(FLAGS) & RECEIVE_EMPTY == 0).then(|| self.read(DATA) as u8)
        }
    }

    impl Port {
        pub fn new(registers: *mut u8) -> Port {
            Port(registers.cast())
        }

        /// The kernel set the line up (speed, queues) and still sends on
        /// it - by the port's transmit interrupt (K22). So the interrupt
        /// mask is the kernel's alone: it lets in bytes arriving each
        /// time this driver waits on the line, and keeps them out from
        /// when they come until it waits again. Never written here: one
        /// write would undo the kernel's transmit half. (k82-hunt-1's
        /// change, put in this module at night-b17's merge.)
        /// (Only the timeout is ever cleared by hand: the other clears
        /// itself when the queue has been read empty, and must stay up
        /// while it has not.)
        pub fn start(&self) {
            self.write(INTERRUPT_CLEAR, RECEIVE_TIMEOUT);
        }

        /// Before reading: the timeout's interrupt, cleared.
        pub fn acknowledge(&self) {
            self.write(INTERRUPT_CLEAR, RECEIVE_TIMEOUT);
        }
    }
}

/// A 16550 (RISC-V's `virt`, "ns16550a"; K169): one byte a register.
/// The firmware set the speed; the kernel writes its log through the
/// transmit register, polling, and never touches the others - so the
/// interrupts are this driver's alone. The 32-bit PC's COM1 (K175) the
/// same, its registers I/O ports from 0x3F8: the kernel set the line up
/// and writes its log there polling, leaving the interrupts to this
/// driver (its ISA IRQ 4 is the line init hands on). Malta's (MIPS64,
/// k173-4) is RISC-V's kind: the PC's COM1, its registers in memory
/// through the board's ISA window.
#[cfg(any(target_arch = "riscv64", target_arch = "riscv32", target_arch = "mips64", target_arch = "x86", target_arch = "sparc64"))]
mod ns16550 {
    /// Received data (read), the interrupts let in, the modem's
    /// outputs, the line's status.
    const DATA: usize = 0;
    const INTERRUPT_ENABLE: usize = 1;
    const MODEM_CONTROL: usize = 4;
    const LINE_STATUS: usize = 5;
    /// Interrupt: data has arrived - with the queues on, also when a
    /// byte has waited in it a while (the 16550's "timeout"), so one
    /// typed letter does not wait for more.
    const RECEIVED: u8 = 1 << 0;
    /// OUT2: on a PC's port it lets the interrupt out of the chip. Set,
    /// so the driver does not depend on a 16550 that ignores it.
    const OUT2: u8 = 1 << 3;
    /// Line status: a byte is waiting.
    const DATA_READY: u8 = 1 << 0;

    #[cfg(any(target_arch = "riscv64", target_arch = "riscv32", target_arch = "mips64", target_arch = "sparc64"))]
    pub struct Port(*mut u8);

    #[cfg(any(target_arch = "riscv64", target_arch = "riscv32", target_arch = "mips64", target_arch = "sparc64"))]
    impl Port {
        pub fn new(registers: *mut u8) -> Port {
            Port(registers)
        }

        fn read(&self, register: usize) -> u8 {
            // SAFETY: a register of the 16550 this process was given,
            // inside the page it mapped. Volatile: reading the data
            // register takes a byte out of the queue.
            unsafe { self.0.add(register).read_volatile() }
        }

        fn write(&self, register: usize, value: u8) {
            // SAFETY: as for `read`.
            unsafe { self.0.add(register).write_volatile(value) }
        }
    }

    /// The 32-bit PC's: COM1's ports, from its base.
    #[cfg(target_arch = "x86")]
    pub struct Port(u16);

    #[cfg(target_arch = "x86")]
    impl Port {
        /// COM1's first port.
        pub const COM1: u16 = 0x3F8;

        pub fn new(base: u16) -> Port {
            Port(base)
        }

        fn read(&self, register: usize) -> u8 {
            // SAFETY: a port of the 16550 this process was given, enabled
            // (`ioports_enable`). Reading the data port takes a byte out
            // of the queue.
            unsafe { taaj::port::in8(self.0 + register as u16) }
        }

        fn write(&self, register: usize, value: u8) {
            // SAFETY: as for `read`.
            unsafe { taaj::port::out8(self.0 + register as u16, value) }
        }
    }

    impl Port {

        /// The next byte that has arrived, if any.
        pub fn next(&self) -> Option<u8> {
            (self.read(LINE_STATUS) & DATA_READY != 0).then(|| self.read(DATA))
        }

        /// Interrupts for bytes arriving, and for nothing else: not for
        /// room to send (the kernel writes, polling), nor for the line
        /// or the modem.
        pub fn start(&self) {
            self.write(MODEM_CONTROL, self.read(MODEM_CONTROL) | OUT2);
            self.write(INTERRUPT_ENABLE, RECEIVED);
        }

        /// Nothing to clear by hand: the interrupt stops when the queue
        /// has been read empty.
        pub fn acknowledge(&self) {}
    }
}

/// s390x's console (k172-3): the SCLP's VT220 console, which only the
/// kernel can speak to (`servc` is privileged). The kernel keeps what is
/// typed, and this driver reads it through the console's device handle
/// (abi::device::CONSOLE_READ) - the bytes only: what they mean is
/// still this driver's. Its line fires when bytes come.
///
/// PowerPC64's pseries (K171, k171-2) the same way: its console is the
/// hypervisor's vty, which only the kernel can reach (H_GET_TERM_CHAR is
/// an hcall), so the kernel keeps the bytes and this driver reads them
/// through the console's handle.
#[cfg(any(target_arch = "s390x", target_arch = "powerpc64"))]
mod sclp {
    use core::cell::Cell;
    use taaj::Handle;

    pub struct Port {
        device: Handle,
        /// Bytes read from the kernel, not yet taken: `held[next..end]`.
        held: Cell<[u8; 64]>,
        next: Cell<usize>,
        end: Cell<usize>,
    }

    impl Port {
        pub fn new(device: Handle) -> Port {
            Port { device, held: Cell::new([0; 64]), next: Cell::new(0), end: Cell::new(0) }
        }

        /// The next byte typed, if any.
        pub fn next(&self) -> Option<u8> {
            if self.next.get() == self.end.get() {
                let mut held = [0u8; 64];
                let taken = taaj::device::console_read(self.device, &mut held).unwrap_or(0);
                self.held.set(held);
                self.next.set(0);
                self.end.set(taken);
                if taken == 0 {
                    return None;
                }
            }
            let at = self.next.get();
            self.next.set(at + 1);
            Some(self.held.get()[at])
        }

        /// The kernel lets the console's input in when it hands it out.
        pub fn start(&self) {}

        /// Nothing to clear: the line fires once for each batch.
        pub fn acknowledge(&self) {}
    }
}

/// The next display message, and the channel that came with it if it
/// is a SIZE question (K44) or a FORGET (login-screen-1). Any other handles are closed: a message
/// whose handles found no room would stay at the head of the queue,
/// refused again for ever.
fn receive(channel: Handle, message: &mut [u8]) -> Result<(usize, Option<Handle>), Error> {
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = taaj::receive(channel, message, &mut handles)?;
    let keep = (n, count) == (1, 1) && (message[0] == abi::display::SIZE || message[0] == abi::display::FORGET);
    if !keep {
        for &handle in &handles[..count] {
            let _ = taaj::close(handle);
        }
    }
    Ok((n, keep.then_some(handles[0])))
}

/// Shows `text` (terminal bytes, as the display takes them). A form
/// feed clears the PC's screen; a terminal is asked to in its own way.
fn show(text: &[u8]) {
    // Shared with the SSH pty (pty-1), whose far end is a terminal too.
    input::serial::form_feeds_cleared(text, &mut |piece: &[u8]| {
        let _ = taaj::debug_write(piece);
    });
}

fn main() -> i64 {
    let (Some(interrupt), Some(registers), Some(keys), Some(text)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[serial] no capabilities - nothing to drive");
        return 1;
    };
    let mut pings = taaj::startup_handle(4);
    // The 32-bit PC (K175): COM1's ports, not memory.
    #[cfg(target_arch = "x86")]
    let port = match taaj::ioports_enable(registers) {
        Ok(()) => Port::new(Port::COM1),
        Err(error) => {
            println!("[serial] cannot use the port's registers: {error:?}");
            return 2;
        }
    };
    // On s390x the console's device handle: nothing to map (k172-3).
    // And on PowerPC64 the vty's (k171-2).
    #[cfg(any(target_arch = "s390x", target_arch = "powerpc64"))]
    let port = Port::new(registers);
    #[cfg(not(any(target_arch = "x86", target_arch = "s390x", target_arch = "powerpc64", target_arch = "mips64")))]
    let port = match taaj::memory_map(registers, true) {
        // SAFETY: REGISTERS_AT is inside the page mapped.
        Ok(page) => Port::new(unsafe { page.cast::<u8>().add(REGISTERS_AT) }),
        Err(error) => {
            println!("[serial] cannot map the port's registers: {error:?}");
            return 2;
        }
    };
    #[cfg(target_arch = "mips64")]
    let port = match taaj::memory_map(registers, true) {
        // SAFETY: `registers_at` is inside the page mapped.
        Ok(page) => Port::new(unsafe { page.cast::<u8>().add(registers_at(page.cast())) }),
        Err(error) => {
            println!("[serial] cannot map the port's registers: {error:?}");
            return 2;
        }
    };
    // Ready for bytes arriving (`Port::start`: on the PL011 the mask is
    // the kernel's, K22; the 16550's interrupts are this driver's).
    port.start();
    println!("[serial] serial port ready: keys in, text out (driver in user mode, process {})", taaj::process_id());

    // How often the port's interrupt was taken. Said once, a little
    // way in: a driver that only ever looked at the port when something
    // else woke it would still work, slowly, and nothing would show it.
    let mut interrupts = 0u32;
    let mut decoder = Decoder::new();
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    // The line being typed, and the mode (K?-line-discipline).
    let mut discipline = Discipline::new();
    // What could not be sent yet - a line, or a key in a raw mode: its
    // reader's queue was full. While anything is here no more is read
    // from the port (below); a mode's change may add one more piece.
    let mut unsent = Held::<4, PIECE_MAX>::new();
    // Why sending failed for good, if it did: the code to end with.
    let failed = core::cell::Cell::new(None::<i64>);
    let mut send = |piece: &[u8]| match taaj::send(keys, piece, &[]) {
        Ok(()) => Sent::Sent,
        Err(Error::QueueFull) => Sent::Full,
        Err(Error::PeerClosed) => {
            failed.set(Some(0)); // nobody listening any more
            Sent::Failed
        }
        Err(_) => {
            failed.set(Some(4));
            Sent::Failed
        }
    };
    // Starting: the text already waiting is shown before any key is
    // read. A driver that replaces one that stopped finds the shell's
    // prompt (and its READ) in the queue, and the keys typed meanwhile in
    // the port; taking the keys first, their echo came before the prompt
    // and the command's output after it (`taaj:/> unseen`,
    // K?-line-discipline's bug 2).
    let mut starting = true;
    loop {
        // Everything that has arrived, first: before the driver waits
        // again the port must have nothing left to interrupt about -
        // its line stays raised for as long as it has.
        //
        // Unless the reader is not keeping up. `kbd` then drops keys: a
        // keyboard cannot be told to wait. A serial line can. What is
        // not read here stays in the port's queue; when that is full
        // the port stops taking bytes, and the other end holds on to
        // them. Nothing typed is lost, however long the shell is busy.
        port.acknowledge();
        unsent.flush(&mut send);
        // And unless the line discipline has no room left for keys typed
        // while nobody waits for them: those too stay in the port.
        while !starting && unsent.is_empty() && discipline.has_room(input::serial::KEY_MAX) {
            let Some(byte) = port.next() else { break };
            match decoder.feed(byte) {
                Input::Nothing => {}
                Input::Bytes(bytes) => discipline.key(bytes.as_bytes(), &mut |shown: &[u8]| show(shown), &mut |piece: &[u8]| unsent.send(piece, &mut send)),
                Input::Function(12) => {
                    println!("[serial] F12: simulating a driver bug - reading address 0");
                    // SAFETY: none - this is the bug.
                    return unsafe { core::ptr::read_volatile(core::ptr::null::<i64>()) };
                }
                Input::Function(11) => {
                    println!("[serial] F11: simulating a driver bug - looping forever");
                    loop {
                        core::hint::spin_loop();
                    }
                }
                Input::Function(_) => {}
            }
        }

        // A key, text to show, or init asking whether this loop still
        // turns. With half an escape sequence in hand, not for long.
        // And with a key unsent, not for the port at all - it has more,
        // and would say so at once, again and again: for the other two
        // only, and soon to try the reader again.
        let others: [Handle; 2] = [text, pings.unwrap_or(text)];
        let all: [Handle; 3] = [interrupt, others[0], others[1]];
        let now = taaj::ticks();
        if let Some(code) = failed.get() {
            return code;
        }
        let ready = if starting {
            match taaj::object_wait_until(&others, now) {
                Ok(None) => {
                    starting = false;
                    continue;
                }
                ready => ready.map(|ready| ready.map(|index| index + 1)),
            }
        } else if !unsent.is_empty() {
            taaj::object_wait_until(&others, now + RETRY_WAIT).map(|ready| ready.map(|index| index + 1))
        } else {
            taaj::object_wait_until(&all, if decoder.holding() { now + SEQUENCE_WAIT } else { u64::MAX })
        };
        match ready {
            Ok(Some(0)) => {
                // Taken, so that the next one can come. The bytes are
                // read at the top of the loop.
                if taaj::interrupt_wait(interrupt).is_err() {
                    return 5;
                }
                interrupts += 1;
                if interrupts == INTERRUPTS_SAID {
                    println!("[serial] {interrupts} interrupts taken: the port says when it has something");
                }
            }
            Ok(Some(1)) => match receive(text, &mut message) {
                Ok((n, _)) if n >= 1 && message[0] == abi::display::TEXT => show(&message[1..n]),
                // How the keys are to be treated (K?-line-discipline), and
                // since k45-tty-1 which keys do what (the long form).
                Ok((n, _)) if abi::display::mode_of_message(&message[..n]).is_some() => {
                    discipline.mode_message(&message[..n], &mut |piece: &[u8]| unsent.send(piece, &mut send));
                }
                // The shell waits for the next piece: the keys kept
                // meanwhile are taken, and shown, now.
                Ok((1, _)) if message[0] == abi::display::READ => {
                    discipline.read(&mut |shown: &[u8]| show(shown), &mut |piece: &[u8]| unsent.send(piece, &mut send));
                }
                // How big this terminal is (K44). The serial line does not
                // say, so the size every terminal starts as: 80 by 24 - as
                // a Unix system says for a serial terminal it knows nothing
                // of. The far end may be bigger; a program that lays out a
                // screen fits in it.
                Ok((1, Some(answer_to))) if message[0] == abi::display::SIZE => {
                    let _ = taaj::send(answer_to, &abi::display::size_answer(input::serial::COLUMNS_UNKNOWN, input::serial::ROWS_UNKNOWN), &[]);
                    let _ = taaj::close(answer_to);
                }
                // A log off (login-screen-1): the serial line keeps
                // nothing for a crash - nothing to forget, done.
                Ok((1, Some(answer_to))) if message[0] == abi::display::FORGET => {
                    let _ = taaj::send(answer_to, &abi::display::forget_answer(true), &[]);
                    let _ = taaj::close(answer_to);
                }
                Ok((n, _)) if n == 9 && message[0] == abi::display::STALL => {
                    let ticks = u64::from_le_bytes(message[1..9].try_into().unwrap_or([0; 8]));
                    if (1..=abi::STALL_MAX).contains(&ticks) {
                        println!("[serial] asked to stall: doing nothing for {ticks} ticks");
                        taaj::sleep(ticks);
                        println!("[serial] working again");
                    }
                }
                Ok(_) => {} // nothing this driver knows: dropped
                Err(Error::PeerClosed) => return 0,
                Err(_) => return 6,
            },
            Ok(Some(_)) => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            // Nothing more came: an ESC alone was the Escape key. (Or
            // it is only time to try the reader again.)
            Ok(None) if unsent.is_empty() => {
                if let Some(bytes) = decoder.flush() {
                    discipline.key(bytes.as_bytes(), &mut |shown: &[u8]| show(shown), &mut |piece: &[u8]| unsent.send(piece, &mut send));
                }
            }
            Ok(None) => {}
            Err(_) => return 5,
        }
    }
}
