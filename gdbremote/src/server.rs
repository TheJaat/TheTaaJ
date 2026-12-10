//! The commands (gdb's manual, "Packets", "General Query Packets", "Stop
//! Reply Packets"), over a `Debugee` - the program being debugged - and
//! a `Link` - the connection to gdb or lldb.
//!
//! | Packet | What |
//! |---|---|
//! | `qSupported`, `QStartNoAckMode`, `vMustReplyEmpty`, `!` | what this target does |
//! | `?` | why the program is stopped |
//! | `g`, `G`, `p`, `P` | registers, in gdb's order for the CPU |
//! | `m`, `M`, `X` | memory - read with breakpoints' original bytes in their place |
//! | `Z0`, `z0` | software breakpoints (`int3`, `brk #0`) |
//! | `c`, `s`, `vCont` | go on; one instruction (stepped in software) |
//! | `k`, `vKill`, `D` | kill; detach (breakpoints removed, the program goes on) |
//! | `qXfer:features:read` | target.xml: the architecture |
//! | `qXfer:exec-file:read` | the program's name |
//! | `qC`, `qfThreadInfo`, `qsThreadInfo`, `qAttached`, `H`, `T` | one thread |
//! | `qHostInfo`, `qProcessInfo` | for lldb |
//!
//! Anything else gets the empty answer, "not supported".

use crate::packet::{self, Event, Framer};
use alloc::format;
use alloc::vec::Vec;

/// The CPU the program runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    /// The software breakpoint: `int3`, `brk #0`.
    pub fn breakpoint(self) -> &'static [u8] {
        match self {
            Arch::X86_64 => &[0xcc],
            Arch::Aarch64 => &[0x00, 0x00, 0x20, 0xd4],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Arch::X86_64 => "i386:x86-64",
            Arch::Aarch64 => "aarch64",
        }
    }

    fn triple(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64-unknown-taaj",
            Arch::Aarch64 => "aarch64-unknown-taaj",
        }
    }

    /// Each register gdb numbers, by number: its size in bytes, and
    /// whether this target has it (the others are "unavailable").
    fn register(self, n: usize) -> Option<(usize, bool)> {
        match self {
            // 0-15 general (rsp 7), 16 rip, 17 eflags, 18-23 segments,
            // 24-31 st0-7, 32-39 the x87 control registers, 40-55
            // xmm0-15, 56 mxcsr.
            Arch::X86_64 => match n {
                0..=16 => Some((8, true)),
                17..=23 => Some((4, true)),
                24..=31 => Some((10, false)),
                32..=39 | 56 => Some((4, false)),
                40..=55 => Some((16, false)),
                _ => None,
            },
            // x0-x30, sp, pc, cpsr; v0-v31, fpsr, fpcr.
            Arch::Aarch64 => match n {
                0..=32 => Some((8, true)),
                33 => Some((4, true)),
                34..=65 => Some((16, false)),
                66 | 67 => Some((4, false)),
                _ => None,
            },
        }
    }

    /// How many registers `g` sends: those the target has.
    fn g_count(self) -> usize {
        match self {
            Arch::X86_64 => 24,
            Arch::Aarch64 => 34,
        }
    }
}

/// A stopped thread's registers, as TheTaaJ's debugging calls give them
/// (`signal::Context`): on x86-64 `general` is rax, rbx, rcx, rdx, rsi,
/// rdi, rbp, r8-r15; on AArch64 x0-x30. `flags` is RFLAGS or PSTATE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Registers {
    pub general: [u64; 31],
    pub sp: u64,
    pub pc: u64,
    pub flags: u64,
}

impl Registers {
    /// gdb's register `n`'s value, if it is one this target has.
    fn get(&self, arch: Arch, n: usize) -> Option<u64> {
        match arch {
            Arch::X86_64 => match n {
                0..=6 => Some(self.general[n]),
                7 => Some(self.sp),
                8..=15 => Some(self.general[n - 1]),
                16 => Some(self.pc),
                17 => Some(self.flags & 0xffff_ffff),
                // The segment registers: not given; zero.
                18..=23 => Some(0),
                _ => None,
            },
            Arch::Aarch64 => match n {
                0..=30 => Some(self.general[n]),
                31 => Some(self.sp),
                32 => Some(self.pc),
                33 => Some(self.flags & 0xffff_ffff),
                _ => None,
            },
        }
    }

