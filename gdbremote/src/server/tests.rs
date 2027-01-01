use super::*;
use alloc::collections::VecDeque;
use alloc::string::String;

const CODE: u64 = 0x40_0000;
const STACK: u64 = 0x7000;

/// A pretend program: code (nops) at CODE, a stack at STACK. Running, it
/// goes forward from pc to the first breakpoint instruction and stops
/// there with pc after it (as the CPU reports `int3`); with none ahead,
/// it ends with `code`.
struct Pretend {
    arch: Arch,
    code: Vec<u8>,
    stack: [u8; 64],
    registers: Registers,
    running: bool,
    /// Runs on until ^C, whatever is ahead.
    forever: bool,
    interrupted: bool,
    exit: i64,
    killed: bool,
    resumed: usize,
    /// Thread ids, if it has them; the one selected.
    threads: Vec<u64>,
    selected: Option<u64>,
    /// Whether `step` works (the CPU's single-step), and a step asked.
    can_step: bool,
    stepping: bool,
    /// Hardware slots (four, shared, as x86-64's): what each is set to.
    hardware: Option<[(u64, Hardware, u64); 4]>,
    /// One store the program makes: at this pc, to this address.
    store: Option<(u64, u64)>,
    /// The CPU's step fails; the CPU refuses every slot.
    step_fails: bool,
    hardware_refuses: bool,
    /// The region it says it knows, if any (`Debugee::region`).
    known: Option<Region>,
    /// Its load bias, if it says one (`Debugee::load_bias`).
    bias: Option<u64>,
    /// Memory made for the debugger (`_M`): where, its bytes, its access.
    /// `allocations` counts every one asked for; `heap_refuses`: none
    /// can be made.
    heap: Vec<(u64, Vec<u8>, Access)>,
    allocations: Vec<(u64, Access)>,
    heap_refuses: bool,
    /// Its page size, if it says one (`Debugee::page_size`).
    page: Option<u64>,
}

/// Where the pretend program's memory for the debugger goes.
const HEAP: u64 = 0x10_0000_0000;

impl Pretend {
    fn new(arch: Arch) -> Pretend {
        let mut registers = Registers { pc: CODE, sp: STACK, flags: 0x246, ..Registers::default() };
        for (n, value) in registers.general.iter_mut().enumerate() {
            *value = 0x1000 + n as u64;
        }
        let code = match arch {
            Arch::X86_64 => alloc::vec![0x90; 0x100],
            Arch::Aarch64 => [0x1f, 0x20, 0x03, 0xd5].repeat(0x40),
        };
        Pretend {
            arch,
            code,
            stack: [0; 64],
            registers,
            running: false,
            forever: false,
            interrupted: false,
            exit: 42,
            killed: false,
            resumed: 0,
            threads: Vec::new(),
            selected: None,
            can_step: false,
            stepping: false,
            hardware: None,
            store: None,
            step_fails: false,
            known: None,
            hardware_refuses: false,
            bias: None,
            heap: Vec::new(),
            allocations: Vec::new(),
            heap_refuses: false,
            page: None,
        }
    }

    fn memory(&mut self, address: u64, length: usize) -> Option<&mut [u8]> {
        let (base, bytes): (u64, &mut [u8]) = if (STACK..STACK + 64).contains(&address) {
            (STACK, &mut self.stack)
        } else if let Some((start, bytes, _)) = self.heap.iter_mut().find(|(start, bytes, _)| (*start..*start + bytes.len() as u64).contains(&address)) {
            (*start, bytes)
        } else {
            (CODE, &mut self.code)
        };
        let start = usize::try_from(address.checked_sub(base)?).ok()?;
        bytes.get_mut(start..start.checked_add(length)?)
    }
}

impl Debugee for Pretend {
    fn arch(&self) -> Arch {
        self.arch
    }
    fn pid(&self) -> u64 {
        0x31
    }
    fn path(&self) -> &str {
        "/bin/hello"
    }
    fn registers(&mut self) -> Option<Registers> {
        (!self.running).then_some(self.registers)
    }
    fn set_registers(&mut self, registers: &Registers) -> bool {
        self.registers = *registers;
        !self.running
    }
    fn read(&mut self, address: u64, out: &mut [u8]) -> bool {
        match self.memory(address, out.len()) {
            Some(bytes) => {
                out.copy_from_slice(bytes);
                true
            }
            None => false,
        }
    }
    fn write(&mut self, address: u64, data: &[u8]) -> bool {
        match self.memory(address, data.len()) {
            Some(bytes) => {
                bytes.copy_from_slice(data);
                true
            }
            None => false,
        }
    }
    fn resume(&mut self) -> bool {
        self.running = true;
        self.resumed += 1;
        // Each ^C stops one run: going on again, it runs until the next.
        self.interrupted = false;
        true
    }
    fn interrupt(&mut self) -> bool {
        self.interrupted = true;
        true
    }
    fn wait(&mut self) -> Option<Stopped> {
        if !self.running {
            return None;
        }
        if self.forever {
            if !self.interrupted {
                return None;
            }
            self.running = false;
            return Some(Stopped::At { thread: self.selected, why: Why::Asked });
        }
        self.running = false;
        let thread = self.selected;
        if self.stepping {
            self.stepping = false;
            self.registers.pc += if self.arch == Arch::X86_64 { 1 } else { 4 };
            return Some(Stopped::At { thread, why: Why::Step });
        }
        let instruction = self.arch.breakpoint();
        let step = match self.arch {
            Arch::X86_64 => 1,
            Arch::Aarch64 => 4,
        };
        let mut at = usize::try_from(self.registers.pc - CODE).unwrap_or(usize::MAX);
        while at + instruction.len() <= self.code.len() {
            let address = CODE + at as u64;
            // A hardware slot: an execute one here, before the instruction
            // (not the one it goes on from), or a watch on the store here.
            if let Some(slots) = self.hardware {
                for (slot, (watched, kind, _)) in slots.iter().enumerate() {
                    let hit = match kind {
                        Hardware::Execute => *watched == address && address != self.registers.pc,
                        _ => self.store.is_some_and(|(pc, to)| pc == address && to == *watched && *watched != 0),
                    };
                    if hit && *watched != 0 {
                        self.registers.pc = address + u64::from(*kind != Hardware::Execute);
                        let address = if *kind == Hardware::Execute { address } else { *watched };
                        return Some(Stopped::At { thread, why: Why::Hardware { slot: slot as u64, address } });
                    }
                }
            }
            if self.code[at..].starts_with(instruction) {
                let address = CODE + at as u64;
                // x86: the pc after the int3; AArch64: at the brk.
                self.registers.pc = address + if self.arch == Arch::X86_64 { 1 } else { 0 };
                return Some(Stopped::At { thread, why: Why::Breakpoint(address) });
            }
            at += step;
        }
        Some(Stopped::Exited(self.exit))
    }
    fn kill(&mut self) {
        self.killed = true;
    }
    fn threads(&mut self) -> Vec<u64> {
        self.threads.clone()
    }
    fn select(&mut self, thread: u64) -> bool {
        let known = self.threads.contains(&thread);
        if known {
            self.selected = Some(thread);
        }
        known
    }
    fn step(&mut self) -> Stepping {
        if self.step_fails {
            return Stepping::Failed;
        }
        if !self.can_step {
            return Stepping::Unsupported;
        }
        self.stepping = true;
        self.running = true;
        Stepping::Started
    }
    fn region(&mut self, address: u64) -> Option<Region> {
        self.known.filter(|r| (r.start..r.start + r.size).contains(&address))
    }
    fn load_bias(&mut self) -> Option<u64> {
        self.bias
    }
    fn allocate(&mut self, size: u64, access: Access) -> Allocated {
        self.allocations.push((size, access));
        if self.heap_refuses {
            return Allocated::Failed;
        }
        // A page or more each, a page apart, as TheTaaJ's kernel gives it.
        let start = self.heap.last().map_or(HEAP, |(start, bytes, _)| (start + bytes.len() as u64).next_multiple_of(0x1000) + 0x1000);
        self.heap.push((start, alloc::vec![0; size.next_multiple_of(0x1000) as usize], access));
        Allocated::At(start)
    }
    fn free(&mut self, address: u64) -> bool {
        let before = self.heap.len();
        self.heap.retain(|(start, _, _)| *start != address);
        self.heap.len() < before
    }
    fn page_size(&mut self) -> u64 {
        self.page.unwrap_or(0x1000)
    }
    fn hardware_slots(&mut self) -> Option<Slots> {
        self.hardware.map(|_| Slots { execute: alloc::vec![0, 1, 2, 3], watch: alloc::vec![0, 1, 2, 3] })
    }
    fn set_hardware(&mut self, slot: u64, address: u64, kind: Hardware, length: u64) -> bool {
        match (&mut self.hardware, usize::try_from(slot)) {
            (Some(slots), Ok(slot)) if slot < 4 && !self.hardware_refuses => {
                slots[slot] = (address, kind, length);
                true
            }
            _ => false,
        }
    }
}

