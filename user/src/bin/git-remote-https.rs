//! `git-remote-https`: git's helper for https:// repositories (K260) -
//! common/git_remote.rs, which carries both schemes; git looks for a
//! helper by the scheme's name.

#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/connect.rs"]
mod connect;
#[path = "common/git_remote.rs"]
mod git_remote;
#[path = "common/git_trust.rs"]
mod git_trust;

taaj::program!(main);

fn main() -> i64 {
    git_remote::main()
}
