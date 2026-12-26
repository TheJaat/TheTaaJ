//! stepcheck: the kernel's debugging of a program by the CPU's own means
//! (TheTaaJ K262, debug-kernel-2), checked from a program, as a
//! debugger uses them. The kernel's self-test starts it with a launcher
//! (handle 1); it starts `stepee` stopped at its entry, and then:
//!
//! - **the entry:** the first stop is ENTRY, at the program's entry;
//!   THREADS lists its one thread, by the id the stop gave;
//! - **single steps** (STEP), each stopping again, as STEP, by the same
//!   thread id, the trap flag (x86) or PSTATE.SS (AArch64) never in its
//!   registers:
//!   - over the `syscall` / `svc` of a `yield`: one stop, just after it;
//!   - over a store to a stack page not yet there: one stop, after it
//!     (the page fault the kernel fills between is not a step);
//! - **bad slots refused** (HW_SET): an address not aligned to its
//!   length, one in the kernel's half, a length the CPU cannot watch;
//! - **a watchpoint** on a word: the store to it stops the thread, as
//!   HARDWARE, with the word's address;
//! - **a hardware breakpoint**: CONTINUE stops it there, as HARDWARE;
//!   a STEP from there goes past it, one instruction;
//! - **a read watch on what `mov ss` loads** (x86), the `syscall` just
//!   after it: the CPU holds the debug exception back into the kernel's
//!   entry, which must drop it (CVE-2018-8897) - the next stop is a
//!   breakpoint after the system call. AArch64: the load stops it, as a
//!   watchpoint, then the breakpoint;
//! - **a signal** delivered by the stepped instruction (it sends one to
//!   itself): the step stops at the handler's first instruction;
//! - **detaching** with a step under way and a breakpoint still set on
//!   its exit: the program runs to its end, exit code 0 - no stop, no
//!   stray debug exception;
//! - **the load bias** (IMAGES, aslr-c-1): `stepee` started twice more,
//!   each time stopped at its entry: one image, its bias a whole number
//!   of pages, and the entry less the bias - where `stepee` was linked
//!   to start - the same both times, whatever each bias was. Asked with
//!   room for none, it still says how many;
//! - **a handle with DEBUG buried** (BURIED, debug-buried-1): `stepee`
//!   started stopped, its one handle with DEBUG sent into a channel
//!   whose receiving end is closed unread: it is let go, and runs to
//!   its end with 0.
//!
//! Its exit code: 0, or a bit for each check that failed (`FAILED`),
//! which the kernel's self-test names.

#![no_std]
#![no_main]

extern crate alloc;

use abi::debug::{hw, op, reason, Stop};
use abi::signal::Context;
use taaj::{println, Handle};

taaj::program!(main);

/// The checks, one bit each.
const ENTRY: i64 = 1 << 0;
const THREADS: i64 = 1 << 1;
const STEP: i64 = 1 << 2;
const SYSCALL: i64 = 1 << 3;
const FAULT: i64 = 1 << 4;
const HIDDEN: i64 = 1 << 5;
const REFUSED: i64 = 1 << 6;
const WATCH: i64 = 1 << 7;
const BREAK: i64 = 1 << 8;
const SIGNAL: i64 = 1 << 9;
const DETACH: i64 = 1 << 10;
const SAME_ID: i64 = 1 << 11;
const HELD_BACK: i64 = 1 << 12;
/// IMAGES (aslr-c-1): the load bias a debugger answers `qOffsets` with.
const IMAGES: i64 = 1 << 13;
/// A handle with DEBUG buried unread (debug-buried-1): the program it
/// names, started stopped, must be let go, not left stopped for ever.
const BURIED: i64 = 1 << 14;

/// The step flag in a context's flags: x86's TF, AArch64's PSTATE.SS.
#[cfg(target_arch = "x86_64")]
const STEP_FLAG: u64 = 1 << 8;
#[cfg(not(target_arch = "x86_64"))]
const STEP_FLAG: u64 = 1 << 21;

