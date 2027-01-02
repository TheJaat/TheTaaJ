//! The program being debugged, shared by `debugserver` (the host's gdb
//! or lldb over TCP) and `lldbrun` (lldb on the machine over a link only
//! it holds) - K262, debug-auth-1.
//!
//! - `Program`: its process handle, with DEBUG (only its starter has it:
//!   entry 170), under gdbremote's `Debugee` - TheTaaJ's debugging calls.
//! - `start_stopped`: started stopped before its first instruction, in a
//!   group of its own set apart from the terminal's job (as `debug`
//!   does), so that Ctrl+C at the terminal never reaches it; given this
//!   program's output and errors, and no names.
//! - `end`: killed and waited for. A debugger that ends without it lets
//!   the program go (the kernel's `debug::closed`: its stopped threads run
//!   on), so every way out of both programs passes here first.
//! - `Lines`: what both programs say - never through `taaj::write`, which
//!   ends a program whose output's reader has gone (NO_READER): that end
//!   would let the program go. On the screen as `taaj::write` shows it
//!   (the terminal asked, the display, the log's copy); to a file or a
//!   pipe with deadlines, a reader gone ignored.
//! - `Signals`: SIGTERM, SIGQUIT and SIGHUP caught (and SIGINT caught or
//!   ignored, as the program asks) as flags (`taaj::caught`), looked at
//!   between waits, every one of which has a deadline.

use abi::debug::{op, reason, Stop};
use abi::signal::Context;
use alloc::string::String;
use alloc::vec::Vec;
use gdbremote::server::{Access, Allocated, Arch, Debugee, Hardware, Registers, Slots, Stepping, Stopped, Why};
use taaj::Handle;

#[cfg(target_arch = "x86_64")]
pub const ARCH: Arch = Arch::X86_64;
#[cfg(target_arch = "aarch64")]
pub const ARCH: Arch = Arch::Aarch64;
// RISC-V and LoongArch: gdbremote has no register layout for them yet,
// and the programs are built for every CPU's disk (USER_RV64_BINS is
// AArch64's list), so they must compile there - `main` refuses before
// anything uses this placeholder.
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub const ARCH: Arch = Arch::X86_64;

/// Whether this CPU's programs can be debugged at all.
pub const SUPPORTED: bool = cfg!(any(target_arch = "x86_64", target_arch = "aarch64"));

/// How many ticks the program has to stop after it is started.
const START_PATIENCE: u64 = 300;
/// How many ticks each other thread has to stop after one has.
const OTHERS_PATIENCE: u64 = 50;
/// The most the debugging calls read or write at once.
const CHUNK: usize = 4096;

/// A second of ticks: the longest any one wait lasts, so that a signal
/// caught is acted on within it.
pub const SECOND: u64 = abi::TICKS_PER_SECOND;

/// The program being debugged, through its process handle.
pub struct Program {
    process: Handle,
    pub pid: u64,
    path: String,
    /// The thread whose registers are shown and which steps: the last
    /// stop's, or the one gdb chose (`H`) - the kernel's lasting id.
    thread: Option<u64>,
    /// Whether a step by the CPU has been done yet (said once).
    stepped: bool,
    /// Whether memory has been made in it for the debugger yet (said once).
    allocated: bool,
    /// Killed and waited for already (`end`).
    ended: bool,
}

/// Why, from a stop's reason (abi::debug::reason; HARDWARE's slot in bits
/// 8-15).
fn why(stop: &Stop) -> Why {
    match stop.reason & 0xff {
        reason::BREAKPOINT => Why::Breakpoint(stop.address),
        reason::STEP => Why::Step,
        reason::ENTRY => Why::Entry,
        reason::HARDWARE => Why::Hardware { slot: (stop.reason >> 8) & 0xff, address: stop.address },
        _ => Why::Asked,
    }
}

/// Where its first stop was.
pub struct FirstStop {
    pub pid: u64,
    pub address: u64,
    /// At its entry (reason::ENTRY), as a program started stopped is.
    pub at_entry: bool,
}

