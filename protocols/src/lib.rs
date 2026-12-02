//! TheTaaJ's protocols (K151): each written by `tools/idl` from its
//! description in `idl/NAME.idl` - change that and run `make idl`, not
//! what is written here. `wire` is what they are written with.

#![no_std]

pub mod wire;

include!("generated.rs");

#[cfg(test)]
mod tests;
