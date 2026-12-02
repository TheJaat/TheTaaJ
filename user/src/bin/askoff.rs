//! askoff: a test of K28 - a program given "init" asks it to switch the
//! machine off, and is refused: that is asked on "init.power", which the
//! shell keeps for itself.
//!
//!   with programs askoff

#![no_std]
#![no_main]

use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let Some(init) = taaj::services().and_then(|services| services.lookup("init").ok()) else {
        eprintln!("askoff: this program was not given init");
        return 1;
    };
    if taaj::send(init, abi::power::ASK_OFF, &[]).is_err() {
        eprintln!("askoff: init did not take the request");
        return 1;
    }
    let mut reply = [0u8; 128];
    match taaj::receive_until(init, &mut reply, &mut [], taaj::ticks() + 500) {
        Ok((n, _)) => {
            println!("askoff: init said: {}", core::str::from_utf8(&reply[..n]).unwrap_or("?"));
            0
        }
        Err(_) => {
            eprintln!("askoff: no answer from init");
            1
        }
    }
}
