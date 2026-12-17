# Interrupt time kept apart from threads' CPU time (irq-time-1)

*Journal entry #929 · MaK-WSL/sched, 2026-12-17. On `display-present-1`. K282, step 1. Found while looking at e1000's CPU in display-present-1. Interrupt handlers' time was billed to whichever thread an interrupt found running. Under KVM that made `ps` show e1000's poll as a CPU hog, and sent two investigations after the wrong process. Now each CPU counts its handlers' time apart, as Linux's IRQ_TIME_ACCOUNTING does.*

## Why

display-present-1 saw e1000's driver charged 13-27 ms in every 24-start batch with no network traffic, and found that the batch took as long with the card left out. The question left was where the time came from. It was also onecpu-1's trap 1: one boot charged e1000 750 ms.

Alternating windows in one boot, on one CPU, after the network was up (`ps` around each):

| window | e1000's CPU |
|---|---|
| `sleep 3`, quiet | 19-23 ms |
| `cat s300` (17 KB, 300 lines, to the terminal) | 172-217 ms |

`cat` does nothing to the network, but its text goes to the serial log too.

## The cause

- Under KVM each byte written to the 16550 is an exit to QEMU, about 14 us on MaK-WSL (console-fast-1). QEMU's FIFO empties at once, so the transmit interrupt comes back as soon as the handler returns. Each one fills the FIFO: 8-16 bytes, about 200 us.
- The port may take up to 5 ms of each 10 ms tick (`console::SHARE_NS`, serial-share-1). The share is given back at the tick.
- The tick also wakes e1000, which is polled once a tick because QEMU's 82540EM here has no MSI and no routed pin. So e1000 was usually the running thread when the share was spent. It could hardly run between interrupts, and it was billed for all of them.
- With the card left out, the same interrupts fell on the idle thread, which belongs to no process: the window's summed CPU fell by 130 ms, and logd took e1000's place at 30 ms.

The CPU cost is real: it is the known serial cost (onecpu-1). What was wrong is whose it was said to be. The same billing also fed the fair scheduler: a thread interrupted a lot had its virtual run time and its budget (K97) grow for work it did not do.

## The change (TheKernel)

The kernel is at TheKernel's `irq-time-1`, 96924e7. (The first TheTaaJ commit's message says 0cec65a: a slip, left as pushed; the submodule pointer itself is right.)

- **`kernel64::irqtime::IrqClock`** (new, host-tested), one per CPU (`interrupts::IRQ_TIME`):
  - `enter` at a handler's start, `leave` when its own work is done. Only the outermost handler is timed.
  - `take` gives the time since the last take: handlers that ended, and the part of one still running (the tick charges from inside its own handler).
  - `pending` gives the same without taking it.
  - `total` gives all of it.
- **Each architecture's handler** (x86's `handle_interrupt`, AArch64's, RISC-V's and LoongArch's `interrupt`) calls `interrupts::handler_entered` first and `handler_left` before `interrupt_done`. `interrupt_done` may switch threads, and a clock left open across a switch would count the next thread's time as interrupt time. In x86's arms with no `interrupt_done` (the TLB shootdown, spurious and unknown vectors), `handler_left` comes last. In S3's park it comes before the park: the machine's sleep is nobody's interrupt time.
- **`threads::charge`** takes the interrupt time out of the thread's process CPU time, its fair share's virtual time (`policy.account`) and its budget (`context.charge`). The CPU-speed governor still gets the whole busy time: the CPU was busy. The interrupt time is taken even when nothing is charged, so time before a CPU's first count is not given to its first thread.
- **`threads::process_cpu_ns`** (the `PROCESS_CPU` clock) leaves out the pending interrupt time too. Otherwise the clock could go back when the next charge came.
- **A boot self-test** (`selftest::timer`): with the CPU busy, it waits for 5 timer interrupts. Their handlers' time must be more than nothing, and less than three quarters of the time that passed (the serial port may take half; a clock left open would make it all). It is checked in check-boot.sh, aarch64-test.sh, riscv64-test.sh and loongarch64-test.sh. Where the clock has not started yet it says "not timed" (LoongArch, where the self-tests run before the clock: `charge` counts nothing there either).

