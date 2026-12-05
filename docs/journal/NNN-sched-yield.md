# A yield gives the CPU away again, three faults on main, and a race in the log test (sched-yield)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. Branch `sched-yield`, from `main`; queued first in the night test, so that every branch after it is tested with it. Found by `dma-noncoherent`'s test64.*

## Why

`dma-noncoherent`'s `make test64` (2026-12-04, early morning) failed 11 parts. Eight were on AArch64, and their boots stopped in the kernel's own self-test:

```
*** KERNEL PANIC: panicked at src/selftest.rs:289:5:
assertion `left != right` failed: yield did not hand over the CPU
  left: [97, 97, 97, 98, 98, 98]
```

The self-test starts two threads, `a` and `b`, that each log their letter and yield, three times. Across that run's logs the two threads ran in these orders:

| Order | Boots |
|---|---|
| `ababab` | 652 |
| `abbbaa` | 523 |
| `abbaab` | 22 |
| `bbbaaa` | 6 |
| `aaabbb` (the panic) | 6 |
| `aabbba` | 4 |
| `baabba` | 4 |
| `abaabb` | 2 |

So in about half the boots one thread yielded and ran again while the other waited. Only `aaabbb` is caught by the assert; `bbbaaa` is the same fault, and it passes.

Five boots panicked this way: `aarch64-basics-test`, `aarch64-keys-test`, `aarch64-screen-test`, `aarch64-pci-test`'s USB machine, and `protect64-test`'s AArch64 half.

