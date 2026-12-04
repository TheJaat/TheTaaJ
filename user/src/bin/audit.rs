//! audit: the audit log (K113) - what was done with power: services
//! stopped and started, the machine switched off, names granted.
//!
//!   audit [FROM]     the records kept, from number FROM (0)

#![no_std]
#![no_main]

use abi::audit::{OK, READ};
use taaj::{eprintln, print};

taaj::program!(main);

fn main() -> i64 {
    let from = taaj::arguments().first().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
    let Some(audit) = taaj::services().and_then(|services| services.lookup("audit").ok()) else {
        eprintln!("audit: this program was not given the audit log");
        return 1;
    };
    let Ok((answer, theirs)) = taaj::channel_create() else { return 1 };
    let mut request = [0u8; 9];
    request[0] = READ;
    request[1..].copy_from_slice(&from.to_le_bytes());
    if taaj::send(audit, &request, &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        eprintln!("audit: the audit log did not take the request");
        return 1;
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    match taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 500) {
        Ok((n, _)) if n >= 1 && reply[0] == OK => {
            print!("{}", core::str::from_utf8(&reply[1..n]).unwrap_or("?"));
            0
        }
        _ => {
            eprintln!("audit: no answer from the audit log");
            1
        }
    }
}
