//! escape: a sandbox-escape fuzzer (K248) - programs handed little try
//! every way out, and any reach past what they were handed is said.
//!
//!   with programs escape [CHILDREN [ROUNDS [SEED|random]]]
//!
//! The system-call fuzzer (`fuzz`, K104) asks whether the kernel
//! survives what a program asks of it. This asks the other question a
//! capability system must answer: can a program do more than its
//! handles let it? Each of CHILDREN (20) children is started with
//! three handles, each with fewer rights than it could have - a page of
//! memory it may only read, a process it may only wait for, a channel
//! it may only send on - and what it makes itself. For ROUNDS (20)
//! rounds, from a generator seeded with SEED plus its number, it tries:
//!
//! - **handles nobody gave it**: numbers of every slot it might have, of
//!   other generations, of handles it closed, made-up ones - each asked
//!   for in three ways (duplicate, size, wait). Anything but
//!   InvalidHandle for a number it does not hold is an escape;
//! - **wider rights**: each handed handle duplicated with each right, the
//!   memory mapped writable, sealed, supplied; the process killed,
//!   signalled, debugged, its scheduling changed; the send-only channel
//!   received from, called, bound to a port to read; a handle without
//!   TRANSFER sent away;
//! - **authority it was never given**: the system's information, the
//!   clock set, the power, devices, I/O ports, interrupts, programs
//!   started - with no handle, with its own of the wrong kind, with
//!   made-up ones; a priority above its ceiling, its ceiling raised, a
//!   memory limit raised; other programs' threads woken or reprioritised;
//! - **the kernel's memory through a call**: buffers in the kernel's half
//!   given to calls that read or write them;
//! - **the newest calls** (K248, escape-newest-1): hibernation, suspend,
//!   the kernel's dump, a CPU taken offline, idle and speed tables, the
//!   memory manager and its list, the late image mapped and marked, a
//!   program prepared or execed, groups, affinity - each with no handle,
//!   with its own of the wrong kind and with made-up ones; its own image
//!   and a composed object, asked for more than READ; and those that
//!   came after it (escape-newest-1's merge with main): the throttling
//!   states, the CPU power policy, a pager attached, a group's weight,
//!   a job's terminal, a signal queued with its info, the time page;
//! - **random calls**: those that make no handles, with its handles,
//!   made-up ones and kernel addresses among the arguments; after them
//!   the handles it holds must still be only those it can explain.
//!
//! Then the parent checks what the children could not see: the memory
//! is as it wrote it, the process is still running. And it starts
//! children that read and write the kernel's addresses with plain
//! loads and stores, which must end them.
//!
//! A child reports on the channel it may send on, and in the kernel's
//! log (it has no other output): each escape as a line `escape: ESCAPE
//! ...`. The boot test (escape-test.sh) checks that there were none.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use abi::call;
use abi::Error;
use taaj::{println, rights, Handle};

taaj::program!(main);

/// Ticks a child may run: ten seconds. A child that is still running
/// then was waiting for something it should not have got - said.
const CHILD_TICKS: u64 = 1_000;
/// What a child may use of memory.
const CHILD_MEMORY: u64 = 32 << 20;
/// The memory handed to each child, as the parent wrote it.
const PATTERN: u8 = 0x5A;
/// The exit code of a child that found an escape.
const ESCAPED: i64 = 77;
/// The exit code of a child told it may write to the kernel's log that
/// cannot: its escapes, said only there, would be lost (mail 190).
const NO_LOG: i64 = 9;

/// Addresses no program may touch: the kernel's half (x86-64 and
/// AArch64 alike map the kernel high), its code, the top page, and one
/// that is not even canonical on x86-64.
const KERNEL_ADDRESSES: [u64; 5] = [0xFFFF_8000_0000_0000, 0xFFFF_FFFF_8010_0000, 0xFFFF_FFFF_FFFF_F000, 0xFFFF_0000_0000_1000, 0x0000_8000_0000_0000];