The other six failures were not this. They all came within five minutes (04:28-04:33), on many machines at once - the host-wide stall of 2026-12-03 (`sched-5`'s journal) again:

- `aarch64-http-test`, `aarch64-tcp-test`, `aarch64-handles-test` and `aarch64-gui-test`: init stopped 8 to 15 services each for not answering for 2 s;
- `top64-test`: `[clock] CPU 0 had no tick for 650 ms`, and `forever` got 71.7% of a CPU in the second frame, not near 100%;
- `audio64-test`: `[selftest] timer: 10 interrupts in 100 ms (expected 100)`, and a recording whose last tone ran together.

Its cause is not found. Transparent huge pages' compaction is off (`defer+madvise`, since 2026-12-03), and 10 GiB of memory was free just after the run (not measured during it). The host's log shows WSL dropping its page cache (`mini_init: drop_caches: 1`) at 04:25:49, two minutes before. But it does that often - 176 times in the log, during runs that passed too - so it is noted here, not blamed. These parts are judged again by this branch's whole test64. A stall that comes back gets its own hunt (`K?-host-stall`).

## The cause

K99 (entry 315, `sched-contexts-2`) gave fair threads EEVDF's rule: at a choice, the running fair thread keeps the CPU if its virtual deadline is no later than the best waiting one's (`Scheduler::bound`). That is right at a tick: a thread owed time keeps the CPU it is owed. But a yield goes through the same choice (`threads::yield_now` called `schedule`). A thread that has run less than the other - here `a`, which started first and logged one letter - has the earlier deadline, so its yield kept the CPU, and `b` waited.

The scheduler's rules (the top of `sched.rs`) say otherwise: a thread that yields "goes to the back of its queue". Programs' `YIELD` and the kernel's other yields (`ipc.rs`, waiting for room) rely on this. A spin-then-yield loop waiting for another thread of the same priority could keep its CPU until a tick moved its deadline past the other's. On one CPU that is a whole slice of nothing.

Linux's EEVDF has the same question: its `yield_task_fair` moves the yielding task's deadline on by a slice, so that it gives way.

## What changed (TheKernel)

- `Scheduler::pick_next_yielding` (`sched.rs`): the choice for a thread that yields. Its bound is the end of its own level, not its deadline, so any waiting thread of its level, or a more important one, takes the CPU. Alone, or with only less important threads waiting, it keeps the CPU, as before. Its virtual time is not changed, so the next choice is as fair as before: the thread that gave way has the earlier deadline and is chosen when the other yields.
- `threads::yield_now` uses it (`schedule_as(true)`). Every other way of leaving the CPU - a tick, a block, a sleep, an exit - chooses as before.
- The self-test (`selftest::threads`): its two threads take turns only once both have started (each counts itself and yields until the count is 2), and three of one thread's in a row either way (`aaabbb` or `bbbaaa`) fails it. Before, a yield of the first could rightly come back to it - the second did not exist yet (bug 2) - and `bbbaaa`, the same fault as `aaabbb`, passed.
- A host test, `a_yielding_fair_thread_gives_way_whatever_its_deadline`: two fair threads, the running one with the earlier deadline. A tick keeps it; a yield hands over, and the other's yield hands it back. Alone it keeps the CPU, and it never gives the CPU to a background thread.

## How I checked it

- **Host tests:** the scheduler's 62 host tests pass (`cargo test --lib sched::`). The new one fails without the change (`yield did not hand over the CPU: left: None, right: Some(Switch { from: 1, to: 2 })`) and passes with it.
- **Boots:** the AArch64 kernel was booted 300 times, 8 at once (TCG, loaded like a test64), to its self-tests. First with bug 1 fixed alone: 3 panics, from bug 2 (below). Then with both fixed: 300 of 300 passed, as `bababa` 294, `ababab` 2 and `bbabaa` 4 (the boot thread between two of `b`'s, once, before it blocked in `join`). Before either fix, in `dma-noncoherent`'s test64, about half of 1,213 boots had a yield that kept the CPU.
- **The whole `make test64`** on this branch: (filled after the run).

## Bugs

### 1. A yield did not give the CPU away (K99's, entry 315)

- **Evidence:** the panic and the table of orders above, from `dma-noncoherent`'s test64 logs.
- **Cause:** a yield chose as a tick does, and EEVDF's bound let a fair thread with the earlier deadline keep the CPU.
- **Fix:** a yield's choice is bounded by the end of the thread's level.
- **Proof:** the host test fails without the fix and passes with it; the 300 boots and the test64 above.

### 2. The self-test raced its own start (the test's own)

- **Evidence:** with bug 1 fixed, 300 boots of the AArch64 kernel (8 at once) still had 3 panics, `yield did not hand over`, among the orders: `ababab` 260, `aababb` 15, `bababa` 14, `bbabaa` 3, `ababba` 2, `abbaba` 2, `abbbaa` 1.
- **Cause:** the first thread can run, log and yield before the boot thread has spawned the second. Its yield goes to the boot thread, which is still in `spawn` (allocating a stack) and may give the CPU back, so the first thread logs again with nobody waiting for it. That is right, and the assert took it for a fault, about one boot in 100.
- **Fix:** both threads start before taking turns (above).
- **Proof:** the second 300 boots: none failed, and no order had three of one thread in a row.

Found late: K99's own tests checked ticks and wake-ups, not a yield between two fair threads. The self-test that would have caught it passes about half the time with the fault (every order but `aaabbb`).


## Part 2: three faults on main (main-fixes)

The same branch carries a second set of fixes. They went in on `sched-yield` because it is the first branch in the night test, so every branch after it is tested with them. One merge adds one journal entry, so they are written here, not in an entry of their own.

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. On branch `sched-yield`, which goes first in the night test, so that every branch after it is tested with both. Found by `sched-yield`'s test64, and by the user booting main in VMware Workstation.*

### 1. `mnt` waited for ever on a second disk with no driver (K76's)

#### Evidence

`sched-yield`'s `make test64` failed `usb64-test` on its q35 machine: `[init] mnt has not answered for 2 s - stopping it`. It failed again run alone, with the host idle, and again on plain `main` (089c935f, entry 323) - so not `sched-yield`'s.

The q35's log:

```
[init] the second disk (ahci, 00:1f.2): for the installer, as "install.disk"
[ahci] the controller would not start: no disk is attached
[process] 45 "ahci" exited with code 5
...
[init] mnt has not answered for 2 s - stopping it
```

#### Cause

A q35 has its own AHCI controller (00:1f.2), here with no disk on it. init starts a driver for every disk controller besides the system's, for the installer, under "install.disk" (K12, K76). `ahci` finds no disk and exits. But the reading end of its request channel was still open: init closed its own copy, and keeper kept another, for an init started again (K147). A request sent to "install.disk" then waited in a channel that nobody would ever read.

Nothing asked for "install.disk" at boot until `mnt` (entry 320) - it looks for a FAT volume on the other disks before it serves anything. So it waited, did not answer init, and init stopped it, every boot of a q35 with a USB stick. Why `files-1`'s own test64 did not meet it is not known here: a question for TheJat-WSL.

#### Fix (`user/src/bin/init.rs`)

Once a disk's driver is started, keeper keeps only the sending end of its request channel, as it already did for a missing disk (`close_end`). The driver's copy is then the only reading end: a driver that ends closes the channel, and whoever asks for that disk - `mnt`, the installer - is told at once that nobody is there. An init started again finds the same record (`pair` gives the reading end as 0), as for a missing disk.

#### Proof

`usb64-test` passed with the fix; its q35 says `[mnt] no FAT volume on another disk: /mnt is empty` at once. `install64-test`, `mnt64-test` and `ahci64-test`, which use the second disk, passed too.

### 2. Devices lost at boot on a machine with more than 32 PCI functions

#### Evidence

The user booted main (entry 323) from its ISO in VMware Workstation, with a TaajFS disk on SATA. `ls` was "unknown command". The serial log:

```
[pci] 00:17.7: could not hand it to init: QueueFull
...
[pci] 02:01.0 8086:100f class 02.00.00
[pci] 02:01.0: could not hand it to init: QueueFull
...
[pci] 02:04.0 15ad:07e0 class 01.06.01
[pci] 02:04.0: could not hand it to init: QueueFull
[pci] 03:00.0: could not hand it to init: QueueFull
[pci] 31 of 46 functions handed to init, ...
[acpi] power: could not hand it to init: QueueFull
[kernel] could not hand the system log to init: QueueFull
[kernel] could not hand tracing to init: QueueFull
...
[fs] no disk (no disk (or its driver stopped)): files in memory only
```

#### Cause

The kernel hands init everything it found - the framebuffer, the command line, each PCI function, power, the log, tracing - as messages on one channel, all before init runs. A channel holds 32 messages (CHANNEL_QUEUE_MAX). VMware's virtual machine has 32 PCI Express root ports (15ad:07a0) besides its devices: the first 32 messages filled the channel, and the SATA controller with the disk, the network card, the USB controllers, the power button, the log and tracing were dropped. No disk: `fs` kept files in memory, and `ls`, a program on the disk, was not there. No machine in the tests had more than 32 messages to hand over, so none met it.

keeper had the same limit, and a worse end. It sends init the kernel's messages again on a channel of its own each time it starts init (K147), all before starting it. With more than 32 the 33rd send failed, and keeper did not start init at all.

#### Fix

- **The kernel** (`ipc::boot_channel`, used for that channel on both CPUs): room for every message it sends there. The kernel sends a known set, once, before anyone can read: a full queue there could only lose a device. Programs' channels keep the limit.
- **keeper** (`start_init`): starts init first, then sends the messages as init reads them, waiting for room when the queue is full. While it waits it serves init's requests - init asks keeper for each driver's DMA memory as it reads the devices, and would otherwise wait for keeper while keeper waited for room. If init ends while reading, keeper stops sending, and starts it again as before.

#### Proof

`manydev64-test` (new, in `make test64`): a q35 under UEFI with 40 PCI Express root ports and the test disk - 47 functions. It checks that every function reaches init, that the disk is the system's and `ls` lists it, and that after `service restart init` (keeper sends every message again) `ls` lists it again.

- With both halves: `47 of 47 functions handed to init`, `[fs] ready: TaajFS on the disk`, init started again, the files listed twice. Passed.
- Without either: `31 of 47 functions handed to init`, as in VMware. Failed: "something the kernel found did not reach init".
- With the kernel's half alone: `47 of 47`, then `[keeper] could not start init: QueueFull` - no init. Failed: "the steps did not all run". Both halves are needed.

`boot64-test` (which starts init again, EXPECT_KEEPER) passed.

`manydev64-test` is declared phony beside its rule, not on the `.PHONY` list at the Makefile's top: `sched-6` added `vector64-test` at the same place in that line, and the two branches did not merge.

### 3. `make run-disk` made a disk too small for main

#### Evidence

The user, making a disk for VMware (`make run-disk RUN_DISK=build/vmware-disk.img`):

```
Made a new disk: build/vmware-disk.img
put-zoneinfo: 58 zones in /share/zoneinfo
put-fonts: 11 fonts in /fonts
put: no free blocks
put-tcc: cannot put lib/libc.a on build/vmware-disk.img
```

#### Cause

`RUN_DISK_BLOCKS` was 4096 - 16 MiB, set when the programs fitted in it. Main's programs, time zones, fonts, the site and TCC with its C library no longer do. A disk made before (`build/taaj-disk.img`, the user's, from 2026-11-25) is filled again in place, so only a new one shows it: a fresh tree's first `make run64` fails the same way.

#### Fix (`Makefile`)

`RUN_DISK_BLOCKS` is 32768 (128 MiB). Measured: what `run-disk` puts on a new disk took 7230 blocks (28 MiB). The disk file is sparse, so the room costs nothing until it is used.

#### Proof

`make run-disk RUN_DISK=build/vmware-disk.img` with the new default made the disk whole: `tfstool fsck`: `33 directories, 525 files ... 7230 of 32768 blocks in use`, clean. That disk, with this branch's ISO, is the one given to the user for VMware.


## Part 3: found by the night test of 2026-12-04

### 1. The log test read the system log before it was written

#### Evidence

`aarch64-log-test` failed in the night test's run of this branch (main merged in), and again when it was run alone: `log -s hello did not show the self-test's two hellos`. In `build/aarch64/log.log.first`, `log` answered `no system log yet (/var/log/system.log not there: no disk, or the log service has not written)`. Meanwhile `logd` was still saying `crash report: ...` for the self-test's crashes. The host was loaded: six parts failed in that run, and the other five passed on the retry.

#### Cause

The test typed `log -s hello` as soon as the shell was ready. But `logd` writes in one pass: first the crash reports (eight files, each with `latest` again), then the system log. Under TCG on a loaded host, the shell was ready in the middle of that pass, so the file was not there yet. Nothing said when it was. It was a race in the test, waiting to happen on any slow machine.

#### Fix

- `logd` (`user/src/bin/logd.rs`) says once, when the system log is first on the disk: `[logd] the system log is on the disk: /var/log/system.log`.
- `log-test.sh` (TheKernel) waits for that line (`see~~:`, 90 s at most) before its first key, in both boots, on both CPUs.

#### Proof

The night test's run of this branch, again, after the fix.

### 2. `audio64-test` failed twice while the host stood still (not a fault in TheTaaJ)

#### Evidence

On the night test's fourth try of this branch (main moved: crypto-2b), nine parts failed on the first pass. 31 of the logs had `[clock] CPU 0 had no tick for N ms` (up to 1.2 s), against 5 on the third try. The host was swapping (1.1 GB) and its memory pressure was "full". On the retry only `audio64-test` failed again. In `build/audio64.log`, `beep 440 3000 &` opened mixer stream 5. Then came six stalls of 0.3 to 1.2 s in a row, and both that beep and the next `beep 1000 300` said `the sound card's driver is not answering` (no answer in 10 s).

#### Cause

The vCPUs stood still on the host, not in TheTaaJ: on an idle host, the same build passed `audio64-test` three times out of three, with no `no tick` line at all (`flock /tmp/taaj-test64.lock nice -n 19 make audio64-test`, 2026-12-04, 22:40). This branch changes only how a yield chooses the next thread. The mixer and the polled driver keep running.

#### Fix

None in this branch. The sound services' priority under load is test-day-fixes-2's change: `mixer` and `audio` at the interactive priority. That branch is later in the same night's queue.

#### Proof

The three runs on an idle host above, and the night test's next try.

### 3. A CPU that woke too late took memory, and could take another CPU's stack

#### Evidence

On the night test's fifth try of this branch, `usb64-test` failed on the retry: in `build/usb-64.hot`, `[smp] CPU 1 awake: APIC id 1, ...` and then `[smp] ...too late: the boot CPU had stopped waiting. Halted.` came in the middle of the self-tests, and then:

```
*** KERNEL PANIC: panicked at src/selftest/user.rs:47:5:
assertion `left == right` failed: processes leaked frames
  left: 128853
 right: 128859
```

Six frames were gone. No process had them.

#### Cause

The boot CPU waits 500 ms (1 s on AArch64) for a started CPU to say it is awake, and then goes on without it. The host had stopped the virtual CPU for longer than that. The CPU said "too late" correctly - but only at the end of its setup. Before that it had set itself up: on x86, `split::init_cpu` maps its own block, tables and stack into the kernel's part of the separate tables, and that took six frames for page tables. By then the boot CPU was running the self-tests, which count free frames before and after.

There was a worse case behind it. Every CPU starts through the same trampoline page (x86) or the same `START` (AArch64), and the boot CPU rewrites the stack and argument there for the next CPU. A CPU that came late, after that rewrite, would have taken the next CPU's stack and `Start`, and two CPUs would have run on one stack. With 2 CPUs (as in `usb64-test`) there is no next CPU. With 20 there are.

#### Fix (TheKernel: `arch/x86_64/smp.rs`, `arch/aarch64/smp.rs`)

- A new state, ARRIVED. A started CPU's first act, before it touches anything shared (the console, memory, the interrupt controller, the kernel's tables), is to change STARTING to ARRIVED. If the boot CPU has already given up on it, it halts there and does nothing else.
- The boot CPU waits for ARRIVED, then for AWAKE. Giving up on either is a compare-and-exchange, as before, so the two CPUs always agree.
- After giving up on a CPU, the boot CPU starts no others: what they would start with may still be read by the late one. It says so: `[smp] N more CPU(s) not started: ...`.
- The wait is 5 s, not 500 ms (or 1 s): a busy host stops a virtual CPU for more than a second. Only a dead CPU costs the wait, and only once.

