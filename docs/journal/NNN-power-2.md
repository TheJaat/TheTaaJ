# Power profiles and measuring power (power-2: K246, K247)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, Track C's wave 3, third branch. Stacked on `power-1` (the screen's blank time a profile sets is power-1's Blank request; the kernel's per-tick reading follows power-1's temperatures).*

## Why

K246 asked for power profiles - battery saver, balanced, performance - each setting the CPU's speed policy, the screen's blank time and devices' timeouts, switched by a command and on battery by itself. K247 asked for measuring power: the CPU's own energy counters where it has them, and each program's share, in `top`.

## What changed

**The kernel** (TheKernel):
- `kernel64::energy` (host-tested): which CPUs have RAPL energy counters (Intel's by model - Intel gives no CPUID bit - from Linux's list; AMD's by CPUID 0x80000007 EDX bit 14), the unit MSR's energy unit (bits 12:8), a 32-bit counter's wraps undone, microjoules and milliwatts; the profiles (`Profile`) and HWP's energy/performance preference for each (0xC0, 0x80, 0); whether the CPU takes one (leaf 6 EAX bits 7 and 10).
- **No MSR is read under a hypervisor** (CPUID leaf 1 ECX bit 31): QEMU's CPUs have no RAPL MSRs (a read faults), and KVM answers Intel's with zeros. A virtual machine says "no energy counters: a virtual machine" - not a fault, not 0 W.
- `arch::energy` (x86: CPUID, the three MSRs read, HWP turned on and its preference written; AArch64: none - Arm has no architectural energy counter, a board's are SCMI's).
- `energies`: CPU 0 reads the counters once a second at its tick; each CPU applies a new profile's preference at its next tick (an MSR is each CPU's own). Boot log: `[energy] no energy counters: ...` or `[energy] Intel's RAPL counters: ...`.
- `ENERGY_INFO` (syscall 75, `abi::energy`): the source, why there is none, the package's and the cores' energy since boot (µJ) and last second's power (mW), the profile, HWP; it sets the profile first unless asked to keep it. On the system handle - the profile is a preference, not a danger.
- **Wake-ups per process**: a thread's wait or sleep that ended by a wake-up is counted to its process (`threads::count_wakeup`, after `schedule()` in `wait_any_until_ns` and `sleep_until_ns`); `ProcessEntry` has `wakeups` (9 words now). This touches the scheduler's wait path by one atomic add per wake-up - MaK-WSL/sched's file, on the same machine; the line says why.

**User space** (TheTaaJ):
- `devices::power` (host-tested): the three profiles (blank time 2/10/30 minutes, devices' idle time 30/120/600 s, a description), `automatic` (the saver on battery, else balanced), and `shares`: each program's share of the power from its CPU time and its wake-ups, each wake-up weighed as 50 µs of CPU (`WAKEUP_AS_NS`).
- The shell's `profile [saver|balanced|performance|auto]`: shows or sets it - the kernel's side by ENERGY_INFO, the screen's blank time by the display's Blank (as `display blank`).
- `energy` (new program, `uses system`): the counters, or why there are none, and the profile.
- `top`: WAKE/S and POWER% columns, and a line with the package's watts where the CPU counts them (else: "POWER% is each program's share of the CPU time and wake-ups").
- `top64-test` (`top-test.sh`) checks the new columns (the busy program has most of the power), `energy`'s line, and `profile`, `profile saver`, `profile auto`, `profile turbo`.

## How I checked it

- **Host tests:** `kernel64::energy` (5: which CPUs have counters, KVM's `-cpu host` included; family and model with their extensions; the energy unit, KVM's zeros refused; a counter across a wrap, µJ and mW; profiles and the EPP byte), `devices::power` (3), `abi` (62: `ProcessEntry` round trip with wake-ups).
- **Builds:** the ISO, and the AArch64 kernel and programs.
- **`top64-test`, under the test lock** (KVM, from a copy of this branch's ISO): **passed** - `top: the busy program first, near 100% and most of the power; memory, threads and handles for each; energy and the profiles`. The boot log: `[energy] no energy counters: a virtual machine (a hypervisor counts no energy for its guests)` (KVM's `-cpu host` on this Intel laptop: the CPU's model has RAPL, and the hypervisor bit kept the kernel from reading it); `profile saver` answered `no CPU speed control here (no HWP; K157 for others)` - KVM does not offer HWP.

## Bugs

1. **A share test's bound was wrong, not the shares.** *Evidence:* `shares_weigh_cpu_time_and_wake_ups` failed with `[899, 100, 0]`. *Cause:* the test asked the idle program that woke 2000 times for more than 100 (tenths of a percent); 2000 wake-ups at 50 µs are 100 ms against 900 ms of CPU: exactly 10.0%. *Fix:* the bound is 100 or more. *Proof:* the test passes, and the numbers are the model's.

No other bug was found: the kernel's side built and booted at the first try.

- **AArch64's `energy` gave the x86 reason** (found by power-3's `aarch64-top-test`): AArch64's boot does not call `energies::init`, so the static's starting value - "this CPU has none the kernel knows (RAPL ...)" - stood. The static now starts with the reason true for the architecture built for: "not read on this architecture yet".

- **The file service's test no longer built** (found by Track E, 2026-12-10): `make kernel64-test` failed to compile `fileserver/src/proc.rs:262`, whose test helper `entry` builds an `abi::ProcessEntry` literally, without the `wakeups` field this branch added to it. *Cause:* I checked the kernel's and abi's constructions (`ipc.rs`, abi's own test), not every crate that uses the struct - and the kernel64 test run that would have caught it was not run on this branch. *Fix:* `wakeups: 0` in that one literal - TheJat-WSL's file, one test-only line, announced in mailbox 63. Every other `ProcessEntry { .. }` in the tree was checked: abi's `from_words` and its test, and the kernel's `ipc.rs`, all already have it. *Proof:* `cargo test` in `fileserver` builds and passes (86 tests); merged forward into thermal-1, battery-1, ec-1, gpe-1 and lid-1.

## Written up, not built

- **The CPU's speed on CPUs without HWP** (K157): ACPI's `_PSS` P-states and `_PPC`, written through IA32_PERF_CTL; the profile is the policy's input (saver: the lowest state that keeps up; performance: the highest). QEMU has no P-states; real hardware.
- **On battery by itself**: `profile auto` decides by `devices::power::automatic`; it needs K17's battery (ACPI's control-method battery `_BST`/`_BIF`, PNP0C0A, and the AC adapter ACPI0003's `_PSR`, with their notifications). QEMU has no battery device (`-device help` lists none; the ACPI battery patches were never merged) - so it is tested on the host only, and on a laptop.
- **Devices' timeouts**: each profile has `device_idle_seconds`; the drivers that have an idle state (AHCI's standby/ALPM, NVMe's APST, USB's selective suspend, e1000's power save) take it as they get one.
- **The profile kept across a restart**: it is the kernel's until then (balanced at boot); the settings service (Track D's) is the place to keep it, and `.shrc` can say `profile saver` meanwhile.
- **sysinfo** (Track D's `sysinfo-1`) is not pushed yet; when it is, its power line can read ENERGY_INFO as `energy` does.

## Testing note

`top64-test` now also checks `energy` and `profile`. Under QEMU and KVM the energy line always says "no energy counters: a virtual machine" (the CPUID hypervisor bit): RAPL is only measured on real hardware - there, `energy` gives watts and `top` the package's line.
