# K252: a woken waiter no longer sets up a second wait to find its first one over (return-path-1)

*Journal entry #941 · MaK-WSL/sched, 2026-12-17. On `linux-wakeparts-1`. That entry found TheTaaJ's woken thread taking 1.7 µs (traced) from its switch to its program, against Linux's 0.65 µs, and named this as K252's next step. Timed in parts here, untraced: two-thirds of it was the woken thread going round its wait loop once more for nothing. Fixed in `threads::wait_any_until_ns`, the one wait every kernel wait goes through.*

## Measured (throw-away stamps, taken out)

Six TSC stamps on the woken thread's CPU, counted only when all of them came in order on one CPU, for a futex wait:
- **T0:** just before `context::switch`;
- **T1:** after `switched()`;
- **T2:** `schedule` done (after `reap` and the interrupts back on);
- **T3:** `futex::wait_at` has `wait_until`'s answer;
- **T4:** the dispatcher has the call's result;
- **T5:** at `SYSCALL_END`.

Medians of each 2,048 returns, in 64-cycle steps (TSC 2,918 MHz), from `schedbench split 2` eight times per boot (KVM, 2 CPUs, no tracer running):

| segment | before | after the fix |
|---|---|---|
| T0→T1 the switch's tail | 320 | 384 |
| T1→T2 `reap`, interrupts back | 0-64 | 0-64 |
| **T2→T3 the rest of the wait** | **2,304-2,496** | **448-512** |
| T3→T4 back through `wait_at` | 320-384 | 320 |
| T4→T5 the dispatcher's exit work | 448-512 | 448-512 |
| **the whole way back** | **~3,600 cycles, 1.25 µs** | **~1,700 cycles, 0.6 µs** |

Linux's same way back (switch → futex return, linux-wakeparts-1) is 0.63-0.68 µs. schedbench's busy cross-CPU wake, at its 1 µs resolution, went from 14-16 µs to 13-15 µs over the same 16 splits.

## The cause

`wait_any_until_ns` waits in a loop. Each pass follows rule 2:
1. join the queues;
2. `announce` the thread as waiting (the scheduler's lock);
3. look at the condition;
4. `schedule`.

After a wake it left the queues and went round again. Being woken, the second pass found the condition over, so it `stay()`ed (the scheduler's lock again), left the queues, and only then returned. Every woken waiter in the kernel paid for a second wait being set up and undone: 0.65 µs under KVM.

## The fix

After a wake, before going round, the loop asks the question it already asks on the way in: `kernel64::waits::before_waiting`, the host-tested rule portwait-1 added.
- Ready → `Done`.
- The deadline gone → `Interrupted` if an interruption is waiting, else `TimedOut`, in the waiting path's order.
- Anything else → round the loop as before: a spurious wake, or a kill or signal with time left. `before_waiting` does not look at an interruption while there is time; the rule-2 pass finds it, as before.

So it answers only what the waiting path's next pass would have answered, in the same order, and nothing else changes. Every kernel wait comes through here, so channels, ports, calls and object waits all gain, not just futexes.

### A kill or a signal around the check (TheJat-WSL's question, mail 256)

- **Before the check, with time left (or no deadline):** the condition still holds (nothing came), so `before_waiting` says Wait without looking at the interruption. The loop goes round, and rule 2's pass finds `interrupted()` after `announce`, as it always did → Interrupted.
- **Before the check, with the deadline gone:** `before_waiting` asks `interrupted()` first, then answers TimedOut. That is the waiting path's own order (`condition`, then `interrupted`, then the clock).
- **What was waited for came, and a kill as well:** Done. The old second pass gave Done too: it looks at the condition before `interrupted()`. The kill is then taken on the way out (`process::stop_if_killed` in the system call's exit), as for any call that finished as the kill came.
- **After the check:** the wait is over, and the call returns; the kill or signal is taken at the system call's exit, as it would have been after the old pass's look.
- **THREAD_INTERRUPT** (J59's cancel): `interrupted()` takes it. `before_waiting` calls it only with the deadline gone, and only once, so it is never taken without its wait ending Interrupted. Its host test (`waits.rs`, "ready ... an interruption is not even looked at") holds that.

- **A deadline passing in the same moment as the wake** (mail 257):
  - Woken by what it waited for: Done, whatever the clock says. That was the old pass's answer too: the condition is looked at before the clock.
  - Woken by its timer (a sleeper's wake at its deadline) with nothing come: `now >= deadline` → `interrupted()` → TimedOut or Interrupted. The old pass gave the same, in the same order.
  - Woken just before the deadline (nothing come, `now < deadline`): Wait, round the loop. The rule-2 pass sleeps again for what is left, as the old loop did.

  `now_ns()` is read once for the check, after the wake. The old pass read it once too, after its look.

No case returns something the old loop could not have returned at the same moment.

## Bugs

### 1. Every woken waiter set up and undid a second wait before returning

- **Evidence:** linux-wakeparts-1's split. From the switch to the woken thread to its program, TheTaaJ took 1.7 µs (traced) against Linux's 0.5 µs. The throw-away stamps put 0.65 µs of it in `wait_any_until_ns` ("Measured" above).
- **Cause:** after a wake the loop went round again. It joined the queues, announced the wait under the scheduler's lock, found the condition over, `stay()`ed under that lock again, and left the queues ("The cause").
- **Fix:** the check `before_waiting` makes is made right after a wake, so a woken waiter returns at once ("The fix"). A kill or a signal around the check: see TheJat-WSL's question above.
- **Proof:** the way back 1.25 → 0.6 µs, and the interleaved runs in the testing note, below. The busy wake's 20 µs in one batch was host noise, not a bug: the interleaved rerun shows it.

## Testing note

- Host: the kernel's 644 tests (`before_waiting`'s own among them). The four targets build; x86_64 has only the known `set_energy_saving` warning (it gets used on sched-29).
- Boots, all passed: kill64, smp64, thread64, times64, fuzz64, ipcbench64, schedbench64, wakeparts64, boot64, aarch64-thread, aarch64-times, aarch64-fuzz, aarch64, riscv64, loongarch64.
- **A scare, and why it was noise:** in that batch, wakeparts64's untraced `schedbench` gave 20 µs for the busy wake, and its traced whole 17.6-18.2 µs, both above the 15-18 µs before the fix. The two stamped kernels (without and with the fix) were then run through `wakeparts-test.sh` interleaved, two rounds each:

  | busy wake (2 / 4 CPUs) | without the fix | with the fix |
  |---|---|---|
  | "back in its program", traced | 1599 / 1735, 1805 / 1855 ns | 859 / 981, 1055 / 1004 ns |
  | the whole wake, traced | 14692 / 16302, 15666 / 18281 ns | 13846 / 16708, 15248 / 16458 ns |
  | schedbench, untraced | 16 / 16, 19 / 18 µs | 15 / 15, 15 / 18 µs |

  The fix is better in every pair but one (the whole, 4 CPUs, round 1, within its spread), and the 20 µs did not come again. It was one run during an hour of boots on this host, which stalls now and then (sched-5). The lesson again: single runs mislead, so interleave.
- The measurement above: an ISO with the stamps, before and after, two boots each, interleaved.