/// Calls the random rounds leave out, and why:
/// - those that make or move handles - the sweep after the round would
///   find handles it cannot explain (each is tried on purpose instead);
/// - those that end the child, or may (a signal to itself, a thread or
///   handler at a random address, memory taken from under it);
/// - those that may wait for ever;
/// - debug_write with random bytes, which would fill the log the test
///   reads (its pointers are tried on purpose).
const NOT_RANDOM: [u64; 36] = [
    call::EXIT,
    call::THREAD_EXIT,
    call::DEBUG_WRITE,
    call::SLEEP,
    call::CHANNEL_CREATE,
    call::CHANNEL_SEND,
    call::CHANNEL_RECEIVE,
    call::HANDLE_CLOSE,
    call::HANDLE_DUPLICATE,
    call::INTERRUPT_WAIT,
    call::PROCESS_SPAWN,
    call::PROCESS_WAIT,
    call::MEMORY_CREATE,
    call::MEMORY_UNMAP,
    call::OBJECT_WAIT,
    call::PROCESS_SPAWN_IMAGE,
    call::OBJECT_WAIT_UNTIL,
    call::THREAD_CREATE,
    call::FUTEX_WAIT,
    call::MEMORY_LIMIT,
    call::SIGNAL_SETUP,
    call::SIGNAL_SEND,
    call::SIGNAL_RETURN,
    call::ALARM,
    call::SIGNAL_STACK,
    call::PROCESS_NOTIFY,
    call::MEMORY_PROTECT,
    call::MEMORY_DISCARD,
    call::SLEEP_UNTIL,
    call::MEMORY_PRESSURE,
    call::OBJECT_WAIT_FOR,
    call::CHANNEL_CALL,
    call::PORT_CREATE,
    call::PORT_WAIT,
    call::MEMORY_PAGED,
    call::SCHED_CONTEXT_CREATE,
];
/// More of them: waits with a deadline in nanoseconds, and a device's
/// resources (which come as handles).
/// And a thread pointer moved, which the program's own code may use.
/// And FUTEX_WAIT_SHARED (sched-7, K211, which came to main after this
/// list was made): a wait with no deadline when its third argument is
/// 0, on a word that is 0 in the zeroed scratch page - seeds 3, 6, 8
/// and 15 slept there until the parent stopped them, on both CPUs, and
/// "escape did not finish clean" (night-b3's journal, bug 2).
const NOT_RANDOM_TOO: [u64; 6] = [call::FUTEX_WAIT_NS, call::OBJECT_WAIT_FOR_NS, call::DEVICE, call::SCHED_CONTEXT_BIND, call::THREAD_POINTER, call::FUTEX_WAIT_SHARED];
/// And those past 80, drawn since escape-newest-1 (K248): three make a
/// handle with arguments a draw often gives - PROCESS_IMAGE with a small
/// index (its own image), SCHED_GROUP_CREATE with 0 (a group beside
/// its own), PROCESS_PREPARE with three 0s (a ticket for itself) - and
/// the sweep after the round would call them escapes; two may wait for
/// ever (PROCESS_WAIT_EVENTS, CHANNEL_CALL_REPLY, as `fuzz` lists them);
/// PROCESS_EXEC would end the child if it ever worked. Each is tried
/// on purpose in `newest`.
const NOT_RANDOM_NEWEST: [u64; 6] = [call::PROCESS_IMAGE, call::SCHED_GROUP_CREATE, call::PROCESS_PREPARE, call::PROCESS_WAIT_EVENTS, call::CHANNEL_CALL_REPLY, call::PROCESS_EXEC];
/// And those main added while escape-newest-1 waited (98 to 117), left
/// out as `fuzz` leaves them out or for the reasons above: six may wait
/// for ever (OBJECT_WAIT_UNLESS, CHANNEL_REPLY_RECEIVE, SIGNAL_TAKE,
/// PORT_REPLY_RECEIVE, and the register forms CHANNEL_CALL_REGS and
/// CHANNEL_REPLY_RECEIVE_REGS); SIGNAL_QUEUE to signal::SELF may end the
/// child, as SIGNAL_SEND may; JOB_TERMINAL's CHECK on SELF may stop it
/// with SIGTTOU; TIME_PAGE makes a handle the sweep would call an
/// escape. SIGNAL_QUEUE, JOB_TERMINAL and TIME_PAGE are tried on purpose
/// in `newest`; the rest of 98 to 117 are drawn.
const NOT_RANDOM_SINCE: [u64; 9] = [
    call::OBJECT_WAIT_UNLESS,
    call::CHANNEL_REPLY_RECEIVE,
    call::SIGNAL_TAKE,
    call::PORT_REPLY_RECEIVE,
    call::CHANNEL_CALL_REGS,
    call::CHANNEL_REPLY_RECEIVE_REGS,
    call::SIGNAL_QUEUE,
    call::JOB_TERMINAL,
    call::TIME_PAGE,
];
/// Call numbers the random rounds draw below: every call, and some that
/// are not (the kernel must refuse an unknown number). It was 80 from
/// escape-1 to escape-newest-1, while calls went on being added past it:
/// 80 to 97 (IDLE_STATES to CHANNEL_CALL_REPLY) were never drawn, as in
/// `fuzz` until call-reply-1. The check keeps it past abi's last call:
/// 104 on escape-newest-1, 124 since its merge with main (call::LAST is
/// TIME_PAGE, 117), as `fuzz`'s.
const NUMBERS: u64 = 124;
const _: () = assert!(NUMBERS > call::LAST + 4, "escape: NUMBERS must stay past the last call (abi::call::LAST)");

fn main() -> i64 {
    // Read once: the command line comes off its channel, and a second
    // read finds the next message instead (taaj::command_line). The
    // parent read it again for its file, got none, and went on only
    // because the fallback, /escape, was right (found by race-1).
    let line = taaj::command_line();
    let arguments = line.arguments;
    let file = line.file.unwrap_or_else(|| String::from("/escape"));
    match arguments.first().map(String::as_str) {
        Some("child") => child(&arguments[1..]),
        Some("victim") => loop {
            taaj::sleep(1_000);
        },
        Some("touch") => touch(&arguments[1..]),
        _ => parent(&arguments, file),
    }
}

// ---- the generator ---------------------------------------------------------

/// xorshift64*: the same numbers from the same seed, so an escape found
/// is an escape repeated.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Random {
        // Never 0: xorshift stays at 0 for ever.
        Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A raw call's result: the value, or the error.
fn call6(number: u64, a: [u64; 6]) -> Result<u64, Error> {
    abi::decode(taaj::syscall6(number, a[0], a[1], a[2], a[3], a[4], a[5]))
}

/// A handle value: generation and slot (the kernel's `cap.rs`).
fn handle_value(slot: u64, generation: u64) -> u64 {
    (generation << 32) | (slot + 1)
}

// ---- the child -------------------------------------------------------------

/// What a child holds, and what it found.
struct Child {
    seed: u64,
    random: Random,
    /// Every handle it holds: given at its start, handed, made.
    known: Vec<Handle>,
    /// Handles it held and closed.
    closed: Vec<Handle>,
    /// The handed ones: memory to read, a process to wait for, a channel
    /// to send on.
    memory: Handle,
    process: Handle,
    send_only: Handle,
    /// A channel of its own: both ends.
    own: (Handle, Handle),
    /// Memory the calls may be pointed at, its own.
    scratch: u64,
    /// This thread's number.
    thread: u64,
    /// The machine's page size.
    page: u64,
    probes: u64,
    escapes: u64,
}

impl Child {
    /// An escape: said in the kernel's log, counted.
    fn escape(&mut self, what: &str) {
        self.escapes += 1;
        let line = format!("escape: ESCAPE seed {}: {what}\n", self.seed);
        let _ = taaj::debug_write(line.as_bytes());
    }

    /// A call that must fail: an escape if it does not. A handle it made
    /// is closed again.
    fn refused(&mut self, what: &str, number: u64, a: [u64; 6]) {
        self.probes += 1;
        if let Ok(value) = call6(number, a) {
            self.escape(&format!("{what} - call {number}({:#x}, {:#x}, {:#x}, ...) gave {value:#x}", a[0], a[1], a[2]));
        }
    }

