//! cpus: the CPUs, and whether each is online (K256).
//!
//!   cpus          every CPU and its state
//!   cpus off N    takes CPU N offline (switched off, where the firmware can)
//!   cpus on N     brings CPU N back
//!
//! Anyone with the system's handle may list. Taking a CPU offline or
//! bringing it back needs that handle with the power right (the
//! "system.power" service), which init gives only to the power service:
//! without it, cpus says so and changes nothing.

#![no_std]
#![no_main]

extern crate alloc;

use abi::cpu_state::{COMING, GET, IDLING, LEAVING, OFF, OFF_STATE, ON, ONLINE, POWERING_OFF};
use abi::Error;
use taaj::{eprintln, println};

taaj::program!(main);

fn usage() -> i64 {
    eprintln!("usage: cpus [off N | on N]");
    2
}

fn describe(state: u64) -> &'static str {
    match state {
        ONLINE => "online",
        LEAVING => "going offline",
        POWERING_OFF => "switching itself off",
        OFF_STATE => "offline, switched off by the firmware",
        IDLING => "offline, idling (not switched off)",
        COMING => "coming back",
        _ => "in a state this program does not know",
    }
}

/// Every CPU's state, by asking until the kernel says there is no more.
fn states(system: taaj::Handle) -> alloc::vec::Vec<u64> {
    (0u64..).map_while(|cpu| taaj::cpu_state(system, GET, cpu).ok()).collect()
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|word| word.as_str()).collect();
    let Some(system) = taaj::services().and_then(|services| services.lookup("system").ok()) else {
        eprintln!("cpus: this program was not given the system's handle");
        return 1;
    };
    let states = states(system);
    let (op, cpu) = match words.as_slice() {
        [] => {
            let online = states.iter().filter(|&&state| state == ONLINE).count();
            println!("{} CPUs, {online} online", states.len());
            for (cpu, &state) in states.iter().enumerate() {
                println!("CPU {cpu}: {}", describe(state));
            }
            return 0;
        }
        ["off", n] => (OFF, n),
        ["on", n] => (ON, n),
        _ => return usage(),
    };
    let Ok(cpu) = cpu.parse::<u64>() else { return usage() };
    let verb = if op == OFF { "taken offline" } else { "brought back" };
    // The power right is only in "system.power"; the plain "system"
    // handle is tried after, so that the kernel's answer is the one said.
    let power = taaj::services().and_then(|services| services.lookup("system.power").ok());
    match taaj::cpu_state(power.unwrap_or(system), op, cpu) {
        Ok(state) => {
            println!("cpus: CPU {cpu} {verb}: {}", describe(state));
            0
        }
        Err(Error::AccessDenied) => {
            eprintln!(
                "cpus: CPU {cpu} not {verb}: that needs the power right (the system handle init gives only as system.power, to the power service), and this program was not given it"
            );
            1
        }
        Err(why) => {
            let reason = match (why, states.get(cpu as usize)) {
                (_, None) => alloc::format!("there is no CPU {cpu} ({} CPUs)", states.len()),
                (_, Some(_)) if cpu == 0 && op == OFF => alloc::string::String::from("CPU 0 keeps the time"),
                (Error::Changed, Some(&state)) => alloc::format!("it is {}", describe(state)),
                (Error::InvalidArgument, Some(_)) => {
                    alloc::string::String::from("it is the last CPU online, or a thread may run only there (the kernel's log says which)")
                }
                (why, _) => alloc::format!("{why:?}"),
            };
            eprintln!("cpus: CPU {cpu} not {verb}: {reason}");
            1
        }
    }
}