/// Why the program could not be had.
pub enum NotStarted {
    /// Not started: init's or start's reason.
    Refused(String),
    /// Started, and ended before it stopped (its code).
    Ended(i64),
    /// Started and never stopped: killed.
    NoStop,
}

/// The given's group: a new one, set apart from the terminal's job
/// (`job_terminal_apart`, as debug.rs does for its debuggee), so that
/// Ctrl+C - sent to the job's whole group - never reaches the program.
/// This program keeps no handle to it. On a kernel without APART the
/// program is in the job, as it was before.
fn apart(given: &mut taaj::start::Given) -> Option<Handle> {
    let group = taaj::sched_group_create(None).ok()?;
    let _ = taaj::job_terminal_apart(group);
    given.group = Some(group);
    Some(group)
}

impl Program {
    /// Starts `name` with `arguments`, stopped before its first
    /// instruction (debug-server-2), with this program's output and
    /// errors (and whether they are the screen) and no names; waits for
    /// that first stop. The program's output: `output`, or this
    /// program's own.
    pub fn start_stopped(name: &str, arguments: &[String], output: Option<Handle>) -> Result<(Program, FirstStop), NotStarted> {
        let mut given = taaj::start::Given { stopped: true, ..taaj::start::Given::inherited() };
        if let Some(output) = output {
            if let Some(old) = given.output.replace(output) {
                let _ = taaj::close(old);
            }
            given.screen = false;
        }
        if given.output.is_none() {
            for handle in [given.error].into_iter().flatten() {
                let _ = taaj::close(handle);
            }
            return Err(NotStarted::Refused(String::from("no output to give it")));
        }
        let group = apart(&mut given);
        let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let started = taaj::start::start(name, &words, given);
        if let Some(group) = group {
            let _ = taaj::close(group);
        }
        let process = started.map_err(NotStarted::Refused)?;
        let mut program = Program { process, pid: 0, path: String::from(name), thread: None, stepped: false, allocated: false, ended: false };
        // Started stopped: its first stop is its entry (reason::ENTRY).
        let Some(stop) = program.stopped(START_PATIENCE) else {
            if let Some(code) = program.exit_code() {
                return Err(NotStarted::Ended(code));
            }
            program.end();
            return Err(NotStarted::NoStop);
        };
        program.pid = stop.pid;
        let first = FirstStop { pid: stop.pid, address: stop.address, at_entry: stop.reason & 0xff == reason::ENTRY };
        Ok((program, first))
    }

    /// Killed, and waited for; once. Every way out of debugserver and
    /// lldbrun comes here before its last word: a debugger's end would
    /// only let the program go on.
    pub fn end(&mut self) {
        if !self.ended {
            self.ended = true;
            let _ = taaj::kill(self.process);
            let _ = taaj::wait_any(&[self.process]);
            let _ = taaj::close(self.process);
        }
    }

    /// Let go, as the debugger asked (gdb's `D`): its handle closed, so
    /// the kernel lets it run on (debug::closed); never killed here.
    pub fn let_go(&mut self) {
        if !self.ended {
            self.ended = true;
            let _ = taaj::close(self.process);
        }
    }


    fn context(&mut self) -> Option<(u64, Context)> {
        let thread = self.thread?;
        let mut bytes = [0u8; abi::signal::CONTEXT_SIZE];
        taaj::process_debug(self.process, op::GET_REGISTERS, thread, bytes.as_mut_ptr() as u64, 0).ok()?;
        Context::from_bytes(&bytes).map(|context| (thread, context))
    }

    /// Waits up to `ticks` for a thread to stop.
    fn stopped(&mut self, ticks: u64) -> Option<Stop> {
        let mut words = [0u64; Stop::WORDS];
        let thread = taaj::process_debug(self.process, op::WAIT, ticks, words.as_mut_ptr() as u64, 0).ok()?;
        self.thread = Some(thread);
        Some(Stop::from_words(words))
    }