/// A pretend connection: what gdb sends, a piece at a time; what came
/// back.
struct Wire {
    input: VecDeque<Vec<u8>>,
    output: Vec<u8>,
    /// Closed when the input runs out.
    close: bool,
}

/// A connection that takes nothing sent after `sends` sends.
struct Deaf {
    input: VecDeque<Vec<u8>>,
    sends: usize,
}

impl Link for Deaf {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Closed> {
        match self.input.pop_front() {
            Some(bytes) => {
                buffer[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
            None => Ok(0),
        }
    }
    fn send(&mut self, _bytes: &[u8]) -> Result<(), Closed> {
        if self.sends == 0 {
            return Err(Closed);
        }
        self.sends -= 1;
        Ok(())
    }
}

/// A program with none of the optional calls: every default of the trait.
struct Bare(Pretend);

impl Debugee for Bare {
    fn arch(&self) -> Arch {
        self.0.arch()
    }
    fn pid(&self) -> u64 {
        self.0.pid()
    }
    fn path(&self) -> &str {
        self.0.path()
    }
    fn registers(&mut self) -> Option<Registers> {
        self.0.registers()
    }
    fn set_registers(&mut self, registers: &Registers) -> bool {
        self.0.set_registers(registers)
    }
    fn read(&mut self, address: u64, out: &mut [u8]) -> bool {
        self.0.read(address, out)
    }
    fn write(&mut self, address: u64, data: &[u8]) -> bool {
        self.0.write(address, data)
    }
    fn resume(&mut self) -> bool {
        self.0.resume()
    }
    fn interrupt(&mut self) -> bool {
        self.0.interrupt()
    }
    fn wait(&mut self) -> Option<Stopped> {
        self.0.wait()
    }
    fn kill(&mut self) {
        self.0.kill()
    }
}

impl Link for Wire {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Closed> {
        match self.input.pop_front() {
            Some(bytes) => {
                buffer[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
            None if self.close => Err(Closed),
            None => Ok(0),
        }
    }
    fn send(&mut self, bytes: &[u8]) -> Result<(), Closed> {
        self.output.extend_from_slice(bytes);
        Ok(())
    }
}

fn answer(server: &mut Server<Pretend>, packet: &str) -> String {
    match server.handle(packet.as_bytes()) {
        Reply::Packet(reply) => String::from_utf8(reply).unwrap(),
        other => panic!("{packet}: {other:?}"),
    }
}

/// Runs the program from the server (after a c or s) to its stop reply.
fn run_to_stop(server: &mut Server<Pretend>) -> String {
    let stop = server.debugee.wait().expect("a stop");
    String::from_utf8(server.stopped(stop)).unwrap()
}

#[test]
fn what_gdb_asks_first() {
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    let supported = answer(&mut server, "qSupported:multiprocess+;swbreak+;hwbreak+");
    assert!(supported.starts_with("PacketSize=1000;") && supported.contains("swbreak+") && supported.contains("QStartNoAckMode+"), "{supported}");
    assert_eq!(answer(&mut server, "?"), "T05thread:1;");
    assert_eq!(answer(&mut server, "qC"), "QC1");
    assert_eq!(answer(&mut server, "qfThreadInfo"), "m1");
    assert_eq!(answer(&mut server, "qsThreadInfo"), "l");
    assert_eq!(answer(&mut server, "qAttached"), "0");
    assert_eq!(answer(&mut server, "Hg0"), "OK");
    assert_eq!(answer(&mut server, "vMustReplyEmpty"), "");
    assert_eq!(answer(&mut server, "qTStatus"), "");
    assert_eq!(answer(&mut server, "vCont?"), "vCont;c;C;s;S");
    // target.xml, whole and in pieces.
    let whole = answer(&mut server, "qXfer:features:read:target.xml:0,1000");
    assert!(whole.starts_with("l<?xml") && whole.contains("<architecture>i386:x86-64</architecture>"), "{whole}");
    let first = answer(&mut server, "qXfer:features:read:target.xml:0,10");
    assert_eq!(first, alloc::format!("m{}", &whole[1..17]));
    assert_eq!(answer(&mut server, "qXfer:features:read:target.xml:ffff,10"), "l");
    assert_eq!(answer(&mut server, "qXfer:exec-file:read:31:0,1000"), "l/bin/hello");
    assert_eq!(answer(&mut server, "qProcessInfo"), "pid:31;triple:7838365f36342d756e6b6e6f776e2d7461616a;ptrsize:8;endian:little;");
}

#[test]
fn registers_in_gdbs_order() {
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    let g = answer(&mut server, "g");
    // 17 of 8 bytes, 7 of 4: 164 bytes.
    assert_eq!(g.len(), 164 * 2);
    assert_eq!(&g[..16], "0010000000000000", "rax");
    assert_eq!(&g[7 * 16..8 * 16], "0070000000000000", "rsp, gdb's 7th");
    assert_eq!(&g[8 * 16..9 * 16], "0710000000000000", "r8: the Context's 8th");
    assert_eq!(&g[16 * 16..17 * 16], "0000400000000000", "rip");
    assert_eq!(&g[17 * 16..17 * 16 + 8], "46020000", "eflags, 4 bytes");
    assert_eq!(answer(&mut server, "p7"), "0070000000000000");
    assert_eq!(answer(&mut server, "p12"), "00000000", "a segment: 0");
    assert_eq!(answer(&mut server, "p18"), "x".repeat(20), "st0: unavailable");
    assert_eq!(answer(&mut server, "p28"), "x".repeat(32), "xmm0 (gdb's 40: p takes hex)");
    assert_eq!(answer(&mut server, "p38"), "x".repeat(8), "mxcsr (56)");
    assert_eq!(answer(&mut server, "p39"), "E01", "past what is known");
    // P and G.
    assert_eq!(answer(&mut server, "P0=8877665544332211"), "OK");
    assert_eq!(server.debugee.registers.general[0], 0x1122_3344_5566_7788);
    assert_eq!(answer(&mut server, "P18=00000000000000000000"), "E01", "st0 cannot be set");
    let mut changed = g.clone();
    changed.replace_range(7 * 16..8 * 16, "00f0000000000000");
    assert_eq!(answer(&mut server, &alloc::format!("G{changed}")), "OK");
    assert_eq!(server.debugee.registers.sp, 0xf000);
    assert_eq!(answer(&mut server, &alloc::format!("G{}", &changed[..100])), "E01", "too short");
    // AArch64: x0-x30, sp, pc, cpsr.
    let mut server = Server::new(Pretend::new(Arch::Aarch64));
    let g = answer(&mut server, "g");
    assert_eq!(g.len(), (33 * 8 + 4) * 2);
    assert_eq!(&g[31 * 16..32 * 16], "0070000000000000", "sp");
    assert_eq!(&g[32 * 16..33 * 16], "0000400000000000", "pc");
    assert_eq!(answer(&mut server, "p22"), "x".repeat(32), "v0");
    assert!(answer(&mut server, "qXfer:features:read:target.xml:0,1000").contains("<architecture>aarch64</architecture>"));
}

#[test]
fn memory_with_breakpoints_shadowed() {
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(answer(&mut server, "m400000,4"), "90909090");
    assert_eq!(answer(&mut server, "Z0,400002,1"), "OK");
    assert_eq!(server.debugee.code[2], 0xcc, "the int3 is in the code");
    assert_eq!(answer(&mut server, "m400000,4"), "90909090", "gdb sees the original");
    // A write over the breakpoint: the original changes, the int3 stays.
    assert_eq!(answer(&mut server, "M400001,3:414243"), "OK");
    assert_eq!(server.debugee.code[1..4], [0x41, 0xcc, 0x43]);
    assert_eq!(answer(&mut server, "m400001,3"), "414243");
    assert_eq!(answer(&mut server, "X400004,2:}]a"), "OK", "binary, escaped");
    assert_eq!(server.debugee.code[4..6], [0x7d, b'a']);
    assert_eq!(answer(&mut server, "X400004,0:"), "OK", "gdb's probe");
    // Removed: the written byte comes back, not the first one.
    assert_eq!(answer(&mut server, "z0,400002,1"), "OK");
    assert_eq!(server.debugee.code[2], 0x42);
    assert_eq!(answer(&mut server, "z0,400002,1"), "E01", "not there");
    assert_eq!(answer(&mut server, "m500000,4"), "E01", "no memory there");
    assert_eq!(answer(&mut server, "Z1,400002,1"), "", "hardware breakpoints: not supported");
    assert_eq!(answer(&mut server, "Z2,7000,8"), "", "watchpoints: not supported");
}

#[test]
fn continue_to_a_breakpoint_then_step_then_finish() {
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(answer(&mut server, "Z0,400010,1"), "OK");
    assert_eq!(server.handle(b"c"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "T05thread:1;swbreak:;");
    assert_eq!(server.debugee.registers.pc, 0x400010, "put back on the int3's address");
    assert_eq!(answer(&mut server, "?"), "T05thread:1;swbreak:;");
    // gdb takes its breakpoint out to step off it, as it does.
    assert_eq!(answer(&mut server, "z0,400010,1"), "OK");
    assert_eq!(server.handle(b"s"), Reply::Resumed);
    assert_eq!(server.debugee.code[0x11], 0xcc, "a step's breakpoint after the nop");
    assert_eq!(run_to_stop(&mut server), "T05thread:1;");
    assert_eq!(server.debugee.registers.pc, 0x400011);
    assert_eq!(server.debugee.code[0x11], 0x90, "and taken away");
    assert!(server.breakpoints.is_empty());
    // vCont's step too.
    assert_eq!(server.handle(b"vCont;s:1;c"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "T05thread:1;");
    assert_eq!(server.debugee.registers.pc, 0x400012);
    // c ADDRESS: from there; to the end.
    assert_eq!(server.handle(b"c400020"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "W2a");
    // An exit code that is no byte: as killed.
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    server.debugee.exit = -9;
    assert_eq!(server.handle(b"c"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "X09");
}

#[test]
fn a_step_follows_a_jump_and_a_return() {
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    // jmp +0x20 at the start: the step's breakpoint is at its target.
    server.debugee.code[..2].copy_from_slice(&[0xeb, 0x20]);
    assert_eq!(server.handle(b"s"), Reply::Resumed);
    assert_eq!(server.debugee.code[0x22], 0xcc);
    assert_eq!(server.debugee.code[0x02], 0x90, "not after the jmp");
    assert_eq!(run_to_stop(&mut server), "T05thread:1;");
    assert_eq!(server.debugee.registers.pc, 0x400022);
    // ret: to the address on the stack.
    server.debugee.code[0x22] = 0xc3;
    server.debugee.stack[..8].copy_from_slice(&0x400030u64.to_le_bytes());
    assert_eq!(server.handle(b"s"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "T05thread:1;");
    assert_eq!(server.debugee.registers.pc, 0x400030);
    // An instruction a step cannot follow: refused, nothing changed.
    server.debugee.code[0x30..0x32].copy_from_slice(&[0xcd, 0x80]);
    assert_eq!(answer(&mut server, "s"), "E01");
    assert_eq!(server.debugee.resumed, 2);
    // AArch64: b .+16.
    let mut server = Server::new(Pretend::new(Arch::Aarch64));
    server.debugee.code[..4].copy_from_slice(&0x1400_0004u32.to_le_bytes());
    assert_eq!(server.handle(b"s"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "T05thread:1;");
    assert_eq!(server.debugee.registers.pc, 0x400010);
}

#[test]
fn bad_packets_are_errors_never_panics() {
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    for packet in [
        "m", "m400000", "mzz,1", "m400000,", "m400000,801", "m,4", "m400000,ffffffffffffffffff", "M400000,2:zz", "M400000,2:4142ff", "M400000,2", "X400000,2:}",
        "X400000,3:ab", "Z0", "Z0,", "Z0,400000", "Z0,zz,1", "z0,1", "p", "pzz", "P", "P0", "P0=12", "Pzz=00", "G", "G12", "Gzz", "c zz", "czz", "sq",
        "vCont;x", "vCont;", "qXfer:features:read:target.xml:", "qXfer:features:read:target.xml:zz,1", "qXfer:exec-file:read:", "\u{7f}",
    ] {
        match server.handle(packet.as_bytes()) {
            Reply::Packet(reply) => assert!(reply == b"E01" || reply.is_empty(), "{packet}: {:?}", String::from_utf8_lossy(&reply)),
            other => panic!("{packet}: {other:?}"),
        }
    }
    // Anything at all, at random: an answer, never a panic.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    for _ in 0..20000 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let length = (seed % 24) as usize;
        const ALPHABET: &[u8] = b"mMXZzpPgGcsvqH0123456789abcdef,:;=}x";
        let packet: Vec<u8> = (0..length).map(|n| ALPHABET[((seed >> (n % 8 * 8)) as usize + n) % ALPHABET.len()]).collect();
        let _ = server.handle(&packet);
        server.running = false;
        server.debugee.running = false;
    }
}

#[test]
fn a_whole_session_over_the_wire() {
    let packets: [&[u8]; 8] = [b"+$qSupported:swbreak+#8b", b"$QStartNoAckMode#b0", b"$Z0,400004,1#3b", b"$c#63", b"$?#3f", b"$Z0,400008,1#3f", b"$D#44", b"$g#67"];
    let mut wire = Wire { input: packets.iter().map(|p| p.to_vec()).collect(), output: Vec::new(), close: true };
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(server.serve(&mut wire), Outcome::Detached);
    let out = String::from_utf8_lossy(&wire.output);
    // Acked until QStartNoAckMode's answer; then no more acks.
    assert!(out.starts_with("+$PacketSize=1000;"), "{out}");
    assert!(out.contains("+$OK#9a$OK#9a"), "QStartNoAckMode acked, Z0 not: {out}");
    assert!(out.contains("$T05thread:1;swbreak:;#"), "{out}");
    assert!(out.ends_with("$OK#9a"), "detached: {out}");
    // Detached: breakpoints out, the program going on.
    assert_eq!(server.debugee.code[4], 0x90);
    assert_eq!(server.debugee.code[8], 0x90);
    assert!(server.debugee.running && !server.debugee.killed);
}

#[test]
fn interrupts_resends_kills_and_hangups() {
    // ^C while running: stopped, SIGINT.
    let mut wire = Wire { input: VecDeque::from([b"$c#63".to_vec(), alloc::vec![], b"\x03".to_vec(), alloc::vec![], b"$k#6b".to_vec()]), output: Vec::new(), close: false };
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    server.debugee.forever = true;
    assert_eq!(server.serve(&mut wire), Outcome::Killed);
    assert!(String::from_utf8_lossy(&wire.output).contains("$T02thread:1;#"), "{}", String::from_utf8_lossy(&wire.output));
    // `k` answered as lldb-server answers it - LLDB's `process kill`
    // waits for W or X (k262-3).
    assert!(String::from_utf8_lossy(&wire.output).ends_with("$X09#c1"), "{}", String::from_utf8_lossy(&wire.output));
    assert!(server.debugee.killed);
    // A bad checksum is answered "-"; a "-" gets the last packet again.
    let mut wire = Wire { input: VecDeque::from([b"$?#00".to_vec(), b"$?#3f".to_vec(), b"-".to_vec()]), output: Vec::new(), close: true };
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(server.serve(&mut wire), Outcome::Closed);
    assert_eq!(String::from_utf8_lossy(&wire.output), "-+$T05thread:1;#d7$T05thread:1;#d7");
    // The connection gone: the program is killed.
    assert!(server.debugee.killed);
    // The program ends while running: W, and the session ends.
    let mut wire = Wire { input: VecDeque::from([b"$c#63".to_vec()]), output: Vec::new(), close: false };
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(server.serve(&mut wire), Outcome::Exited(42));
    assert!(String::from_utf8_lossy(&wire.output).ends_with("$W2a#ea"));
    // vKill.
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(server.handle(b"vKill;31"), Reply::End(Some(b"OK".to_vec()), Outcome::Killed));
}

/// A real connection on this host, for the next test.
struct Socket(std::net::TcpStream);

impl Link for Socket {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Closed> {
        use std::io::Read;
        match self.0.read(buffer) {
            Ok(0) => Err(Closed),
            Ok(count) => Ok(count),
            Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(0),
            Err(_) => Err(Closed),
        }
    }
    fn send(&mut self, bytes: &[u8]) -> Result<(), Closed> {
        use std::io::Write;
        self.0.write_all(bytes).map_err(|_| Closed)
    }
}

/// The host's own gdb against the server and a pretend program, over
/// TCP: target.xml, registers, memory, a breakpoint, continue, stepi,
/// kill - the protocol as gdb speaks it, not as these tests think it
/// does. Passed over where there is no gdb.
#[test]
fn the_hosts_gdb_against_a_pretend_program() {
    if std::process::Command::new("gdb").arg("--version").output().is_err() {
        std::eprintln!("no gdb on this host: passed over");
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let gdb = std::process::Command::new("gdb")
        .args(["-batch", "-nx", "-ex", "set pagination off", "-ex", "set confirm off"])
        .args(["-ex", &alloc::format!("target remote 127.0.0.1:{port}")])
        .args(["-ex", "show architecture", "-ex", "p/x $rip", "-ex", "p/x $rsp", "-ex", "x/4xb 0x400000"])
        .args(["-ex", "break *0x400010", "-ex", "continue", "-ex", "p/x $rip", "-ex", "x/1xb 0x400010"])
        .args(["-ex", "stepi", "-ex", "p/x $rip", "-ex", "set var $rax = 0x1234", "-ex", "p/x $rax", "-ex", "kill"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_millis(20))).unwrap();
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    let handle = std::thread::spawn(move || {
        let outcome = server.serve(&mut Socket(stream));
        (outcome, server.debugee.registers.general[0], server.debugee.code[0x10])
    });
    let output = gdb.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr);
    let (outcome, rax, byte) = handle.join().unwrap();
    for wanted in ["i386:x86-64", "$1 = 0x400000", "$2 = 0x7000", "0x400000:\t0x90\t0x90\t0x90\t0x90", "$3 = 0x400010", "0x400010:\t0x90", "$4 = 0x400011", "$5 = 0x1234"] {
        assert!(said.contains(wanted), "gdb did not say {wanted:?}:\n{said}");
    }
    assert_eq!(outcome, Outcome::Killed, "{said}");
    assert_eq!(rax, 0x1234, "gdb's register write reached the program");
    assert_eq!(byte, 0x90, "no breakpoint left in the code");
}

/// The host's own LLDB breaking into a pretend program that runs until
/// it is interrupted (k262-3, M4's "break into a running program"):
/// `continue`, `process interrupt` - ^C on the wire, answered T02, which
/// LLDB takes for the stop it asked for (SIGINT) - `continue` again,
/// interrupt again, `process kill` - answered X09, so that LLDB says the
/// program was killed and not "failed to send k packet". LLDB reads its
/// commands one at a time from a pipe, not a command file: a command
/// file runs synchronously (lldb's Driver.cpp), and its `continue` would
/// wait for a stop that only an interrupt brings. Passed over where
/// there is no lldb.
#[test]
fn the_hosts_lldb_breaks_into_a_running_program() {
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};
    if std::process::Command::new("lldb").arg("--version").output().is_err() {
        std::eprintln!("no lldb on this host: passed over");
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut lldb = std::process::Command::new("lldb")
        .args(["--no-lldbinit", "--no-use-colors"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // What lldb says, both streams, as it says it.
    let said = Arc::new(Mutex::new(String::new()));
    let readers: Vec<_> = [Box::new(lldb.stdout.take().unwrap()) as Box<dyn Read + Send>, Box::new(lldb.stderr.take().unwrap())]
        .into_iter()
        .map(|mut stream| {
            let said = Arc::clone(&said);
            std::thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(count @ 1..) = stream.read(&mut buffer) {
                    said.lock().unwrap().push_str(&String::from_utf8_lossy(&buffer[..count]));
                }
            })
        })
        .collect();
    let mut commands = lldb.stdin.take().unwrap();
    // Until lldb has said `wanted` `times` times (30 s at most), and a
    // moment more for lldb's own threads to take it in (a `process
    // interrupt` read before lldb holds the program for running is
    // refused, "Process is not running").
    let wait = |wanted: &str, times: usize| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while said.lock().unwrap().matches(wanted).count() < times && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    };
    // A command, and then what it makes happen, as a person at the
    // prompt waits for it.
    let mut say = |line: &str, wanted: &str, times: usize| {
        commands.write_all(line.as_bytes()).unwrap();
        commands.write_all(b"\n").unwrap();
        commands.flush().unwrap();
        wait(wanted, times);
    };
    say("settings set auto-confirm true", "", 0);
    say(&alloc::format!("gdb-remote 127.0.0.1:{port}"), "", 0);
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_millis(20))).unwrap();
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    server.debugee.forever = true;
    let handle = std::thread::spawn(move || {
        let outcome = server.serve(&mut Socket(stream));
        (outcome, server.debugee.resumed, server.debugee.killed)
    });
    wait(" stopped", 1);
    say("continue", " resuming", 1);
    say("process interrupt", "signal SIGINT", 1);
    say("continue", " resuming", 2);
    say("process interrupt", "signal SIGINT", 2);
    say("process kill", "exited with status", 1);
    say("quit", "", 0);
    drop(say);
    drop(commands);
    let _ = lldb.wait();
    for reader in readers {
        reader.join().unwrap();
    }
    let said = said.lock().unwrap().clone();
    let (outcome, resumed, killed) = handle.join().unwrap();
    assert_eq!(said.matches(" resuming").count(), 2, "two continues:\n{said}");
    assert!(said.matches("stop reason = signal SIGINT").count() >= 2, "each interrupt a stop, SIGINT:\n{said}");
    assert!(said.contains("exited with status = 9 (0x00000009) killed"), "process kill:\n{said}");
    assert!(!said.contains("failed to send k packet"), "{said}");
    // Two continues at least: LLDB also interrupts a running program to
    // ask something while it runs (its event thread reading memory for
    // the stop it is still showing) and goes on with `c` - each such
    // ^C answered T02 as well.
    assert!(outcome == Outcome::Killed && resumed >= 2 && killed, "{outcome:?}, {resumed} resumes, killed {killed}:\n{said}");
}

#[test]
fn registers_by_number_and_by_x86_encoding() {
    let mut registers = Registers::default();
    for (n, value) in registers.general.iter_mut().enumerate() {
        *value = n as u64;
    }
    registers.sp = 0x99;
    // An instruction's numbering: rax rcx rdx rbx rsp rbp rsi rdi r8-r15,
    // against the Context's rax rbx rcx rdx rsi rdi rbp r8-r15.
    let expected = [0, 2, 3, 1, 0x99, 6, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14];
    for (n, &value) in expected.iter().enumerate() {
        assert_eq!(registers.x86(n as u8), value, "register {n}");
    }
    assert_eq!(registers.x86(16), 0);
    // AArch64: P and G, cpsr's 32 bits.
    let mut server = Server::new(Pretend::new(Arch::Aarch64));
    assert_eq!(answer(&mut server, "P1f=0080000000000000"), "OK", "sp");
    assert_eq!(server.debugee.registers.sp, 0x8000);
    assert_eq!(answer(&mut server, "P21=c5030000"), "OK", "cpsr");
    assert_eq!(server.debugee.registers.flags, 0x3c5);
    assert_eq!(answer(&mut server, "P42=00000000"), "E01", "fpsr: not settable");
    assert_eq!(answer(&mut server, "p43"), "xxxxxxxx", "fpcr: unavailable");
    assert_eq!(answer(&mut server, "p44"), "E01");
    let g = answer(&mut server, "g");
    assert_eq!(answer(&mut server, &alloc::format!("G{g}")), "OK", "the same back");
    assert_eq!(answer(&mut server, "qHostInfo"), "triple:616172636836342d756e6b6e6f776e2d7461616a;ptrsize:8;endian:little;");
    // x86: eflags keeps its high half; a segment written is kept as it is.
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    server.debugee.registers.flags = 0xffff_0000_0000_0246;
    assert_eq!(answer(&mut server, "P11=02020000"), "OK");
    assert_eq!(server.debugee.registers.flags, 0xffff_0000_0000_0202);
    assert_eq!(answer(&mut server, "P12=33000000"), "OK", "cs: accepted, kept");
    assert_eq!(answer(&mut server, "p12"), "00000000");
    assert_eq!(answer(&mut server, "qSymbol::"), "OK");
}

#[test]
fn steps_and_breakpoints_that_cannot_be_done() {
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    // The last byte of the code: fewer than 15 bytes can be read there,
    // the nop is decoded from what can; the next pc is past the code, so
    // no breakpoint can go there.
    server.debugee.registers.pc = CODE + 0xff;
    assert_eq!(answer(&mut server, "s"), "E01");
    assert_eq!(server.debugee.resumed, 0);
    assert!(server.breakpoints.is_empty());
    // je .+0x7f at 0x90: the next instruction can have its breakpoint, the
    // branch's target (0x111) cannot - and the first is taken back.
    server.debugee.registers.pc = CODE + 0x90;
    server.debugee.code[0x90..0x92].copy_from_slice(&[0x74, 0x7f]);
    assert_eq!(answer(&mut server, "s"), "E01");
    assert_eq!(server.debugee.code[0x92], 0x90, "the first breakpoint taken back");
    assert!(server.breakpoints.is_empty());
    // A breakpoint where there is no memory.
    assert_eq!(answer(&mut server, "Z0,500000,1"), "E01");
    // AArch64: no code at pc to read.
    let mut server = Server::new(Pretend::new(Arch::Aarch64));
    server.debugee.registers.pc = 0x500000;
    assert_eq!(answer(&mut server, "s"), "E01");
    // c from an address that cannot be set: registers refused while
    // running is the pretend's way to say no.
    server.debugee.running = true;
    assert_eq!(answer(&mut server, "c400000"), "E01");
    assert_eq!(answer(&mut server, "g"), "E01");
    assert_eq!(answer(&mut server, "p0"), "E01");
    assert_eq!(answer(&mut server, "P0=0000000000000000"), "E01");
    assert_eq!(answer(&mut server, "G00"), "E01");
}

#[test]
fn quiet_after_no_ack_mode_and_deaf_while_running() {
    // After QStartNoAckMode a bad packet gets no "-"; a packet while the
    // program runs is not answered.
    let mut wire = Wire {
        input: VecDeque::from([b"$QStartNoAckMode#b0".to_vec(), b"$?#00".to_vec(), b"$c#63".to_vec(), b"$g#67".to_vec(), b"\x03".to_vec()]),
        output: Vec::new(),
        close: true,
    };
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    server.debugee.forever = true;
    assert_eq!(server.serve(&mut wire), Outcome::Closed);
    assert_eq!(String::from_utf8_lossy(&wire.output), "+$OK#9a$T02thread:1;#d4");
    assert!(server.debugee.killed, "the connection gone: killed");
}

#[test]
fn threads_by_their_lasting_ids() {
    let mut pretend = Pretend::new(Arch::X86_64);
    pretend.threads = alloc::vec![5, 9];
    let mut server = Server::new(pretend);
    // gdb's ids are the debugee's plus one (gdb's 0 means "any").
    assert_eq!(answer(&mut server, "?"), "T05thread:6;");
    assert_eq!(answer(&mut server, "qC"), "QC6");
    assert_eq!(answer(&mut server, "qfThreadInfo"), "m6,a");
    assert_eq!(answer(&mut server, "qsThreadInfo"), "l");
    assert_eq!(answer(&mut server, "Hga"), "OK");
    assert_eq!(server.debugee.selected, Some(9));
    assert_eq!(answer(&mut server, "qC"), "QCa");
    assert_eq!(answer(&mut server, "Hg7"), "E01", "no thread 6");
    assert_eq!(answer(&mut server, "Hg0"), "OK", "any");
    assert_eq!(answer(&mut server, "Hc-1"), "OK", "all");
    assert_eq!(answer(&mut server, "Hgzz"), "E01");
    assert_eq!(answer(&mut server, "H"), "E01");
    assert_eq!(answer(&mut server, "T6"), "OK");
    assert_eq!(answer(&mut server, "T7"), "E01");
    assert_eq!(answer(&mut server, "T0"), "E01");
    // A stop names its thread: an entry stop, a breakpoint's.
    assert_eq!(String::from_utf8(server.stopped(Stopped::At { thread: Some(5), why: Why::Entry })).unwrap(), "T05thread:6;");
    assert_eq!(answer(&mut server, "?"), "T05thread:6;");
    // Without lasting ids: one thread, 1.
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(answer(&mut server, "qfThreadInfo"), "m1");
    assert_eq!(answer(&mut server, "Hg1"), "OK");
    assert_eq!(answer(&mut server, "T1"), "OK");
}

#[test]
fn the_cpus_single_step_and_the_fallback() {
    let mut pretend = Pretend::new(Arch::X86_64);
    pretend.can_step = true;
    pretend.threads = alloc::vec![3, 4];
    let mut server = Server::new(pretend);
    // vCont;s:5 - thread 4 - by the CPU: no breakpoint written.
    assert_eq!(server.handle(b"vCont;s:5;c"), Reply::Resumed);
    assert_eq!(server.debugee.selected, Some(4));
    assert!(server.debugee.code.iter().all(|&b| b == 0x90), "nothing written into the code");
    assert_eq!(run_to_stop(&mut server), "T05thread:5;");
    assert_eq!(server.debugee.registers.pc, CODE + 1);
    assert_eq!(answer(&mut server, "vCont;s:63"), "E01", "no thread 0x62");
    // A CPU without one: the first step finds out, and steps in software
    // from then on, even if it is asked again.
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(server.handle(b"s"), Reply::Resumed);
    assert_eq!(server.debugee.code[1], 0xcc, "a step's breakpoint");
    assert_eq!(run_to_stop(&mut server), "T05thread:1;");
    server.debugee.can_step = true;
    assert_eq!(server.handle(b"s"), Reply::Resumed);
    assert!(!server.debugee.stepping, "still in software");
    assert_eq!(run_to_stop(&mut server), "T05thread:1;");
    assert_eq!(server.debugee.registers.pc, CODE + 2);
}

#[test]
fn hardware_breakpoints_and_watchpoints() {
    let mut pretend = Pretend::new(Arch::X86_64);
    pretend.hardware = Some([(0, Hardware::Execute, 0); 4]);
    pretend.store = Some((CODE + 0x20, STACK + 0x10));
    let mut server = Server::new(pretend);
    assert!(answer(&mut server, "qSupported").contains("hwbreak+"));
    // hbreak: a slot, no byte written; the stop says hwbreak.
    assert_eq!(answer(&mut server, "Z1,400010,1"), "OK");
    assert_eq!(server.debugee.hardware.unwrap()[0], (CODE + 0x10, Hardware::Execute, 0));
    assert!(server.debugee.code.iter().all(|&b| b == 0x90));
    assert_eq!(server.handle(b"c"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "T05thread:1;hwbreak:;");
    assert_eq!(server.debugee.registers.pc, CODE + 0x10);
    assert_eq!(answer(&mut server, "z1,400010,1"), "OK");
    assert_eq!(answer(&mut server, "z1,400010,1"), "E01", "not there");
    // watch: the store at 0x400020 to the stack is caught.
    assert_eq!(answer(&mut server, "Z2,7010,4"), "OK");
    assert_eq!(server.debugee.hardware.unwrap()[0], (STACK + 0x10, Hardware::Write, 4));
    assert_eq!(server.handle(b"c"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "T05thread:1;watch:7010;");
    assert_eq!(answer(&mut server, "z2,7010,4"), "OK");
    // awatch, the same way.
    assert_eq!(answer(&mut server, "Z4,7010,4"), "OK");
    server.debugee.registers.pc = CODE;
    assert_eq!(server.handle(b"c"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "T05thread:1;awatch:7010;");
    // Read watches: none here (gdb makes them of access watches).
    assert_eq!(answer(&mut server, "Z3,7010,4"), "");
    // Four slots, and the same one again is no new slot; a fifth: no.
    for address in ["400030", "400034", "400038"] {
        assert_eq!(answer(&mut server, &alloc::format!("Z1,{address},1")), "OK");
    }
    assert_eq!(answer(&mut server, "Z1,400030,1"), "OK", "already there");
    assert_eq!(answer(&mut server, "Z1,40003c,1"), "E01", "no slot left");
    // Detached: every slot cleared.
    assert_eq!(server.handle(b"D"), Reply::End(Some(b"OK".to_vec()), Outcome::Detached));
    assert!(server.debugee.hardware.unwrap().iter().all(|&(address, _, _)| address == 0));
    // No slots at all: not supported.
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(answer(&mut server, "Z1,400010,1"), "");
    assert_eq!(answer(&mut server, "Z2,7010,4"), "");
}

#[test]
fn qoffsets_says_where_the_program_was_put() {
    // A position-independent program, put at a bias of its own (K25).
    let mut pretend = Pretend::new(Arch::X86_64);
    pretend.bias = Some(0x7f3a_1c40_0000);
    let mut server = Server::new(pretend);
    assert_eq!(answer(&mut server, "qOffsets"), "Text=7f3a1c400000;Data=7f3a1c400000;Bss=7f3a1c400000");
    // A program run where it was linked: said as 0, not left out.
    let mut pretend = Pretend::new(Arch::Aarch64);
    pretend.bias = Some(0);
    let mut server = Server::new(pretend);
    assert_eq!(answer(&mut server, "qOffsets"), "Text=0;Data=0;Bss=0");
}

#[test]
fn what_a_program_without_the_new_calls_gets() {
    let mut server = Server::new(Bare(Pretend::new(Arch::X86_64)));
    let mut answer = |packet: &str| match server.handle(packet.as_bytes()) {
        Reply::Packet(reply) => String::from_utf8(reply).unwrap(),
        Reply::Resumed => String::from("resumed"),
        other => panic!("{other:?}"),
    };
    assert_eq!(answer("qfThreadInfo"), "m1");
    assert_eq!(answer("Hg2"), "OK", "no ids: any thread is the one");
    assert_eq!(answer("Z1,400010,1"), "", "no slots");
    assert_eq!(answer("qOffsets"), "", "no load bias: qOffsets not supported");
    assert_eq!(answer("s"), "resumed", "stepped in software");
    assert_eq!(server.debugee.0.code[1], 0xcc);
    assert!(!Bare(Pretend::new(Arch::X86_64)).set_hardware(0, 1, Hardware::Write, 4));
}

#[test]
fn steps_slots_and_threads_that_fail() {
    // The CPU's step fails: an error, nothing changed.
    let mut pretend = Pretend::new(Arch::X86_64);
    pretend.step_fails = true;
    let mut server = Server::new(pretend);
    assert_eq!(answer(&mut server, "s"), "E01");
    assert_eq!(server.debugee.resumed, 0);
    // A slot the CPU will not take; a stop on a slot that is not ours.
    let mut pretend = Pretend::new(Arch::X86_64);
    pretend.hardware = Some([(0, Hardware::Execute, 0); 4]);
    pretend.hardware_refuses = true;
    let mut server = Server::new(pretend);
    assert_eq!(answer(&mut server, "Z2,7010,4"), "E01");
    assert!(server.hardware.is_empty());
    assert_eq!(String::from_utf8(server.stopped(Stopped::At { thread: None, why: Why::Hardware { slot: 3, address: 9 } })).unwrap(), "T05thread:1;");
    // A step whose next instruction already has gdb's breakpoint: shared,
    // and gdb's is still there after the step.
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(answer(&mut server, "Z0,400001,1"), "OK");
    assert_eq!(server.handle(b"s"), Reply::Resumed);
    assert_eq!(run_to_stop(&mut server), "T05thread:1;");
    assert_eq!(server.debugee.code[1], 0xcc, "gdb's breakpoint stays");
    assert_eq!(answer(&mut server, "Z0,400001,1"), "OK", "set again: the same one");
    // Thread ids that are not.
    let mut pretend = Pretend::new(Arch::X86_64);
    pretend.threads = alloc::vec![1];
    let mut server = Server::new(pretend);
    assert_eq!(answer(&mut server, "vCont;s:zz"), "E01");
    assert_eq!(answer(&mut server, "Tzz"), "E01");
    assert_eq!(server.handle(b"vCont;s:-1"), Reply::Resumed, "any thread: the current one");
}

#[test]
fn a_connection_that_takes_nothing_ends_the_session() {
    // The ack cannot be sent; the reply cannot; the stop reply cannot.
    for (input, sends) in [(alloc::vec![b"$?#3f".to_vec()], 0), (alloc::vec![b"$?#3f".to_vec()], 1), (alloc::vec![b"$c#63".to_vec()], 1)] {
        let mut server = Server::new(Pretend::new(Arch::X86_64));
        server.debugee.exit = 0;
        server.debugee.code[0x80] = 0xcc;
        assert_eq!(server.serve(&mut Deaf { input: input.into(), sends }), Outcome::Closed);
        assert!(server.debugee.killed);
    }
    // A bad packet's "-" cannot be sent.
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(server.serve(&mut Deaf { input: alloc::vec![b"$?#00".to_vec()].into(), sends: 0 }), Outcome::Closed);
}

/// What lldb asks beyond gdb (lldb-1): the registers by qRegisterInfo,
/// in `g`'s order with their DWARF and generic numbers, E45 after the
/// last; and qMemoryRegionInfo - exact if the debugee knows, unmapped
/// for a page that cannot be read, E01 (unknown) for one that can.
#[test]
fn what_lldb_asks_beyond_gdb() {
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(
        answer(&mut server, "qRegisterInfo0"),
        "name:rax;bitsize:64;offset:0;encoding:uint;format:hex;set:General Purpose Registers;gcc:0;ehframe:0;dwarf:0;"
    );
    assert_eq!(
        answer(&mut server, "qRegisterInfo5"),
        "name:rdi;bitsize:64;offset:40;encoding:uint;format:hex;set:General Purpose Registers;gcc:5;ehframe:5;dwarf:5;generic:arg1;"
    );
    assert!(answer(&mut server, "qRegisterInfo7").contains("name:rsp;bitsize:64;offset:56;") && answer(&mut server, "qRegisterInfo7").ends_with("dwarf:7;generic:sp;"));
    assert!(answer(&mut server, "qRegisterInfo10").starts_with("name:rip;bitsize:64;offset:128;"));
    assert!(answer(&mut server, "qRegisterInfo10").ends_with("dwarf:16;generic:pc;"));
    assert!(answer(&mut server, "qRegisterInfo11").starts_with("name:eflags;bitsize:32;offset:136;"));
    let gs = answer(&mut server, "qRegisterInfo17");
    assert!(gs.starts_with("name:gs;bitsize:32;offset:160;"), "the last, 24 registers in all: {gs}");
    assert_eq!(answer(&mut server, "qRegisterInfo18"), "E45", "past the last");
    assert_eq!(answer(&mut server, "qRegisterInfoz"), "E45");
    // Every register's size and offset add up to what `g` sends.
    let g = answer(&mut server, "g").len() / 2;
    let last = answer(&mut server, "qRegisterInfo17");
    assert_eq!(g, 164, "{last}");

    let mut server = Server::new(Pretend::new(Arch::Aarch64));
    assert!(answer(&mut server, "qRegisterInfo0").ends_with("dwarf:0;generic:arg1;"));
    assert!(answer(&mut server, "qRegisterInfo8").ends_with("dwarf:8;"), "x8: no role");
    assert!(answer(&mut server, "qRegisterInfo1d").starts_with("name:x29;") && answer(&mut server, "qRegisterInfo1d").ends_with("generic:fp;"));
    assert!(answer(&mut server, "qRegisterInfo1e").ends_with("dwarf:30;generic:ra;"));
    assert!(answer(&mut server, "qRegisterInfo1f").starts_with("name:sp;bitsize:64;offset:248;"));
    assert!(answer(&mut server, "qRegisterInfo20").starts_with("name:pc;bitsize:64;offset:256;"));
    assert_eq!(
        answer(&mut server, "qRegisterInfo21"),
        "name:cpsr;bitsize:32;offset:264;encoding:uint;format:hex;set:General Purpose Registers;generic:flags;",
        "cpsr has no DWARF number"
    );
    assert_eq!(answer(&mut server, "qRegisterInfo22"), "E45");
    assert_eq!(answer(&mut server, "g").len() / 2, 268);

    // Regions: the null page cannot be read - unmapped; the code can -
    // unknown; an exact answer when the debugee has one.
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    assert_eq!(answer(&mut server, "qMemoryRegionInfo:c"), "start:0;size:1000;");
    assert_eq!(answer(&mut server, "qMemoryRegionInfo:123456789"), "start:123456000;size:1000;");
    assert_eq!(answer(&mut server, &alloc::format!("qMemoryRegionInfo:{:x}", CODE + 5)), "E01");
    assert_eq!(answer(&mut server, "qMemoryRegionInfo:zz"), "E01");
    server.debugee.known = Some(Region { start: CODE, size: 0x1000, read: true, write: false, execute: true });
    assert_eq!(answer(&mut server, &alloc::format!("qMemoryRegionInfo:{:x}", CODE + 5)), "start:400000;size:1000;permissions:rx;");
    server.debugee.known = Some(Region { start: 0, size: 0x10000, read: false, write: false, execute: false });
    assert_eq!(answer(&mut server, "qMemoryRegionInfo:c"), "start:0;size:10000;", "known and unmapped: no permissions");

    // K161: probed in the debugee's own pages - 16 KiB ones on an AArch64
    // kernel with bigger pages; a size that is no power of two is not
    // taken (4 KiB, as before).
    let mut server = Server::new(Pretend::new(Arch::Aarch64));
    server.debugee.page = Some(0x4000);
    assert_eq!(answer(&mut server, "qMemoryRegionInfo:123456789"), "start:123454000;size:4000;");
    assert_eq!(answer(&mut server, "qMemoryRegionInfo:3fff"), "start:0;size:4000;");
    server.debugee.page = Some(0x3000);
    assert_eq!(answer(&mut server, "qMemoryRegionInfo:123456789"), "start:123456000;size:1000;");
}

#[test]
fn memory_for_the_debugger() {
    let mut server = Server::new(Pretend::new(Arch::X86_64));
    // lldb's first: whether it may JIT at all (Process::CanJIT).
    assert_eq!(answer(&mut server, "_M8,rwx"), "1000000000");
    assert_eq!(answer(&mut server, "_m1000000000"), "OK");
    assert_eq!(answer(&mut server, "_m1000000000"), "E01", "given back once");
    let code = answer(&mut server, "_M2000,rx");
    let data = answer(&mut server, "_M10,rw");
    assert_eq!((code.as_str(), data.as_str()), ("1000000000", "1000003000"), "each its own pages");
    let read = Access { read: true, ..Access::default() };
    let all = Access { read: true, write: true, execute: true };
    assert_eq!(
        server.debugee.allocations,
        [(8, all), (0x2000, Access { execute: true, ..read }), (0x10, Access { write: true, ..read })],
        "asked with the size and access lldb gave"
    );
    // Written and read back as any memory: lldb puts its code there.
    assert_eq!(answer(&mut server, "M1000003008,4:c3909090"), "OK");
    assert_eq!(answer(&mut server, "m1000003006,4"), "0000c390");
    assert_eq!(answer(&mut server, "_m1000003000"), "OK");
    assert_eq!(answer(&mut server, "m1000003008,4"), "E01", "gone with the memory");
    // Malformed: an error, nothing asked of the program.
    let asked = server.debugee.allocations.len();
    for bad in ["_M", "_M10", "_M,rw", "_M10,", "_M10,rr", "_M10,rq", "_M0,rw", "_M11111111111111111,rw", "_m", "_mxyz"] {
        assert_eq!(answer(&mut server, bad), "E01", "{bad}");
    }
    // Another of lldb's `_` packets: not supported, not an error.
    assert_eq!(answer(&mut server, "_Q"), "");
    assert_eq!(server.debugee.allocations.len(), asked);
    // Out of memory: an error, so lldb says it could not.
    server.debugee.heap_refuses = true;
    assert_eq!(answer(&mut server, "_M1000,rw"), "E01");
    // A debugee that cannot: not supported - lldb then does without.
    let mut bare = Server::new(Bare(Pretend::new(Arch::Aarch64)));
    let mut ask = |packet: &str| match bare.handle(packet.as_bytes()) {
        Reply::Packet(reply) => String::from_utf8(reply).unwrap(),
        other => panic!("{other:?}"),
    };
    assert_eq!(ask("_M1000,rwx"), "");
    assert_eq!(ask("_m1000"), "E01");
    assert!(bare.debugee.0.allocations.is_empty());
}

/// The host's own lldb, at its prompt, against the server and `pretend`
/// over TCP: each command typed once lldb has said what the one before
/// it waits for (`wanted`, `times` times in all). What lldb said, and
/// the program afterwards. None if the host has no lldb.
fn host_lldb(pretend: Pretend, commands: &[(&str, &str, usize)]) -> Option<(String, Pretend)> {
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};
    if std::process::Command::new("lldb").arg("--version").output().is_err() {
        std::eprintln!("no lldb on this host: passed over");
        return None;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut lldb = std::process::Command::new("lldb")
        .args(["--no-lldbinit", "--no-use-colors"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let said = Arc::new(Mutex::new(String::new()));
    let readers: Vec<_> = [Box::new(lldb.stdout.take().unwrap()) as Box<dyn Read + Send>, Box::new(lldb.stderr.take().unwrap())]
        .into_iter()
        .map(|mut stream| {
            let said = Arc::clone(&said);
            std::thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(count @ 1..) = stream.read(&mut buffer) {
                    said.lock().unwrap().push_str(&String::from_utf8_lossy(&buffer[..count]));
                }
            })
        })
        .collect();
    let mut input = lldb.stdin.take().unwrap();
    let wait = |wanted: &str, times: usize| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while said.lock().unwrap().matches(wanted).count() < times && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    };
    let mut say = |line: &str, wanted: &str, times: usize| {
        input.write_all(line.as_bytes()).unwrap();
        input.write_all(b"\n").unwrap();
        input.flush().unwrap();
        wait(wanted, times);
    };
    say("settings set auto-confirm true", "", 0);
    say(&alloc::format!("gdb-remote 127.0.0.1:{port}"), "", 0);
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_millis(20))).unwrap();
    let mut server = Server::new(pretend);
    let handle = std::thread::spawn(move || {
        server.serve(&mut Socket(stream));
        server.debugee
    });
    wait(" stopped", 1);
    for (line, wanted, times) in commands {
        say(line, wanted, *times);
    }
    say("process kill", "exited with status", 1);
    say("quit", "", 0);
    drop(say);
    drop(input);
    let _ = lldb.wait();
    for reader in readers {
        reader.join().unwrap();
    }
    let said = said.lock().unwrap().clone();
    Some((said, handle.join().unwrap()))
}

/// lldb's expressions against a pretend program (k262-4): computed by
/// lldb's interpreter from the registers, nothing of the program's
/// memory needed. (lldb JITs only where its dynamic loader lets it, and
/// for a program of no known OS - the pretend one, and TheTaaJ's - the
/// host's lldb never does: TheTaaJ's own lldb is changed for that, and
/// lldb64-native-test runs its function calls.) `_M` and `_m` as lldb
/// reads them, sent by hand.
#[test]
fn the_hosts_lldb_evaluates_expressions() {
    let Some((said, pretend)) = host_lldb(
        Pretend::new(Arch::X86_64),
        &[
            ("expression 6 * 7", "= 42", 1),
            ("expression -- $rax + 1", "= 4097", 1),
            ("expression -- (long)$rsp * 2", "= 57344", 1),
            ("process plugin packet send _M1000,rx", "response: ", 1),
            ("process plugin packet send _m1000000000", "response: ", 2),
        ],
    ) else {
        return;
    };
    assert!(said.contains("(int) $0 = 42"), "6 * 7:\n{said}");
    assert!(said.contains("$1 = 4097"), "rax (0x1000) + 1:\n{said}");
    assert!(said.contains("(long) $2 = 57344"), "rsp (0x7000) * 2:\n{said}");
    assert!(said.contains("response: 1000000000"), "_M:\n{said}");
    assert!(said.contains("response: OK"), "_m:\n{said}");
    let rx = Access { read: true, write: false, execute: true };
    assert_eq!(pretend.allocations, [(0x1000, rx)], "{said}");
    assert!(pretend.heap.is_empty(), "given back");
}
