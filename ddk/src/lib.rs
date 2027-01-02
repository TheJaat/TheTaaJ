//! `taaj_ddk` - TheTaaJ's driver development kit, **0.1: unstable**
//! (ddk-1, docs/design/ddk.md; the guide is docs/ddk.md).
//!
//! A packaged driver is an ordinary program: `drivers`, the packaged
//! drivers' manager, starts it with no names and one channel, its
//! standard input, on which the first message is its START (abi::ddk):
//! its device, the device's DMA memory and its clients' requests. This
//! crate is what a driver does with them:
//!
//! - [`Device::take`]: the START read; the device's description, its
//!   configuration space (read), [`Device::claim`] for a BAR and an
//!   interrupt;
//! - [`Registers`]: a BAR's registers, every access bounds-checked and
//!   little-endian;
//! - [`Interrupt`]: waited for with a deadline;
//! - [`Dma`]: the DMA memory, its device addresses, read and written in
//!   bounds;
//! - [`virtio`]: a modern virtio PCI device set up, its queues (whose
//!   checks of what the device gives back are `virtio::Queue`'s);
//! - [`le`]: byte order;
//! - [`Requests`]: the clients' requests, each answered once
//!   ([`Request::reply`]), and the manager's pings answered between them.
//!
//! **The rule the harness relies on**: a driver reaches its device only
//! through `Registers`, `Interrupt` and `Dma`. Then `taaj-sdk driver
//! test` can make the device lie to it (`lies`: here, at that boundary).

#![no_std]

extern crate alloc;

pub use abi::ddk as protocol;
pub use abi::Error;
/// Ticks a second: `rt::ticks()` and every deadline count in them.
pub use abi::TICKS_PER_SECOND;

pub mod le;
pub mod lies;

// The driver's side - everything on TheTaaJ's runtime. Its `rt` feature
// is on but for the host tests of the parts above (`cargo test
// --no-default-features`: the runtime's panic handler is not std's).
#[cfg(feature = "rt")]
mod device;
#[cfg(feature = "rt")]
pub use device::*;
#[cfg(feature = "rt")]
pub mod virtio;
