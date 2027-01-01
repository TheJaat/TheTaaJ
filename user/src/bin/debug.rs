//! debug: a small debugger (K142). Starts a program - and so holds its
//! handle with the DEBUG right, which only whoever starts a program
//! gets - then takes commands, a line each:
//!
//!   stop              stop it (each thread at its next return to it)
//!   wait [TICKS]      wait for a thread to stop (default 300 ticks)
//!   cont              let it go on - past the breakpoint it stopped at
//!   step              the stopped thread on by one instruction (a
//!                     system call counts as one), then wait for its stop
//!   regs              the stopped thread's registers
//!   x ADDR [N]        N bytes of its memory at ADDR (default 16)
//!   w ADDR BYTE...    write bytes there (hex)
//!   break ADDR        a breakpoint at ADDR: it stops there, once
//!   break pc          one where the stopped thread goes on from
//!   threads           its threads' ids (a stop names one: the same
//!                     thread has the same id at every stop)
//!   detach            let go of it: it goes on, undebugged, and this
//!                     keeps only the right to end it
//!   kill              end it
//!   quit              end it, and this
//!
//!   usage: debug PROGRAM [ARGUMENTS]
//!
//! The shell gives it init's name, to start programs with. The program
//! is started in a process group of its own (round2-fixes-1): the
//! terminal's Ctrl+C ends debug, never the program it debugs.

#![no_std]
#![no_main]

extern crate alloc;

use abi::debug::{op, reason, Stop};
use abi::signal::Context;
use alloc::string::String;
use alloc::vec::Vec;
use taaj::{eprintln, print, println, Handle};

taaj::program!(main);

#[cfg(target_arch = "x86_64")]
const BREAKPOINT: &[u8] = &abi::debug::BREAKPOINT_X86_64;
#[cfg(target_arch = "aarch64")]
const BREAKPOINT: &[u8] = &abi::debug::BREAKPOINT_AARCH64;
#[cfg(any(target_arch = "riscv64", target_arch = "riscv32"))]
const BREAKPOINT: &[u8] = &abi::debug::BREAKPOINT_RISCV64;
// i686 (K175, k175-6a): `int3` is the same byte as on x86_64.
#[cfg(target_arch = "x86")]
const BREAKPOINT: &[u8] = &abi::debug::BREAKPOINT_X86_64;
// ARMv7-A (K175, k175-armv7-1): `bkpt #0` in A32 (0xE1200070), a
// prefetch abort with a debug event, which the kernel gives the debugger.
#[cfg(target_arch = "arm")]
const BREAKPOINT: &[u8] = &0xE120_0070u32.to_le_bytes();

