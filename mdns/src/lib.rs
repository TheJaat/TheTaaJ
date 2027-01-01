//! Multicast DNS (RFC 6762) and DNS-SD (RFC 6763) for TheTaaJ's `mdnsd`
//! (mdns-1, docs/design/mdns.md): what is heard on the link, read
//! strictly (`wire`); what was heard, kept within bounds (`cache`); and
//! the querier and responder (`engine`) - every rule of the RFCs that
//! decides what to send and when, as bytes and milliseconds. Nothing here
//! knows of sockets, channels or clocks, so all of it is host-tested, and
//! the reader is fuzzed (fuzz/src/bin/mdns.rs).

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod cache;
pub mod client;
pub mod engine;
pub mod name;
pub mod wire;

#[cfg(test)]
mod tests;
