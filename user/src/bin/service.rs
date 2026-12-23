//! service: the services init supervises (K144) - a program on the disk,
//! given "init.services" (only it is).
//!
//!   service list             every service, and its state
//!   service status NAME      one
//!   service stop NAME        stopped, and left stopped
//!   service start NAME       started again
//!   service restart NAME     stopped and started at once
//!   service enable NAME      a `start when-asked` service (the machine's
//!                            sshd) kept on: started now and at every
//!                            boot, until disabled (sshd-boot-1)
//!   service disable NAME     kept off again: stopped now, and not
//!                            started at boot
//!   service kill NAME        ended as if it had crashed, as a test:
//!                            init starts it again
//!   service stall init       init hangs, as a test: keeper starts it
//!                            again within about half a minute
//!
//! A state is running, stopped (when asked), given-up (it ended too
//! often) or absent (not on this machine). The registry and the shell
//! cannot be stopped, nor power. A `start when-asked` service's line
//! also says whether it is on or off at boot.
//!
//! Only an administrator can run it to any effect: "init.services" is
//! in no user's session (neither the console's USER_NAMES nor SSH's
//! REMOTE_NAMES), so an ordinary user's `service` says it may not ask.
//! enable and disable are kept by init itself, in /etc/init/enabled
//! (servicefile::enabled says why there and not in the settings).

#![no_std]
#![no_main]

use abi::init::services::{DISABLE, ENABLE, KILL, LIST, OK, RESTART, STALL, START, STATUS, STOP};
use taaj::{eprintln, print};

taaj::program!(main);

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|word| word.as_str()).collect();
    let (op, name) = match words[..] {
        ["list"] => (LIST, ""),
        ["status", name] => (STATUS, name),
        ["stop", name] => (STOP, name),
        ["start", name] => (START, name),
        ["restart", name] => (RESTART, name),
        ["kill", name] => (KILL, name),
        ["enable", name] => (ENABLE, name),
        ["disable", name] => (DISABLE, name),
        ["stall", "init"] => (STALL, "init"),
        _ => {
            eprintln!("usage: service list | status NAME | stop NAME | start NAME | restart NAME | enable NAME | disable NAME | kill NAME | stall init");
            return 2;
        }
    };
    let Some(channel) = taaj::services().and_then(|services| services.lookup("init.services").ok()) else {
        eprintln!("service: this program may not ask init about its services");
        return 1;
    };
    let mut request = alloc::vec![op];
    request.extend_from_slice(name.as_bytes());
    let Ok((answer, theirs)) = taaj::channel_create() else { return 1 };
    if taaj::send(channel, &request, &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        eprintln!("service: init did not take the request");
        return 1;
    }
    // Stopping waits up to 2 s for the service to end (and its grace
    // before that); starting, for nothing long. enable and disable also
    // write /etc/init/enabled, each step given up after 2 s: 10 s is
    // room for all of it.
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let Ok((n, _)) = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 1000) else {
        eprintln!("service: no answer from init");
        return 1;
    };
    let text = core::str::from_utf8(&reply[1..n.max(1)]).unwrap_or("?");
    if n >= 1 && reply[0] == OK {
        print!("{text}");
        if !text.ends_with('\n') {
            print!("\n");
        }
        0
    } else {
        eprintln!("service: {text}");
        1
    }
}

extern crate alloc;
