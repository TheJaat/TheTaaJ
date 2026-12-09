# Where a boot's time goes, again, and the self-tests only when asked for (boot-5, K259 steps 1-2)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-09. K259's first two steps (`docs/items/era-21.md`). Measured on MaK-WSL (KVM and TCG), while other branches were building on the same host: the numbers are medians of three boots, and single boots vary by up to a second.*

## What was missing

Boot time was last measured in entry 144 (K23, late November): the kernel's first line at 0.50 s and the shell at 3.2-3.3 s under KVM, by BIOS only. Never since, never to the desktop, never by UEFI. Since then the kernel has gained self-tests - about twenty-four `[selftest]` lines at every boot, some of them starting programs of their own - and nobody had looked at what they cost.

## What was done

**Step 1: the timeline** (`tools/boot-timeline.py`, K23's tool, extended):
- Boots the PC's ISO by BIOS, or by UEFI (`--uefi`, OVMF), under KVM or TCG (`--accel`), or the AArch64 kernel (`--arch aarch64`, QEMU's `-kernel`, its command line with `--append`).
- Every serial line is stamped by the host as it appears, as before. New: the milestones - the loader's first line, the kernel's (`Hello from TheTaaJ!`), the last self-test, `[kernel] boot done`, the window server's first frame (`[display] painted`), init's `started: ...` line and `[shell] ready` - and, with `--runs N`, each one's median over N boots.
- Also new: each self-test with the time since the line before it, and when each program first spoke after the kernel was done - init's services on one line of time.
- **`make boot-timeline`**: three BIOS boots, three UEFI boots, and three UEFI boots of a copy of the ISO whose `menu.cfg` gives the kernel `selftest=quick` (below), each with a test disk, as `boot64-test` boots. `BOOT_TIMELINE_ARGS="--accel tcg"` emulates. A measurement, nothing checked: not in `test64`.

**Step 2: the self-tests only when asked for** (`kernel64/src/selftest.rs`, `main.rs`):
- A new kernel option, **`selftest=quick`**: the memory checks and the timer's still run (25 ms together, and a machine whose memory or tick is wrong should stop before anything starts). The rest - threads, CPUs, idle CPUs, wake-ups, memory pressure, the serial interrupt, programs, IPC, files, kill, and AArch64's first disk - are left out, and the kernel says so in one line: `[kernel] self-tests: the quick ones only (selftest=quick) - ...`. That line is not a `[selftest]` line, so nothing counting those mistakes it for one.
- **The default is every self-test, as before.** The directive's first choice was the other way round - quick by default, and the tests' boots asking for `selftest=all` - but the tests cannot ask: they boot an ISO, and stage 2 (the BIOS loader) gives the kernel no command line but A/B's `slot=` from `boot.state`; the UEFI loader gives one only from a `menu.cfg`, which the tests' ISO has none of. Making the tests' boots carry a line would mean a menu (and its wait) in every UEFI test and a new way into stage 2. So one kernel serves both: no option, every check (the tests, unchanged); `selftest=quick` on a menu's line, AArch64's `bootargs`, or a line edited at the menu (`e`), a boot for use.
- Read in `options()`, with `aslr=off`, before the first self-test on both architectures (the PC's command line is read in `report`, AArch64's from the device tree, both before `selftest::run`).

## What it showed

Under KVM, 4 CPUs, 512 MiB, a test disk (seconds since QEMU started; medians of three):

| | loader | kernel | self-tests end | boot done | desktop | shell |
|---|---|---|---|---|---|---|
| BIOS, every self-test | 0.20 | 0.82 | 6.76 | 6.99 | 7.04 | **7.16** |
| UEFI, every self-test | 1.46 | 2.06 | 7.91 | 8.09 | 8.12 | **8.19** |
| UEFI, `selftest=quick` | 1.12 | 1.71 | 1.95 | 2.21 | 2.28 | **2.32** |

Emulated (TCG), the same (single boots varied by up to 5 s: other branches were building):

| | loader | kernel | self-tests end | boot done | desktop | shell |
|---|---|---|---|---|---|---|
| BIOS, every self-test | 0.14 | 0.53 | 8.53 | 8.58 | 8.74 | **8.94** |
| UEFI, every self-test | 3.58 | 4.12 | 13.69 | 13.85 | 14.10 | **14.35** |
| UEFI, `selftest=quick` | 4.74 | 6.63 | 7.10 | 7.93 | 9.29 | **9.58** |