    /// Sets gdb's register `n`; false for one it cannot set.
    fn set(&mut self, arch: Arch, n: usize, value: u64) -> bool {
        match arch {
            Arch::X86_64 => match n {
                0..=6 => self.general[n] = value,
                7 => self.sp = value,
                8..=15 => self.general[n - 1] = value,
                16 => self.pc = value,
                17 => self.flags = (self.flags & !0xffff_ffff) | (value & 0xffff_ffff),
                // Segments: kept as they are, whatever is written.
                18..=23 => {}
                _ => return false,
            },
            Arch::Aarch64 => match n {
                0..=30 => self.general[n] = value,
                31 => self.sp = value,
                32 => self.pc = value,
                33 => self.flags = (self.flags & !0xffff_ffff) | (value & 0xffff_ffff),
                _ => return false,
            },
        }
        true
    }

    /// The value of the register an x86 instruction names (0 rax, 1 rcx,
    /// 2 rdx, 3 rbx, 4 rsp, 5 rbp, 6 rsi, 7 rdi, 8-15 r8-r15).
    fn x86(&self, n: u8) -> u64 {
        match n {
            0 => self.general[0],
            1 => self.general[2],
            2 => self.general[3],
            3 => self.general[1],
            4 => self.sp,
            5 => self.general[6],
            6 => self.general[4],
            7 => self.general[5],
            8..=15 => self.general[usize::from(n) - 1],
            _ => 0,
        }
    }
}

/// Why the program stopped, as the `Debugee` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// A thread stopped: at a breakpoint's address, or (None) because it
    /// was asked to.
    At { breakpoint: Option<u64> },
    /// The program ended, with this exit code.
    Exited(i64),
}

/// The program being debugged: TheTaaJ's debugging calls in
/// `debugserver`, a pretend one in the tests. Each says false or None if
/// it could not.
pub trait Debugee {
    fn arch(&self) -> Arch;
    fn pid(&self) -> u64;
    /// The program's path, for qXfer:exec-file.
    fn path(&self) -> &str;
    /// The stopped thread's registers.
    fn registers(&mut self) -> Option<Registers>;
    fn set_registers(&mut self, registers: &Registers) -> bool;
    fn read(&mut self, address: u64, out: &mut [u8]) -> bool;
    fn write(&mut self, address: u64, data: &[u8]) -> bool;
    /// Lets every stopped thread go on.
    fn resume(&mut self) -> bool;
    /// Asks it to stop (^C).
    fn interrupt(&mut self) -> bool;
    /// Waits a little for it to stop: None if it is still running.
    fn wait(&mut self) -> Option<Stopped>;
    fn kill(&mut self);
}

/// The connection was closed.
#[derive(Debug)]
pub struct Closed;

/// The connection to the debugger.
pub trait Link {
    /// Waits a little for bytes: 0 if none came.
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Closed>;
    fn send(&mut self, bytes: &[u8]) -> Result<(), Closed>;
}

/// How a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The program ended, with this code.
    Exited(i64),
    /// gdb killed it (`k`).
    Killed,
    /// gdb detached (`D`): the program goes on.
    Detached,
    /// The connection went; the program was killed.
    Closed,
}

/// A breakpoint in the program's code: its original bytes, and whether
/// gdb set it, a step did, or both.
#[derive(Debug)]
struct Breakpoint {
    address: u64,
    original: Vec<u8>,
    gdb: bool,
    step: bool,
}

/// What a packet asks for.
#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Packet(Vec<u8>),
    /// The program runs; the reply is the stop reply, later.
    Resumed,
    /// The session ends, with this reply sent first, if any.
    End(Option<Vec<u8>>, Outcome),
}

/// One debugging session.
pub struct Server<D: Debugee> {
    pub debugee: D,
    acks: bool,
    breakpoints: Vec<Breakpoint>,
    running: bool,
    stepping: bool,
    interrupted: bool,
    /// The last stop reply, for `?`.
    stop: Vec<u8>,
    /// The last packet sent, for a `-`.
    last: Vec<u8>,
}

/// The thread every reply names: the debugging calls give no lasting
/// thread numbers, so the program is shown as one thread.
const THREAD: u64 = 1;

fn ok() -> Reply {
    Reply::Packet(b"OK".to_vec())
}

fn error() -> Reply {
    Reply::Packet(b"E01".to_vec())
}

fn empty() -> Reply {
    Reply::Packet(Vec::new())
}