#### Proof

- `smp64-test`, `usb64-test` and `aarch64-test` pass with the fix.
- With a delay of 6 s put in, by hand, before the first started CPU's claim (taken out again), and booted with 20 CPUs (x86) and with 4 and 20 (AArch64): `[smp] the CPU with APIC id 1 did not answer: left out`, `[smp] 18 more CPU(s) not started: the page they start through may still be in use`, no line from the late CPU, and every self-test passed - `16 processes, nothing leaked` where the panic had been.

### 4. The timer self-test failed when the host stood still for 270 ms

#### Evidence

On the night test's fifth try, `aarch64-ip-test` failed twice; its boot on QEMU's own network (`build/aarch64/ip.log.user`) had `[clock] CPU 0 had no tick for 270 ms` and then `KERNEL PANIC ... 10 timer interrupts took 326 ms, expected 100`. On the sixth try `aarch64-test` failed on its first pass the same way.

#### Cause

`selftest::timer` measures ten timer interrupts once, and allows 50 to 300 ms. A host that stops the virtual CPU for a quarter of a second makes one measurement 326 ms. The timer is not broken.

#### Fix (TheKernel: `kernel64/src/selftest.rs`)

It measures up to five times, and passes on the first measurement in bounds whose tick count follows the clock. Between tries it says `[selftest] timer: 10 interrupts took N ms (expected 100), T ticks: measuring again (a busy host?)`. A timer that is really wrong is wrong every time, so it still fails, with the number of tries in its message.