From the kernel's first line to the shell: **6.1 s with every self-test, 0.6 s without** under KVM (UEFI); 10.2 s and 2.9 s emulated (the median boots; the fastest quick one took 1.7 s). Since entry 144 the shell had moved from 3.3 s to 7.2 s (BIOS, KVM), and the self-tests are why.

Where the self-tests' six seconds go (KVM, BIOS; from the timeline's list):
- **the file service's** (`selftest::files`): fs is asked to stall twice, "answering nothing for 100 ticks", to prove a stalled service is survived - **2.0 s**, by design;
- **IPC's** (`selftest::ipc`): `echoc` builds and destroys a chain of 2000 nested channels, twice - **1.1 s**;
- **wake-ups and idle CPUs** (`selftest::wakeups`): 0.8 s and 0.5 s of measuring;
- `smp` 0.3 s, the timer 0.15 s, threads 0.1 s; the programs' own (`user`, `kill`) the rest.

**Init's part is small** - from `[kernel] boot done` to `[shell] ready`: 0.19 s under KVM (BIOS), 0.11 s (UEFI, quick), 0.36 s emulated. The window server paints its first frame 0.05 s after the kernel is done; init has started all twenty-one services 0.08 s after; every service has spoken within 0.17 s. **The firmware and loader are the next biggest**: OVMF takes 1.1-1.5 s before TheTaaJBoot's first line under KVM (the BIOS 0.2 s); stage 2 reads the kernel in 0.6 s (BIOS, KVM; `[stage2] kernel read` to `kernel loaded`, 1.1 s in one boot).

**For TheJat-WSL (init's order, K259 steps 3-4), measured findings:**
- Starting services in parallel would save at most what init takes now: about 0.1-0.2 s under KVM (`boot done` to `shell`). Worth doing for real hardware, where a driver may wait on its device, but not where the time is today.
- DHCP does not hold up the shell now: in a quick boot `[shell] ready` came at 1.93 s and DHCP's address at 2.89 s. The 1.5 s of K259's step 4 is not on the path to the shell or the desktop in these boots.

## How it was checked

- `make boot-timeline` and `make boot-timeline BOOT_TIMELINE_ARGS="--accel tcg"`, the tables above. Each `selftest=quick` boot printed `self-tests: the quick ones only (selftest=quick, K259)` under the command line and the one `[kernel] self-tests:` line, and its only `[selftest]` lines were memory's seven and the timer's two.
- A `selftest=quick` boot (UEFI, KVM), every line stamped: `self-tests: the quick ones only (selftest=quick, K259)` under the command line; memory's seven and the timer's two `[selftest]` lines, nothing else; the `[kernel] self-tests: the quick ones only` line; `[shell] ready` at 1.93 s; DHCP's address (`[net] the address is DHCP's`) at 2.89 s, a second after the shell.
- The tests whose checks look for `[selftest]` lines, under the test lock: `smp64-test`, `boot64-test`, `boot64-uefi-test` and `aarch64-test` pass (392 s, 696 s, 662 s, 549 s). Run on `sysinfo-1`'s tree, which is this branch and more: the lock's queue was long, and one run covered both.

## Bugs

None found: the kernel's change built, and the checks above passed at their first run.

## For the user

- **Which ordinary boots get `selftest=quick`** - the installed disk's `menu.cfg`, `make run64`, the stick - is the user's decision for the morning. Until then every boot runs every self-test, the default and the safe choice: the boot tests rely on their `[selftest]` lines.

## What is left

- K259 steps 3-6: services in parallel and DHCP in the background (init's, TheJat-WSL's - the findings above say they are small today), programs started faster (K212), and a real PC's time (K1-K4).
- Whether ordinary boots get `selftest=quick`: the installed disk's `menu.cfg` (`install`'s `/boot/menu.cfg`), `make run64`, and the stick. Each needs a menu with a line, and none has one yet: the user's choice, as the tests stay as they are either way.
- The firmware: OVMF's 1.1-1.5 s is QEMU's; a real PC's own firmware time is K23's other half.

## Testing note

- `make boot-timeline`: the three tables' rows (BIOS, UEFI, UEFI with `selftest=quick`), each with the loader, kernel, self-tests, boot done, desktop, services and shell. The quick row's shell should be about 2.3 s under KVM, the others 7-8 s.
- `python3 tools/boot-timeline.py build/image64.iso --disk build/boot-timeline.disk`: one BIOS boot, every line stamped, the biggest gaps, each self-test's time and each service's first line.
- `make boot64-test boot64-uefi-test smp64-test aarch64-test`: pass, as before (the default boot runs every self-test).