/// A watchpoint's slot for HW_SET: x86's shares the four with
/// breakpoints; AArch64's has its own numbers.
#[cfg(target_arch = "x86_64")]
const WATCH_SLOT: u64 = 1;
#[cfg(not(target_arch = "x86_64"))]
const WATCH_SLOT: u64 = hw::WATCH_SLOTS;
/// The slot a watchpoint's stop names (bits 8-15 of HARDWARE): x86's
/// own number, the one HW_SET took (its four slots are shared by both
/// kinds); AArch64's watchpoint by its number among the watchpoints, 0
/// for the first (debug::hardware).
#[cfg(target_arch = "x86_64")]
const WATCH_REPORTED: u64 = WATCH_SLOT;
#[cfg(not(target_arch = "x86_64"))]
const WATCH_REPORTED: u64 = 0;

/// Where stepee's table says things are (stepee.rs).
const CODE: usize = 0;
const SYSCALL_AT: usize = 1;
const AFTER_SYSCALL: usize = 2;
const FAULT_AT: usize = 3;
const AFTER_FAULT: usize = 4;
const WATCH_AT: usize = 5;
const AFTER_WATCH: usize = 6;
const WATCHED: usize = 7;
const BREAK_AT: usize = 8;
const AFTER_BREAK: usize = 9;
const SIGNAL_AT: usize = 10;
const HANDLER: usize = 11;
const EXIT_AT: usize = 12;
const MOVSS_AT: usize = 13;
const AFTER_MOVSS: usize = 14;
const SS_WORD: usize = 15;
const TABLE: usize = 16;

struct Debugee {
    process: Handle,
    thread: u64,
    failed: core::cell::Cell<i64>,
}

impl Debugee {
    fn check(&self, bit: i64, holds: bool, what: &str) {
        if !holds {
            println!("[stepcheck] FAILED: {what}");
            self.failed.set(self.failed.get() | bit);
        }
    }

    fn call(&self, operation: u64, a: u64, b: u64, c: u64) -> Result<u64, abi::Error> {
        taaj::process_debug(self.process, operation, a, b, c)
    }

    /// The next stop: its thread and why.
    fn wait(&self) -> Option<(u64, Stop)> {
        let mut words = [0u64; Stop::WORDS];
        let thread = self.call(op::WAIT, 300, words.as_mut_ptr() as u64, 0).ok()?;
        Some((thread, Stop::from_words(words)))
    }

    fn registers(&self) -> Option<Context> {
        let mut bytes = [0u8; abi::signal::CONTEXT_SIZE];
        self.call(op::GET_REGISTERS, self.thread, bytes.as_mut_ptr() as u64, 0).ok()?;
        Context::from_bytes(&bytes)
    }

    /// One instruction: the stop it ends at (its pc), if a STEP stop of
    /// the same thread.
    fn step(&self) -> Option<u64> {
        self.call(op::STEP, self.thread, 0, 0).ok()?;
        let (thread, stop) = self.wait()?;
        self.check(SAME_ID, thread == self.thread, "a step stopped another thread id");
        self.check(STEP, stop.reason == reason::STEP, "a step stopped for another reason");
        let pc = self.registers()?.pc;
        self.check(HIDDEN, self.registers().is_some_and(|c| c.flags & STEP_FLAG == 0), "the step flag showed in the registers");
        self.check(STEP, stop.address == pc, "a step's stop was not at its pc");
        Some(pc)
    }

    /// Steps until the pc is `at` (a few instructions at most).
    fn step_to(&self, at: u64) -> bool {
        for _ in 0..16 {
            match self.registers() {
                Some(c) if c.pc == at => return true,
                Some(_) => {
                    if self.step().is_none() {
                        return false;
                    }
                }
                None => return false,
            }
        }
        false
    }

    fn go(&self) -> Option<(u64, Stop)> {
        self.call(op::CONTINUE, 0, 0, 0).ok()?;
        self.wait()
    }
}

