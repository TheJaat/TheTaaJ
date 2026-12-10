//! debugserver: a program on TheTaaJ, debugged by the host's own gdb or
//! lldb (K262's first step). It starts the program - and so holds its
//! handle with DEBUG, which only a program's starter gets - stops it,
//! and speaks gdb's remote serial protocol (`gdbremote`) on a TCP port,
//! TheTaaJ's debugging calls (K142, abi::debug) underneath.
//!
//!   debugserver [--from ADDRESS] PORT PROGRAM [ARGUMENTS]
//!
//! Then, on the host: `gdb PROGRAM-WITH-SYMBOLS`, `target remote
//! HOST:PORT`. One connection; the session ends when the program does,
//! or gdb kills it or detaches - or the connection goes, and the program
//! is killed with it.
//!
//! Who may connect: by default only this machine (127.0.0.1); with
//! `--from ADDRESS`, that address only. Whoever connects controls the
//! program entirely - its memory, its registers, where it goes - with the
//! rights the program was given. The network service listens on every
//! address the machine has; the peer is checked here, and any other is
//! refused before a byte is read.

#![no_std]
#![no_main]

extern crate alloc;

use abi::debug::{op, reason, Stop};
use abi::signal::Context;
use alloc::string::String;
use alloc::vec::Vec;
use gdbremote::server::{Arch, Closed, Debugee, Link, Outcome, Registers, Server, Stopped};
use taaj::net::{Ip, Ipv4, Net, TcpStream};
use taaj::{eprintln, println, Handle};

taaj::program!(main);

#[cfg(target_arch = "x86_64")]
const ARCH: Arch = Arch::X86_64;
#[cfg(target_arch = "aarch64")]
const ARCH: Arch = Arch::Aarch64;

/// How many ticks the program has to stop after it is started.
const START_PATIENCE: u64 = 300;
/// The most the debugging calls read or write at once.
const CHUNK: usize = 4096;

/// The program being debugged, through its process handle.
struct Program {
    process: Handle,
    pid: u64,
    path: String,
    /// The stopped thread whose registers are shown: the last WAIT's.
    thread: Option<u64>,
}

impl Program {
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

    /// The exit code, if the program has ended.
    fn ended(&mut self) -> Option<i64> {
        taaj::poll(&[self.process]).ok().flatten()?;
        taaj::wait_any(&[self.process]).ok().map(|(_, code)| code)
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
        self.thread = None;
        taaj::process_debug(self.process, op::CONTINUE, 0, 0, 0).is_ok()
    }

    fn interrupt(&mut self) -> bool {
        taaj::process_debug(self.process, op::STOP, 0, 0, 0).is_ok()
    }

    fn wait(&mut self) -> Option<Stopped> {
        if let Some(stop) = self.stopped(1) {
            let breakpoint = (stop.reason == reason::BREAKPOINT).then_some(stop.address);
            return Some(Stopped::At { breakpoint });
        }
        self.ended().map(Stopped::Exited)
    }

    fn kill(&mut self) {
        let _ = taaj::kill(self.process);
        let _ = taaj::wait_any(&[self.process]);
    }
}

/// The connection to gdb.
struct Wire {
    stream: TcpStream,
}

impl Link for Wire {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Closed> {
        match self.stream.read_until(buffer, taaj::ticks() + 1) {
            Ok(Some(0)) | Err(_) => Err(Closed),
            Ok(Some(count)) => Ok(count),
            Ok(None) => Ok(0),
        }
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), Closed> {
        self.stream.write(bytes).map_err(|_| Closed)
    }
}

fn address(text: &str) -> Option<Ipv4> {
    let mut bytes = [0u8; 4];
    let mut parts = text.split('.');
    for byte in &mut bytes {
        *byte = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(Ipv4(bytes))
}

/// Starts `name` through init, with this program's output and errors
/// as its own (the screen, if they are): its process handle, with DEBUG
/// (as `debug` does).
fn start(name: &str, arguments: &[String]) -> Result<Handle, String> {
    // This program's output and errors, and whether they are the screen
    // (without that, a program printed into nothing: start-stdout-1).
    let given = taaj::start::Given::inherited();
    if given.output.is_none() {
        return Err(String::from("no output to give it"));
    }
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    taaj::start::start(name, &words, given)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let usage = "usage: debugserver [--from ADDRESS] PORT PROGRAM [ARGUMENTS]";
    let (from, rest) = match arguments.split_first() {
        Some((flag, rest)) if flag == "--from" => match rest.split_first().map(|(a, rest)| (address(a), rest)) {
            Some((Some(from), rest)) => (from, rest),
            _ => {
                eprintln!("{usage}");
                return 2;
            }
        },
        Some((flag, _)) if flag == "--attach" => {
            eprintln!("debugserver: attaching is not possible: only a program's starter may debug it (K142)");
            return 2;
        }
        _ => (Ipv4([127, 0, 0, 1]), &arguments[..]),
    };
    let (Some(port), Some((name, program_arguments))) = (rest.first().and_then(|p| p.parse::<u16>().ok()).filter(|&p| p != 0), rest.get(1..).and_then(<[String]>::split_first)) else {
        eprintln!("{usage}");
        return 2;
    };
    let Some(net) = Net::find() else {
        eprintln!("debugserver: no network for this program");
        return 1;
    };
    let mut listener = match net.tcp_listen(port) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("debugserver: port {port}: {}", error.describe());
            return 1;
        }
    };
    let process = match start(name, program_arguments) {
        Ok(process) => process,
        Err(why) => {
            eprintln!("debugserver: {name}: {why}");
            return 1;
        }
    };
    let mut program = Program { process, pid: 0, path: name.clone(), thread: None };
    // Stopped at once: each thread at its next return to the program -
    // its start, or its first system call's return if it already ran.
    if taaj::process_debug(process, op::STOP, 0, 0, 0).is_err() {
        eprintln!("debugserver: {name} cannot be debugged");
        program.kill();
        return 1;
    }
    let Some(stop) = program.stopped(START_PATIENCE) else {
        match program.ended() {
            Some(code) => eprintln!("debugserver: {name} ended (code {code}) before it could be stopped"),
            None => eprintln!("debugserver: {name} did not stop"),
        }
        program.kill();
        return 1;
    };
    program.pid = stop.pid;
    println!("debugserver: {name} (pid {}) stopped at {:#x}; waiting for gdb on port {port}", stop.pid, stop.address);
    let stream = loop {
        match listener.accept_until(u64::MAX) {
            Ok(Some(stream)) => {
                if stream.peer().0 == Ip::V4(from) {
                    break stream;
                }
                let peer = match stream.peer().0 {
                    Ip::V4(peer) => alloc::format!("{peer}"),
                    other => alloc::format!("{other:?}"),
                };
                println!("debugserver: a connection from {peer} refused: only {from} may debug");
            }
            Ok(None) => {}
            Err(_) => {
                eprintln!("debugserver: the network service stopped");
                program.kill();
                return 1;
            }
        }
    };
    println!("debugserver: gdb connected");
    let mut server = Server::new(program);
    let outcome = server.serve(&mut Wire { stream });
    match outcome {
        Outcome::Exited(code) => println!("debugserver: {name} exited with code {code}"),
        Outcome::Killed => println!("debugserver: {name} killed by gdb"),
        Outcome::Detached => println!("debugserver: gdb detached; {name} goes on"),
        Outcome::Closed => println!("debugserver: the connection closed; {name} killed"),
    }
    0
}
