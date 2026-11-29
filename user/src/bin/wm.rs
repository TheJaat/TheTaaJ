//! The window manager (K?-window-manager): what the pointer does to the
//! windows, and where a new one opens - decided here, in a program of its
//! own, and drawn by the window server (`display`).
//!
//! Until this step the window server decided it all itself
//! (`gui::desktop`, in its process): a bug in how a drag or a click was
//! understood took the whole screen down. Now the server draws, numbers
//! the windows, talks to their programs and makes characters of the
//! keys; this program says which window a press raises and focuses,
//! where a dragged one goes, which close box was clicked and whose
//! content a press is for (`gui::wm::Manager`, tested on the host). A
//! crash here costs the pointer for a moment: init starts the manager
//! again, it says hello, and the server tells it the windows as they are
//! - the screen, the windows and the keys stay.
//!
//! Startup handles, from init:
//!   1  the server's reports (receive): `gui::wm::Report`
//!   2  this manager's decisions, to the server (send): `gui::wm::Decision`

#![no_std]
#![no_main]

extern crate alloc;

use gui::wm::{Decision, Manager, Report, MESSAGE_MAX};
use taaj::{println, Error, Handle};

taaj::program!(main);

/// How long a decision waits for room in the server's queue, in ticks: a
/// server that has stopped is being replaced, and will be told again.
const SEND_PATIENCE: u64 = 100;

/// Sends a decision; waits a while for room. False if the server's end
/// is gone for good.
fn decide(decisions: Handle, decision: Decision) -> bool {
    let mut message = [0u8; MESSAGE_MAX];
    let length = decision.encode(&mut message);
    let started = taaj::ticks();
    loop {
        match taaj::send(decisions, &message[..length], &[]) {
            Ok(()) => return true,
            Err(Error::QueueFull) if taaj::ticks() - started < SEND_PATIENCE => taaj::yield_now(),
            // A server that does not read: this decision is lost, and the
            // next ones say where things are.
            Err(Error::QueueFull) => return true,
            Err(_) => return false,
        }
    }
}

fn main() -> i64 {
    let (Some(reports), Some(decisions)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[wm] started without its handles");
        return 1;
    };
    println!("[wm] window manager ready (process {}): asking the window server for its windows", taaj::process_id());
    if !decide(decisions, Decision::Hello) {
        return 2;
    }
    let mut manager = Manager::new();
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    loop {
        let n = match taaj::receive(reports, &mut message, &mut []) {
            Ok((n, _)) => n,
            Err(_) => return 3,
        };
        let Some(report) = Report::decode(&message[..n]) else { continue };
        match report {
            Report::Reset { width, height, .. } => println!("[wm] the screen is {width}x{height}"),
            Report::Crash => {
                println!("[wm] asked to crash");
                panic!("the window manager was asked to crash (a test)");
            }
            _ => {}
        }
        for decision in manager.report(report) {
            if !decide(decisions, decision) {
                return 4;
            }
        }
    }
}