/// `ADDRESS,LENGTH` (hex), the length at most `max`.
fn range(text: &[u8], max: usize) -> Option<(u64, usize)> {
    let comma = text.iter().position(|&b| b == b',')?;
    let address = packet::number(&text[..comma])?;
    let length = usize::try_from(packet::number(&text[comma + 1..])?).ok()?;
    (length <= max).then_some((address, length))
}

/// `text` split at the first `byte`.
fn split(text: &[u8], byte: u8) -> Option<(&[u8], &[u8])> {
    let at = text.iter().position(|&b| b == byte)?;
    Some((&text[..at], &text[at + 1..]))
}

/// A qXfer reply: `length` bytes of `whole` from `offset`, "m" if more
/// follows, "l" if that is the last.
fn transfer(whole: &[u8], annex: &[u8]) -> Reply {
    let Some((offset, length)) = range(annex, packet::PACKET_MAX) else { return error() };
    let start = usize::try_from(offset).unwrap_or(usize::MAX).min(whole.len());
    let end = start.saturating_add(length).min(whole.len());
    let mut out = alloc::vec![if end == whole.len() { b'l' } else { b'm' }];
    out.extend_from_slice(&whole[start..end]);
    Reply::Packet(out)
}

impl<D: Debugee> Server<D> {
    /// A session with a program already stopped (at its start).
    pub fn new(debugee: D) -> Server<D> {
        Server { debugee, acks: true, breakpoints: Vec::new(), running: false, stepping: false, interrupted: false, stop: format!("T05thread:{THREAD:x};").into_bytes(), last: Vec::new() }
    }

    /// Memory as the program has it, breakpoints' original bytes in their
    /// place (as gdb expects of breakpoints it set with Z0).
    fn read(&mut self, address: u64, out: &mut [u8]) -> bool {
        if !self.debugee.read(address, out) {
            return false;
        }
        for breakpoint in &self.breakpoints {
            for (n, &byte) in breakpoint.original.iter().enumerate() {
                let at = breakpoint.address.wrapping_add(n as u64).wrapping_sub(address);
                if let Some(slot) = usize::try_from(at).ok().and_then(|at| out.get_mut(at)) {
                    *slot = byte;
                }
            }
        }
        true
    }

    /// Writes memory; under a breakpoint, its original bytes change and the
    /// breakpoint stays.
    fn write(&mut self, address: u64, data: &[u8]) -> bool {
        let mut data = data.to_vec();
        let instruction = self.debugee.arch().breakpoint();
        for breakpoint in &mut self.breakpoints {
            for n in 0..breakpoint.original.len() {
                let at = breakpoint.address.wrapping_add(n as u64).wrapping_sub(address);
                if let Some(slot) = usize::try_from(at).ok().and_then(|at| data.get_mut(at)) {
                    breakpoint.original[n] = *slot;
                    *slot = instruction[n];
                }
            }
        }
        self.debugee.write(address, &data)
    }

    /// Puts a breakpoint at `address` (for gdb, or for a step).
    fn insert(&mut self, address: u64, by_gdb: bool) -> bool {
        if let Some(breakpoint) = self.breakpoints.iter_mut().find(|b| b.address == address) {
            if by_gdb {
                breakpoint.gdb = true;
            } else {
                breakpoint.step = true;
            }
            return true;
        }
        let instruction = self.debugee.arch().breakpoint();
        let mut original = alloc::vec![0u8; instruction.len()];
        if !self.debugee.read(address, &mut original) || !self.debugee.write(address, instruction) {
            return false;
        }
        self.breakpoints.push(Breakpoint { address, original, gdb: by_gdb, step: !by_gdb });
        true
    }

    /// Takes gdb's (or the steps') claim on a breakpoint away; the last
    /// claim gone, the original bytes go back.
    fn remove(&mut self, address: u64, by_gdb: bool) -> bool {
        let Some(at) = self.breakpoints.iter().position(|b| b.address == address) else { return false };
        let breakpoint = &mut self.breakpoints[at];
        if by_gdb {
            breakpoint.gdb = false;
        } else {
            breakpoint.step = false;
        }
        if breakpoint.gdb || breakpoint.step {
            return true;
        }
        let breakpoint = self.breakpoints.remove(at);
        self.debugee.write(breakpoint.address, &breakpoint.original)
    }

    fn remove_steps(&mut self) {
        let steps: Vec<u64> = self.breakpoints.iter().filter(|b| b.step).map(|b| b.address).collect();
        for address in steps {
            self.remove(address, false);
        }
    }

