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
//! | `k`, `vKill`, `D` | kill (`k` answered X09, `vKill` OK); detach (breakpoints removed, the program goes on) |
//! | `qXfer:features:read` | target.xml: the architecture |
//! | `qXfer:exec-file:read` | the program's name |
//! | `qC`, `qfThreadInfo`, `qsThreadInfo`, `qAttached`, `H`, `T` | one thread |
//! | `qHostInfo`, `qProcessInfo` | for lldb |
//! | `qRegisterInfo<n>` | for lldb: register n, its size, place in `g`, DWARF and generic numbers (lldb-1) |
//! | `qMemoryRegionInfo:ADDRESS` | for lldb: the region there - exactly if the debugee knows it, else unmapped for a page it cannot read, unknown (E01) for one it can (lldb-1) |
//! | `_M`, `_m` | for lldb: memory in the program for its expressions, made and given back (k262-4) - not supported where the debugee cannot |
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

    /// LLDB's description of register `n` (gdb's number) for
    /// `qRegisterInfo`: name, DWARF number (also eh_frame's and gcc's -
    /// the same numbering on both CPUs), and LLDB's generic role, if it
    /// has one. Only those `g` sends.
    fn lldb_register(self, n: usize) -> Option<(&'static str, u32, Option<&'static str>)> {
        const X86: [(&str, u32, Option<&str>); 24] = [
            ("rax", 0, None),
            ("rbx", 3, None),
            ("rcx", 2, Some("arg4")),
            ("rdx", 1, Some("arg3")),
            ("rsi", 4, Some("arg2")),
            ("rdi", 5, Some("arg1")),
            ("rbp", 6, Some("fp")),
            ("rsp", 7, Some("sp")),
            ("r8", 8, Some("arg5")),
            ("r9", 9, Some("arg6")),
            ("r10", 10, None),
            ("r11", 11, None),
            ("r12", 12, None),
            ("r13", 13, None),
            ("r14", 14, None),
            ("r15", 15, None),
            ("rip", 16, Some("pc")),
            ("eflags", 49, Some("flags")),
            ("cs", 51, None),
            ("ss", 52, None),
            ("ds", 53, None),
            ("es", 50, None),
            ("fs", 54, None),
            ("gs", 55, None),
        ];
        const ARGS: [&str; 8] = ["arg1", "arg2", "arg3", "arg4", "arg5", "arg6", "arg7", "arg8"];
        const X: [&str; 31] = [
            "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13", "x14", "x15", "x16", "x17", "x18",
            "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26", "x27", "x28", "x29", "x30",
        ];
        match self {
            Arch::X86_64 => X86.get(n).copied(),
            Arch::Aarch64 => match n {
                0..=7 => Some((X[n], n as u32, Some(ARGS[n]))),
                29 => Some(("x29", 29, Some("fp"))),
                30 => Some(("x30", 30, Some("ra"))),
                8..=30 => Some((X[n], n as u32, None)),
                31 => Some(("sp", 31, Some("sp"))),
                32 => Some(("pc", 32, Some("pc"))),
                33 => Some(("cpsr", 33, Some("flags"))),
                _ => None,
            },
        }
    }

    /// `qRegisterInfo` for register `n`, or None past the last.
    fn lldb_register_info(self, n: usize) -> Option<alloc::string::String> {
        let (name, dwarf, generic) = self.lldb_register(n)?;
        let offset: usize = (0..n).map(|r| self.register(r).map_or(0, |(size, _)| size)).sum();
        let (size, _) = self.register(n)?;
        let mut info = format!("name:{name};bitsize:{};offset:{offset};encoding:uint;format:hex;set:General Purpose Registers;", size * 8);
        // cpsr has no DWARF number on AArch64.
        if !(self == Arch::Aarch64 && n == 33) {
            info.push_str(&format!("gcc:{dwarf};ehframe:{dwarf};dwarf:{dwarf};"));
        }
        if let Some(generic) = generic {
            info.push_str(&format!("generic:{generic};"));
        }
        Some(info)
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

/// Why a thread stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// It was asked to (^C, or the program's start before ENTRY).
    Asked,
    /// It reached a software breakpoint at this address.
    Breakpoint(u64),
    /// It went one instruction on, by the CPU's single-step.
    Step,
    /// It was started stopped: before its first instruction.
    Entry,
    /// A hardware breakpoint or watchpoint: its slot, and the address -
    /// the breakpoint's, or the one the program touched.
    Hardware { slot: u64, address: u64 },
}