    /// The exit code, if the program has ended (and it is then let go of
    /// as ended: no kill).
    fn exit_code(&mut self) -> Option<i64> {
        taaj::poll(&[self.process]).ok().flatten()?;
        let code = taaj::wait_any(&[self.process]).ok().map(|(_, code)| code);
        if code.is_some() {
            self.ended = true;
            let _ = taaj::close(self.process);
        }
        code
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.end();
    }
}

impl Debugee for Program {
    fn arch(&self) -> Arch {
        ARCH
    }

    fn pid(&self) -> u64 {
        self.pid
    }

    fn path(&self) -> &str {
        &self.path
    }

    fn registers(&mut self) -> Option<Registers> {
        let (_, context) = self.context()?;
        Some(Registers { general: context.registers, sp: context.sp, pc: context.pc, flags: context.flags })
    }

    fn set_registers(&mut self, registers: &Registers) -> bool {
        let Some((thread, mut context)) = self.context() else { return false };
        context.registers = registers.general;
        context.sp = registers.sp;
        context.pc = registers.pc;
        context.flags = registers.flags;
        let bytes = context.to_bytes();
        taaj::process_debug(self.process, op::SET_REGISTERS, thread, bytes.as_ptr() as u64, 0).is_ok()
    }

    fn read(&mut self, address: u64, out: &mut [u8]) -> bool {
        out.chunks_mut(CHUNK).enumerate().all(|(n, piece)| {
            let at = address.wrapping_add((n * CHUNK) as u64);
            taaj::process_debug(self.process, op::READ, at, piece.as_mut_ptr() as u64, piece.len() as u64).is_ok()
        })
    }

    fn write(&mut self, address: u64, data: &[u8]) -> bool {
        data.chunks(CHUNK).enumerate().all(|(n, piece)| {
            let at = address.wrapping_add((n * CHUNK) as u64);
            taaj::process_debug(self.process, op::WRITE, at, piece.as_ptr() as u64, piece.len() as u64).is_ok()
        })
    }

    fn resume(&mut self) -> bool {
        taaj::process_debug(self.process, op::CONTINUE, 0, 0, 0).is_ok()
    }

    fn interrupt(&mut self) -> bool {
        taaj::process_debug(self.process, op::STOP, 0, 0, 0).is_ok()
    }

    fn wait(&mut self) -> Option<Stopped> {
        if let Some(stop) = self.stopped(1) {
            let thread = self.thread;
            // All-stop, as gdb expects: one thread's stop stops the others at
            // their next return to the program; each says so once. Taken
            // here, so that every thread is stopped when gdb reads it.
            // (After a STEP the others never went on.)
            if stop.reason & 0xff != reason::STEP {
                for _ in 1..self.threads().len() {
                    if self.stopped(OTHERS_PATIENCE).is_none() {
                        break;
                    }
                }
            }
            self.thread = thread;
            return Some(Stopped::At { thread, why: why(&stop) });
        }
        self.exit_code().map(Stopped::Exited)
    }

    fn threads(&mut self) -> Vec<u64> {
        let mut ids = [0u64; abi::THREADS_MAX];
        match taaj::process_debug(self.process, op::THREADS, 0, ids.as_mut_ptr() as u64, ids.len() as u64) {
            Ok(count) => ids[..(count as usize).min(ids.len())].to_vec(),
            Err(_) => Vec::new(),
        }
    }

    fn select(&mut self, thread: u64) -> bool {
        let known = self.threads().contains(&thread);
        if known {
            self.thread = Some(thread);
        }
        known
    }

    fn step(&mut self) -> Stepping {
        let Some(thread) = self.thread else { return Stepping::Failed };
        match taaj::process_debug(self.process, op::STEP, thread, 0, 0) {
            Ok(_) => {
                if !self.stepped {
                    self.stepped = true;
                    say(format_args!("{}: stepping by the CPU (op::STEP)\n", crate::NAME));
                }
                Stepping::Started
            }
            // A CPU (or a kernel) without single-step: gdbremote steps in
            // software instead.
            Err(abi::Error::UnknownCall) => Stepping::Unsupported,
            Err(_) => Stepping::Failed,
        }
    }

