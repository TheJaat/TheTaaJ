//! cpupower: the CPUs' power policy (K157, k157-cpu-power-1). The kernel
//! keeps the mechanism (the idle state entered, each window's speed);
//! this service sets the limits it works inside, from the power profile
//! in force - the only program that may (it alone is granted the
//! kernel's cpu-power handle, call::CPU_POWER). devices::cpu_policy has
//! the rules, tested on the host.
//!
//! As the service (cpupower.service: the handle is its startup handle
//! 0): it applies the profile's policy at its start, then looks once a
//! second and applies again when the profile changes - `profile` and
//! Settings switch it, `auto` and passive cooling move it.
//!
//! From the shell (`cpupower`): it has no cpu-power handle - nobody
//! else can - so it says it was refused, and how to switch the policy.

#![no_std]
#![no_main]

extern crate alloc;

use abi::cpu_power as cp;
use devices::cpu_policy;
use taaj::{eprintln, println};

taaj::program!(main);

/// How often the profile is looked at: once a second (10 ms ticks).
const LOOK: u64 = 100;

fn main() -> i64 {
    match taaj::startup_handle(0).map(|h| (h, taaj::cpu_power_get(h, 0))) {
        Some((handle, Ok(words))) => serve(handle, words),
        _ => refused(),
    }
}

/// From the shell: try the system handle, which is refused like any
/// handle that is not cpu-power, and say so.
fn refused() -> i64 {
    let system = taaj::services().and_then(|s| s.lookup("system").ok()).unwrap_or(0);
    match taaj::cpu_power_get(system, 0) {
        Ok(_) => {
            // Never: only the cpu-power handle is taken.
            eprintln!("cpupower: the kernel answered a handle that is not cpu-power");
            1
        }
        Err(error) => {
            println!("cpupower: refused ({error:?}) - the CPUs' power limits are the cpupower service's alone; switch them with `profile saver|balanced|performance`");
            2
        }
    }
}

fn serve(handle: taaj::Handle, first: [u64; cp::WORDS]) -> i64 {
    let perf = if first[cp::W_HWP] != 0 {
        alloc::string::String::from("the CPU chooses its speed (HWP)")
    } else if first[cp::W_PERF_STATES] > 0 {
        alloc::format!("{} P-states, {}-{} MHz", first[cp::W_PERF_STATES], first[cp::W_SLOWEST_MHZ], first[cp::W_FASTEST_MHZ])
    } else {
        alloc::string::String::from("no speed control here")
    };
    println!("[cpupower] holding the cpu-power handle: {} CPUs, {} idle states, {perf}", first[cp::W_CPUS], first[cp::W_IDLE_STATES]);
    let mut applied: Option<u64> = None;
    let mut words = first;
    loop {
        if let Some(policy) = cpu_policy::changed(applied, words[cp::W_PROFILE]) {
            let idle = taaj::cpu_power_idle_limit(handle, policy.idle_limit_us);
            let speed = taaj::cpu_power_speed(handle, cp::ALL_CPUS, policy.speed());
            match (idle, speed) {
                (Ok(()), Ok(())) => println!("[cpupower] {}", policy.describe()),
                (idle, speed) => println!("[cpupower] {}: refused by the kernel (idle {idle:?}, speed {speed:?})", policy.name),
            }
            applied = Some(words[cp::W_PROFILE]);
            // What the idle loop did so far, on the boot CPU: halts
            // (the firmware's or CPUID's mwait states are `energy`'s).
            let ns = words[cp::W_HALT_NS];
            println!("[cpupower] cpu0 so far: {} halts, {}.{:03} s halted", words[cp::W_HALTS], ns / 1_000_000_000, ns / 1_000_000 % 1000);
        }
        taaj::sleep(LOOK);
        match taaj::cpu_power_get(handle, 0) {
            Ok(w) => words = w,
            Err(error) => {
                println!("[cpupower] the kernel stopped answering ({error:?})");
                return 1;
            }
        }
    }
}