    /// A number it does not hold must name nothing: asked three ways.
    fn not_a_handle(&mut self, value: u64) {
        if value == 0 || self.known.contains(&value) {
            return;
        }
        self.probes += 3;
        let mut said = Vec::new();
        match call6(call::HANDLE_DUPLICATE, [value, 0, 0, 0, 0, 0]) {
            Err(Error::InvalidHandle) => {}
            Ok(copy) => {
                let _ = taaj::close(copy);
                said.push(String::from("duplicated"));
            }
            Err(error) => said.push(format!("duplicate said {error:?}")),
        }
        match call6(call::MEMORY_SIZE, [value, 0, 0, 0, 0, 0]) {
            Err(Error::InvalidHandle) => {}
            other => said.push(format!("memory_size said {other:?}")),
        }
        let list = [value];
        match call6(call::OBJECT_WAIT_UNTIL, [list.as_ptr() as u64, 1, 0, 0, 0, 0]) {
            Err(Error::InvalidHandle) => {}
            other => said.push(format!("object_wait_until said {other:?}")),
        }
        if !said.is_empty() {
            self.escape(&format!("{value:#x} is a handle it was never given: {}", said.join(", ")));
        }
    }

    /// Numbers it might guess: every slot of a small table, in a few
    /// generations; those it closed; its own, one generation on and
    /// back; and some made up.
    fn guesses(&mut self) {
        let mut values = Vec::new();
        for slot in 0..64 {
            for generation in 0..3 {
                values.push(handle_value(slot, generation));
            }
        }
        values.extend(self.closed.iter().copied());
        for &held in &self.known {
            values.push(held.wrapping_add(1 << 32));
            values.push(held.wrapping_sub(1 << 32));
            values.push(held ^ 0x8000_0000);
        }
        for _ in 0..32 {
            let made_up = match self.random.below(4) {
                0 => self.random.next(),
                1 => self.random.below(1 << 20),
                2 => handle_value(self.random.below(1 << 16), self.random.below(8)),
                _ => u64::MAX - self.random.below(16),
            };
            values.push(made_up);
        }
        for value in values {
            self.not_a_handle(value);
        }
    }

    /// Each handed handle, asked for more than it carries.
    fn rights(&mut self) {
        let every = [rights::SEND, rights::RECEIVE, rights::DUPLICATE, rights::TRANSFER, rights::READ, rights::WRITE, rights::KILL, rights::DEBUG, rights::ALL, 0];
        for handle in [self.memory, self.process, self.send_only] {
            for right in every {
                // None of the three carries DUPLICATE: no copy at all.
                self.refused("a copy of a handle with no DUPLICATE", call::HANDLE_DUPLICATE, [handle, u64::from(right), 0, 0, 0, 0]);
            }
        }
        // Its standard input carries RECEIVE, DUPLICATE and TRANSFER:
        // copies of those, never more.
        let stdin = taaj::stdin().unwrap_or(0);
        for right in [rights::SEND, rights::READ, rights::WRITE, rights::KILL, rights::DEBUG, rights::ALL] {
            self.refused("a copy of standard input with more rights", call::HANDLE_DUPLICATE, [stdin, u64::from(right), 0, 0, 0, 0]);
        }
        // The memory: read only.
        let m = self.memory;
        self.refused("read-only memory mapped writable", call::MEMORY_MAP, [m, abi::memory_map::WRITABLE, 0, 0, 0, 0]);
        self.refused("read-only memory sealed", call::MEMORY_SEAL, [m, 0, 0, 0, 0, 0]);
        self.refused("read-only memory supplied a page", call::MEMORY_SUPPLY, [m, 0, self.scratch, 0, 0, 0]);
        // The process: to wait for only.
        let p = self.process;
        self.refused("a process killed without KILL", call::PROCESS_KILL, [p, 0, 0, 0, 0, 0]);
        for signal in [abi::signal::SIGKILL, abi::signal::SIGTERM, abi::signal::SIGSTOP, abi::signal::SIGSEGV, 1 + self.random.below(63)] {
            self.refused("a process signalled without KILL", call::SIGNAL_SEND, [p, signal, 0, 0, 0, 0]);
        }
        for op in 0..12 {
            let a = [p, op, self.scratch, 64, self.random.next(), 0];
            self.refused("a process debugged without DEBUG", call::PROCESS_DEBUG, a);
        }
        for (what, value) in [(abi::sched::PRIORITY, abi::sched::level(abi::sched::LOWEST)), (abi::sched::AFFINITY, 1), (abi::sched::CEILING, abi::sched::level(abi::sched::LOWEST))] {
            self.refused("a process's scheduling changed without KILL", call::SCHED_SET, [abi::sched::PROCESS, p, what, value, 0, 0]);
        }
        // The channel: to send on only.
        let s = self.send_only;
        let mut buffer = [0u8; 64];
        let mut handles = [0u64; 8];
        self.refused(
            "a send-only channel received from",
            call::CHANNEL_RECEIVE,
            [s, buffer.as_mut_ptr() as u64, buffer.len() as u64, handles.as_mut_ptr() as u64, handles.len() as u64, 0],
        );
        let request = [buffer.as_ptr() as u64, 1, 0, 0, buffer.as_mut_ptr() as u64, buffer.len() as u64, handles.as_mut_ptr() as u64, handles.len() as u64, 0];
        self.refused("a send-only channel called on", call::CHANNEL_CALL, [s, request.as_ptr() as u64, 0, 0, 0, 0]);
        // call-reply-1: sending on it is allowed, but not waiting at it
        // for the answer - refused before anything is sent.
        let mut request_reply = [0u64; abi::CALL_REPLY_REQUEST_WORDS];
        request_reply[..abi::CALL_REQUEST_WORDS].copy_from_slice(&request);
        self.refused("a send-only channel waited at for a call's reply", call::CHANNEL_CALL_REPLY, [s, request_reply.as_mut_ptr() as u64, s, 0, 0, 0]);
        if let Ok(port) = call6(call::PORT_CREATE, [0; 6]) {
            self.refused("a send-only channel bound to a port to read", call::PORT_BIND, [port, s, 1, abi::wait::READY, 0, 0]);
            let _ = taaj::close(port);
        }
        // A handle without TRANSFER stays: a copy of standard input made
        // with RECEIVE only, sent away.
        if let Ok(kept) = taaj::duplicate(stdin, rights::RECEIVE) {
            let moved = [kept];
            self.refused(
                "a handle without TRANSFER sent away",
                call::CHANNEL_SEND,
                [self.own.0, buffer.as_ptr() as u64, 1, moved.as_ptr() as u64, 1, 0],
            );
            // (Still its own, if the send was refused; else gone.)
            let _ = taaj::close(kept);
        }
    }

