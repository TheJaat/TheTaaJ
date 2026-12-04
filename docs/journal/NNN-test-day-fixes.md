# What the night's test64 runs found (2026-12-03)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04 (night). The user's rule: learn from every test day - fix the cause of each failure, so that it does not come back. Three parts failed in `shell-1`'s full `make test64`, none of them `shell-1`'s, and two of them had failed in the night test's runs too; a fourth in its next run.*

## Why

A part that fails one run in twenty is a fault: in the code, or in the test. Retried until it passes (`make test64-again`, the night test's second try), it is still there, and fails a later branch's run. Tonight's three each had a cause that could be found and fixed.

## What changed

### K135: `place=random` could leave the kernel where it is linked (TheBootloader)

`uefi-place64-test`, boot 4: "place=random, but the kernel says it was not moved". The UEFI loader asks the firmware for the kernel's pages at each place a whole number of 2 MiB up in the first GiB, starting from a random one and going round. On the test's machine (1 GiB) the firmware keeps the top of that GiB for itself: a random pick there found nothing free up to the end, went round to place 0 - the linked place - and took it. Now the random pick is among the places that are moved (1 to the last), round among them, and the linked place is tried only if none of them is free (`src/boot/uefi/main.c`, `LoadKernel`). Without `place=random` the loader walks up from the linked place, as before.

### K98: a server's time was not all charged to its client (TheKernel)

`aarch64-thread-test`: "a client on 5 ms in 50 made three calls of 10 ms in 149 ms: the server's time was not charged to it". Not AArch64's alone: tonight's logs have the same measure at 300 ms most times, and at 250 (x86), 210, 149 and 30. A thread's time is charged when the kernel counts it - at each tick, and at each switch - to whoever it runs for at that moment: a server serving a client's call, the client's scheduling context. When the server answered and took no next request, `served` set its client back to none at once; the time since the last tick, counted at the next tick or switch, then went to the server itself. The client paid for whatever of each 10 ms request lay before a tick: anything from all of it to none. Now `set_client` - and `bind_context`, a thread's own context changing - charges the time run so far first, to whom it was for (`threads.rs`). `threadcheck`'s bound is 270 ms now, not 150: three calls charged whole take about 300 (each leaves 5 ms owed, waited out at the next period's start); 150 let a call charged in part through.

### settingsd stopped while the disk was still being mounted

`aarch64-tcc-test`: "a service stopped answering during the test" - `[init] settingsd has not answered for 2 s - stopping it`. The log: `[fs] ready ... mounted in 3671.504 ms`, after it. settingsd's first act was to read `/etc/settings`, which waits for the file service; init's watchdog asks from the start, with 2 s of patience (`settingsd.service`). Under the load of a whole `make test64` the mount took longer than that. Now settingsd reads its file on a thread of its own and answers pings meanwhile; anything else asked before the settings are read is kept (64 requests at most; past that, the channels are not read until they are) and answered in order afterwards (`user/src/bin/settingsd.rs`). The patience stays 2 s: settingsd's answer no longer waits on anyone.

### The memory-pressure self-test: the tick's look over the test's (TheKernel)

Found after this branch's own test64, in `shell-1`'s, which has this branch merged in: `tcc64-test`, "the script in which tcc builds itself did not start". Its boot had panicked in the kernel's self-tests (`build/tcc64.log.self`):

```
*** KERNEL PANIC: panicked at src/selftest/system.rs:206:5:
memory pretended gone, and no pressure
    #1 kernel64::selftest::system::pressure+0x1ea
```

The self-test pretends every free frame gone (`pressure::pretend_taken`) and looks (`pressure::check`): memory is low, and `ready()` must say so. But the boot CPU's timer tick looks too, on every tick, and the two looks were not kept apart: a tick that read the pretended count as 0 just before the self-test set it, then counted the frames, put its answer - "not low" - into `LOW` after the self-test had put "low" there. The self-test's next line read the tick's answer. A window of a few microseconds a tick, so rare; a busy host, where a vCPU stops in the middle of the tick's look, widens it.

Now a look - the count read, the frames counted, `LOW` set - is done under a lock of its own (an `IrqLock`, the tick's look being in an interrupt), one at a time: a look that read the old count ends before the self-test's starts, so the last answer is always from the new count (`pressure.rs`). And the self-test pretends `usize::MAX` frames gone, not the free count read a moment before the look, which frames freed in between could pass (`selftest/system.rs`).

### A false "the last line typed did not run" after every poweroff (TheKernel)

Not a failure, but a waste and a false alarm in every run: `nvme64-test`'s q35 boot, and others, printed `qemu-boot: the last line typed did not run`, then `nc: ...monitor: No such file or directory` three times - and passed. The last line typed was `poweroff`: `qemu-boot.sh` waited 10 s for the shell's `[shell] ran "poweroff"`, which never comes - the machine is off, and QEMU gone, before the shell could say it - and then asked the gone QEMU's monitor for its registers and the screen. It is in the night test's logs since 2026-12-01. Now the wait ends when QEMU is gone (`has_run`), and the screen is asked for only while it is there.

## How I checked it

On MaK-WSL, under the test lock:

| Test | Result |
|---|---|
| `uefi-place64-test` | three runs in a row, passed: every `place=random` boot moved (the last run's: 664, 150 and 90 MiB up); without it, at the linked place |
| `stage2-test` | passed (the loader's host tests) |
| `thread64-test`, `aarch64-thread-test` | three runs of each in a row, passed: the K98 measure 300 ms on x86 and 299 on AArch64 every time, against the night's 149 to 300 (and once 30) |
| `aarch64-tcc-test`, `boot64-test` | passed with the new settingsd: "[settings] ready" on both, and boot64's `setting set`, `get` and `list` |
| `make test64` | all passed, the first time |
| after the self-test and `qemu-boot.sh` fixes: `nvme64-test`, `tcc64-test`, `boot64-test` (twice), `aarch64-test`, `smp64-test` | all passed; the memory-pressure self-test passed in every boot; the q35 boot's `poweroff` no longer printed "did not run", nor nc's complaints |
| `make test64` again | in `shell-1`'s, which has this branch merged in (see its entry) |

## Bugs

The five above are this entry's bugs; each one's evidence, cause and fix is its section.

## What is still missing

- A test that makes the file service slow while settingsd starts, every time: `fs stall` makes it so, but `service restart settingsd` is itself read from the disk, and so waits out the stall too. The fix rests on the reading of the code and on `aarch64-tcc-test`'s machine, which mounts slowest.
- Looked for: the other services init watches, for a first act that waits on another service. None does: `auditd` writes its file only when a record comes; `dev`, `proc` and `tmp` keep nothing on the disk; fs waits on the disk's driver, and has the longer patience (400) for it.

## Testing note

- `threadcheck`'s K98 measure must be at least 270 ms (it was 150).
