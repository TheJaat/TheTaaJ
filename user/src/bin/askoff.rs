//! askoff: a test of K28 - a program given "init" asks it to switch the
//! machine off, and is refused: that is asked on "init.power", which the
//! shell keeps for itself.
//!
//! It asks twice and reads one answer, so that one is always left on the
//! channel every program given "init" shares. Whoever starts the next
//! program must not take it for its own: the shell did until night-c1,
//! when its answers came there too - one run in many, whenever this
//! program gave up before its answer came. Now every boot that types the
//! line below checks it: the commands after it must still be waited for.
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
    for _ in 0..2 {
        if taaj::send(init, abi::power::ASK_OFF, &[]).is_err() {
            eprintln!("askoff: init did not take the request");
            return 1;
        }
    }
    let mut reply = [0u8; 128];
    match taaj::receive_until(init, &mut reply, &mut [], taaj::ticks() + 500) {
        Ok((n, _)) => {
            println!("askoff: init said: {}", core::str::from_utf8(&reply[..n]).unwrap_or("?"));
            0
        }
        // Which error: a message meant for another reader of this channel
        // (BufferTooSmall: it brings a handle) is not a silent init - the
        // shell read here too until night-c1.
        Err(error) => {
            eprintln!("askoff: no answer from init: {error:?}");
            1
        }
    }
}