    fn hardware_slots(&mut self) -> Option<Slots> {
        let slots = taaj::process_debug(self.process, op::HW_SLOTS, 0, 0, 0).ok()?;
        let (execute, watch) = (slots & 0xffff_ffff, slots >> 32);
        // x86-64's DR0-DR3 serve both kinds, the same numbers; AArch64's
        // watchpoints are numbered from hw::WATCH_SLOTS.
        let first_watch = if ARCH == Arch::Aarch64 { abi::debug::hw::WATCH_SLOTS } else { 0 };
        Some(Slots { execute: (0..execute).collect(), watch: (first_watch..first_watch + watch).collect() })
    }

    /// Image 0's bias: the program's own (its libraries' come after it;
    /// gdb is told of them another way, not yet). An older kernel without
    /// IMAGES: None, and gdb takes the addresses as linked.
    fn load_bias(&mut self) -> Option<u64> {
        let mut bias = [0u8; 8];
        let count = taaj::process_debug(self.process, op::IMAGES, 0, bias.as_mut_ptr() as u64, 1).ok()?;
        (count >= 1).then(|| u64::from_le_bytes(bias))
    }

    /// The debugee runs on this machine, so its pages are this
    /// program's (K161).
    fn page_size(&mut self) -> u64 {
        taaj::page_size()
    }

    fn set_hardware(&mut self, slot: u64, address: u64, kind: Hardware, length: u64) -> bool {
        use abi::debug::hw;
        let kind = match kind {
            Hardware::Execute => hw::EXECUTE,
            Hardware::Write => hw::WRITE,
            Hardware::Access => hw::READ_WRITE,
        };
        taaj::process_debug(self.process, op::HW_SET, slot, address, hw::kind_and_length(kind, length)).is_ok()
    }

    /// lldb's `_M` (k262-4): the kernel's ALLOCATE, pages in the program
    /// with the access asked - what lldb's JIT puts an expression's code
    /// and data in. A kernel without ALLOCATE refuses the operation as
    /// unknown (InvalidArgument, for arguments checked here first): not
    /// supported then, and lldb does without.
    fn allocate(&mut self, size: u64, access: Access) -> Allocated {
        use abi::debug::access::{EXECUTE, READ, WRITE};
        if size > abi::debug::ALLOCATE_MAX {
            return Allocated::Failed;
        }
        let bits = [(access.read, READ), (access.write, WRITE), (access.execute, EXECUTE)].iter().filter(|(on, _)| *on).fold(0, |bits, (_, bit)| bits | bit);
        match taaj::process_debug(self.process, op::ALLOCATE, size, bits, 0) {
            Ok(address) => {
                if !self.allocated {
                    self.allocated = true;
                    say(format_args!("{}: memory made in the program for the debugger (op::ALLOCATE)\n", crate::NAME));
                }
                Allocated::At(address)
            }
            Err(abi::Error::InvalidArgument) => Allocated::Unsupported,
            Err(_) => Allocated::Failed,
        }
    }

    fn free(&mut self, address: u64) -> bool {
        taaj::process_debug(self.process, op::FREE, address, 0, 0).is_ok()
    }

    fn kill(&mut self) {
        self.end();
    }
}

/// A line for the person, to standard output (`Lines::out`).
pub fn say(text: core::fmt::Arguments) {
    Lines::out(&alloc::format!("{text}"));
}

/// A line for the person, to standard error (`Lines::error`).
pub fn complain(text: core::fmt::Arguments) {
    Lines::error(&alloc::format!("{text}"));
}

/// What these programs say, never through `taaj::write` (see the top).
pub struct Lines;

