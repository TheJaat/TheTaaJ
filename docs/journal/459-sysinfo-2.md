# What the machine is, as files: /proc/cpuinfo, /proc/devices and /proc/version (sysinfo-2)

*Journal entry #459 · sysinfo-2, written on TheJat-WSL, 2026-12-09, in the night the user asked for all of the day's items to be worked. K227's `/proc` part, which the row gives to the files lane. Stacked on MaK-WSL's sysinfo-1, whose `machine_info` call (74) it reads.*

## Why

K227 asks that TheTaaJ say what machine it runs on. MaK-WSL's sysinfo-1 gave the kernel a call that says it, `machine_info`, and three programs that show it: `sysinfo`, `lsdev`, the About page. `/proc` still said only `processor : N` for each CPU, had no devices, and did not say which build was running. A script that reads `/proc/cpuinfo`, as scripts do on Linux, found nothing to read.

## What it is

All in `fileserver/src/proc.rs` (the store, tested on the host) and `user/src/bin/proc.rs` (the service).

- **`/proc/cpuinfo`** is made from the kernel's `machine_info` text, for each CPU:
  - **On a PC:** `vendor_id`, `cpu family`, `model`, `model name`, `stepping`, `cpu MHz` (the top speed SMBIOS gives, `cpu.max_mhz`; left out when not given), `cache size` (the biggest), `siblings` (the CPUs) and `cpu cores` (the CPUs over the threads a core).
  - **On ARM:** `model name` (the kernel's name for the part: `Arm Cortex-A72`), then `MIDR_EL1`'s `CPU implementer`, `CPU architecture`, `CPU variant`, `CPU part` and `CPU revision`, as Linux prints them.
  - **Both** get a `caches` line of the kernel's cache lines.
  - A kernel that does not answer leaves the CPUs' numbers, as before. A name the kernel has none for is `unknown`, not made up.
- **`/proc/devices`:** one line per PCI function the kernel found, tab-separated: address, `vendor:device`, class, the driver with its process id in brackets (`-` for none), and what it is in words. The words are `abi::machine`'s, the same as `lsdev` says. A kernel that does not answer is an error the reader sees, not an empty list.
- **`/proc/version`:** `TheTaaJ 0.6 (TheTaaJ COMMIT, TheKernel COMMIT, built DAY) MACHINE`.
  - It holds the same commits and day `sysinfo` shows: the Makefile's `TAAJ_COMMIT`, `TAAJ_KERNEL_COMMIT` and `TAAJ_BUILD_DATE`, through sysinfo-1's `taaj::build!` and `taaj::machine::RELEASE`.
  - Anything not known, or not in its form (a commit with a space, a day not `YYYY-MM-DD`), is `unknown`. A script can then split the line the same way every time.
- **The service asks `machine_info` at each read**, like every other file here: a device's driver can end.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where `/proc` learns what the machine is | The kernel's `machine_info`, which `sysinfo` reads | The service asking CPUID itself, as my first version of this branch did: a second description that could disagree with `sysinfo`'s, and nothing at all on ARM, where a program cannot read MIDR. Dropped when sysinfo-1 came (MaK-WSL's mailbox 19) |
| `/proc/devices`' contents | PCI functions and their drivers | Linux's device numbers: TheTaaJ has none, and the row asks for the devices and their drivers |
| `/proc/devices`' layout | Tab-separated columns, the words last | Spaces: the words have spaces in them, and `cut -f` should work |
| A kernel that does not answer | cpuinfo the numbers only; devices an error | devices empty: a reader would take it as "no devices" |
| `/proc/version`'s values | The ones `taaj::build!` bakes in | The Makefile exporting values of its own: two sets of names for the same thing |
| Reading `machine_info` | Its own few lines in the service | `taaj::machine::Machine::read`: it keeps the text private, and sysinfo-1's files are not to be changed here; asked of MaK-WSL (below) |
| Chapter 18 | Its section 12 (`/proc`, entry 188's) brought up to date; MaK-WSL's section 14 untouched | Leaving section 12 as it was: its quote of `proc.rs` would point at the wrong lines |

## Bugs

1. **The host tests read only 256 bytes of a file.** Evidence: a described cpuinfo compared cut short in my first version. Cause: the tests' `read_all` asked once with a 256-byte buffer. That was enough for every file before, but not for a described CPU. Fix: `read_all` reads in pieces at growing offsets, as a client does. Proof: the tests compare both CPUs' whole text.
2. **Found in review: checks only on x86 would have failed the ARM boot test.** handles-test.sh counts the `check(` lines in `proc.c` and expects `proc: N checks, all passed`. Fix: each new check runs on both CPUs, each with what is true there. ARM has MIDR's lines and nothing of x86's; a PC has CPUID's lines and its host bridge at `00:00.0`. Proof: both boot tests (below).
3. **Found in review: sysinfo-1's day for an unknown build is `on an unknown day`**, which in `/proc/version`'s line would have read `built on an unknown day`. A script splitting on spaces would get a different number of words. Fix: anything not in its form is `unknown`. Proof: `a_version_is_one_line_a_script_can_split`.

## How I checked it

- `cd fileserver && cargo test --release`: 90 tests pass. 4 are new, and two old ones check more:
  - cpuinfo from the text QEMU's PC and QEMU's ARM machine gave sysinfo-1, including two threads a core and an ARM part with no name;
  - devices, with a driver and without, a vendor with no name and an unassigned class;
  - version's line with odd values, and cache sizes in KiB and MiB;
  - a kernel that would not say.
- `make handles64-test aarch64-handles-test`, under the test64 lock: `proc.c` makes 36 checks, 9 of them new:
  - version and devices are listed;
  - cpuinfo has a model's name, then the maker and family (PC) or MIDR's implementer and part (ARM), then CPUs and cores (PC) or nothing of x86's (ARM);
  - devices has five columns a line, and on a PC the host bridge first;
  - version says `uname`'s release, both commits, the day and the machine.

  The shell's `cat /proc/version` must print the release, both commits, the day and the CPU's name.
- The boot tests `tools/touched-parts.py` chose.
- `make user64` builds with no warnings. `doc-check` finds no problem that was not on sysinfo-1.

## Not done

- **`df`.** The file service has no request that says a volume's free and used space. It is the files lane's own: a request in `fileserver`'s protocol and the IDL, libc's `statvfs` (ENOSYS today) answering from it, and `df`. It is a branch of its own, after this one.
- **USB devices in `/proc/devices`:** only the `usb` driver knows what is behind each port (sysinfo-1's Not done).
- **The speed a CPU runs at now:** `cpu MHz` is SMBIOS's top speed, which is what Linux shows too on a machine that does not change its speed. TheTaaJ does not change it yet (K157).
- **K227's rows** (`docs/items/era-22.md`) are not changed here: sysinfo-1 changed that file, and this branch changes none of its files. The row's `/proc` part is done with this entry.

## For MaK-WSL

- A `Machine::text()` (or `Machine::read` giving the text) in `user/src/machine.rs`, and the service's loop can go.
- `cpu.max_mhz` and `cpu.socket_name` are written by the kernel but not in `abi::machine`'s list of keys.
- `TAAJ_BUILD_DATE` is the day of the build (`date -u`). The same source built on two days makes two different images; the commit's date (`git log -1 --format=%cs`) would not.

## What I learned

- When two lanes need the same facts, the one place they come from is worth more than either lane's own way of finding them. My CPUID reader worked and was tested, and it was still right to drop it when the kernel's call arrived: `/proc/cpuinfo` and `sysinfo` now cannot disagree.

## Testing note

- `cd fileserver && cargo test --release`: "90 passed".
- `make handles64-test`: "handles64-test passed", and "/proc (x86_64): 36 checks of uptime, meminfo, cpuinfo, stat, PID/status, self, exe and fd, version, devices and cpuinfo's description (K227), and the shell's cat /proc/uptime and /proc/version".
- `make aarch64-handles-test`: "aarch64-handles-test passed", with the same line for aarch64.