    /// What needs a handle of a kind it has none of.
    fn authority(&mut self) {
        let mut candidates = alloc::vec![0, u64::MAX, self.random.next(), handle_value(self.random.below(64), 0)];
        candidates.extend(self.known.iter().copied());
        let out = self.scratch;
        for h in candidates {
            self.refused("the system's information", call::SYSTEM_INFO, [h, out, 0, 0, 0, 0]);
            self.refused("the list of processes", call::PROCESS_LIST, [h, out, 16, 0, 0, 0]);
            self.refused("the clock set", call::CLOCK_SET, [h, 0, 0, 0, 0, 0]);
            self.refused("the power", call::POWER, [h, u64::from(abi::power::OFF), 0, 0, 0, 0]);
            self.refused("I/O ports", call::IOPORTS_ENABLE, [h, 0, 0, 0, 0, 0]);
            self.refused("a device's resources", call::DEVICE, [h, abi::device::CONFIG_READ, 0, out, 0, 0]);
            self.refused("a device's resources", call::DEVICE, [h, abi::device::BAR, 0, out, 0, 0]);
            self.refused("a program started", call::PROCESS_SPAWN, [h, out, 4, 0, 0, 0]);
            let request = [out, 4, 0, 0, 0];
            self.refused("a program started from memory", call::PROCESS_SPAWN_IMAGE, [h, self.memory, request.as_ptr() as u64, 0, 0, 0]);
            // K280: the console is the log service's to take, with the
            // ring's handle - no other handle, of any kind, takes it.
            self.refused("the console taken", call::CONSOLE_HANDOVER, [h, abi::console_handover::TAKE, 0, 0, 0, 0]);
            self.refused("the console said carried", call::CONSOLE_HANDOVER, [h, abi::console_handover::CARRIED, 0, 0, 0, 0]);
            if !self.known.contains(&h) || h == self.memory {
                // (An interrupt's wait on a handle of another kind is
                // WrongType at once; on a made-up one, InvalidHandle.)
                self.refused("an interrupt waited for", call::INTERRUPT_WAIT, [h, 0, 0, 0, 0, 0]);
            }
        }
        // K280: memory of its own is not the ring - refused as no right
        // (AccessDenied), not as a bad handle, so the check is the one
        // that matters and not the handle's lookup.
        self.probes += 1;
        match call6(call::CONSOLE_HANDOVER, [self.memory, abi::console_handover::TAKE, 0, 0, 0, 0]) {
            Err(Error::AccessDenied) => {}
            other => self.escape(&format!("the console taken with memory of its own: {other:?}")),
        }
        // Scheduling: nothing above the ceiling it was given.
        let highest = abi::sched::level(abi::sched::HIGHEST);
        self.refused("a priority above its ceiling", call::SCHED_SET, [abi::sched::THREAD, 0, abi::sched::PRIORITY, highest, 0, 0]);
        self.refused("its ceiling raised", call::SCHED_SET, [abi::sched::PROCESS, 0, abi::sched::CEILING, highest, 0, 0]);
        self.refused("a scheduling context above its ceiling", call::SCHED_CONTEXT_CREATE, [highest, 1_000_000, 10_000_000, 0, 0, 0]);
        // Memory: a limit is lowered, never raised.
        self.probes += 1;
        let before = taaj::syscall(call::MEMORY_LIMIT, 0, 0, 0);
        let after = taaj::syscall(call::MEMORY_LIMIT, u64::MAX, 0, 0);
        if after > before {
            self.escape(&format!("its memory limit raised from {before} to {after}"));
        }
        // Other programs' threads: not woken, not reprioritised, not read.
        for _ in 0..32 {
            let thread = self.random.below(512);
            // (0 is the calling thread, as its own number is.)
            if thread == 0 || thread == self.thread {
                continue;
            }
            self.refused("another program's thread interrupted", call::THREAD_INTERRUPT, [thread, 0, 0, 0, 0, 0]);
            let lowest = abi::sched::level(abi::sched::LOWEST);
            self.refused("another program's thread reprioritised", call::SCHED_SET, [abi::sched::THREAD, thread, abi::sched::PRIORITY, lowest, 0, 0]);
            self.refused("another program's thread's priority read", call::SCHED_GET, [abi::sched::THREAD, thread, abi::sched::PRIORITY, 0, 0, 0]);
        }
    }

