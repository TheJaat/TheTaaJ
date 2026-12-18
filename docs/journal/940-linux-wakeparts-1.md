# K252: a Linux guest's wake taken apart the same way - where TheTaaJ's 6-8 µs go (linux-wakeparts-1)

*Journal entry #940 · MaK-WSL/sched, 2026-12-17. On `pv-ipi-1` (itself on `sched-28`). K252 asks for a thread woken onto a busy CPU to be as fast as Linux. sched-27 put a Linux guest on the same QEMU; sched-28 took TheTaaJ's wake apart step by step (`trace -w`, `wakeparts64-test`). pv-ipi-1 showed the interrupt's send costs both systems the same. This entry takes the Linux guest's wake apart into the same steps, so the two tables can be read side by side, and says which steps hold the gap.*

## What changed (tools only)

- **`tools/schedbench-linux/init.c`:** a trace mode. With `taaj_trace` on the kernel's command line, the guest:
  1. mounts tracefs, takes the TSC as the trace clock, and switches on `sched_waking`, `sched_wakeup`, `sched_switch`, `ipi_send_cpu(mask)`, the reschedule and function-call interrupt entries, and `sys_enter`/`sys_exit` filtered to futex calls (202);
  2. runs `schedbench split CPUS`, the same wake split `trace -w` takes apart on TheTaaJ;
  3. prints the TSC's rate and the trace between two marks.
- **`tools/schedbench-linux/linux-guest.sh`:** `TRACE=1` gives that mode (sizes 2 and 4 by default), and runs `wakeparts.py` on each guest's console.
- **`tools/schedbench-linux/wakeparts.py`:** pairs each wake's events as `abi::trace::cross_wake` does on TheTaaJ:
  1. the waker's FUTEX_WAKE entered;
  2. `sched_waking` with another CPU as the target;
  3. the IPI sent there;
  4. the interrupt taken there;
  5. the switch to the woken thread;
  6. its futex call returning.

  It prints each step's median and 99th percentile, and the whole as `trace -w` takes it: the median of each wake's own total. A busy CPU is one whose switch replaced a thread other than the idle one.

## Results (KVM, QEMU's default CPU model, 2 and 4 CPUs, three boots each)

**Onto a busy CPU**, medians:

| step | Linux | TheTaaJ (sched-28, pv-ipi-1's ICR boots) |
|---|---|---|
| waker's call → the interrupt sent | 0.7-0.9 µs (waking 0.3, then the send 0.4-0.5) | 0.75-0.80 µs |
| the interrupt's flight | 6.2-7.8 µs | 8.0-8.7 µs |
| taken → the woken thread switched to | 0.48-0.58 µs | 1.7-2.1 µs (scheduler entered 0.17, chosen 1.1-1.5, address space 0.45-0.49) |
| → back in its program | 0.63-0.68 µs | 1.7-1.8 µs |
| **the whole, traced** | **8.1-9.6 µs** | **15.1-17.5 µs** |
| schedbench's own median, untraced | 10 µs (both sizes) | 15-18 µs |

- **Linux's tracer costs it almost nothing** here (traced 9-10 µs, untraced 10 µs): it records only the futex calls and the scheduler's events. TheTaaJ's `trace -w` records every event, about 1.1 million in 5 s, and adds about 4 µs (traced 19-20 µs, untraced 15-18). Its per-step numbers therefore read high. Their *shares* are what to act on.
- **The waker's side is the same** in both (0.7-0.9 µs).
- **The flight is 1.5-2 µs longer on TheTaaJ.**
  - Both send the same way: the x2APIC's ICR, and pv-ipi-1 showed the send itself costs both the same (~4 µs of exit).
  - Both mark the same points: before the send, and at the reschedule handler's start.
  - Not the speculation mitigations: on this CPU model TheTaaJ does none (its boot line says so).
  - Left to check: what TheTaaJ's interrupt entry does before `interrupts::poked` (the IDT stub, the EOI, the tracer's own event write), and whether the busy CPU had interrupts off at the time (a busy program's system call holding an IrqLock).
- **After the interrupt, TheTaaJ takes 3.5-3.9 µs to Linux's 1.1-1.3 µs.** This is the biggest part that is ours alone, and the most promising:
  - choosing (1.1-1.5 µs) against Linux's whole interrupt-to-switch (0.5 µs);
  - the return to the program (1.7 µs against 0.65 µs). On TheTaaJ, that covers the woken thread coming back through its wait (IPC's reply path) to `sysret`.
- **TheTaaJ's whole is larger than its step medians' sum** (15.3 against 12.7 µs), and Linux's is not (8.5 against 8.4). Some of TheTaaJ's wakes are slow in one step or another, a tail Linux doesn't have. Its 99th percentiles show it: up to 12 µs for "scheduler entered", 17 µs for "chosen", 61 µs for "back". The timer writes (3.5 µs exits, sched-28) were checked: neither is on a busy CPU's wake path.
- **Onto an idle CPU TheTaaJ is faster**: 35-45 µs against Linux's 54-95 µs traced (68-110 µs untraced). That matches sched-27.
- **Linux's worst cases are far worse**: a busy wake's worst was 1.8-5.7 ms in every boot.

## What is left for K252 (the next steps, in order)

1. **The return path, 1.7 → under 1 µs:** the woken thread's way back from its wait to its program. Time it in parts with throw-away trace points, as switch-measure-1 did for the switch.
2. **The choosing, 1.1-1.5 µs:** EEVDF's pick on a reschedule interrupt. Linux does its pick and switch in 0.5 µs.
3. **The tail:** which step's slow wakes make the whole 2.6 µs more than the medians' sum. `trace -w` would need to print each slow wake's steps.
4. **The flight's 1.5-2 µs:** the entry before `poked`.

Each step can now be checked against Linux with `TRACE=1 tools/schedbench-linux/linux-guest.sh` on the same machine.

## Bugs

None found. The tools are new (a trace mode in the Linux guest's init, `TRACE=1`, `wakeparts.py`), and TheTaaJ's code is unchanged.

## Testing note

- `TRACE=1 sh tools/schedbench-linux/linux-guest.sh KERNEL WORK LOG 2 4`, with the host's WSL kernel (6.6.114.1, which has CONFIG_FTRACE_SYSCALLS), three times, each guest finishing and its trace taken apart (196-199 busy wakes per guest). Once without TRACE as before: unchanged. `wakeparts.py` takes 0.07 s on a guest's 10,000 lines.
- TheTaaJ's side: `wakeparts64-test` (`make`) and the three ICR runs of pv-ipi-1 on the same machine.
- No kernel or program of TheTaaJ changed.