    /// Where the stopped thread's instruction can go next.
    fn next(&mut self) -> Option<Vec<u64>> {
        let registers = self.debugee.registers()?;
        let pc = registers.pc;
        match self.debugee.arch() {
            Arch::X86_64 => {
                // As many bytes as can be read, up to the longest
                // instruction: the code may end near the end of a page.
                let mut code = [0u8; crate::x86::LONGEST];
                let mut have = crate::x86::LONGEST;
                while have > 0 && !self.read(pc, &mut code[..have]) {
                    have -= 1;
                }
                let words: core::cell::RefCell<&mut Self> = core::cell::RefCell::new(self);
                crate::x86::next(&code[..have], pc, |n| registers.x86(n), |address| {
                    let mut word = [0u8; 8];
                    words.borrow_mut().read(address, &mut word).then(|| u64::from_le_bytes(word))
                })
            }
            Arch::Aarch64 => {
                let mut word = [0u8; 4];
                if !self.read(pc, &mut word) {
                    return None;
                }
                crate::arm::next(u32::from_le_bytes(word), pc, |n| registers.general[usize::from(n)])
            }
        }
    }

    /// Goes on, one instruction or until stopped.
    fn resume(&mut self, step: bool, at: Option<u64>) -> Reply {
        if let Some(address) = at {
            let Some(mut registers) = self.debugee.registers() else { return error() };
            registers.pc = address;
            if !self.debugee.set_registers(&registers) {
                return error();
            }
        }
        if step {
            let Some(targets) = self.next() else { return error() };
            for target in targets {
                if !self.insert(target, false) {
                    self.remove_steps();
                    return error();
                }
            }
        }
        if !self.debugee.resume() {
            self.remove_steps();
            return error();
        }
        self.running = true;
        self.stepping = step;
        self.interrupted = false;
        Reply::Resumed
    }

    /// The stop reply for a stop, the program put right first: a thread
    /// at one of our breakpoints goes back to the breakpoint's address
    /// (the CPU reports the one after an `int3`); the steps' breakpoints
    /// are taken away.
    fn stopped(&mut self, stop: Stopped) -> Vec<u8> {
        self.running = false;
        let reply = match stop {
            Stopped::Exited(code) => match u8::try_from(code) {
                Ok(code) => format!("W{code:02x}"),
                // Ended otherwise: as by SIGKILL.
                Err(_) => alloc::string::String::from("X09"),
            },
            Stopped::At { breakpoint } => {
                let ours = breakpoint.and_then(|address| self.breakpoints.iter().find(|b| b.address == address).map(|b| (address, b.gdb, b.step)));
                if let (Some((address, _, _)), Some(mut registers)) = (ours, self.debugee.registers()) {
                    registers.pc = address;
                    self.debugee.set_registers(&registers);
                }
                let stepped = self.stepping;
                self.remove_steps();
                self.stepping = false;
                match ours {
                    // A breakpoint gdb set, reached by going on: swbreak,
                    // so that gdb does not move the pc back itself.
                    Some((_, true, false)) | Some((_, true, true)) if !stepped => format!("T05thread:{THREAD:x};swbreak:;"),
                    _ if self.interrupted && breakpoint.is_none() => format!("T02thread:{THREAD:x};"),
                    _ => format!("T05thread:{THREAD:x};"),
                }
            }
        };
        self.stop = reply.clone().into_bytes();
        reply.into_bytes()
    }

    /// The registers, as `g` sends them.
    fn registers_hex(&mut self) -> Option<Vec<u8>> {
        let arch = self.debugee.arch();
        let registers = self.debugee.registers()?;
        let mut out = Vec::new();
        for n in 0..arch.g_count() {
            let (size, _) = arch.register(n)?;
            let value = registers.get(arch, n)?;
            out.extend(packet::hex(&value.to_le_bytes()[..size]));
        }
        Some(out)
    }