fn main() -> i64 {
    let launcher: Handle = 1;
    let process = match taaj::spawn_from(launcher, None, "stepee", &[], 0, true) {
        Ok(process) => process,
        Err(e) => {
            println!("[stepcheck] FAILED: stepee not started stopped: {e:?}");
            return ENTRY;
        }
    };
    let mut d = Debugee { process, thread: 0, failed: core::cell::Cell::new(0) };

    // The entry.
    let Some((thread, stop)) = d.wait() else {
        println!("[stepcheck] FAILED: stepee did not stop at its entry");
        let _ = taaj::kill(process);
        return ENTRY;
    };
    d.thread = thread;
    let entry = stop.address;
    d.check(ENTRY, stop.reason == reason::ENTRY, "the first stop was not ENTRY");
    d.check(ENTRY, d.registers().is_some_and(|c| c.pc == entry), "the entry stop's pc was not the entry");
    let mut ids = [0u64; 4];
    let count = d.call(op::THREADS, 0, ids.as_mut_ptr() as u64, ids.len() as u64);
    d.check(THREADS, count == Ok(1) && ids[0] == thread, "THREADS did not list the one thread by its id");

    // stepee's table: each word the distance from itself.
    let mut words = [0u64; TABLE];
    let table = entry + 8;
    let read = d.call(op::READ, table, words.as_mut_ptr() as u64, (TABLE * 8) as u64);
    if read.is_err() {
        println!("[stepcheck] FAILED: stepee's table not read");
        let _ = taaj::kill(process);
        return d.failed.get() | ENTRY;
    }
    let at = |n: usize| (table + 8 * n as u64).wrapping_add(words[n]);

    // Steps: the first, over the jump; over a system call; over a fault.
    d.check(STEP, d.step() == Some(at(CODE)), "the first step did not end after the jump");
    d.check(SYSCALL, d.step_to(at(SYSCALL_AT)), "never stepped to the yield's system call");
    d.check(SYSCALL, d.step() == Some(at(AFTER_SYSCALL)), "the step over the system call did not stop once, just after it");
    d.check(FAULT, d.step_to(at(FAULT_AT)), "never stepped to the store that faults");
    d.check(FAULT, d.step() == Some(at(AFTER_FAULT)), "the step over the page fault did not end after the store");

    // Bad slots, refused.
    let invalid = Err(abi::Error::InvalidArgument);
    let write8 = hw::kind_and_length(hw::WRITE, 8);
    d.check(REFUSED, d.call(op::HW_SET, WATCH_SLOT, at(WATCHED) + 4, write8) == invalid, "a watchpoint not aligned to its length was taken");
    d.check(REFUSED, d.call(op::HW_SET, WATCH_SLOT, 0xffff_8000_0000_0000, write8) == invalid, "a watchpoint in the kernel's half was taken");
    d.check(REFUSED, d.call(op::HW_SET, WATCH_SLOT, at(WATCHED), hw::kind_and_length(hw::WRITE, 3)) == invalid, "a watchpoint of 3 bytes was taken");
    d.check(REFUSED, d.call(op::HW_SET, 0, at(BREAK_AT), hw::kind_and_length(hw::EXECUTE, 2)) == invalid, "a breakpoint of 2 bytes was taken");
    let slots = d.call(op::HW_SLOTS, 0, 0, 0).unwrap_or(0);
    d.check(WATCH, slots & 0xffff_ffff >= 1 && slots >> 32 >= 1, "HW_SLOTS said no slots");

    // A watchpoint: the store stops it, with the word's address.
    d.check(WATCH, d.call(op::HW_SET, WATCH_SLOT, at(WATCHED), write8) == Ok(0), "the watchpoint was refused");
    d.check(BREAK, d.call(op::HW_SET, 0, at(BREAK_AT), hw::kind_and_length(hw::EXECUTE, 0)) == Ok(0), "the breakpoint was refused");
    match d.go() {
        Some((thread, stop)) => {
            d.check(SAME_ID, thread == d.thread, "the watchpoint stopped another thread id");
            d.check(WATCH, stop.reason & 0xff == reason::HARDWARE && stop.reason >> 8 == WATCH_REPORTED, "the watchpoint's stop was not HARDWARE, at the slot it was set in");
            d.check(WATCH, stop.address == at(WATCHED), "the watchpoint's stop did not give the word's address");
            // After the store on x86-64, before it on AArch64.
            let pc = d.registers().map_or(0, |c| c.pc);
            d.check(WATCH, pc == at(AFTER_WATCH) || (cfg!(target_arch = "aarch64") && pc == at(WATCH_AT)), "the watchpoint stopped somewhere else");
        }
        None => d.check(WATCH, false, "the store to the watched word did not stop it"),
    }
    let _ = d.call(op::HW_SET, WATCH_SLOT, 0, 0);

    // A hardware breakpoint, and a step past it.
    match d.go() {
        Some((_, stop)) => {
            d.check(BREAK, stop.reason & 0xff == reason::HARDWARE && stop.address == at(BREAK_AT), "the breakpoint's stop was not HARDWARE at its address");
            d.check(BREAK, d.step() == Some(at(AFTER_BREAK)), "a step from the breakpoint did not go past it");
        }
        None => d.check(BREAK, false, "the breakpoint did not stop it"),
    }
    let _ = d.call(op::HW_SET, 0, 0, 0);

    // A read watch on the word `mov ss` loads, a `syscall` after it.
    // x86 holds the debug exception back into the kernel's entry, which
    // drops it: the next stop is the breakpoint after the system call.
    // (An emulator may report it in user mode instead: a watch stop
    // first, which is no harm.) AArch64: the load stops it first.
    let read2 = hw::kind_and_length(hw::READ_WRITE, 2);
    d.check(HELD_BACK, d.call(op::HW_SET, WATCH_SLOT, at(SS_WORD), read2) == Ok(0), "the read watch on mov ss's word was refused");
    d.check(HELD_BACK, d.call(op::HW_SET, 0, at(AFTER_MOVSS), hw::kind_and_length(hw::EXECUTE, 0)) == Ok(0), "the breakpoint after mov ss's system call was refused");
    let (mut watched, mut arrived) = (false, false);
    for _ in 0..3 {
        match d.go() {
            Some((_, stop)) if stop.reason & 0xff == reason::HARDWARE && stop.address == at(AFTER_MOVSS) => {
                arrived = true;
                break;
            }
            Some((_, stop)) if stop.reason & 0xff == reason::HARDWARE && stop.address == at(SS_WORD) => {
                let pc = d.registers().map_or(0, |c| c.pc);
                d.check(HELD_BACK, pc == at(MOVSS_AT) || pc == at(MOVSS_AT) + 4 || cfg!(target_arch = "x86_64"), "the read watch stopped somewhere else");
                watched = true;
            }
            _ => break,
        }
    }
    d.check(HELD_BACK, arrived, "never stopped at the breakpoint after mov ss; syscall");
    d.check(HELD_BACK, watched || cfg!(target_arch = "x86_64"), "the read of the watched word did not stop it");
    let _ = d.call(op::HW_SET, WATCH_SLOT, 0, 0);
    let _ = d.call(op::HW_SET, 0, 0, 0);

    // A signal it sends itself, from the stepped system call: the step
    // ends at the handler's first instruction.
    d.check(SIGNAL, d.step_to(at(SIGNAL_AT)), "never stepped to signal_send's system call");
    d.check(SIGNAL, d.step() == Some(at(HANDLER)), "the step into the signal did not stop at the handler's first instruction");

    // Detach with a step under way and a breakpoint on the exit: it must
    // run to its end by itself.
    let _ = d.call(op::HW_SET, 0, at(EXIT_AT), hw::kind_and_length(hw::EXECUTE, 0));
    let _ = d.call(op::STEP, d.thread, 0, 0);
    let ending = taaj::duplicate(process, abi::rights::KILL);
    let _ = taaj::close(process);
    match ending {
        Ok(ending) => match taaj::wait_any(&[ending]) {
            Ok((_, code)) => d.check(DETACH, code == 0, "detached, stepee did not run to its end with 0"),
            Err(_) => d.check(DETACH, false, "stepee's end not waited for"),
        },
        Err(_) => d.check(DETACH, false, "no handle kept to wait for stepee"),
    }
    d.failed.get() | images(launcher) | buried(launcher)
}

