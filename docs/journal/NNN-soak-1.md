# A soak test, faults at random moments, and the same faults on Linux (soak-1)

*Journal entry #NNN · soak-1, written on TheJat-WSL, 2026-12-09, the first step of K213, K214 and K215 (the user's items of 2026-12-09, worked by TheJat-WSL as agreed in the mailbox). Stacked on lanes-1.*

## Why

The boot tests check that each part works once, at moments chosen by hand: kill64-test kills each disk driver three times at fixed points of killcheck's writes, and the power tests cut the power where their scripts say. Nothing kept one machine busy for long, nothing chose the moment of a fault at random, and nothing compared how TheTaaJ comes back with how Linux does. The user asked for all three: K213 a soak test, K214 faults injected at random times, K215 the same failures on Linux. This entry is their first step: three harnesses, each run short tonight, and the first numbers.

## What it is

- **`tools/taajmachine.py`**: one TheTaaJ machine in QEMU, driven as a person would drive it, and shared by the two harnesses below.
  - It boots the CD and a test disk (virtio, as kill64-test does).
  - It types lines through QMP key events (the names of `key-names.py`), and reads in the serial log what a line said: the output between the shell's `[shell] line: "..."` and `[shell] ran "..."`. A line with no `ran` within its time is a stall: the CPUs' registers are written next to the log.
  - It reads `mem`, `ps` and `uptime`, and cuts the power (QEMU killed).
  - It checks a disk image once the machine is off: `tfstool fsck` clean, and every file killcheck said was acked exactly as written (`tfstool get`, compared byte for byte with killcheck's contents).
- **`tools/soak.py`, `make soak64` (K213)**: one boot kept busy for `SOAK_MINUTES` (10 by default) with a mixed load, chosen at random (`SOAK_SEED`):
  - **files**: `write`, `append`, `cat`, `wc` and `rm` on the disk, and `with files killcheck write` and `check` of three 8 KiB files each time;
  - **programs**: `run hello`, `ls` and `primes`;
  - **the network**: `tcpecho` on a loopback port in the background, `tcpsend` to it, and the echo checked.

  Every minute (`--sample`) it reads `mem`, `ps` and `uptime`. The run fails on:
  - a stall, a panic or a CPU exception;
  - a service restarted;
  - a line's output wrong;
  - the disk filling;
  - an acked file not on the disk as written once the machine is off;
  - growth: the kernel heap above its level after the first quarter by 512 KiB, used memory by 16 MiB or channels by 8, while still growing; a service holding 8 more handles than it did; programs left running; more processes at the end than at the start.

  LOG.report has a table of the samples, among them the guest's clock against the host's, in ppm.
- **`tools/faults.py`, `make faults64` (K214)**: `FAULTS_RUNS` boots (20 by default). Each run, chosen by its seed:
  - `with files killcheck write` writes 300 files of 8 KiB in the background;
  - the run's one fault comes once a random number of them (below half) are acked, and up to 50 ms more. For the disk driver, the fault is its Nth write, armed before the writes, so the guest times it.

  The faults:
  - **service**: a running service, chosen from `ps`, killed (`kill PID`);
  - **disk**: the disk driver crashed during its Nth write (`disk crash N`, N up to 400);
  - **power**: QEMU killed;
  - **memory**: `bigmem big`, which touches 3 GiB on a 512 MiB machine;
  - **display**: the terminal or the window manager crashed.

  A run recovered when all of these hold:
  - the machine answers within 60 s: `echo`, and `ls` from the disk;
  - nothing panicked;
  - killcheck ended;
  - every acked file is on the disk as written, and the volume is clean.

  After a power cut, the disk is checked on the host, then booted again until the shell answers. A fault that came after the writes had ended is counted "missed", not "recovered". Each run's seed is `SOAK_SEED`+R, so a failed run can be repeated alone.
- **`tools/linux-faults.py`, `make linux-faults` (K215)**: the same service kill, power cut and memory starvation done to Linux, on this PC and offline. The guest:
  - **the kernel**: WSL's own (6.6.87.2, from `C:\Program Files\WSL\tools\kernel`, copied once), which has the PIIX disk, ext4 and the serial console built in;
  - **the rest**: an initramfs that the harness writes itself (newc cpio: a static busybox, already on this PC, and an `/init` script), and an ext4 disk made by `mkfs.ext4`;
  - **the machine**: 512 MiB, two CPUs and KVM, as TheTaaJ's runs have.

  `/init` runs a writer as killcheck writes: 30 files of 8 KiB, each written, fsync'd with its directory, and only then said. It keeps the writer running as TheTaaJ's init keeps a service: if the writer dies, it starts again from the first file not acked.
  - **The fault's moment**: Linux writes a file here in about 2.5 ms, too fast for the host to time a fault from the log. So the writer marks the moment at the chosen ack, and `/init`, spinning on the mark, gives the fault after up to 2.5 ms of jitter.
  - **The power cut**: the guest's own reset (sysrq `b`: no sync, no unmount), after which QEMU (`-no-reboot`) ends.
  - **The acks and the cut's line**: said through `/dev/kmsg`, which reaches the serial port before the write returns. A tty's buffer is lost at a reset.
  - **The checks**: e2fsck (the journal replayed after a power cut, then nothing more to fix), and `debugfs cat` of every acked file.
  - **Space**: a run's disk and logs are deleted unless it failed, and so are the soak's and faults.py's. The soak stops if its serial log passes `--log-limit` MiB (64).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How the harness drives TheTaaJ | QMP key events, and the output read from the serial log between the shell's `line` and `ran` markers | A serial shell: there is none; the shell reads the keyboard. A test program on the disk that makes the load itself: then the shell, init's starting of programs and the registry would not be in the soak |
| One driver for both harnesses | `tools/taajmachine.py` | Each harness its own: the stall, power-cut and disk checks would drift apart |
| When a fault comes | After a random number of acked files; on Linux, timed in the guest. The disk crash is armed before the writes | A random number of seconds: the two systems write at very different speeds (Linux 30 files in 80 ms here), so the same seconds are different points of the writes. The first runs showed it: 10 of 10 of TheTaaJ's faults and 2 of 3 of Linux's came after the writes had ended |
| A fault that missed | Counted "missed", apart from "recovered" | Counted as recovered: it tested nothing |
| What a power cut is | TheTaaJ: QEMU killed (SIGKILL). Linux: its own sysrq reset. Both disks `cache=unsafe` | QEMU quit: it flushes. Both ways, what QEMU was given is in the image and nothing else: a disk without a write cache. A disk whose cache loses writes is not modelled (Not done) |
| What "recovered" means | It answers (`echo`, and `ls` from the disk), nothing panicked, every acked file is as written, and the volume is clean | Only "the machine answers": a recovery that loses acked data is not one |
| Growth limits | Above the first quarter's level, and still growing | A fixed ceiling: the first minutes fill caches, which is not a leak |
| The disk for soak64 and faults64 | 64 MiB (`SOAK_DISK_BLOCKS`, a sparse file) | The 12 MiB test disk: about 1 MiB is free, and logd's system log filled it in 11 minutes of soak (Bugs) |
| The Linux guest | WSL's kernel, a busybox initramfs written by the harness, ext4 | A distribution's image: a large download, which the user ruled out |
| The Linux "service" | A writer process that `/init` restarts | systemd: not in an initramfs, and a large download. What is compared is the restart and the data, which a shell loop shows |

## Bugs

Two found in TheTaaJ, neither in my lanes, so neither is changed here. Both are written as reports for MaK-WSL.

### 1. TheTaaJ's clock runs slow, by 0.03% to 10.8% (`kernel/kernel64/src/arch/x86_64/apic.rs`, `arch/`: MaK-WSL's)

`apic::calibrate` measures the TSC against the PIT over a 10 ms window. Under KVM, its estimate is always high, so the kernel's seconds are long:

- The soaks' guest clock fell behind the host's steadily from sample to sample: by 1868-1953 ppm in the 3-minute trial (6.8 s an hour), and by 680-810 ppm in the 14-minute soak.
- Each boot's error is the drift exactly. The trial's boot measured 3077811800 Hz, 1892 ppm above the host's TSC of 3071999000 Hz (`dmesg | grep 'tsc: Detected'`). The 14-minute soak's measured 3074073600 Hz, 675 ppm above (drift -690).
- Across 358 x86_64 boot logs in this PC's trees, the estimate was at least 270 ppm high, 1416 ppm in the median and 10.8% at worst, with 9 boots over 1%. The worst boots are those made while the PC was loaded: the vCPU is not run for part of the window, so the PIT's 10 ms ends late.

To reproduce it:

1. `make soak64 SOAK_MINUTES=3`. The drift column of `build/soak64.log.report` is negative and steady, from -600 to -2000.
2. `grep -a 'time is counted from here' build/soak64.log` gives the measured rate. Compare it with the host's `dmesg | grep 'tsc: Detected'`: the ppm difference is the drift.
3. Across many boots: `grep -aoh 'counted from here at [0-9]* Hz' ~/Projects/*/build/*.log`.

Possible fixes, for MaK to choose:

- Have QEMU state the rate: given `-cpu host,+invtsc` or `tsc-frequency=`, KVM answers leaf 0x4000_0010, which `stated_frequencies` already reads under VMware.
- Use kvmclock.
- Use a longer window, or the median of several.
- Correct the estimate against the CMOS clock after a few seconds.

### 2. logd's system log fills a small disk (`user/src/bin/logd.rs`: a service of MaK-WSL's)

logd keeps up to `FILE_MAX` (1 MiB) in `/var/log/system.log`, and 1 MiB more in `system.log.1`, however little room the disk has. The test disk (12 MiB) has about 1 MiB free after the packages are installed.

In the first 14-minute soak, `system.log` reached 438851 bytes. At minute 11, every write on the disk began to fail with "the file system is full": killcheck's, append's and logd's own ("[logd] could not write /var/log/system.log").

TaajFS did right: each write was refused and said so, and nothing acked was lost. A later killcheck write that was refused left its file empty, which is what a refused rewrite does. But on a small or nearly full disk, the system log takes the last free space and every program's writes fail.

To reproduce it:

1. Run `make soak64 SOAK_MINUTES=14 SOAK_DISK_BLOCKS=3072`.
2. Run `grep -a 'file system is full' build/soak64.log`: the first such line comes after about 11 minutes.
3. Run `tools/tfstool-rs/target/release/tfstool ls build/soak64.log.disk var/log`.

A fix could cap the log by the free space as well (for example, never leave less than 10% free), or rotate early when a write is refused.

### Harness bugs, found by the first trials and fixed before this entry

- A bare `killcheck` writes to the in-memory files ("killcheck: started without the file service"). kill64-test runs `with files killcheck`, and so do these harnesses now.
- `hello` ends with code 42 on purpose, and `primes` takes no argument.
- A killcheck set written again replaces its earlier files: the soak now checks only a set's last write (kc0 was "lost" only because a later, refused rewrite emptied it).
- The faults' moments: see Design decisions (the first runs all "missed").
- On Linux, the power cut's line and the last acks were lost in the tty's buffer at the reset (one run reported "the moment never came"). They now go through `/dev/kmsg`.
- The reboot's time after a power cut counted the wait for the test lock (one run showed 506 s). It is now timed from QEMU's start.

## How I checked it

Each was run tonight, every boot under `flock /tmp/taaj-test64.lock`, with `nice -n 19`.

**TheTaaJ's faults: `make faults64 FAULTS_RUNS=10`. 10 of 10 recovered, none missed.**

| run | fault | acked | restarts | answered, s | verdict |
|---|---|---|---|---|---|
| 0 | disk crash 292, armed | 300 | 2 | 0.8 | recovered |
| 1 | kill fs (the file service) after 23 acked | 300 | 0 | 0.9 | recovered |
| 2 | disk crash 304, armed | 300 | 2 | 0.8 | recovered |
| 3 | disk crash 156, armed | 300 | 2 | 0.8 | recovered |
| 4 | display crash terminal after 65 acked | 300 | 1 | 0.9 | recovered |
| 5 | display crash wm after 20 acked | 300 | 1 | 0.9 | recovered |
| 6 | power cut after 38 acked | 52 | - | 8.3 (boot to answer) | recovered |
| 7 | disk crash 190, armed | 300 | 2 | 0.8 | recovered |
| 8 | bigmem big after 95 acked | 300 | 0 | 0.9 | recovered |
| 9 | display crash terminal after 8 acked | 300 | 1 | 0.9 | recovered |

"Answered" is the time for `echo` and `ls` to run after the fault, keys included. After a power cut, it is the time from QEMU's start to that answer.

**Linux's faults: `make linux-faults FAULTS_RUNS=12`. 12 of 12 recovered, none missed.**

| run | fault | acked | back, s | verdict |
|---|---|---|---|---|
| 0 | writer killed after 18 acked | 30 | 0.00 | recovered |
| 1 | writer killed after 2 acked | 30 | 0.00 | recovered |
| 2 | writer killed after 18 acked | 30 | 0.00 | recovered |
| 3 | writer killed after 9 acked | 30 | 0.00 | recovered |
| 4 | memory starved after 8 acked | 30 | 0.54 | recovered |
| 5 | memory starved after 26 acked | 30 | 0.74 | recovered |
| 6 | power cut after 4 acked | 4 | 0.90 (boot to alive) | recovered |
| 7 | writer killed after 11 acked | 30 | 0.00 | recovered |
| 8 | power cut after 19 acked | 19 | 1.00 | recovered |
| 9 | memory starved after 1 acked | 30 | - | recovered |
| 10 | power cut after 27 acked | 28 | 1.00 | recovered |
| 11 | power cut after 8 acked | 9 | 1.00 | recovered |

"Back" is the time from the fault to the restart (the uptime's 10 ms steps), or until the OOM killer ended the memory eater. In run 9, the eater's end line was not found in the log, so it has no time. After a power cut, the acked count is the cut's point, or one more (the write in flight was acked). Every acked file was on the disk, and e2fsck found nothing beyond the journal's replay.

**Side by side** (one PC, the same 512 MiB, two CPUs and KVM, and the same `cache=unsafe` disk):

| | TheTaaJ | Linux 6.6 (WSL's kernel, busybox, ext4) |
|---|---|---|
| Service killed mid-write | the file service itself killed: answered in 0.9 s, all 300 files as written | the writer killed: restarted within 10 ms, all 30 files as written |
| Disk driver crashed mid-write | 4 of 4: two restart lines in init's log each, answered in 0.8 s, no acked write lost | no equal: Linux's driver is in the kernel |
| Power cut mid-write | 1 of 1: the volume clean, every acked file there; boot to answer 8.3 s | 4 of 4: the journal replayed, every acked file there; boot to alive 0.9-1.0 s |
| Memory starved | 1 of 1: after `bigmem big`, answered in 0.9 s, all 300 files as written | 3 of 3: the OOM killer ended the eater in 0.5-0.7 s |
| Display crashed | 3 of 3: restarted, answered in 0.9 s | no desktop in the guest |

The boot times are not comparable as they stand. Linux boots its kernel and an initramfs directly (`-kernel`), with no firmware and no services. TheTaaJ boots from a CD through the firmware and starts 23 processes before its shell.

**The soak: `make soak64 SOAK_MINUTES=14`. It held: no stall, restart, wrong data or leak.**
- 239 steps: 79 of files, 75 of programs, 85 of the network.
- Used memory stayed at 34-35 MiB, processes at 23, threads at 27 and channels at 100.
- The kernel heap went from 508 KiB to 567 KiB. That is 59 KiB, under the 512 KiB limit, but it was still rising slowly in the last quarter. Too short a run to call it a leak or not: the long run will tell.
- Handles at the end were as in the 3-minute trial, to the handle: init 220, keeper 185, registry 44 and fs 18.
- The clock drift was -680 to -810 ppm (Bugs, 1).

Earlier trials: a 3-minute soak held (52 steps). The first 14-minute soak failed on the full 12 MiB disk (Bugs, 2), which is why the disk is now 64 MiB.

**The rest**: the build (`iso64 cprogs64 libc64 tfstool-rs`) and `make kernel64-test` passed (1569 tests in 77 suites, none failed). `python3 tools/lanes-check.py` reported "every open item is in one lane".

## How long each ran, and what a full run needs

| | Tonight | A full run |
|---|---|---|
| Soak (K213) | 14 minutes, one boot (the lock's 15-minute limit) | 24-72 hours: `make soak64 SOAK_MINUTES=1440`, on a machine of its own (`SOAK_LOCK` unset). The serial log grows about 12 KB a minute (17 MiB a day), under the 64 MiB cap; the 64 MiB sparse disk is deleted if the run held |
| TheTaaJ faults (K214) | 10 runs, about 1-2 minutes each | Hundreds: `make faults64 FAULTS_RUNS=500`, about 10-15 hours. Every boot takes the lock on its own, so it can share the PC with the boot tests |
| Linux faults (K215) | 12 runs, about 5 s each | `make linux-faults FAULTS_RUNS=500 LINUX_KERNEL=... BUSYBOX=...`, under an hour |

## Not done

- **The long runs**: see the table above.
- **The desktop in the soak.** The load runs through the terminal, which the window manager draws, but no window is opened, moved or closed. The harness has no mouse yet: QMP could send one, with `input-send-event` and `abs` events.
- **The disk pulled mid-write.** It needs QEMU's `device_del` of the virtio disk, and the driver's answer to a device that left. Not written yet.
- **A disk whose write cache loses writes at the cut.** With `cache=unsafe`, everything QEMU was given is kept. A test that drops the last unflushed writes needs a block filter, such as a qemu-nbd backend that holds writes until a flush. With it, TaajFS's flushes would be tested, not only the order of its writes.
- **Windows.** K215 asks for the same faults on Windows too. Hyper-V is here, but a Windows guest is a large download.
- **More Linux faults.** The disk driver crash and the display crash have no Linux equal: Linux's drivers are in the kernel, and the guest has no desktop.
- **Leak limits learned from long runs.** The limits are set by hand from short runs. A 24-hour run will show what normal growth is, the kernel heap's first.
- **Fair boot times.** For TheTaaJ against Linux, both need to boot the same way: both from a disk through the firmware, or both with `-kernel`.

## Testing note

- New tests, not in test64 (minutes to hours each): `make soak64`, `make faults64` and `make linux-faults`. They were run tonight as above.
- `python3 tools/touched-parts.py origin/lanes-1` names boot64-test and aarch64-test, which it names for every branch. Both were run under the lock, one after the other: "boot64-test passed" and "aarch64-test: all passed".