impl Lines {
    /// To standard output.
    pub fn out(text: &str) {
        match taaj::stdout() {
            // The screen: as `taaj::write` shows it - the terminal asked,
            // the display (which gives up on a full one after about a
            // second), the log's copy. No NO_READER end on this path.
            Some(_) if taaj::output_is_screen() => {
                let _ = taaj::write(text.as_bytes());
            }
            Some(channel) => Self::to_stream(channel, text.as_bytes()),
            // None at all: the kernel's log, as `taaj::write` does.
            None => {
                let _ = taaj::debug_write(text.as_bytes());
            }
        }
    }

    /// To standard error.
    pub fn error(text: &str) {
        match taaj::stderr() {
            Some(_) if taaj::error_is_screen() => {
                let _ = taaj::write_error(text.as_bytes());
            }
            Some(channel) => Self::to_stream(channel, text.as_bytes()),
            None => {
                let _ = taaj::debug_write(text.as_bytes());
            }
        }
    }

    /// `bytes` as stream DATA messages on a file's or a pipe's channel,
    /// waiting for room at most a second at a time and ten in all - then
    /// the rest dropped; a reader gone ignored.
    pub fn to_stream(channel: Handle, bytes: &[u8]) {
        let give_up = taaj::ticks().saturating_add(10 * SECOND);
        let mut message = [0u8; 1024];
        message[0] = abi::stream::DATA;
        for chunk in bytes.chunks(message.len() - 1) {
            message[1..=chunk.len()].copy_from_slice(chunk);
            loop {
                match taaj::send(channel, &message[..=chunk.len()], &[]) {
                    Ok(()) => break,
                    Err(abi::Error::QueueFull) => {
                        let now = taaj::ticks();
                        if now >= give_up {
                            return;
                        }
                        let _ = taaj::wait_writable(channel, Some(now.saturating_add(SECOND).min(give_up)));
                    }
                    Err(_) => return,
                }
            }
        }
    }
}

/// The signals both programs take as flags (`taaj::caught`).
pub struct Signals;

/// The signals that end a session from outside: the shell's `kill -s
/// TERM`, Ctrl+\'s SIGQUIT, a terminal gone's SIGHUP.
const ENDING: [u64; 3] = [abi::signal::SIGTERM, abi::signal::SIGQUIT, abi::signal::SIGHUP];

impl Signals {
    /// SIGTERM, SIGQUIT and SIGHUP caught; SIGINT caught too
    /// (`interrupt_ends`: debugserver) or ignored (lldbrun, whose lldb
    /// takes the terminal's Ctrl+C itself). False if the kernel refused,
    /// or this CPU has no entry for caught signals - then the program
    /// must not start anything.
    pub fn set_up(interrupt_ends: bool) -> bool {
        let Some(entry) = taaj::caught::entry() else { return false };
        let mut caught = ENDING.iter().fold(0, |bits, &signal| bits | abi::signal::bit(signal));
        let mut ignored = 0;
        if interrupt_ends {
            caught |= abi::signal::bit(abi::signal::SIGINT);
        } else {
            ignored |= abi::signal::bit(abi::signal::SIGINT);
        }
        taaj::signal_setup(entry, caught, ignored, 0).is_ok()
    }

    /// The first ending signal that came since last asked, taken; every
    /// one that came is taken.
    pub fn ending() -> Option<u64> {
        let mut came = None;
        for signal in ENDING.iter().copied().chain(core::iter::once(abi::signal::SIGINT)) {
            if taaj::caught::take(signal) && came.is_none() {
                came = Some(signal);
            }
        }
        came
    }
}

/// A signal's name, for the person.
pub fn signal_name(signal: u64) -> &'static str {
    match signal {
        abi::signal::SIGINT => "Ctrl+C (SIGINT)",
        abi::signal::SIGTERM => "SIGTERM",
        abi::signal::SIGQUIT => "SIGQUIT",
        abi::signal::SIGHUP => "SIGHUP",
        _ => "a signal",
    }
}
