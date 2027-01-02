//! The target's side of gdb's remote serial protocol (K262's first
//! step): what lets the host's own gdb or lldb debug a program on
//! TheTaaJ, by source line, with `target remote`.
//!
//! | Module | What |
//! |---|---|
//! | `packet` | the bytes: `$data#cs` packets, acks, ^C, hex |
//! | `secret` | the one-time secret a TCP client gives first, compared in constant time (debug-auth-1) |
//! | `server` | the commands - registers, memory, breakpoints, continue, step, stop replies - over a `Debugee` and a `Link` |
//! | `x86` | x86-64 instructions: their lengths, and where one goes next |
//! | `arm` | AArch64's: where one goes next |
//!
//! Single-stepping is done here, in software: TheTaaJ's debugging calls
//! have no step, so the server decodes the instruction at pc, puts a
//! breakpoint on every place it can go next, and lets the program run
//! to one of them.
//!
//! No allocation but `alloc`'s; nothing here blocks: the `Link` and the
//! `Debugee` say when there is nothing yet. Every packet is read with its
//! bounds checked: a bad one is an error reply, never a panic.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod arm;
pub mod packet;
pub mod secret;
pub mod server;
pub mod x86;
