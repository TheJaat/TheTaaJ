# `ps` and `top` show the CPUs' interrupt time (irq-time-2)

*Journal entry #953 · MaK-WSL/sched, 2026-12-17. On `fb-wc-2`. K282, step 2. irq-time-1 took interrupt handlers' time out of every thread's CPU time, which made the numbers true but hid that time: a busy serial line or disk showed up nowhere. Now SYSTEM_INFO has a longer reply with each CPU's interrupt time, and `ps` and `top` show it.*

## Why

irq-time-1's "Not done": the time is kept per CPU (`interrupts::IRQ_TIME`, `irq_ns`) but nothing could read it. Under KVM a log written to the serial port costs about 14 µs a byte in interrupts. Before irq-time-1 it was billed to whichever thread the tick woke (e1000), and after it to nobody visible. A user looking at `top` while the machine is slow should see where the time went.

## The ABI: an ask word, as agreed

TheJat-WSL's answer to mail 334 (mail 250): the ask-word pattern of ENERGY_INFO's `IDLE_ASK`, not a new call; the CPUs bounded by the reader's room, as THERMAL_INFO does; and the count of CPUs in the reply, so that a reader with too little room can tell.

- **`SystemInfo::IRQ_ASK`** ("IRQT" in the high half; the reader's room, in CPUs, in the low half), put in the first word of SYSTEM_INFO's `out`.
- **The reply:** the 11 words as before, then `IRQ_HEADER` words (IRQ_VERSION, the CPUs there are, the CPUs reported), then each reported CPU's interrupt nanoseconds since the boot. SYSTEM_INFO then returns the words written.
- **Old readers and old kernels:**
  - `taaj::system_info` zeroes the word, so an old reader gets 11 words and 0, as before;
  - a new reader asking an old kernel gets 0, which `irq_from_words` reads as "not kept".
- **`SystemInfo::irq_from_words`** decodes it, host-tested on: no reply; two CPUs; eight CPUs with room for four, where the reader can tell it was cut; an unknown version; a count past what was written.
- **`taaj::system_info_with_irq(system, cpus)`**.

All callers of SYSTEM_INFO were read: every program goes through `taaj::system_info`. `escape` calls it without a system handle, and is refused before `out` is read, as before.

## The kernel

`ipc::system_info` reads the first word of `out`, as `energy_info` does. When asked, it adds the header and `interrupts::irq_ns(cpu)` for `min(CPUs there, room)` CPUs. `irq_ns` is what each charge took (`IrqClock::total`): up to a tick behind, plenty for a display refreshed each second.

## What is shown

- **`ps`** (the shell's), after the processes line:

  `interrupt handlers: 0.796 s in all (CPU 0 0.723 s, CPU 1 0.072 s), in no process's CPU above`

  Since the boot; up to 16 CPUs named, with "and N more CPUs" past them.
- **`top`**, after its system line, from the difference between two frames:

  `interrupts: 1.2% of the CPUs' time, most on CPU 0 (1.5%) - in no program's CPU% below`

  It asks for up to 64 CPUs and says "the first 64 of N CPUs'" on a bigger machine. Nothing is shown with a kernel that does not keep the time.

## Bugs

### 1. check-boot.sh's new check never matched (the test's, not the code's)

- **Evidence:** boot64-test and aarch64-keys-test failed with "ps did not say the CPUs' interrupt time (K282)", while the log had the line twice, in the expected form: `interrupt handlers: 0.945 s in all (CPU 0 0.801 s, CPU 1 0.055 s, ...), in no process's CPU above`.
- **Cause:** the pattern ended in `$`, and the serial log's lines end in `\r`: `grep` on the raw log never sees the line end right after "above". check-boot.sh's other checks leave the end open for that reason; top-test.sh strips `\r` first (`text()`), so its check passed.
- **Fix:** the `$` dropped.
- **Proof:** both tests passed again (Testing note).

On the way, a boot showed `top` without its new line. It was run from a measuring disk built earlier in the day (`build/oc.disk`), whose `/bin/top` was older than the change; the shell's `ps` is built in and was new. With top64-test's fresh disk the line is there. Not a bug: noted so that the next measurement on an old disk is not taken for one.

## Tests

- abi: `the_longer_reply_reads_back_and_an_old_kernel_s_does_not`; kernel64's host tests (651).
- `top-test.sh`: the interrupts line in both frames of `top -n 2`.
- `check-boot.sh`: the `ps` line each time `ps` is typed, at least twice, in the PC's and AArch64's typed sessions.
- The four kernel targets build (x86 with main's one warning).
- top64, aarch64-top, escape64, sysinfo64, smp64, riscv64, loongarch64 passed; boot64 and aarch64-keys failed on bug 1, then passed with its fix.

## Goals kept

| goal | how |
|---|---|
| time accounted truly, and visibly | threads' CPU without interrupts (irq-time-1); the interrupts' own line in `ps` and `top` |
| the ABI grown without breaking | the ask word: old readers and old kernels unchanged; the count lets a short reader know |
| as agreed with the ABI's owner | the pattern TheJat-WSL chose (mail 250) |

## Not done

- Per-interrupt-source time (the serial port's, a disk's): the clock is per CPU, not per vector. A per-vector count would say which device; it costs a slot per vector per CPU, so not until it is wanted.
- `sysinfo` (the program) shows the 11 words only.

## Testing note

- See Tests. By hand: `ps` ends with the `interrupt handlers:` line; `top -n 2` shows `interrupts:` under its first line in each frame.