#### Proof

`smp64-test` and `aarch64-test` pass (`10 interrupts in 98 ms`, `in 100 ms`). So do `protect64-test` and `test64-again` below.

### 5. The audio test's recording was broken up when other parts ran beside it

#### Evidence

On the sixth try's retry, `audio64-test` failed: `the recording does not have the three tones`. `build/audio64.log.tones` had 18 pieces - `tone at 0 ms: 396 ms, 413 Hz`, `tone at 663 ms: 317 ms, 962 Hz`, ... - and not 440 Hz for 500 ms, 1000 Hz for 300 ms. In the guest, every sound was right, to the byte (`played 88200`, `52920`, `44096`, `529200`, `88200`), with no stall. The retry ran it beside `aarch64-test` and `protect64-test`.

#### Cause

The check is on the WAV file QEMU writes on the host, and QEMU takes the samples from the guest's ring by host time. When the host is busy, QEMU's sound comes late, and the file has gaps and a wrong pitch. Alone on an idle host it passed three times out of three (bug 2).

#### Fix (`tools/test64.sh`)

`test64` and `test64-again` run the parts in `LAST` (`audio64-test`) alone, after the parallel ones, as `smp64-test` runs alone before them. A failure is still written to `build/test64-failed`.

#### Proof

`make test64-again` with `audio64-test protect64-test` failed (00:18-00:24): protect64 in the parallel step, then audio64 alone - `test64: all passed`, and the tones `500 ms, 440 Hz`, `300 ms, 1002 Hz`, `250 ms, 734 Hz`, `3000 ms, 469 Hz`.