/// BURIED (debug-buried-1; TheJat-WSL, mails 328, 329): `stepee` started
/// stopped, and its one handle with DEBUG sent into a channel whose
/// receiving end is then closed unread - as an answer from init left
/// unread at its asker's channel was (libc-drain-1, start-drain-1). The
/// kernel buries the message; nobody holds a handle with DEBUG, nobody
/// has claimed it, so it must be let go: it runs to its end with 0
/// (stepee alone does all its steps and exits with 0). Before the fix it
/// stayed stopped before its first instruction for ever. Waited for
/// with a handle that has KILL only, which lets go of nothing.
fn buried(launcher: Handle) -> i64 {
    let Ok(process) = taaj::spawn_from(launcher, None, "stepee", &[], 0, true) else {
        println!("[stepcheck] FAILED: stepee not started stopped, for BURIED");
        return BURIED;
    };
    let Ok(ending) = taaj::duplicate(process, abi::rights::KILL) else {
        println!("[stepcheck] FAILED: no handle kept to wait for stepee, for BURIED");
        let _ = taaj::kill(process);
        let _ = taaj::close(process);
        return BURIED;
    };
    let sent = taaj::channel_create().and_then(|(near, far)| {
        let sent = taaj::send(near, b"stepee", &[process]);
        // The receiving end first, unread: the message is buried with it.
        let _ = taaj::close(far);
        let _ = taaj::close(near);
        sent
    });
    if let Err(e) = sent {
        println!("[stepcheck] FAILED: stepee's handle not sent, for BURIED: {e:?}");
        let _ = taaj::kill(process);
        let _ = taaj::close(process);
        let _ = taaj::kill(ending);
        let _ = taaj::close(ending);
        return BURIED;
    }
    // Ten seconds: stepee's run is a few system calls, a page fault and
    // a signal; emulated (TCG) and on a busy host alike, far less.
    let deadline = taaj::ticks() + 10 * abi::TICKS_PER_SECOND;
    let failed = match taaj::object_wait_until(&[ending], deadline) {
        Ok(Some(_)) => match taaj::wait_any(&[ending]) {
            Ok((_, 0)) => 0,
            other => {
                println!("[stepcheck] FAILED: BURIED: stepee let go, but ended with {other:?}");
                BURIED
            }
        },
        other => {
            println!("[stepcheck] FAILED: BURIED: stepee still stopped 10 s after its only handle with DEBUG was buried ({other:?})");
            let _ = taaj::kill(ending);
            let _ = taaj::wait_any(&[ending]);
            BURIED
        }
    };
    let _ = taaj::close(ending);
    if failed == 0 {
        println!("[stepcheck] BURIED: stepee, started stopped, ran to its end with 0 once its only handle with DEBUG was buried unread");
    }
    failed
}

