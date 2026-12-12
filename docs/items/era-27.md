# Era 27 · Time and power

*Part of the work list. The rules, who is doing what now, and what waits for the user are in [`docs/who-does-what.md`](../who-does-what.md); the lanes in [`docs/lanes.md`](../lanes.md).*


**Done when**: the clock shows local time in the user's time zone, is set from the network, and stays right across a suspend; the machine suspends to RAM and resumes with its programs and devices working; the power button and the lid do what the settings say; a laptop shows its battery; and idle CPUs and devices save power. Whose it is, and when, is for the user to say. Pointed to: K13-K18 (ACPI and power), K24 (fine timers), K72 (Era 13), K83 (Era 15), K150 (Era 23).

What is right: a monotonic clock in nanoseconds from the CPU's counter (`clock.rs`), Unix time read from the RTC at boot (`rtc.rs`); powering off and resetting from user space, the `\_S5` value read from the DSDT without an AML interpreter, all of it tested on the host against a simulated chipset (`acpi` crate); PSCI on AArch64.

What is missing: **no time zones** (`localtime` is UTC, `libc/c/time.c`); no network time; the RTC read once and never written; 10 ms ticks (K24); no AML interpreter (K13), so no power button, battery, lid or suspend (K15, K17, K18); every CPU woken every tick; no device power states; no CPU frequency control.

| # | Item | Size | Notes |
|---|---|---|---|
| J103 | **Time zones**: the tz database (or the zones in use) on the disk, `TZ`, `localtime` that means local | M | First: small and seen by everyone. TZ as POSIX writes it first (the `time-zones` journal entry), then the zone files, `TZ=Asia/Kolkata`. **Done (entry 219)** |
| K156 | **Network time**: an NTP (SNTP) client service that sets the clock and writes the RTC | S | After K30 (DHCP) and K33 (UDP) **Done (entry 281)**: CLOCK_SET (the system with WRITE) writes the CMOS clock or the PL031 too; the network service asks DHCP's time server at boot, or one a net.admin program names (`timesync`). No slewing, no asking again |
| K157 | **CPU power**: idle states (C-states, `mwait`; WFI on AArch64) and frequency (P-states) chosen by a user-space policy | M | With K72 and K24 Not built overnight: QEMU has no C- or P-states (entry 252) After K13 (`devices-acpi-2`): the C-states are ACPI's `_CST`; still none in QEMU (entry 314). **First step on branch `cst-1`** (journal NNN-cst-1): `devices::acpi_cstate` reads each processor's `_CST` and `power` says the states; QEMU given some by a fake SSDT. Step 2's call on branch `idle-states-1` (journal NNN-idle-states-1): `IDLE_STATES` on `system.power`, checked and published lock-free; power hands the table over. Left: the idle loop using them (Track A), per-CPU tables, `_CSD`, P-states |
| K158 | **Suspend and resume** end to end: services told before and after, devices saved and restored, the clock corrected | L | Is K18, after K13 and K83 Not built overnight (entry 264) |
| K159 | **Power button, lid and battery** as events a power service hands to whoever asked (the desktop shows them; the settings say what they do) | M | After K13; is K15 and K17 Not built overnight: needs K13 (entry 264) **Built on branch `power-events-1`** (journal NNN-power-events-1): `power.watch`, served by init - any program whose manifest uses it is told the state, then the button, lids, source, charge (steps of 5, and 10% and 5%), suspend and wake, thermal trips (`taaj::power_watch`, `powerwatch`). Left: the desktop's indicator. The lid's action as a setting: settingsd's `power.lid`, read at power's start and watched, on branch `lid-setting-1` (journal NNN-lid-setting-1); the button's as `power.button`, and settingsd watched again after a restart, on `power-setting-2` (journal NNN-power-setting-2) |

### Added 2026-12-09: the user's comparisons with other systems (for later)

| # | Item | Size | Notes |
|---|---|---|---|
| K243 | **Temperature** (the user, 2026-12-09: for later): ACPI's thermal zones (after K13) and the CPU's own sensors (x86's thermal MSRs; the device tree's thermal zones on ARM): fans controlled, the CPU slowed when hot (with K157), a clean shutdown before the critical point, and the temperatures in K227's `sysinfo`. **First of these:** the others save battery, this one keeps a machine safe | M | In `devices`'s lane (`docs/lanes.md`) |
| K244 | **The screen off when idle** (the user, 2026-12-09: for later): after some minutes without a key or the pointer, the display blanks and the screen is told to sleep (DPMS, or the GPU's own, K217), and wakes on the first key; with the lock (K125) if asked; the time in `settings` | S | In `devices`'s lane (`docs/lanes.md`) |
| K245 | **Hibernate** (the user, 2026-12-09: for later): memory written to disk (through swap, entry 307 - encrypted, entry 313), power off, and the next boot resumes it (the loaders, K132's kernels); after K18's suspend, sharing its device-state saving (K83) | L | In `devices`'s lane (`docs/lanes.md`) |
| K246 | **Power profiles** (the user, 2026-12-09: for later): battery saver, balanced, performance - each a choice of CPU speed (K157), deep sleep, screen and device timeouts; switched by hand or when on battery (K17) | S | In `devices`'s lane (`docs/lanes.md`) |
| K247 | **Measuring power** (the user, 2026-12-09: for later): the CPU's energy counters (Intel's RAPL, AMD's), the battery's rate (K17), and each program's share by its CPU time and wake-ups, in `top` and `sysinfo` (as powertop) - each power item then says what it saved | M | In `devices`'s lane (`docs/lanes.md`) |