Not in this branch: showing the interrupt time. `interrupts::irq_ns(cpu)` has it. `ps` and `top` need it through the ABI (`SystemInfo` is fixed at 11 words by design; a longer reply as ENERGY_INFO's `IDLE_ASK`, or a new call), so that is step 2, to be agreed with TheJat-WSL's `ipc` lane first.

## The proof

`ps` around alternating windows (`sleep 3`, then `cat s300`, twice), one CPU, the old kernel (display-present-1) against the new, interleaved:

| | old kernel, 5 boots | new kernel, 3 boots |
|---|---|---|
| e1000, `cat s300` window | 137-312 ms | 11-15 ms |
| e1000, `sleep 3` window | 13-44 ms | 7-8 ms |

One more new-kernel boot was inflated everywhere (display 108 ms, term 84 ms, registry 31 ms in one window): a host stall, as onecpu-1's trap 1. One old-kernel boot had one too (the shell 587 ms in a quiet window). 7-8 ms in 3.5 s is e1000's real poll, about 20 us a tick.

The self-test in the boots: 5 timer interrupts in 41-42 ms took 55-444 us in their handlers, on x86 and AArch64.

## Bugs

### 1. LoongArch: the self-test found no interrupt time

- **Evidence:** loongarch64-test, every boot: `panicked at src/selftest.rs:409: interrupt time: 5 timer interrupts, and no time counted in their handlers`. The line before says `the clock says 0 ms since it started`.
- **Cause:** on LoongArch the self-tests run before the clock starts. `clock::monotonic` reads 0, so nothing can be timed. `charge` counts from the same clock, so no thread is charged there either: the two agree.
- **Fix:** the self-test says "not timed - the clock has not started" when `clock::started()` is false, and loongarch64-test accepts that line. The other three architectures must still give the timed line.
- **Proof:** loongarch64-test passed; aarch64-test and riscv64-test passed again with the change.

### 2. A handler begun before the clock started counted the whole uptime (found in review)

- **Found by:** TheJat-WSL's review, mail 250: on LoongArch an interrupt can begin while `clock::monotonic` still reads 0 (the self-tests run before the clock starts, bug 1) and end after it has started. Its interrupt time was then `now - 0`, the whole uptime.
- **Effect:** at most one interval, clamped (`charge` takes `interrupted.min(busy)`): a thread loses that interval's CPU time once. `irq_ns` is not shown yet, but step 2 (`ps`) would show it.
- **Fix (committed on `fb-wc-2`, the top of this line of branches, 2026-12-17):** `IrqClock` treats a start of 0 as "began before the clock started": that stretch counts nothing (`elapsed`), and a `take` during it times the rest from a real reading.
- **Proof:** the host test `a_handler_begun_before_the_clock_started_counts_nothing_of_that_stretch` (5 s begun at 0 counts 0; a take at 6000 then a leave at 6040 counts 40); loongarch64-test.

### Seen, not this branch's: a yield self-test failure on AArch64

aarch64-test's first run failed one boot (fault-nx's): `yield did not hand over the CPU: [98, 98, 98, 97, 97, 97]` (`bbbaaa`). This change touches the virtual time a yield decides by, so it was checked rather than passed over. The AArch64 kernel was booted 120 times, 8 at once, with and without this change:

| order | with irq-time-1 | without |
|---|---|---|
| `bababa` | 113 | 111 |
| `ababab` | 5 | 5 |
| `bbabaa` | 2 | 3 |
| `abbaba` | 0 | 1 |
| panics | 0 | 0 |

The same spread as entry 331's healthy 300 boots, and no panic either way. aarch64-test passed on its second run. The one `bbbaaa` is a rare event under the full test's load, not shown to be this change's. It is noted for the sched lane: entry 331's 300 boots found none, so it is rarer than one in a few hundred.

## Goals kept

| goal | how |
|---|---|
| the microkernel's | a counter per CPU in the kernel's handlers; nothing moves out of or into the kernel |
| cost | two `clock::monotonic` reads per interrupt, each a counter read (the TSC on x86, the generic timer on AArch64) and a 128-bit division; no lock: the CPU's own slot, its interrupts off |
| no time lost | interrupt time is moved, not dropped: the CPU's total holds it, and the governor still counts it as busy |

## Testing note

- Kernel host tests: 648 passed (5 new: `irqtime`), 3 ignored.
- The four targets build (x86 with main's one warning).
- boot64-test, smp64-test, riscv64-test, loongarch64-test, aarch64-test (second run; the first's one failure above), thread64-test, aarch64-thread-test, race64-test, top64-test, kill64-test, ipcparts64-test: all passed.
- Measured under KVM on MaK-WSL, one CPU, onecpu-1's test disk with `s300` (300 lines of the same text) added.