/// IMAGES: two starts of `stepee`, each stopped at its entry, compared.
fn images(launcher: Handle) -> i64 {
    let mut linked = [0u64; 2];
    let mut biases = [0u64; 2];
    for run in 0..2 {
        let Ok(process) = taaj::spawn_from(launcher, None, "stepee", &[], 0, true) else {
            println!("[stepcheck] FAILED: stepee not started stopped, for IMAGES");
            return IMAGES;
        };
        let d = Debugee { process, thread: 0, failed: core::cell::Cell::new(0) };
        let stop = d.wait();
        let counted = d.call(op::IMAGES, 0, 0, 0);
        // Room for two: a third word left as it was shows nothing more
        // was written than there is.
        let mut words = [0u64, u64::MAX, u64::MAX];
        let count = d.call(op::IMAGES, 0, words.as_mut_ptr() as u64, 2);
        let _ = taaj::kill(process);
        let _ = taaj::close(process);
        let Some((_, stop)) = stop.filter(|(_, stop)| stop.reason == reason::ENTRY) else {
            println!("[stepcheck] FAILED: stepee did not stop at its entry, for IMAGES");
            return IMAGES;
        };
        if counted != Ok(1) || count != Ok(1) || words[1] != u64::MAX || words[2] != u64::MAX || !words[0].is_multiple_of(taaj::page_size()) {
            println!("[stepcheck] FAILED: IMAGES said {counted:?} with no room, {count:?} and {words:#x?} with room for two");
            return IMAGES;
        }
        biases[run] = words[0];
        linked[run] = stop.address.wrapping_sub(words[0]);
    }
    if linked[0] != linked[1] {
        println!("[stepcheck] FAILED: IMAGES: the entry less the bias was {:#x}, then {:#x}", linked[0], linked[1]);
        return IMAGES;
    }
    println!("[stepcheck] IMAGES: biases {:#x} and {:#x}, the entry linked at {:#x} both times", biases[0], biases[1], linked[0]);
    0
}