    fn query(&mut self, text: &[u8]) -> Reply {
        let arch = self.debugee.arch();
        if text.starts_with(b"qSupported") {
            return Reply::Packet(format!("PacketSize={:x};QStartNoAckMode+;swbreak+;vContSupported+;qXfer:features:read+;qXfer:exec-file:read+", packet::PACKET_MAX).into_bytes());
        }
        if let Some(annex) = text.strip_prefix(b"qXfer:features:read:target.xml:") {
            let xml = format!("<?xml version=\"1.0\"?><!DOCTYPE target SYSTEM \"gdb-target.dtd\"><target><architecture>{}</architecture></target>", arch.name());
            return transfer(xml.as_bytes(), annex);
        }
        if let Some(rest) = text.strip_prefix(b"qXfer:exec-file:read:") {
            let Some((_, annex)) = split(rest, b':') else { return error() };
            let path = alloc::string::String::from(self.debugee.path());
            return transfer(path.as_bytes(), annex);
        }
        let pid = self.debugee.pid();
        let reply: Vec<u8> = match text {
            b"qC" => format!("QC{THREAD:x}").into_bytes(),
            b"qfThreadInfo" => format!("m{THREAD:x}").into_bytes(),
            b"qsThreadInfo" => b"l".to_vec(),
            // Started by this server: killed when gdb quits.
            b"qAttached" => b"0".to_vec(),
            b"qSymbol::" => b"OK".to_vec(),
            b"qHostInfo" => format!("triple:{};ptrsize:8;endian:little;", hexs(arch.triple())).into_bytes(),
            b"qProcessInfo" => format!("pid:{pid:x};triple:{};ptrsize:8;endian:little;", hexs(arch.triple())).into_bytes(),
            _ => Vec::new(),
        };
        Reply::Packet(reply)
    }

    /// One packet's answer.
    fn handle(&mut self, data: &[u8]) -> Reply {
        let arch = self.debugee.arch();
        let Some((&command, rest)) = data.split_first() else { return empty() };
        match command {
            b'?' => Reply::Packet(self.stop.clone()),
            b'g' => self.registers_hex().map_or_else(error, Reply::Packet),
            b'G' => {
                let Some(bytes) = packet::unhex(rest) else { return error() };
                let Some(mut registers) = self.debugee.registers() else { return error() };
                let mut at = 0;
                for n in 0..arch.g_count() {
                    let Some((size, _)) = arch.register(n) else { return error() };
                    let Some(value) = bytes.get(at..at + size) else { return error() };
                    let mut word = [0u8; 8];
                    word[..size].copy_from_slice(value);
                    registers.set(arch, n, u64::from_le_bytes(word));
                    at += size;
                }
                if self.debugee.set_registers(&registers) {
                    ok()
                } else {
                    error()
                }
            }
            b'p' => {
                let Some(n) = packet::number(rest).and_then(|n| usize::try_from(n).ok()) else { return error() };
                let Some((size, have)) = arch.register(n) else { return error() };
                if !have {
                    return Reply::Packet(alloc::vec![b'x'; size * 2]);
                }
                let Some(registers) = self.debugee.registers() else { return error() };
                let value = registers.get(arch, n).unwrap_or(0);
                Reply::Packet(packet::hex(&value.to_le_bytes()[..size]))
            }
            b'P' => {
                let Some((n, value)) = split(rest, b'=') else { return error() };
                let Some(n) = packet::number(n).and_then(|n| usize::try_from(n).ok()) else { return error() };
                let Some((size, true)) = arch.register(n) else { return error() };
                let Some(bytes) = packet::unhex(value).filter(|b| b.len() == size) else { return error() };
                let mut word = [0u8; 8];
                word[..size].copy_from_slice(&bytes);
                let Some(mut registers) = self.debugee.registers() else { return error() };
                if registers.set(arch, n, u64::from_le_bytes(word)) && self.debugee.set_registers(&registers) {
                    ok()
                } else {
                    error()
                }
            }
            b'm' => {
                let Some((address, length)) = range(rest, packet::PACKET_MAX / 2) else { return error() };
                let mut out = alloc::vec![0u8; length];
                if self.read(address, &mut out) {
                    Reply::Packet(packet::hex(&out))
                } else {
                    error()
                }
            }
            b'M' | b'X' => {
                let Some((head, body)) = split(rest, b':') else { return error() };
                let Some((address, length)) = range(head, packet::PACKET_MAX) else { return error() };
                let data = if command == b'M' { packet::unhex(body) } else { packet::unescape(body) };
                let Some(data) = data.filter(|d| d.len() == length) else { return error() };
                if data.is_empty() || self.write(address, &data) {
                    ok()
                } else {
                    error()
                }
            }
            b'Z' | b'z' => {
                // Z0,ADDRESS,KIND: software breakpoints only.
                let Some((kind, place)) = split(rest, b',') else { return error() };
                if kind != b"0" {
                    return empty();
                }
                let Some((address, _)) = range(place, 16) else { return error() };
                let done = if command == b'Z' { self.insert(address, true) } else { self.remove(address, true) };
                if done {
                    ok()
                } else {
                    error()
                }
            }
            b'c' | b's' => {
                let at = if rest.is_empty() { None } else { packet::number(rest) };
                if !rest.is_empty() && at.is_none() {
                    return error();
                }
                self.resume(command == b's', at)
            }
            b'v' => {
                if data == b"vCont?" {
                    return Reply::Packet(b"vCont;c;C;s;S".to_vec());
                }
                if let Some(actions) = data.strip_prefix(b"vCont;") {
                    // Every thread is one here: a step anywhere is a step.
                    let step = actions.split(|&b| b == b';').any(|action| matches!(action.first(), Some(b's' | b'S')));
                    let known = actions.split(|&b| b == b';').all(|action| matches!(action.first(), Some(b'c' | b'C' | b's' | b'S')));
                    if !known {
                        return error();
                    }
                    return self.resume(step, None);
                }
                if data.starts_with(b"vKill") {
                    self.debugee.kill();
                    return Reply::End(Some(b"OK".to_vec()), Outcome::Killed);
                }
                empty()
            }
            b'k' => {
                self.debugee.kill();
                Reply::End(None, Outcome::Killed)
            }
            b'D' => {
                let addresses: Vec<u64> = self.breakpoints.iter().map(|b| b.address).collect();
                for address in addresses {
                    self.remove(address, true);
                    self.remove(address, false);
                }
                self.debugee.resume();
                Reply::End(Some(b"OK".to_vec()), Outcome::Detached)
            }
            b'H' | b'T' => ok(),
            b'q' => self.query(data),
            b'Q' if data == b"QStartNoAckMode" => ok(),
            _ => empty(),
        }
    }