/// Why the program stopped, as the `Debugee` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// A thread stopped: which (the debugee's thread id, if it has
    /// them), and why.
    At { thread: Option<u64>, why: Why },
    /// The program ended, with this exit code.
    Exited(i64),
}

/// What asking for a hardware single-step did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stepping {
    /// The thread goes on for one instruction; its stop is `Why::Step`.
    Started,
    /// The CPU (or the kernel) has none: step in software instead.
    Unsupported,
    Failed,
}

/// A hardware slot's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hardware {
    /// An instruction fetched there: `hbreak`.
    Execute,
    /// A write there: `watch`.
    Write,
    /// A read or a write there: `awatch`.
    Access,
}

/// The hardware slots there are, by the numbers `set_hardware` takes:
/// those for breakpoints and those for watchpoints (the same numbers
/// where the CPU shares them, as x86-64's DR0-DR3).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Slots {
    pub execute: Vec<u64>,
    pub watch: Vec<u64>,
}

/// A region of the program's memory, as the debugee knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub start: u64,
    pub size: u64,
    pub read: bool,
    pub write: bool,
    pub execute: bool,
}

/// What memory `_M` asks for may be used for: its letters r, w and x.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Access {
    pub read: bool,
    pub write: bool,
    pub execute: bool,
}

impl Access {
    /// `_M`'s permissions: some of r, w and x, each at most once, in
    /// any order; at least one.
    fn parse(text: &[u8]) -> Option<Access> {
        let mut access = Access::default();
        for &letter in text {
            let bit = match letter {
                b'r' => &mut access.read,
                b'w' => &mut access.write,
                b'x' => &mut access.execute,
                _ => return None,
            };
            if *bit {
                return None;
            }
            *bit = true;
        }
        (access != Access::default()).then_some(access)
    }
}

/// What `Debugee::allocate` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Allocated {
    At(u64),
    /// It could not (no memory): `_M` is answered with an error.
    Failed,
    /// It never can: `_M` is not supported, and lldb does without.
    Unsupported,
}

/// The page size `qMemoryRegionInfo` probes by when the debugee does not
/// say its own (`Debugee::page_size`): the smallest page of both CPUs.
const PAGE: u64 = 4096;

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
    /// The threads' ids; none if the debugee has no ids that last.
    fn threads(&mut self) -> Vec<u64> {
        Vec::new()
    }
    /// The thread `registers` and `step` are of, by id: false if there is
    /// no such thread stopped.
    fn select(&mut self, _thread: u64) -> bool {
        false
    }
    /// One instruction of the selected thread, by the CPU.
    fn step(&mut self) -> Stepping {
        Stepping::Unsupported
    }
    /// The region of memory `address` is in, with its permissions; None
    /// if the debugee cannot say (then the server probes: see
    /// `memory_region`).
    fn region(&mut self, _address: u64) -> Option<Region> {
        None
    }
    /// The size of the debugee's pages, a power of two: what an unknown
    /// region is probed and answered in (K161: 16 or 64 KiB on an AArch64
    /// kernel with bigger pages, where a 4 KiB answer would cut a page in
    /// parts that cannot differ).
    fn page_size(&mut self) -> u64 {
        PAGE
    }
    /// The hardware slots; None if there are none.
    fn hardware_slots(&mut self) -> Option<Slots> {
        None
    }
    /// What was added to every address the program was linked at (K25:
    /// a position-independent program is put somewhere new at every
    /// start); None if the debugee cannot say. `qOffsets` gives it, and
    /// gdb and lldb move the program's symbols by it - without it they
    /// would look for every function and variable where it was linked.
    fn load_bias(&mut self) -> Option<u64> {
        None
    }
    /// Sets slot `slot` to `kind` at `address`, `length` bytes (0: the
    /// CPU's own for an instruction); address 0 clears it.
    fn set_hardware(&mut self, _slot: u64, _address: u64, _kind: Hardware, _length: u64) -> bool {
        false
    }
    /// `size` bytes of memory in the program for the debugger, zeroed,
    /// with `access` (lldb's `_M`: what its expressions are compiled
    /// into and keep their values in).
    fn allocate(&mut self, _size: u64, _access: Access) -> Allocated {
        Allocated::Unsupported
    }
    /// Gives back what `allocate` made, by its address (`_m`).
    fn free(&mut self, _address: u64) -> bool {
        false
    }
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

