# The screen off when idle; the CPU's temperature (power-1: K244, K243)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09. The user's day of development ("no night test, develop everything today"): Track C's second branch. K243 and K244 are among the power items added that day (docs/items/era-15.md on `spawn-1`); K243 first of them, "the others save battery, this one keeps a machine safe".*

## Why

- **K244: the screen never went off.** A desktop left alone showed the same picture for hours: power drawn for nothing, and an OLED or plasma screen keeps the picture burnt in.
- **K243: the CPU's temperature was unknown.** Nothing read it, nothing warned when a fan had stopped or a laptop's vents were blocked; the first sign was the CPU slowing itself, or switching itself off.

## What changed

**The screen off when idle (K244):**
- **`gui::idle::Blanker`** (new, host-tested): the time since the last key or pointer input, when to blank, and what an input does - passed on (`Pass`), wakes the screen and goes no further (`Wake`), or is part of the key that woke it (`Swallow`: its repeats and its release). A key pressed to see the screen must not also type into a window, or click, or lock.
- **The display** (`user/src/bin/display.rs`):
  - after `DEFAULT_MINUTES` (10) without a key or the pointer, the screen is filled black and, on a virtio GPU, its scanout turned off; nothing is drawn while it is off (windows keep drawing their own pixels);
  - the first key or pointer report wakes it: the whole desktop drawn again, the input not passed on. The modifiers are kept up to date all the same (a Shift that woke it is still held). The pointer's place and buttons are taken, so the next report is told from there;
  - output - text, windows drawing - does not wake it: only the user's input counts;
  - it says so in the log: `[display] the screen goes off after 10 minutes without a key or the pointer` at start, `[display] the screen is off: ...`, `[display] the screen is on again`.
  - **Why 10 minutes:** what most systems use on mains power (Windows and GNOME's 5 to 15); long enough not to blank while someone reads.
- **The GPU's driver** (`user/src/bin/gpu.rs`): a one-byte message on the display's flush channel - 0 off, 1 on - which it tells from a flush's 16. Off is SET_SCANOUT with resource 0 (virtio's "no picture": a host window or a monitor sees no signal, and a monitor sleeps on it); on is the screen's resource again, and the whole screen flushed. A firmware's framebuffer has no such switch (DPMS needs a GPU driver, K217): there, black is all.
- **The setting:** `abi::display::BLANK` (20 - 19 is `desktop-3`'s CRASH: MaK-WSL 10 in the mailbox; it was 19 until then), minutes, 0 never, at most 240. A window's `Setting` (the window protocol's `kind` is a value, so its layout is unchanged), which a page of the settings window can send; and **`display blank N`** in the shell (added later the same night, below).
- **`display blank N`** (a second commit, after TheJat-WSL's yes in the mailbox, their message 4): the display protocol's request `Blank` (20, `minutes: u8`) in `idl/display.idl`, its line `display 1 Blank 20 minutes:u8` in the display block of `idl/abi.lock`, and what `make idl` writes from them (`protocols/src/display.rs`, `protocols/include/taaj/display.h`, `docs/protocols/display.md`). The display takes `[BLANK, minutes]` as it takes `[ZOOM, n]`; the shell's `display blank N` sends it (0 never, at most 240) and says what it set.

**The CPU's temperature (K243):**
- **`kernel64::thermal`** (new, in the kernel's library, host-tested): CPUID leaf 6's sensors; TjMax from MSR_TEMPERATURE_TARGET (bits 23:16; 100 °C where it is not a plausible value); a status MSR's reading as °C (TjMax less its readout, only if bit 31 says it is valid), with the CPU's own critical and throttling bits; and `Watch`, when a reading is worth a log line: within 10 °C of TjMax ("hot", once, said again only after cooling 5 °C below that - a CPU at the edge must not fill the log), the CPU's critical bit (once while it lasts), and cooled.
- **`arch::thermal`:** x86's reads the MSRs, and only those CPUID promises - an MSR that is not there faults. Intel only (AMD's leaf 6 bit 0 means the same, but its temperatures are in SMN registers); MSR_TEMPERATURE_TARGET only on family 6 from Nehalem (model 0x1A), where Intel has always had it. AArch64's has none (below).
- **`thermals`** (the kernel): at boot, which sensors there are (`[thermal] ...` in the log); then at each CPU's timer tick, once a second, that CPU reads its own core's sensor (a core's MSR can only be read on it), CPU 0 the package's too. The readings are kept for THERMAL_INFO; the warnings go through `kprintln`, to the serial line and the log ring's kernel side.
- **THERMAL_INFO (72)** on the system handle: a header (sensor kind, TjMax, the package's reading, where the warning starts) and a reading per CPU (`abi::thermal`). A new call and not SYSTEM_INFO grown: SYSTEM_INFO copies a fixed 11 words, and a program built before would be given more than its buffer. 72, not 70: `sched-7`, not yet merged, has 70 and 71.
- **`temp`** (with a manifest, `uses system`): `temp: package 54 °C; CPU 0 52 °C, CPU 1 54 °C, TjMax 100 °C (warned from 90 °C)`, or `temp: no temperature sensor this system can read (...)`.

## How I checked it

- **Host tests:**
  - `gui` (5 new, `idle`): blanking after the time and not before, input moving it on; the waking key, its repeat and release swallowed while another key passes; a release or the pointer waking it; never; a new time counted from now; minutes as ticks, 4 hours at most.
  - `kernel64` (5 new, `thermal`): leaf 6's bits (none for QEMU's and KVM's, ARAT alone not a sensor); TjMax's bits or 100; readings, invalid ones, never below 0; hot said once with hysteresis; critical said once while it lasts.
- **Builds:** the x86_64 kernel and ISO, the AArch64 kernel, the user programs.
- **Boots, under the test lock** (KVM), from a copy of this branch's ISO and a test disk made by its Makefile:
  - `screen-test.sh x86_64` (what `screen64-test` runs - the firmware's framebuffer, a big screen, and a virtio GPU): passed; the display says `the screen goes off after 10 minutes without a key or the pointer`.
  - **`display blank 1`** (after the second commit; a boot with a screen, from a copy of its ISO and a test disk): the shell said `display: the screen goes off after 1 minutes idle` and the display took it; 60 s later `[display] the screen is off: nothing typed or moved for 60 s`; a key, and `[display] the screen is on again`. ("1 minutes" in both lines was then made "1 minute".)
  - a boot typing `temp`: the kernel said `[thermal] no temperature sensor this kernel can read (CPUID leaf 6, Intel only)`, and `temp: no temperature sensor this system can read (an emulator's CPU, AMD's, or AArch64's)`; the next line ran (`== end ==`).

## Bugs

None found in the system. (**The kind would have collided:** 19, kept for BLANK since the first commit, is also `desktop-3`'s CRASH, pushed by Track F the same evening - two meanings for one byte once both were merged. Track F's MaK-WSL 10 gave BLANK 20; renumbered in the abi, the IDL and `abi.lock` before this branch was merged. And `display blank 1` said "1 minutes": the shell's and the display's lines now say "minute" for one.) The kernel's first build warned of three `unsafe` blocks round `__cpuid`, which this compiler's `core::arch` no longer asks for; they were taken out.

## What is still missing

- **Keeping the time:** it is 10 minutes at each start of the display, or what `display blank` or a window's Setting last said; keeping it across a restart is the settings service's, with K244's settings page - not this branch: `settings.rs` is Track D's tonight.
- **A boot test of the blanking in `test64`:** checked once by hand (above: a minute's blank, then a key). Put into `screen-test.sh` it would add a minute of waiting to every run; the shortest time the protocol can say is a minute. Left out for the test time's sake; a test-only shorter path was not added either - it would be a second way in that only tests use.
- **With the lock** (K125, "if asked"): the screen locked when it goes off - an option for later.
- **Switching off at the critical point** (K243): a clean switch-off is init's (services stopped in order, disks flushed, K149), and the kernel cannot ask init for it; editing init is not this branch's. The kernel warns; the CPU slows itself at TjMax and switches itself off at THERMTRIP. A small service that reads THERMAL_INFO and asks `init.power` to switch off would do it without changing init's code, but it needs a place in init's service order.
- **AArch64:** the device tree's `thermal-zones` (each zone a sensor's phandle and its trip points), and a driver for each kind of sensor. QEMU's `virt` has none, so nothing can be read or tested there; `temp` says there is no sensor.
- **AMD's temperatures** (the SMN registers through PCI), **ACPI's thermal zones** (`_TMP`, `_CRT`, `_PSV`, with the AML interpreter, K13), fans and slowing the CPU (K157).
- **Real hardware:** QEMU's and KVM's CPUs have no thermal sensor, so the reading path has run only in the host tests; on MaK-WSL's or a real PC's Intel CPU it is to be seen.

## Testing note

No test asserts the blanking yet (see above). `temp` prints `temp: no temperature sensor ...` in QEMU and under KVM, and the kernel logs `[thermal] no temperature sensor this kernel can read (CPUID leaf 6, Intel only)` at boot on x86_64. The display logs `[display] the screen goes off after 10 minutes without a key or the pointer` at start. Host tests: `gui`'s `idle`, `kernel64`'s `thermal`.
