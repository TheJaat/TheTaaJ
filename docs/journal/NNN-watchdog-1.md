# The watchdog: a hung kernel found, recorded and reset (watchdog-1: K223, K222's rest)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, the night the user asked both machines to finish the planned work. Track C's wave 2, second branch. Stacked on `debug-1` (it uses K222's state dump, and adds its other keyboards).*

## Why

- **K223: a kernel that hangs stays hung.** A CPU spinning with its interrupts off, or stuck in an interrupt, stopped the machine for good: nothing noticed, nothing was written down, nothing reset it. On a machine nobody watches that is the worst failure there is. PCs have a hardware watchdog for it - the ICH9's TCO timer on q35 and on Intel PCs since 2007 - which nothing used.
- **K222's rest:** Ctrl+Alt+SysRq (the state dump, `debug-1`) was caught on the PS/2 keyboard only. A USB keyboard's and a virtio keyboard's drivers (`usbhid`, `hid`) get Linux's key codes, where the key is 99 (KEY_SYSRQ) and set 1 has no byte of its own for it, so it never reached the decoder that `kbd` looks at.

## What changed

**Two layers** (kernel: `kernel64::hangs`, host-tested; the binary's `watchdog.rs`; `arch/*/watchdog.rs`):

1. **A hung CPU is found and reported.** Every timer interrupt is its CPU's *beat* (`interrupts::timer_tick` calls `watchdog::beat`). A CPU that stops its ticks to idle (K72, `timer_stop_ticks`) is *quiet* - not watched - and one that starts them again (`timer_resume_ticks`, at each choice of thread: a load when nothing changed) is watched from then. Every 500 ms some CPU's beat looks at all of them (`hangs::hung`): a ticking CPU silent for more than **10 s** (`HUNG_MS`) has hung. Then the kernel enters its stopping mode (the console's lock broken, everything said goes into the crash record, as a panic's words do), says `*** KERNEL HUNG: CPU n has had no timer interrupt for N ms`, takes K222's dump - every CPU's place by an NMI, which reaches a CPU with its interrupts off, and every thread - stops the other CPUs, and has the hardware reset the machine in about 2.4 s (`RESET_SOON_MS`). Without hardware it resets through 0xCF9 at once (x86) or stays stopped (AArch64). The next boot finds the record: `[kernel] the boot before this one stopped: "*** KERNEL HUNG: ..."`, and `log -s crash` shows where each CPU was.
2. **The hardware resets a kernel that cannot say anything.** The ICH9's TCO timer (`arch/x86_64/watchdog.rs`) is armed at start for **24 s** (`HARDWARE_MS`: its timer counts 0.6 s steps and resets at its second timeout, so 20 steps) and fed at each look where nothing has hung. A kernel hung on every CPU at once - nobody left to look - stops feeding it, and it resets the machine. Its record then says less (only what was said before); the next boot says `the hardware watchdog reset the machine before this boot` when the chipset kept TCO2_STS's SECOND_TO_STS through the reset - a PC keeps it in its always-on well, and QEMU 10.2 keeps it too (seen in the test).

The 10 s and 24 s are long on purpose: an emulated machine on a loaded host has had its CPUs unscheduled for 1.5 s (2026-12-03's night tests, "CPU 0 had no tick"), and a false reset would cost more than a late one.

**Arming the TCO** (only on the ICH9's LPC bridge, 8086:2918 at 0:31.0): its ports from PMBASE (+0x60), status cleared, the timer set and reloaded, TCO_TMR_HLT cleared; then GCS.NO_REBOOT cleared through RCBA's chipset registers - after the reload, since firmware leaves the timer running and one timeout may already be counted. If NO_REBOOT will not clear (or RCBA is off), the timer is held and not used. A kernel stopped in gdb (K198, `gdb::attached`) is not judged, and the TCO is held while it is.

The record is written through what the crash record already has - the console's stopping mode, which `logtap` copies into it - so `lastwords.rs` and `logtap.rs` (TheJat-WSL's) are not changed.

**The test command:** a kernel built with `fault-hang` (Cargo feature, as `fault-panic`): a boot that finds no crash record has the next tick of a CPU other than 0 spin there with its interrupts off (`watchdog::hang_here`); the next boot goes on.

**SysRq on the other keyboards** (`input::evdev::KEY_SYSRQ`, `is_sysrq`, host-tested):
- `hid` (virtio keyboards: AArch64's `virt`): Ctrl+Alt+SysRq asks the kernel with the device's own interrupt.
- `usbhid`: it holds no interrupt (the kernel's proof that a driver asks), so it asks `usb` with a new class message, `Message::Dump` (10, host-tested round trip), and `usb` asks with the controller's interrupt.
- Neither the press nor the release is passed on.

`dump::dump_for(why)`: the dump's heading says who asked (`Ctrl+Alt+SysRq`, `the watchdog`).

## How I checked it

- **Host tests:** `kernel64` (4 new, `hangs`): the TCO's steps (half the wait, 2 to 1023), the hardware waiting past the first layer, a ticking CPU silent past the limit hung and an idle one never, the ports and registers found only when on. `input` (1 new): Ctrl+Alt+SysRq and nothing less, and a USB keyboard's PrintScreen is KEY_SYSRQ. `usb` (`Message::Dump` in the round trip).
- **Builds:** the x86_64 kernel, the `fault-hang` kernel, the AArch64 kernel, the user programs.
- **Boots, under the test lock** (KVM):
  - `hang64-test`: passed. The first boot armed the TCO, hung CPU 1, and 10.5 s later CPU 0 said `*** KERNEL HUNG: CPU 1 has had no timer interrupt for 10491 ms`, CPU 1 `in the kernel at ... kernel64::watchdog::hang_here+0x42`, CPU 0 in `watchdog::hung` from `beat`, and every thread; the machine was reset 2.4 s later by the TCO (the kernel did not reset it). The second boot: `the boot before this one stopped: "*** KERNEL HUNG: ..."`, `the hardware watchdog reset the machine before this boot`, and `log -a -s crash` showed the whole record as `crit`.
  - `sysrq64-test`: passed - the PS/2 keyboard's dump (4 CPUs, 29 threads), the USB keyboard's (`usbhid` asking `usb`), AArch64's virtio keyboard's (`hid`; CPU 1 "not asked: this CPU has no NMI here"); the system went on after each.
  - The first runs of both failed on checks of their own (Bugs, below), not on the system.

## Bugs

None found in the system so far. In this branch, before it was pushed:
- **The pure module and the kernel's had one file.** `kernel64`'s library and the kernel binary share `src/`: a library module `watchdog` and the binary's `watchdog` were the same file, and writing the second overwrote the first. The library's is `hangs`.
- **The TCO could have reset the machine as it was armed.** Firmware leaves the timer running (QEMU's default too), and clearing NO_REBOOT first would have let a timeout already counted reset the machine at its next. The timer is reloaded first.
- **A TCO found unusable would have been fed anyway** (and so un-held): its port is forgotten when it is held.
- **The state dump said a thread waiting with no time limit slept "until 18446744073709 ms after boot"** (`debug-1`'s `threads::report_all`; seen in the first hang test's record: kbd's thread). A wait for ever is kept as the last instant there is; it now says `sleeping, with no time to wake`.
- **The first hang test failed on its own check:** `log -s crash` shows the last 20 lines only, and the record is ~70 (the dump lists every thread). The test asks for all of it (`log -a -s crash`).
- **The reset was said to come in 4 s** where the TCO's two timeouts of two 0.6 s steps are 2.4 s: the time is now worked out from the steps (`[watchdog] the hardware resets the machine in 2400 ms`).
- **The AArch64 SysRq boot failed on its own check:** with a screen, the shell's output is in its window, not on the serial line, so `== end ==` was never there; the check is the shell's `[shell] ran "echo == end =="`.

## What is still missing

- **A hang on every CPU at once says nothing of where.** The second layer resets it, but the record has no CPU's place. Linux finds those with a performance-counter NMI per CPU (a "hard lockup detector"); that needs the PMU, which QEMU's TCG does not have.
- **AArch64's hardware watchdog:** the SBSA generic watchdog (`sbsa-ref`, and servers) or a board's own; `virt` has none. And a reset there needs the PSCI call at hand where the watchdog fires.
- **The time is fixed** (10 s, 24 s); a setting, and a way for a service to hold the hardware longer (suspend, a firmware update), are later.
- **Other chipsets' TCO** (older ICHs at other places, AMD's FCH watchdog) are not looked for.

## Testing note

`make hang64-test` (new, in `test64` after `crash64-test`): builds the `fault-hang` kernel, boots it on q35 with two CPUs (`-global ICH9-LPC.noreboot=off -action reboot=reset`), and checks: the TCO armed; CPU 1 hung; `*** KERNEL HUNG` once; the record saying where CPU 1 was (`hang_here`) and CPU 0; the reset left to the hardware (the kernel did not reset it); the second boot finding the record and going on; `log -s crash` showing the hang and the hung CPU's place. About 30 s of boots.

`make sysrq64-test` now boots three machines at once: the PS/2 keyboard (as before), a USB keyboard on qemu-xhci (`[usbhid] ... asked of usb`, one dump, `usb` listed as running, the system going on), and - where QEMU has AArch64 - `virt` with a virtio keyboard (`[hid] Ctrl+Alt+SysRq`, one dump for 2 CPUs).

Every boot on q35 now has the TCO armed: a kernel that stops (a panic, a hang) there is reset 24 s later - with `-no-reboot`, QEMU quits.