#[cfg(target_arch = "x86_64")]
const REGISTERS: [&str; 16] = ["rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", ""];
#[cfg(target_arch = "aarch64")]
const REGISTERS: [&str; 31] = [
    "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13", "x14", "x15", "x16", "x17", "x18", "x19", "x20",
    "x21", "x22", "x23", "x24", "x25", "x26", "x27", "x28", "x29", "x30",
];
// RISC-V (K169): x1 to x31 by their ABI names; x2 is `sp`, shown with pc.
#[cfg(any(target_arch = "riscv64", target_arch = "riscv32"))]
const REGISTERS: [&str; 31] = [
    "ra", "", "gp", "tp", "t0", "t1", "t2", "s0", "s1", "a0", "a1", "a2", "a3", "a4", "a5", "a6", "a7", "s2", "s3", "s4", "s5", "s6", "s7",
    "s8", "s9", "s10", "s11", "t3", "t4", "t5", "t6",
];
// i686 (K175): the 32-bit registers in x86_64's first seven places
// (abi::signal::Context); r8 to r15's places are not shown.
#[cfg(target_arch = "x86")]
const REGISTERS: [&str; 7] = ["eax", "ebx", "ecx", "edx", "esi", "edi", "ebp"];
// ARMv7-A: r0 to r12, then sp (shown with pc) and lr, in the kernel's
// places (kernel64::armv7::user).
#[cfg(target_arch = "arm")]
const REGISTERS: [&str; 15] = ["r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "", "lr"];

/// How many hex digits a register is shown with: its width.
#[cfg(target_pointer_width = "64")]
const DIGITS: usize = 16;
#[cfg(target_pointer_width = "32")]
const DIGITS: usize = 8;

/// Starts `name` from the disk through init (taaj::start), with this
/// program's output and errors as its own (the screen, if they are);
/// its process handle - with DEBUG, as the starter's.
fn start(name: &str, arguments: &[String]) -> Result<Handle, String> {
    // This program's output and errors, and whether they are the screen
    // (without that, a program printed into nothing: start-stdout-1).
    let given = taaj::start::Given::inherited();
    if given.output.is_none() {
        return Err(String::from("no output to give it"));
    }
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    // A process group of its own (round2-fixes-1), as a Unix debugger
    // starts its inferior: the terminal's Ctrl+C signals this program's
    // job, and must not reach the debuggee - stopped here, or detached
    // and going on to its end. Made beside this program, as start's own
    // group would be; this program keeps no handle to it. On a kernel
    // without APART the debuggee is in the job, as it was before.
    let mut given = given;
    let group = taaj::sched_group_create(None).ok();
    if let Some(group) = group {
        let _ = taaj::job_terminal_apart(group);
        given.group = Some(group);
    }
    let started = taaj::start::start(name, &words, given);
    if let Some(group) = group {
        let _ = taaj::close(group);
    }
    started
}

fn number(word: &str) -> Option<u64> {
    let word = word.trim_start_matches("0x");
    u64::from_str_radix(word, 16).ok()
}

/// The last thread that stopped, and a breakpoint's original bytes.
struct Session {
    process: Handle,
    stopped: Option<(u64, Stop)>,
    breakpoints: Vec<(u64, Vec<u8>)>,
}

impl Session {
    fn wait(&mut self, ticks: u64) {
        let mut words = [0u64; Stop::WORDS];
        match taaj::process_debug(self.process, op::WAIT, ticks, words.as_mut_ptr() as u64, 0) {
            Ok(thread) => {
                let stop = Stop::from_words(words);
                let why = match stop.reason & 0xff {
                    reason::BREAKPOINT => "at a breakpoint",
                    reason::ENTRY => "at its entry",
                    reason::STEP => "after a step",
                    // Waiting inside a system call (K262): stopped there,
                    // its call going on.
                    _ if stop.reason & reason::IN_CALL != 0 => "as asked, in a system call",
                    _ => "as asked",
                };
                println!("debug: thread {thread} of pid {} stopped {why}, at {:#x}", stop.pid, stop.address);
                self.stopped = Some((thread, stop));
            }
            Err(abi::Error::TimedOut) => println!("debug: no thread stopped"),
            Err(e) => println!("debug: {e:?}"),
        }
    }

    fn registers(&self) -> Option<(u64, Context)> {
        let (thread, _) = self.stopped?;
        let mut bytes = [0u8; abi::signal::CONTEXT_SIZE];
        taaj::process_debug(self.process, op::GET_REGISTERS, thread, bytes.as_mut_ptr() as u64, 0).ok()?;
        Context::from_bytes(&bytes).map(|c| (thread, c))
    }

    fn cont(&mut self) {
        // Stopped at one of ours: its bytes back, and the pc on it -
        // the breakpoint is gone (set it again to stop there again).
        if let Some((thread, stop)) = self.stopped.filter(|(_, s)| s.reason == reason::BREAKPOINT) {
            if let Some(at) = self.breakpoints.iter().position(|(a, _)| *a == stop.address) {
                let (address, original) = self.breakpoints.remove(at);
                let _ = taaj::process_debug(self.process, op::WRITE, address, original.as_ptr() as u64, original.len() as u64);
                if let Some((_, mut context)) = self.registers() {
                    context.pc = address;
                    let bytes = context.to_bytes();
                    let _ = taaj::process_debug(self.process, op::SET_REGISTERS, thread, bytes.as_ptr() as u64, 0);
                }
            }
        }
        self.stopped = None;
        match taaj::process_debug(self.process, op::CONTINUE, 0, 0, 0) {
            Ok(_) => println!("debug: going on"),
            Err(e) => println!("debug: {e:?}"),
        }
    }

    fn command(&mut self, line: &str) -> bool {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["stop"] => {
                match taaj::process_debug(self.process, op::STOP, 0, 0, 0) {
                    Ok(_) => self.wait(300),
                    Err(e) => println!("debug: {e:?}"),
                }
            }
            ["wait"] => self.wait(300),
            ["wait", ticks] => self.wait(ticks.parse().unwrap_or(300)),
            ["cont"] => self.cont(),
            ["step"] => match self.stopped {
                Some((thread, _)) => match taaj::process_debug(self.process, op::STEP, thread, 0, 0) {
                    Ok(_) => {
                        self.stopped = None;
                        self.wait(1000);
                    }
                    Err(e) => println!("debug: {e:?}"),
                },
                None => println!("debug: no thread is stopped (stop, or wait)"),
            },
            ["regs"] => match self.registers() {
                Some((thread, c)) => {
                    println!("debug: thread {thread}: pc {:#x}  sp {:#x}  flags {:#x}", c.pc, c.sp, c.flags);
                    for (n, name) in REGISTERS.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
                        print!("{name:>4} {:#0width$x}{}", c.registers[n], if n % 4 == 3 { "\n" } else { "  " }, width = DIGITS + 2);
                    }
                    println!();
                }
                None => println!("debug: no thread is stopped (stop, or wait)"),
            },
            ["x", address] | ["x", address, _] => {
                // "pc": where the stopped thread is - a program's code is
                // at a different place each run (K25's ASLR).
                let address = if *address == "pc" { self.registers().map(|(_, c)| c.pc) } else { number(address) };
                let (Some(address), count) = (address, words.get(2).and_then(|n| n.parse().ok()).unwrap_or(16usize)) else {
                    println!("debug: x ADDRESS|pc [COUNT]");
                    return true;
                };
                let mut bytes = alloc::vec![0u8; count.min(256)];
                match taaj::process_debug(self.process, op::READ, address, bytes.as_mut_ptr() as u64, bytes.len() as u64) {
                    Ok(_) => {
                        for (n, row) in bytes.chunks(16).enumerate() {
                            print!("{:#x}:", address + n as u64 * 16);
                            for byte in row {
                                print!(" {byte:02x}");
                            }
                            println!();
                        }
                    }
                    Err(e) => println!("debug: cannot read {address:#x}: {e:?}"),
                }
            }
            ["w", address, bytes @ ..] if !bytes.is_empty() => {
                let values: Option<Vec<u8>> = bytes.iter().map(|b| u8::from_str_radix(b.trim_start_matches("0x"), 16).ok()).collect();
                match (number(address), values) {
                    (Some(address), Some(values)) => {
                        match taaj::process_debug(self.process, op::WRITE, address, values.as_ptr() as u64, values.len() as u64) {
                            Ok(n) => println!("debug: {n} bytes written at {address:#x}"),
                            Err(e) => println!("debug: cannot write {address:#x}: {e:?}"),
                        }
                    }
                    _ => println!("debug: w ADDRESS BYTE..."),
                }
            }
            ["break", address] => match if *address == "pc" { self.registers().map(|(_, c)| c.pc) } else { number(address) } {
                Some(address) => {
                    let mut original = alloc::vec![0u8; BREAKPOINT.len()];
                    let read = taaj::process_debug(self.process, op::READ, address, original.as_mut_ptr() as u64, original.len() as u64);
                    let wrote = read.and_then(|_| taaj::process_debug(self.process, op::WRITE, address, BREAKPOINT.as_ptr() as u64, BREAKPOINT.len() as u64));
                    match wrote {
                        Ok(_) => {
                            self.breakpoints.push((address, original));
                            println!("debug: a breakpoint at {address:#x}");
                        }
                        Err(e) => println!("debug: cannot set a breakpoint at {address:#x}: {e:?}"),
                    }
                }
                None => println!("debug: break ADDRESS"),
            },
            ["threads"] => {
                let mut ids = [0u64; abi::THREADS_MAX];
                match taaj::process_debug(self.process, op::THREADS, 0, ids.as_mut_ptr() as u64, ids.len() as u64) {
                    Ok(count) => {
                        print!("debug: {count} threads:");
                        for id in &ids[..(count as usize).min(ids.len())] {
                            print!(" {id}");
                        }
                        println!();
                    }
                    Err(e) => println!("debug: {e:?}"),
                }
            }
            ["detach"] => {
                // A handle that can end it, and nothing more; then the one
                // with DEBUG closed - the kernel detaches it (its debug.rs).
                match taaj::duplicate(self.process, abi::rights::KILL) {
                    Ok(kill_only) => {
                        let _ = taaj::close(self.process);
                        self.process = kill_only;
                        self.stopped = None;
                        self.breakpoints.clear();
                        println!("debug: detached, it goes on undebugged");
                    }
                    Err(e) => println!("debug: {e:?}"),
                }
            }
            ["kill"] | ["quit"] => {
                let _ = taaj::kill(self.process);
                println!("debug: ended it");
                return words[0] == "kill";
            }
            [] => {}
            _ => println!("debug: stop, wait [TICKS], cont, step, regs, x ADDR [N], w ADDR BYTE..., break ADDR, threads, detach, kill, quit"),
        }
        true
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some((name, rest)) = arguments.split_first() else {
        eprintln!("usage: debug PROGRAM [ARGUMENTS]");
        return 2;
    };
    let process = match start(name, rest) {
        Ok(process) => process,
        Err(why) => {
            eprintln!("debug: {name}: {why}");
            return 1;
        }
    };
    println!("debug: started {name}; commands: stop, wait, cont, step, regs, x, w, break, threads, detach, kill, quit");
    let mut session = Session { process, stopped: None, breakpoints: Vec::new() };
    let mut input = taaj::input();
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if input.read(&mut byte) == 0 {
            let _ = taaj::kill(process);
            return 0;
        }
        if byte[0] != b'\n' {
            line.push(byte[0]);
            continue;
        }
        let text = String::from_utf8_lossy(&line).into_owned();
        line.clear();
        if !session.command(text.trim()) {
            return 0;
        }
    }
}
