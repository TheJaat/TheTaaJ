//! sysinfo: what this system is and what it runs on (K227) - the
//! release and the build, the CPU, the machine and its firmware, memory,
//! uptime, power, temperatures and the disk controllers. A program on
//! the disk, given the system's handle to look with (as `top` is), and
//! power.watch to ask the power service what the firmware's ACPI
//! thermal zones say (sysinfo-thermal-1, K243):
//!
//!   Temperature    package 54 °C, hottest core 56 °C (CPU 1 of 4); TjMax 100 °C
//!     zone         \_TZ_.TZ00 70 °C; critical 100 °C, passive 60 °C
//!
//! The CPU's own sensors come from the kernel (THERMAL_INFO); a zone's
//! line from power, which runs its `_TMP`, `_CRT`, `_HOT` and `_PSV`
//! when asked; "  zones        no ACPI thermal zone" where the firmware
//! has none (QEMU's machines, AArch64's).
//!
//! The commits and the date are baked in when it is built (the
//! Makefile's TAAJ_COMMIT, TAAJ_KERNEL_COMMIT, TAAJ_BUILD_DATE): only
//! this program and the settings window read them, so a new commit
//! relinks those two and nothing else.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::machine::{class_name, Machine};
use taaj::{eprintln, println};

taaj::program!(main);

const MIB: u64 = 1024 * 1024;

fn main() -> i64 {
    let Some(system) = taaj::services().and_then(|services| services.lookup("system").ok()) else {
        eprintln!("sysinfo: this program was not given the system's handle");
        return 1;
    };
    let machine = match Machine::read(system) {
        Ok(machine) => machine,
        Err(error) => {
            eprintln!("sysinfo: the kernel did not say what the machine is: {:?}", error);
            return 1;
        }
    };
    let info = taaj::system_info(system).ok();
    let build = taaj::build!();
    println!("TheTaaJ {} ({}), built {}", taaj::machine::RELEASE, machine.get("arch"), build.date);
    println!("  commits      TheTaaJ {}, TheKernel {}", build.commit, build.kernel_commit);
    println!("  booted by    {}", machine.loader());
    println!("Machine        {}", machine.product());
    if let Some(board) = machine.board() {
        println!("  board        {}", board);
    }
    println!("  firmware     {}", machine.firmware());
    println!("CPU            {}", machine.cpu());
    println!("  cores        {}", machine.cores());
    println!("  caches       {}", machine.caches());
    if let Some(info) = info {
        let page = taaj::page_size();
        let (total, free) = (info.frames_total * page / MIB, info.frames_free * page / MIB);
        println!("Memory         {} MiB, {} MiB used, {} MiB free", total, total - free, free);
        let seconds = info.ticks / info.ticks_per_second.max(1);
        println!("Uptime         {}", taaj::machine::duration(seconds));
        println!("  running      {} processes, {} threads", info.processes, info.threads);
    }
    // Power (K246, K247): the profile, and the CPU's energy counters
    // or why there are none - as `energy` says it.
    if let Ok(w) = taaj::energy_info(system, abi::energy::KEEP) {
        let profile = devices::power::by_number(w[6]).map_or("?", |p| p.name);
        let measured = match (w[0], w[1]) {
            (abi::energy::SOURCE_NONE, abi::energy::ABSENT_VIRTUAL_MACHINE) => alloc::string::String::from("no energy counters (a virtual machine)"),
            (abi::energy::SOURCE_NONE, abi::energy::ABSENT_NOT_X86) => alloc::string::String::from("no energy counters (not read on this architecture yet)"),
            (abi::energy::SOURCE_NONE, _) => alloc::string::String::from("no energy counters (this CPU has none the kernel knows)"),
            _ => alloc::format!("the CPU package {}.{:02} W", w[4] / 1000, w[4] % 1000 / 10),
        };
        println!("Power          profile {profile}; {measured}");
    }
    // Temperature (K243, sysinfo-temp-1): the CPU's own sensors as the
    // kernel last read them (THERMAL_INFO, power-1), as `temp` says them.
    if let Ok((header, cpus)) = taaj::thermal_info(system) {
        println!("Temperature    {}", devices::power::temperature_line(&header, &cpus));
    }
    // The ACPI thermal zones (K243, sysinfo-thermal-1): power holds the
    // firmware's AML, so it is asked (THERMAL, through power.watch) and
    // reads each zone's _TMP and trips then - a line a zone, or one
    // saying there is none. No answer (power not running, or not given
    // power.watch): left out, as the Power line is when its call fails.
    // Then a line a fan power drives, with its level and speed
    // (k243-sensors-1) - none where it drives none.
    if let Some((zones, fans)) = thermal_zones() {
        for line in devices::acpi_thermal::thermal_lines(&zones, &fans) {
            println!("{line}");
        }
    }
    let disks: alloc::vec::Vec<_> = machine.pci().into_iter().filter(|f| f.class == 0x01).collect();
    if disks.is_empty() {
        println!("Disks          no disk controller on PCI");
    }
    for (n, f) in disks.iter().enumerate() {
        let driver = f.driver.map_or(alloc::string::String::from("no driver running"), |(name, _)| alloc::format!("driven by {name}"));
        println!("{}{} at {}, {}", if n == 0 { "Disks          " } else { "               " }, class_name(f.class, f.subclass, f.interface), f.address, driver);
    }
    0
}

/// How long power has to answer THERMAL: it runs each zone's AML, which
/// on a laptop reads the embedded controller - a few milliseconds a
/// zone, so 2 s is far beyond a working one and short enough that a
/// stuck power service does not hold `sysinfo` up for long.
const THERMAL_PATIENCE: u64 = 2 * abi::TICKS_PER_SECOND;

/// power's answer to THERMAL, through power.watch: the zones and the
/// fans it drives, or None if it could not be asked or did not answer
/// in time.
fn thermal_zones() -> Option<(alloc::vec::Vec<devices::acpi_thermal::Zone>, alloc::vec::Vec<devices::acpi_thermal::FanTold>)> {
    let watch = taaj::services().and_then(|s| s.lookup("power.watch").ok())?;
    let (answer, theirs) = taaj::channel_create().ok()?;
    if taaj::send(watch, &[abi::power::THERMAL], &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(answer);
        return None;
    }
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut message, &mut [], taaj::ticks() + THERMAL_PATIENCE);
    let _ = taaj::close(answer);
    let (n, _) = got.ok()?;
    let reply = protocols::power::ThermalZones::decode(&message[..n])?;
    devices::acpi_thermal::decode_thermal(reply.zones)
}