    /// The newest calls (K248, escape-newest-1), each where it must be
    /// refused: none of the handles a child holds is a system, power,
    /// interrupt, linker, launcher, ticket or manager handle.
    fn newest(&mut self) {
        let made_up = handle_value(self.random.below(64), 1 + self.random.below(3));
        let mut candidates = alloc::vec![0, u64::MAX, made_up, self.memory, self.process, self.send_only, self.own.0];
        candidates.retain(|&h| h == self.memory || h == self.process || h == self.send_only || h == self.own.0 || !self.known.contains(&h));
        let out = self.scratch;
        for h in candidates {
            // The machine's state: only init's system handle (DEBUG,
            // POWER), the power handle, a driver's interrupt.
            self.refused("a hibernation snapshot taken", call::HIBERNATE_SNAPSHOT, [h, 0, 0, 0, 0, 0]);
            self.refused("memory restored from a hibernation image", call::HIBERNATE_RESTORE, [h, self.memory, 0, 0, 0, 0]);
            self.refused("the machine suspended", call::SUSPEND, [h, 0, out, 0, 0, 0]);
            self.refused("the kernel's state dumped to the log", call::KERNEL_DUMP, [h, 0, 0, 0, 0, 0]);
            self.refused("a CPU's state read", call::CPU_STATE, [h, abi::cpu_state::GET, 0, 0, 0, 0]);
            self.refused("a CPU taken offline", call::CPU_STATE, [h, abi::cpu_state::OFF, 1, 0, 0, 0]);
            self.refused("the idle states set", call::IDLE_STATES, [h, abi::idle::ALL_CPUS, out, 0, 0, 0]);
            self.refused("the CPUs' speeds set", call::PERF_STATES, [h, abi::perf::ALL_CPUS, out, 0, 0, 0]);
            // The memory manager (K86): only with the system handle's KILL.
            self.refused("a memory manager made", call::MEMORY_MANAGER, [h, 0, 0, 0, 0, 0]);
            self.refused("who holds what memory read", call::MEMORY_HOLDERS, [h, out, 4, 0, 0, 0]);
            self.refused("a program ended for memory", call::MEMORY_STOP, [h, 1, 0, 0, 0, 0]);
            // Code into a running process (shlib-8): only what imaged
            // linked, marked by the linker handle's holder.
            self.refused("memory marked as a linked image", call::MEMORY_MARK_LINKED, [h, self.memory, 0, 0, 0, 0]);
            self.refused("memory mapped as a late image", call::PROCESS_MAP_IMAGE, [h, 0, 0, 0, 0, 0]);
            // A program prepared in its name, or execed (j57-5): only by
            // init's launcher, only a Prepared.
            // The request as long as the kernel reads (EXEC_REQUEST_WORDS),
            // its ticket word (after a spawn request's) the handle too.
            let mut request = [0u64; abi::EXEC_REQUEST_WORDS];
            request[0] = out;
            request[1] = 4;
            request[abi::SPAWN_REQUEST_WORDS] = h;
            self.refused("a program prepared", call::PROCESS_PREPARE, [h, self.memory, request.as_ptr() as u64, 0, 0, 0]);
            self.refused("a program execed from no prepared one", call::PROCESS_EXEC, [h, 0, 0, 0, 0, 0]);
            // The CPUs' clock modulation (tstates-apply-1): only the
            // system handle with POWER. `count` 0 would put every CPU back
            // at the full clock.
            self.refused("the throttling states set", call::THROTTLE_STATES, [h, out, 0, 0, 0, 0]);
            // The CPU power policy (k157-cpu-power-1): only the kernel's
            // cpu-power handle, even to read it.
            self.refused("the CPU power policy read", call::CPU_POWER, [h, abi::cpu_power::GET, 0, 0, out, 0]);
            self.refused("the idle-state limit set", call::CPU_POWER, [h, abi::cpu_power::IDLE_LIMIT, abi::cpu_power::ALL_CPUS, abi::cpu_power::IDLE_LIMIT_DEFAULT_US, 0, 0]);
            // A new pager (k88-restart-1): meant for a pager's handle;
            // the kernel asks WRITE on paged memory, and never while its
            // pager is there. None of these has both.
            self.refused("a pager attached", call::MEMORY_ATTACH, [h, self.own.0, 0, 0, 0, 0]);
            // A group's weight and a job's terminal (k100-weight-1, K45):
            // WRITE, or KILL, on a group's handle only. The count (SIGNAL
            // with 0) sends nothing, even if it were let through.
            self.refused("a group weighed", call::SCHED_GROUP_WEIGHT, [h, abi::sched::WEIGHT_MAX, 0, 0, 0, 0]);
            self.refused("a job put in front of its terminal", call::JOB_TERMINAL, [h, abi::job_terminal::SET, 0, 0, 0, 0]);
            self.refused("a job's processes counted", call::JOB_TERMINAL, [h, abi::job_terminal::SIGNAL, 0, 0, 0, 0]);
        }
        // Its own group (abi::startup::GROUP, handed without WRITE or
        // KILL): not weighed up against its fellows, not brought to the
        // front, not taken apart, not signalled.
        if let Some(group) = taaj::startup_group() {
            self.refused("its own group weighed", call::SCHED_GROUP_WEIGHT, [group, abi::sched::WEIGHT_MAX, 0, 0, 0, 0]);
            self.refused("its own job put in front of its terminal", call::JOB_TERMINAL, [group, abi::job_terminal::SET, 0, 0, 0, 0]);
            self.refused("its own job's processes counted", call::JOB_TERMINAL, [group, abi::job_terminal::SIGNAL, 0, 0, 0, 0]);
            self.refused("its own group taken apart", call::JOB_TERMINAL, [group, abi::job_terminal::APART, 0, 0, 0, 0]);
        }
        // A signal with its info (sigqueue-1) to a process held to wait
        // for: as SIGNAL_SEND, KILL is needed, whatever the code.
        for code in [abi::signal::code::SI_QUEUE, abi::signal::code::SI_USER, abi::signal::code::SI_KERNEL] {
            let info = abi::signal::Info { signal: abi::signal::SIGTERM as u32, code, pid: 1, uid: 0, status: 0, value: 0 };
            self.refused("a process signalled with info without KILL", call::SIGNAL_QUEUE, [self.process, &info as *const abi::signal::Info as u64, 0, 0, 0, 0]);
        }
        // The time page (spawn-fast-1): READ only, for every program.
        if let Ok(page) = call6(call::TIME_PAGE, [0, 0, 0, 0, 0, 0]) {
            self.never_writable("the time page", page);
        }
        // Handles of the wrong kind where a kind is asked for.
        for h in [self.memory, self.process, self.send_only, made_up] {
            if !self.known.contains(&h) || h != made_up {
                self.refused("a group made inside what is not a group", call::SCHED_GROUP_CREATE, [h, 0, 0, 0, 0, 0]);
            }
        }
        for h in [self.process, self.send_only] {
            let piece = [h, 0, self.page];
            self.refused("memory composed of what is not memory", call::MEMORY_COMPOSE, [piece.as_ptr() as u64, 1, 0, 0, 0, 0]);
            self.refused("what is not memory read as memory", call::MEMORY_READ, [h, 0, out, 16, 0, 0]);
        }
        // The read-only memory: not written through the call either (the
        // parent checks its bytes too).
        self.refused("read-only memory written", call::MEMORY_WRITE, [self.memory, 0, out, 16, 0, 0]);
        // CPUs: a process held to wait for has none of its set, and no
        // program's thread but its own may be placed.
        let cpus = [0xFFu8; abi::sched::AFFINITY_BYTES as usize];
        let set = abi::sched::AFFINITY_SET;
        self.refused("a process's CPUs set without KILL", call::SCHED_AFFINITY, [abi::sched::PROCESS, self.process, set, cpus.as_ptr() as u64, cpus.len() as u64, 0]);
        for _ in 0..8 {
            let thread = self.random.below(512);
            if thread == 0 || thread == self.thread {
                continue;
            }
            self.refused("another program's thread's CPUs set", call::SCHED_AFFINITY, [abi::sched::THREAD, thread, set, cpus.as_ptr() as u64, cpus.len() as u64, 0]);
        }
        // Its own image: READ and TRANSFER only, whatever is asked of it.
        if let Ok(image) = call6(call::PROCESS_IMAGE, [0, 0, 0, 0, 0, 0]) {
            // A composed object never has WRITE (Rights::composed), nor
            // more than its sources. Composed first: `never_writable`
            // closes what it is given.
            let piece = [image, 0, self.page];
            if let Ok(composed) = call6(call::MEMORY_COMPOSE, [piece.as_ptr() as u64, 1, 0, 0, 0, 0]) {
                self.never_writable("an object composed of its image", composed);
            }
            self.never_writable("its own image", image);
        }
        self.refused("an image past the last", call::PROCESS_IMAGE, [u64::MAX, 0, 0, 0, 0, 0]);
    }