/// A hardware slot in use: gdb's type for it (1 hbreak, 2 watch, 4
/// awatch), where, and how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InUse {
    slot: u64,
    kind: u8,
    address: u64,
    length: u64,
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
    /// The thread of the last stop, or chosen with `H` (the debugee's id).
    thread: Option<u64>,
    /// Whether the CPU's single-step works: not known until the first
    /// step asks; then for the rest of the session.
    hardware_step: Option<bool>,
    hardware: Vec<InUse>,
    running: bool,
    stepping: bool,
    interrupted: bool,
    /// The last stop reply, for `?`.
    stop: Vec<u8>,
    /// The last packet sent, for a `-`.
    last: Vec<u8>,
}

/// gdb's thread id for a debugee's (`id + 1`: gdb's 0 means "any"), and
/// back. Without ids, the program is one thread, 1.
fn gdb_thread(thread: Option<u64>) -> u64 {
    thread.map_or(1, |id| id.wrapping_add(1))
}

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
    pub fn new(mut debugee: D) -> Server<D> {
        let thread = debugee.threads().first().copied();
        Server {
            debugee,
            acks: true,
            breakpoints: Vec::new(),
            thread,
            hardware_step: None,
            hardware: Vec::new(),
            running: false,
            stepping: false,
            interrupted: false,
            stop: format!("T05thread:{:x};", gdb_thread(thread)).into_bytes(),
            last: Vec::new(),
        }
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
        // The CPU's single-step, if it has one: asked once, and known after.
        if step && self.hardware_step != Some(false) {
            match self.debugee.step() {
                Stepping::Started => {
                    self.hardware_step = Some(true);
                    self.running = true;
                    self.stepping = true;
                    self.interrupted = false;
                    return Reply::Resumed;
                }
                Stepping::Unsupported => self.hardware_step = Some(false),
                Stepping::Failed => return error(),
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
            Stopped::At { thread, why } => {
                if thread.is_some() {
                    self.thread = thread;
                }
                let at = format!("thread:{:x};", gdb_thread(self.thread));
                let breakpoint = match why {
                    Why::Breakpoint(address) => Some(address),
                    _ => None,
                };
                let ours = breakpoint.and_then(|address| self.breakpoints.iter().find(|b| b.address == address).map(|b| (address, b.gdb, b.step)));
                if let (Some((address, _, _)), Some(mut registers)) = (ours, self.debugee.registers()) {
                    registers.pc = address;
                    self.debugee.set_registers(&registers);
                }
                let stepped = self.stepping;
                self.remove_steps();
                self.stepping = false;
                match why {
                    Why::Hardware { slot, address } => match self.hardware.iter().find(|h| h.slot == slot).map(|h| h.kind) {
                        Some(1) => format!("T05{at}hwbreak:;"),
                        Some(2) => format!("T05{at}watch:{address:x};"),
                        Some(4) => format!("T05{at}awatch:{address:x};"),
                        _ => format!("T05{at}"),
                    },
                    // A breakpoint gdb set, reached by going on: swbreak,
                    // so that gdb does not move the pc back itself.
                    Why::Breakpoint(_) if !stepped && ours.is_some_and(|(_, gdb, _)| gdb) => format!("T05{at}swbreak:;"),
                    Why::Asked if self.interrupted => format!("T02{at}"),
                    _ => format!("T05{at}"),
                }
            }
        };
        self.stop = reply.clone().into_bytes();
        reply.into_bytes()
    }

    /// Z1/z1, Z2/z2, Z4/z4: a hardware breakpoint or watchpoint (gdb's
    /// type 1, 2 or 4) put in a free slot, or taken out. Empty (not
    /// supported) where there are no slots.
    fn hardware(&mut self, insert: bool, kind: u8, address: u64, length: u64) -> Reply {
        let Some(slots) = self.debugee.hardware_slots() else { return empty() };
        let (hardware, length) = match kind {
            1 => (Hardware::Execute, 0),
            2 => (Hardware::Write, length),
            _ => (Hardware::Access, length),
        };
        let found = self.hardware.iter().position(|h| h.kind == kind && h.address == address && h.length == length);
        if !insert {
            let Some(at) = found else { return error() };
            let used = self.hardware.remove(at);
            return if self.debugee.set_hardware(used.slot, 0, hardware, 0) { ok() } else { error() };
        }
        if found.is_some() {
            return ok();
        }
        let candidates = if kind == 1 { &slots.execute } else { &slots.watch };
        let Some(&slot) = candidates.iter().find(|&&slot| self.hardware.iter().all(|h| h.slot != slot)) else { return error() };
        if !self.debugee.set_hardware(slot, address, hardware, length) {
            return error();
        }
        self.hardware.push(InUse { slot, kind, address, length });
        ok()
    }

    /// gdb's thread id (hex; 0 any, -1 all) as the debugee's: None for
    /// "any" or "all".
    fn thread_of(text: &[u8]) -> Result<Option<u64>, ()> {
        match text {
            b"0" | b"-1" | b"" => Ok(None),
            _ => packet::number(text).filter(|&n| n != 0).map(|n| Some(n - 1)).ok_or(()),
        }
    }

    /// The threads, by gdb's ids.
    fn thread_list(&mut self) -> Vec<u64> {
        let threads = self.debugee.threads();
        if threads.is_empty() {
            alloc::vec![gdb_thread(self.thread)]
        } else {
            threads.into_iter().map(|id| gdb_thread(Some(id))).collect()
        }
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
            return Reply::Packet(format!("PacketSize={:x};QStartNoAckMode+;swbreak+;hwbreak+;vContSupported+;qXfer:features:read+;qXfer:exec-file:read+", packet::PACKET_MAX).into_bytes());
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
        if let Some(address) = text.strip_prefix(b"qMemoryRegionInfo:") {
            let Some(address) = packet::number(address) else { return error() };
            return self.memory_region(address);
        }
        if let Some(n) = text.strip_prefix(b"qRegisterInfo") {
            let n = packet::number(n).and_then(|n| usize::try_from(n).ok());
            // E45: past the last, as LLDB's own server says it.
            return Reply::Packet(n.and_then(|n| arch.lldb_register_info(n)).map_or_else(|| b"E45".to_vec(), |info| info.into_bytes()));
        }
        let pid = self.debugee.pid();
        let reply: Vec<u8> = match text {
            b"qC" => format!("QC{:x}", gdb_thread(self.thread)).into_bytes(),
            b"qfThreadInfo" => {
                let ids: Vec<alloc::string::String> = self.thread_list().into_iter().map(|id| format!("{id:x}")).collect();
                format!("m{}", ids.join(",")).into_bytes()
            }
            b"qsThreadInfo" => b"l".to_vec(),
            // Started by this server: killed when gdb quits.
            b"qAttached" => b"0".to_vec(),
            b"qSymbol::" => b"OK".to_vec(),
            // One bias for the whole program: it is moved as one piece.
            // Not known: no answer (the packet is not supported), and the
            // debugger takes the addresses as linked.
            b"qOffsets" => self.debugee.load_bias().map_or_else(Vec::new, |bias| format!("Text={bias:x};Data={bias:x};Bss={bias:x}").into_bytes()),
            b"qHostInfo" => format!("triple:{};ptrsize:8;endian:little;", hexs(arch.triple())).into_bytes(),
            b"qProcessInfo" => format!("pid:{pid:x};triple:{};ptrsize:8;endian:little;", hexs(arch.triple())).into_bytes(),
            _ => Vec::new(),
        };
        Reply::Packet(reply)
    }

    /// `qMemoryRegionInfo`: the region `address` is in. If the debugee
    /// knows it, exactly. If not, what reading can tell: a page that
    /// cannot be read is not mapped (lldb's reply with no permissions); a
    /// page that can be read is mapped, but whether it may be written or
    /// run is not known - and lldb has no way to be told "readable,
    /// otherwise unknown", so that is E01, which it takes as no answer for
    /// that address (an empty reply would turn the packet off).
    fn memory_region(&mut self, address: u64) -> Reply {
        if let Some(region) = self.debugee.region(address) {
            let permissions: alloc::string::String =
                [(region.read, 'r'), (region.write, 'w'), (region.execute, 'x')].iter().filter(|(on, _)| *on).map(|(_, c)| *c).collect();
            let mut reply = format!("start:{:x};size:{:x};", region.start, region.size);
            if !permissions.is_empty() {
                reply.push_str(&format!("permissions:{permissions};"));
            }
            return Reply::Packet(reply.into_bytes());
        }
        let size = Some(self.debugee.page_size()).filter(|size| size.is_power_of_two()).unwrap_or(PAGE);
        let page = address & !(size - 1);
        let mut byte = [0u8; 1];
        if self.debugee.read(page, &mut byte) {
            return error();
        }
        Reply::Packet(format!("start:{page:x};size:{size:x};").into_bytes())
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
                // Z0,ADDRESS,KIND: software; Z1 hardware; Z2 write and Z4
                // access watchpoints. (Z3, read only: no CPU kind here -
                // gdb makes read watches of access ones itself.)
                let Some((kind, place)) = split(rest, b',') else { return error() };
                let Some((address, length)) = range(place, 16) else { return error() };
                match kind {
                    b"0" => {}
                    b"1" | b"2" | b"4" => return self.hardware(command == b'Z', kind[0] - b'0', address, length as u64),
                    _ => return empty(),
                }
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
                    // The thread to step, if one is named: s:ID.
                    if let Some(action) = actions.split(|&b| b == b';').find(|action| matches!(action.first(), Some(b's' | b'S'))) {
                        if let Some((_, id)) = split(action, b':') {
                            match Self::thread_of(id) {
                                Ok(Some(thread)) => {
                                    if !self.debugee.select(thread) && !self.debugee.threads().is_empty() {
                                        return error();
                                    }
                                }
                                Ok(None) => {}
                                Err(()) => return error(),
                            }
                        }
                    }
                    return self.resume(step, None);
                }
                if data.starts_with(b"vKill") {
                    self.debugee.kill();
                    return Reply::End(Some(b"OK".to_vec()), Outcome::Killed);
                }
                empty()
            }
            // Killed, and said so as lldb-server does: "X09", ended by
            // SIGKILL. LLDB's `process kill` (and `quit` with the program
            // alive) sends `k` and waits for W or X; with no answer it
            // met the closed connection and said "exited with status = 6
            // ... failed to send k packet" for a kill that had worked
            // (k262-3). gdb sends vKill when it is answered, as it is
            // here, and reads nothing after a `k`.
            b'k' => {
                self.debugee.kill();
                Reply::End(Some(b"X09".to_vec()), Outcome::Killed)
            }
            b'D' => {
                for used in core::mem::take(&mut self.hardware) {
                    self.debugee.set_hardware(used.slot, 0, Hardware::Execute, 0);
                }
                let addresses: Vec<u64> = self.breakpoints.iter().map(|b| b.address).collect();
                for address in addresses {
                    self.remove(address, true);
                    self.remove(address, false);
                }
                self.debugee.resume();
                Reply::End(Some(b"OK".to_vec()), Outcome::Detached)
            }
            // Hg/Hc: the thread registers and steps are of.
            b'H' => {
                let Some((_, id)) = rest.split_first() else { return error() };
                match Self::thread_of(id) {
                    Ok(Some(thread)) if self.debugee.select(thread) => {
                        self.thread = Some(thread);
                        ok()
                    }
                    Ok(Some(_)) if self.debugee.threads().is_empty() => ok(),
                    Ok(Some(_)) => error(),
                    Ok(None) => ok(),
                    Err(()) => error(),
                }
            }
            // T: whether a thread is there.
            b'T' => match Self::thread_of(rest) {
                Ok(Some(thread)) if self.thread_list().contains(&gdb_thread(Some(thread))) => ok(),
                Ok(_) => error(),
                Err(()) => error(),
            },
            // lldb's own (its docs' lldbgdbremote.md, "_M" and "_m"):
            // _MSIZE,PERMISSIONS - memory made in the program, answered
            // with its address; _mADDRESS - given back. lldb's JIT puts
            // an expression's code and data there (Process::CanJIT asks
            // for rwx first, to know whether it may); without them it
            // calls mmap in the program itself, which TheTaaJ's C
            // library can make no executable memory with.
            b'_' => match rest.split_first() {
                Some((b'M', what)) => {
                    let Some((size, access)) = split(what, b',') else { return error() };
                    let (Some(size), Some(access)) = (packet::number(size), Access::parse(access)) else { return error() };
                    if size == 0 {
                        return error();
                    }
                    match self.debugee.allocate(size, access) {
                        Allocated::At(address) => Reply::Packet(format!("{address:x}").into_bytes()),
                        Allocated::Failed => error(),
                        Allocated::Unsupported => empty(),
                    }
                }
                Some((b'm', address)) => match packet::number(address) {
                    Some(address) if self.debugee.free(address) => ok(),
                    _ => error(),
                },
                _ => empty(),
            },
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