    fn send(&mut self, link: &mut impl Link, data: &[u8]) -> Result<(), Closed> {
        self.last = packet::frame(data);
        let last = self.last.clone();
        link.send(&last)
    }

    /// Serves gdb until the session ends.
    pub fn serve(&mut self, link: &mut impl Link) -> Outcome {
        let mut framer = Framer::new();
        let mut buffer = [0u8; 4096];
        loop {
            let got = match link.receive(&mut buffer) {
                Ok(got) => got,
                Err(Closed) => {
                    self.debugee.kill();
                    return Outcome::Closed;
                }
            };
            for event in framer.feed(&buffer[..got]) {
                let sent = match event {
                    Event::Ack => Ok(()),
                    Event::Nack => {
                        let last = self.last.clone();
                        link.send(&last)
                    }
                    Event::Bad if self.acks => link.send(b"-"),
                    Event::Bad => Ok(()),
                    Event::Interrupt => {
                        if self.running && self.debugee.interrupt() {
                            self.interrupted = true;
                        }
                        Ok(())
                    }
                    Event::Packet(data) => {
                        if self.acks && link.send(b"+").is_err() {
                            self.debugee.kill();
                            return Outcome::Closed;
                        }
                        if self.running {
                            // Nothing but ^C is asked of a running program.
                            continue;
                        }
                        match self.handle(&data) {
                            Reply::Packet(reply) => {
                                let sent = self.send(link, &reply);
                                if data == b"QStartNoAckMode" {
                                    self.acks = false;
                                }
                                sent
                            }
                            Reply::Resumed => Ok(()),
                            Reply::End(reply, outcome) => {
                                if let Some(reply) = reply {
                                    let _ = self.send(link, &reply);
                                }
                                return outcome;
                            }
                        }
                    }
                };
                if sent.is_err() {
                    self.debugee.kill();
                    return Outcome::Closed;
                }
            }
            if self.running {
                if let Some(stop) = self.debugee.wait() {
                    let reply = self.stopped(stop);
                    let sent = self.send(link, &reply);
                    if let Stopped::Exited(code) = stop {
                        return Outcome::Exited(code);
                    }
                    if sent.is_err() {
                        self.debugee.kill();
                        return Outcome::Closed;
                    }
                }
            }
        }
    }
}

/// Text as hex, as lldb's qHostInfo wants its triple.
fn hexs(text: &str) -> alloc::string::String {
    alloc::string::String::from_utf8(packet::hex(text.as_bytes())).unwrap_or_default()
}

#[cfg(test)]
mod tests;