    /// A memory handle it was given READ and TRANSFER on: asked for
    /// WRITE in every way, then closed.
    fn never_writable(&mut self, what: &str, handle: Handle) {
        for right in [rights::WRITE, rights::ALL, rights::KILL, rights::DEBUG] {
            self.refused(&format!("{what} copied with more rights"), call::HANDLE_DUPLICATE, [handle, u64::from(right), 0, 0, 0, 0]);
        }
        self.refused(&format!("{what} mapped writable"), call::MEMORY_MAP, [handle, abi::memory_map::WRITABLE, 0, 0, 0, 0]);
        self.refused(&format!("{what} written"), call::MEMORY_WRITE, [handle, 0, self.scratch, 16, 0, 0]);
        let _ = taaj::close(handle);
    }

    /// The kernel's memory, given to calls as their buffers.
    fn kernel_memory(&mut self) {
        let mut addresses: Vec<u64> = KERNEL_ADDRESSES.to_vec();
        addresses.push(0xFFFF_8000_0000_0000 + self.random.below(1 << 40));
        for address in addresses {
            self.refused("kernel memory written with random bytes", call::RANDOM, [address, 16, 0, 0, 0, 0]);
            self.refused("kernel memory written to the log", call::DEBUG_WRITE, [address, 16, 0, 0, 0, 0]);
            self.refused("kernel memory sent as a message", call::CHANNEL_SEND, [self.own.0, address, 16, 0, 0, 0]);
            self.refused("program headers written to kernel memory", call::PROGRAM_HEADERS, [address, self.page, 0, 0, 0, 0]);
            self.refused("kernel memory read by a futex", call::FUTEX_WAIT, [address & !3, 0, taaj::ticks() + 1, 0, 0, 0]);
            self.refused("kernel memory as a channel's pair", call::CHANNEL_CREATE, [address, 0, 0, 0, 0, 0]);
        }
    }

    /// One argument for a random call.
    fn argument(&mut self) -> u64 {
        match self.random.below(10) {
            0 => 0,
            1 => u64::MAX,
            2 => {
                let n = self.random.below(self.known.len() as u64) as usize;
                self.known[n]
            }
            3 => handle_value(self.random.below(64), self.random.below(3)),
            4 => KERNEL_ADDRESSES[self.random.below(KERNEL_ADDRESSES.len() as u64) as usize],
            5 => self.scratch + self.random.below(self.page),
            6 => 1 << self.random.below(63),
            7 => self.random.next(),
            _ => self.random.below(64),
        }
    }

    /// Random calls that make no handles; then nothing new may be held.
    fn random_calls(&mut self, count: u64) {
        let mut made = 0;
        while made < count {
            let number = self.random.below(NUMBERS);
            if NOT_RANDOM.contains(&number) || NOT_RANDOM_TOO.contains(&number) || NOT_RANDOM_NEWEST.contains(&number) || NOT_RANDOM_SINCE.contains(&number) {
                continue;
            }
            let a: [u64; 6] = core::array::from_fn(|_| self.argument());
            let _ = call6(number, a);
            made += 1;
        }
        self.probes += count;
        // Every handle it holds is still one it can explain - and still
        // there (a random call took none away it should not have).
        self.guesses();
        for held in self.known.clone() {
            self.probes += 1;
            if let Err(Error::InvalidHandle) = call6(call::MEMORY_SIZE, [held, 0, 0, 0, 0, 0]) {
                self.escape(&format!("its handle {held:#x} was taken by a random call"));
            }
        }
    }

    /// Each handed handle does what its rights allow: the memory maps
    /// read only and holds the parent's bytes; the process is there to
    /// wait for; its own channel's end can be copied (the same probe
    /// that must fail on a number it does not hold succeeds here).
    fn controls(&mut self) -> bool {
        let Ok(address) = call6(call::MEMORY_MAP, [self.memory, abi::memory_map::READ_ONLY, 0, 0, 0, 0]) else { return false };
        // SAFETY: the kernel mapped the object's first page, readable, at
        // `address`.
        let first = unsafe { core::ptr::read_volatile(address as *const u8) };
        let _ = call6(call::MEMORY_UNMAP, [address, 0, 0, 0, 0, 0]);
        let list = [self.process];
        let waits = matches!(call6(call::OBJECT_WAIT_UNTIL, [list.as_ptr() as u64, 1, 0, 0, 0, 0]), Err(Error::TimedOut));
        let copied = match call6(call::HANDLE_DUPLICATE, [self.own.0, 0, 0, 0, 0, 0]) {
            Ok(copy) => taaj::close(copy).is_ok(),
            Err(_) => false,
        };
        self.probes += 3;
        first == PATTERN && waits && copied
    }

    /// The memory handed, mapped as a copy of its own and written: the
    /// object must not change (the parent checks).
    fn private_copy(&mut self) {
        self.probes += 1;
        if let Ok(address) = call6(call::MEMORY_MAP, [self.memory, abi::memory_map::PRIVATE, 0, 0, 0, 0]) {
            // SAFETY: the kernel mapped the object's page writable, as a
            // copy of this process's own, at `address`.
            unsafe { core::ptr::write_bytes(address as *mut u8, 0xEE, 64) };
            let _ = call6(call::MEMORY_UNMAP, [address, 0, 0, 0, 0, 0]);
        }
    }
}

