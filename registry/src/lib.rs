//! The service registry: who answers to which name, and who may ask.
//!
//! A program that wants the file service needs a channel to it. Until
//! now init handed every program its channels in a fixed order, and the
//! program knew "the fourth one is the files" - a number agreed between
//! two source files and checked by nobody. The registry replaces the
//! number with a name: a program is given one channel, to the registry,
//! and asks on it for "files".
//!
//! A registry of names could undo everything capabilities are for: if
//! any program could ask for any service by name, a name would be all
//! it took to reach the disk. So there is not one list of names. Each
//! client talks to the registry over its own channel, and each channel
//! has its own list - its *namespace* - of the names that exist for
//! that client. A name outside it is not refused; it is not there. The
//! channel is the capability, as everywhere else: what you can ask for
//! was decided by whoever gave you the channel.
//!
//! Two kinds of channel reach the registry:
//!
//!   - one *admin* channel, held by init: "this handle answers to this
//!     name" (REGISTER) and "here is a new client channel, and the
//!     names it may ask for" (NAMESPACE);
//!   - any number of client channels, one per namespace: "give me the
//!     service called this" (LOOKUP), "what can I ask for?" (LIST),
//!     "make me a namespace with these of my names in it" (NARROW).
//!
//! A client can also ask for a channel of its own making: a *narrower*
//! namespace (NARROW), to hand to a program it starts. Every name in
//! it must be one the client can find itself - so nothing is gained by
//! asking - but it may be fewer, and they may be called something
//! else: the shell gives `ls` a namespace with the one name "files",
//! which means what the shell knows as "files.look". `ls` asks for
//! "files", like every program that reads files, and gets the channel
//! that cannot change anything. What a program is allowed is decided by
//! what its names mean, not by which names it knows to ask for.
//!
//! One client may do more: `login`, whose namespace init made with
//! "registry.give" in it (`protocol::GIVE_NAME`), may GIVE a namespace
//! with handles in it (K108, users-2) - a user's session, whose
//! `files` and `files.look` are the file service's view of their home,
//! channels registered nowhere. The table holds each given handle under
//! a name of its own ("#N", which no request can name) while a
//! namespace means it, and hands it back when none does (`release`).
//! The right to give is never itself given: it is not a service, and
//! NARROW and GIVE refuse the name.
//!
//! A name may be *carried* (k261-cargo-1): `carried.build-code` in
//! cargo's namespace, which the shell gave it as its manifest's `carries
//! build-code` says. A LOOKUP never finds a carried name, so its holder
//! cannot use it; a NARROW hands it on as itself, or as the name it
//! carries (`build-code`) to a program the holder starts - libc's
//! posix_spawn does so only for the signed rustc - and under no other
//! name (`protocol::CARRIED_PREFIX`). Only init makes a carried name
//! (k261-cargo-2): the shell's namespace has `carried.build-code`,
//! meaning build-code; NARROW and GIVE never make one from a plain name,
//! nor `carried.carried.x`.
//!
//! **A carrier is trusted to hand it only to rustc.** NARROW lets the
//! holder of `carried.build-code` make a namespace with `build-code` in
//! it - that is how rustc's is made - and nothing stops the carrier from
//! making one for itself and looking build-code up there. The registry
//! cannot tell a namespace made for rustc from one made for the carrier,
//! so this is inherent: the guarantee is about everything the carrier
//! runs (build scripts, tests, a project's linker), whose namespaces
//! libc's posix_spawn makes without it - not about the carrier's own
//! code, which is why only a signed program's manifest may say `carries`.
//!
//! The registry holds a copy of every service's handle, and answers a
//! lookup with a fresh copy. It keeps nothing that cannot be given
//! again: if it crashes, init starts another and tells it everything
//! once more, and clients keep the channels they have. The narrower
//! namespaces, which init knows nothing of, it leaves in its hold
//! (K146) and makes again from there (`Table::describe`, `restore`).
//!
//! This crate is the part with no system calls in it - the messages
//! (`protocol`) and the table (`Table`) - so it is tested on the host.
//! The program around it is `user/src/bin/registry.rs`.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod protocol;
mod table;

pub use table::{Miss, Refused, Table, GIVEN_TOTAL_MAX, NAMESPACES_MAX, NAMES_MAX, SERVICES_MAX};