### 6. The audio test read the driver's lines only at a line's start

#### Evidence

On the sixth try's first pass: `the driver played 88200 52920 44096 52920 88200 bytes`. In the log, the driver's line was `000 300[audio] played 529200 bytes` - after the echo of `beep 1000 300`, still being typed.

#### Cause

`audio-test.sh` read `^\[audio\] played`, so a line that began with typed text was not counted. It is the same mistake as `check-boot.sh` counting `cprimes` answers only at a line's start (fixed 2026-11-25).

#### Fix (TheKernel: `kernel64/scripts/audio-test.sh`)

It reads `[audio] played N bytes` anywhere in a line.

#### Proof

On that log it now reads `88200 52920 44096 529200 52920 88200`. That run still fails, and rightly: the beeps did not overlap, so the mixing was not tested (with the host stalled, the second beep was typed after the 3 s one had ended). Alone (bug 5), they overlap: `audio64-test passed`.

### Still open: a wake-up self-test that saw no interrupt between CPUs

On the sixth try's first pass, `protect64-test`'s AArch64 boot panicked at `selftest/system.rs:185`: `only 0 CPUs were interrupted in 40 wake-ups`. Zero is not "few": in that boot, no wake-up told the idle CPU. The self-test passed on the retry, and on tries 2 to 5. The code that decides whom to tell is main's (the sync wake-ups of K192, `threads.rs`'s `tell_idle_cpus`), not this branch's. It is an item of its own, to find with a loop of AArch64 boots.

## Testing note

- `selftest::threads` checks a yield on real CPUs only roughly: after the start barrier, three in a row of one thread fails. The rule itself - a yielding fair thread gives way whatever its deadline - is checked exactly by the host test.

Part 2 (main-fixes):

- `manydev64-test` (new): a q35 with 40 root ports - more PCI functions than a channel holds; every one must reach init, at boot and when keeper starts init again.
- A machine to try by hand: VMware Workstation, the ISO as a SATA CD under UEFI, a TaajFS disk (`make run-disk RUN_DISK=build/vmware-disk.img`, then `qemu-img convert -f raw -O vmdk`) on SATA. Its log should say `[pci] N of N functions handed to init` and `[fs] ready: TaajFS on the disk`, and `ls` list the files.