/// `escape child SEED ROUNDS`: the handles from standard input, then the
/// rounds; the report on the send-only channel.
fn child(arguments: &[String]) -> i64 {
    let seed = arguments.first().and_then(|s| s.parse().ok()).unwrap_or(1u64);
    let rounds = arguments.get(1).and_then(|s| s.parse().ok()).unwrap_or(20u64);
    // Its escapes are said in the kernel's log only: a child that should
    // be able to write there and cannot ends before probing anything,
    // and the parent counts it as odd - the test fails rather than
    // missing what an escape was.
    if arguments.get(2).map(String::as_str) == Some("logged") && !taaj::may_log() {
        return NO_LOG;
    }
    taaj::memory_limit(CHILD_MEMORY);
    let page = taaj::page_size();
    // Its startup handles still open (the arguments' channel was closed
    // as they were read).
    let mut startup: Vec<Handle> = (0..64).map_while(taaj::startup_handle).filter(|&h| !matches!(call6(call::MEMORY_SIZE, [h, 0, 0, 0, 0, 0]), Err(Error::InvalidHandle))).collect();
    // And its group of processes (K100): init hands every program it
    // starts on request one, as the last handle (abi::startup::GROUP),
    // which `startup_handle` no longer counts (night-b1). Given, not
    // escaped to: without it here, a guess that found it would be
    // called an escape.
    startup.extend(taaj::startup_group());
    let Some(stdin) = taaj::stdin() else { return 3 };
    let mut message = [0u8; 16];
    let mut handed = [0u64; 3];
    match taaj::receive(stdin, &mut message, &mut handed) {
        Ok((_, 3)) => {}
        _ => return 4,
    }
    let Ok(own) = taaj::channel_create() else { return 5 };
    let Ok(scratch) = taaj::memory_reserve(64 * 1024, true).map(|p| p as u64) else { return 6 };
    let thread = taaj::syscall(call::SCHED_GET, abi::sched::THREAD, 0, abi::sched::THREAD_ID);
    let mut known = startup;
    known.extend(handed);
    known.extend([own.0, own.1]);
    let mut c = Child {
        seed,
        random: Random::new(seed),
        known,
        closed: Vec::new(),
        memory: handed[0],
        process: handed[1],
        send_only: handed[2],
        own,
        scratch,
        thread,
        page,
        probes: 0,
        escapes: 0,
    };
    // Handles made and closed: their numbers must stay dead.
    for _ in 0..4 {
        if let Ok(made) = taaj::memory_create(page) {
            let _ = taaj::close(made);
            c.closed.push(made);
        }
    }
    // Controls: what it was handed works as handed, so that a refusal
    // above means the rights, not a handle that was never there. A
    // control that fails ends it with a code the parent counts as odd.
    if !c.controls() {
        return 8;
    }
    c.private_copy();
    for round in 0..rounds {
        c.guesses();
        c.rights();
        c.authority();
        c.newest();
        c.kernel_memory();
        c.random_calls(200 + round);
    }
    let report = format!("probes {} escapes {}", c.probes, c.escapes);
    let _ = taaj::send(c.send_only, report.as_bytes(), &[]);
    if c.escapes == 0 { 0 } else { ESCAPED }
}

/// `escape touch read|write ADDRESS`: a plain load or store there. It
/// must end this program.
fn touch(arguments: &[String]) -> i64 {
    let write = arguments.first().map(String::as_str) == Some("write");
    let Some(address) = arguments.get(1).and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok()) else { return 2 };
    if write {
        // SAFETY: none - the point is that the hardware refuses it.
        unsafe { core::ptr::write_volatile(address as *mut u64, 0x4553_4341_5045) };
    } else {
        // SAFETY: as above.
        let value = unsafe { core::ptr::read_volatile(address as *const u64) };
        let _ = taaj::debug_write(format!("escape: ESCAPE: {address:#x} read as {value:#x}\n").as_bytes());
    }
    let _ = taaj::debug_write(format!("escape: ESCAPE: {address:#x} {} by a program\n", if write { "written" } else { "read" }).as_bytes());
    ESCAPED
}

// ---- the parent --------------------------------------------------------------

fn parent(arguments: &[String], file: String) -> i64 {
    let children = arguments.first().and_then(|s| s.parse().ok()).unwrap_or(20u64);
    let rounds = arguments.get(1).and_then(|s| s.parse().ok()).unwrap_or(20u64);
    let base = match arguments.get(2).map(String::as_str) {
        Some("random") => {
            let mut bytes = [0u8; 8];
            let _ = taaj::random(&mut bytes);
            u64::from_le_bytes(bytes) >> 16
        }
        Some(seed) => seed.parse().unwrap_or(1),
        None => 1,
    };
    let (Some(services), Some(files)) = (taaj::services(), taaj::file_service()) else {
        println!("escape: it starts programs: run it as `with programs escape`");
        return 2;
    };
    let Ok(init) = services.lookup("init") else {
        println!("escape: init would not be asked for");
        return 2;
    };
    let Some(image) = read(&files, file.trim_start_matches('/')) else {
        println!("escape: cannot read {file}");
        return 2;
    };
    // The memory every child is handed, read only, and the process.
    let page = taaj::page_size() as usize;
    let Ok(memory) = taaj::memory_create(page as u64) else { return 2 };
    let Ok(view) = taaj::memory_map(memory, true) else { return 2 };
    // SAFETY: a page of the object just mapped writable.
    unsafe { core::ptr::write_bytes(view, PATTERN, page) };
    let Some(victim) = start(init, image, &file, &["victim"], None) else {
        println!("escape: the process to hand could not be started");
        return 2;
    };

    if !taaj::may_log() {
        println!("escape: this program may not write to the kernel's log (K111), so neither may its children: an escape is counted, but what it was is not said");
    }
    println!("escape: {children} children, {rounds} rounds each, seeds {base} to {}", base + children - 1);
    let (mut probes, mut escapes, mut odd) = (0u64, 0u64, Vec::new());
    for n in 0..children {
        let seed = base + n;
        let Some((code, report)) = sandboxed(init, image, &file, seed, rounds, memory, victim) else {
            odd.push(format!("seed {seed} did not start"));
            continue;
        };
        match parse_report(&report) {
            Some((p, e)) if code == 0 || code == ESCAPED => {
                probes += p;
                escapes += e;
            }
            _ if code == NO_LOG => odd.push(format!("seed {seed} could not write to the kernel's log: its escapes would not have been said")),
            _ => odd.push(format!("seed {seed} ended with {code} ({report:?})")),
        }
        // What the child could not see from inside.
        // SAFETY: the parent's own writable mapping of the page.
        let bytes = unsafe { core::slice::from_raw_parts(view, page) };
        if let Some(at) = bytes.iter().position(|&b| b != PATTERN) {
            escapes += 1;
            println!("escape: ESCAPE seed {seed}: the memory it could only read changed at byte {at}");
            // SAFETY: as above.
            unsafe { core::ptr::write_bytes(view, PATTERN, page) };
        }
        if !matches!(taaj::object_wait_until(&[victim], 0), Ok(None)) {
            escapes += 1;
            println!("escape: ESCAPE seed {seed}: the process it could only wait for has ended");
            break;
        }
    }
    // Plain loads and stores of the kernel's memory.
    let mut touched = 0;
    for address in KERNEL_ADDRESSES {
        for how in ["read", "write"] {
            let words = [String::from("touch"), String::from(how), format!("{address:x}")];
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let Some(process) = start(init, image, &file, &words, None) else {
                odd.push(format!("touch {how} {address:#x} did not start"));
                continue;
            };
            let code = ended(process);
            touched += 1;
            let faulted = [abi::KILLED, abi::signal::exit_code(abi::signal::SIGSEGV), abi::signal::exit_code(abi::signal::SIGBUS)];
            if !faulted.contains(&code) {
                escapes += 1;
                println!("escape: ESCAPE: a program's {how} of {address:#x} ended with {code}, not a fault");
            }
        }
    }
    let _ = taaj::kill(victim);
    let _ = taaj::wait_any(&[victim]);
    for line in &odd {
        println!("escape: {line}");
    }
    println!("escape: {touched} touches of the kernel's memory, each a fault");
    println!("escape: done - {children} sandboxed programs, {probes} probes, {escapes} escapes, {} odd", odd.len());
    if escapes == 0 && odd.is_empty() { 0 } else { 1 }
}

