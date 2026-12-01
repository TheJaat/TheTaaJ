# Idle CPUs stop ticking

*Journal entry #NNN · a step, MaK-WSL/sched's K72 (idle CPUs that sleep). K192 and K157, planned for the same branch, are not built: see the end. **Built on branch `sched-cpus`** (entry NNN, K74/K102/K7), which it needs merged first. Written on MaK-WSL/sched, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

Since K24 a CPU's timer is one-shot, but every CPU still set it for its next 10 ms tick, idle or not. An idle CPU was woken a hundred times a second to find nothing to do. On a laptop that is battery, and under a hypervisor it is a host CPU taken a hundred times a second per idle guest CPU.

## What changed

**1. The timers can stop their ticks** (x86's TSC and local APIC timer, AArch64's generic timer; `arch::irq::Timer::stop_ticks` and `resume_ticks`).
- Stopped, a CPU's next tick is "none" (`NO_TICK`): the x86 one-shot timer is given a count of 0, which stops it, and AArch64's compare value is set to the largest there is, which the counter never reaches.
- The timer then interrupts only for what `wake_by` asks: a sleeper's time. That interrupt counts no tick.
- Resumed, the next tick is a tick from now, unless the timer is already set sooner.

**2. The idle loop stops them** (`threads::stop_ticks_while_idle`). Before it halts, a CPU other than CPU 0 stops its ticks and sets its timer for its own first sleeper. CPU 0 keeps ticking: it keeps the time for everyone (`interrupts::timer_tick`), and its ticks write programs' queued output.

**3. `schedule` starts them again**, first thing, before choosing. Whatever runs next has its slice counted down by ticks. It does nothing if they were not stopped, so the cost on a busy CPU is one load.

**4. A self-test** (`selftest::system`, after the SMP test). While the self-test thread sleeps 50 ticks on an otherwise idle machine, each CPU but 0's timer interrupts are counted (`threads::timer_interrupts_on`); the busiest must have fewer than 25; it had 50 before. The quietest of up to ten tries counts, because a service starting meanwhile keeps a CPU busy, and busy it ticks. "[selftest] idle CPUs: at most N timer interrupts each in 50 ticks (K72)".

## Bugs

**1. Mine, caught before it ran:** I first wrote K72 in `sched-cpus`' tree. It was taken back out before that branch was committed, and put on this branch on top of it.

**2. The night test's `aarch64-gui-test`: the terminal's selection was "cWelcom", not "Welcome".** Found on 2026-12-01 by the night test (this branch with main merged in, entry 251), twice: the full run and `make test64-again`. The check `the terminal's selection, pasted, was not "Welcome" (K120)`; the log had `[shell] line: "echo cWelcom"`. It passed on main just before (entry 251's night test) and in this branch's own checks.
- **Cause:** a race in the shell, older than this branch. The shell logged `[shell] ready - type a command` and only then sent the screen its greeting, "Welcome to TheTaaJ...". The tests start typing when they see "ready", and the terminal shows a typed key at once. The test's first key is the `c` of `counter &`: when it reached the terminal before the greeting, the first row read "cWelcome to TheTaaJ", and the test selects that row's first 7 cells. K72 changed which CPU a woken program runs on, and how soon, which is enough for the key to win under AArch64's emulation.
- **Fix:** the shell sends the greeting and the prompt to the screen first, then logs "ready" (`user/src/bin/shell.rs`, with a comment saying why).
- **Proof:** `aarch64-gui-test` passed 3 of 3 with the fix (it had failed 2 of 2 without it), under the test lock; then this branch's full `make test64` in the night test.

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (KVM for the PC boots):

| Test | Result |
|---|---|
| `smp64-test`, `boot64-test` | passed (`[selftest] idle CPUs: at most 2 timer interrupts each in 50 ticks (K72)`) |
| `schedbench64-test` | passed (1, 2 and 4 CPUs) |
| `aarch64-test` | failed at first, on `sched-cpus`' bug 2 (that entry). All passed with its fix under this branch |

A full `make test64` has not been run on this branch.

## What is still missing

- **K192** (a wake-up on another CPU slower under KVM since K24): not built. The memory of entry 181's measurements says the next step is to count where `schedbench`'s wakes run on both kernels before changing anything. That needs boots under the test lock, and K72 changes what an idle CPU does, so it is measured after K72, not before.
- **K157** (CPU power: C-states with `mwait`, P-states, a policy in user space): not built. QEMU gives neither: no `mwait` under TCG or KVM by default, and no P-states. Built here it would be code no test runs. It waits for the real PC (K1-K4).
- CPU 0 still ticks when idle. Moving the timekeeping to whichever CPU is busy (Linux's "NO_HZ_IDLE" hands it over) is a further step.

## Testing note

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/boot64.log` | `[selftest] idle CPUs: at most N timer interrupts each in 50 ticks (K72)`, N well under 25 |

```
make aarch64-gui-test
```

| Look for | You should see |
|---|---|
| `build/aarch64/gui.log` | `[shell] line: "echo Welcome"`: the terminal's first row is the greeting, with nothing typed in front of it (bug 2) |