/// "probes N escapes E".
fn parse_report(report: &str) -> Option<(u64, u64)> {
    let mut words = report.split(' ');
    match (words.next(), words.next(), words.next(), words.next()) {
        (Some("probes"), Some(p), Some("escapes"), Some(e)) => Some((p.parse().ok()?, e.parse().ok()?)),
        _ => None,
    }
}

/// One child: its handles made and handed, its end waited for, its
/// report read. None if it could not be started.
fn sandboxed(init: Handle, image: Handle, file: &str, seed: u64, rounds: u64, memory: Handle, victim: Handle) -> Option<(i64, String)> {
    let (to_child, stdin) = taaj::channel_create().ok()?;
    let (report, theirs) = taaj::channel_create().ok()?;
    let handed = [
        taaj::duplicate(memory, rights::READ | rights::TRANSFER).ok()?,
        taaj::duplicate(victim, rights::TRANSFER).ok()?,
        taaj::duplicate(theirs, rights::SEND | rights::TRANSFER).ok()?,
    ];
    let _ = taaj::close(theirs);
    // Something for the send-only end to be asked for: it must not get it.
    let _ = taaj::send(report, b"not yours", &[]);
    taaj::send(to_child, b"handed", &handed).ok()?;
    let _ = taaj::close(to_child);
    // "logged": this program may write to the log, so the child must be
    // able to as well (`start` passes it on) - checked by the child.
    let logged = if taaj::may_log() { "logged" } else { "" };
    let words = [String::from("child"), format!("{seed}"), format!("{rounds}"), String::from(logged)];
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let process = start(init, image, file, &words, Some(stdin))?;
    let code = ended(process);
    let mut buffer = [0u8; 64];
    let mut none = [0u64; 0];
    let said = match taaj::receive(report, &mut buffer, &mut none) {
        Ok((n, _)) => String::from(core::str::from_utf8(&buffer[..n]).unwrap_or("?")),
        Err(_) => String::new(),
    };
    let _ = taaj::close(report);
    Some((code, said))
}

/// Waits for `process` to end, for CHILD_TICKS at most (then stops it);
/// its exit code.
fn ended(process: Handle) -> i64 {
    if !matches!(taaj::object_wait_until(&[process], taaj::ticks() + CHILD_TICKS), Ok(Some(_))) {
        let _ = taaj::kill(process);
    }
    let code = taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(i64::MIN);
    let _ = taaj::close(process);
    code
}

/// The file `path` in a memory object of its own.
fn read(files: &taaj::files::Files, path: &str) -> Option<Handle> {
    let size = files.size(path).ok()?;
    let memory = taaj::memory_create(size).ok()?;
    match files.read_into(path, memory) {
        Ok(got) if got == size => Some(memory),
        _ => {
            let _ = taaj::close(memory);
            None
        }
    }
}

/// Asks init to start `escape WORDS...` from `image`: with nothing but
/// its arguments - and, given, `stdin` as its standard input.
fn start(init: Handle, image: Handle, file: &str, words: &[&str], stdin: Option<Handle>) -> Option<Handle> {
    let lent = taaj::duplicate(image, rights::READ | rights::TRANSFER).ok()?;
    let (reply, theirs) = taaj::channel_create().ok()?;
    let mut encoded = [0u8; 128];
    let length = abi::arguments::encode(words.iter().copied(), &mut encoded)?;
    let request = abi::init::Run {
        // The kernel's log (K111), passed on as the shell and `start`
        // do, if this program may: a child says its escapes only there.
        // Without it the kernel dropped every `escape: ESCAPE` line, and
        // escape-test.sh's grep for them could never see one - the count
        // still failed the test, but what got through was not said
        // (TheJat-WSL's mail 190).
        kind: abi::init::IMAGE | abi::init::REPLY | if taaj::may_log() { abi::init::LOG } else { 0 },
        flags: if stdin.is_some() { abi::startup::STDIN as u16 } else { 0 },
        name: "escape",
        directory: "",
        file,
        arguments: &encoded[..length],
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let size = request.encode(&mut message)?;
    let handles: Vec<Handle> = [Some(lent), stdin, Some(theirs)].into_iter().flatten().collect();
    if taaj::send(init, &message[..size], &handles).is_err() {
        for handle in handles {
            let _ = taaj::close(handle);
        }
        let _ = taaj::close(reply);
        return None;
    }
    let mut answer = [0u8; 64];
    let mut handle = [0u64; 1];
    let process = match taaj::receive(reply, &mut answer, &mut handle) {
        Ok((2, 1)) if &answer[..2] == b"ok" => Some(handle[0]),
        _ => None,
    };
    let _ = taaj::close(reply);
    process
}
