# The processors' P-states read and said (pss-1: K157's P-states, first step)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `idle-states-1` (025d83b58). TheKernel: branch `pss-1` (thermal-test's P-state lines), on idle-states-1's kernel (8f58ce7): e3db79d.*

## Why

K157 covers both halves of CPU power: idle states (C-states, done through `cst-1`, `idle-states-1` and Track A's `idle-loop-1`) and speeds (P-states). Where a CPU has no HWP (power-2 uses it where it exists), the firmware's `_PSS` is the only list of speeds the OS may ask for, and `_PPC` is how the firmware caps them (on battery, or when hot). As with `cst-1`, this first step only reads and says them. Which speed a CPU runs at is a policy for the scheduler's lane, to be agreed with Track A before anything reaches the kernel (the coordinator's condition).

## What changed

- **`devices::acpi_pstate` (new):**
  - `parse_pct` reads `_PCT`'s two Generic Register buffers. Intel's Functional Fixed Hardware means the MSRs; System I/O means a port and its width; anything else is kept as unknown.
  - `parse_pss` reads the states, fastest first: six integers each (MHz, mW, latency, bus-master latency, control, status). Numbers are clamped to u32 rather than wrapped. A wrong shape is refused with the reason, and so are more than `STATES_MAX` (64) states.
  - `read(aml, path, host)` returns None when a processor has no `_PSS`. It reports an error for `_PSS` without the `_PCT` the specification requires. `_PPC` may be a name or a method, and counts as 0 when absent.
  - `describe` writes e.g. `2400 MHz 35000 mW, 1800 MHz 20000 mW, 800 MHz 6000 mW (10 us); control the CPU's MSRs; _PPC 1: up to 1800 MHz`. A `_PPC` past the last state is said as ignored, as Linux ignores it.
  - It reuses `acpi_cstate::processors` (Processor objects and ACPI0007 devices).
- **`power`:** `say_pstates` runs after `say_cstates` at its start. It says each distinct table once, says a table that could not be read, and counts the processors with no `_PSS`.
- **`tools/fake-ssdt.py --pss 1`:** adds `_PCT` (both registers fixed hardware), `_PSS` at 2400/1800/800 MHz (35/20/6 W, 10 µs, control = the ratio in bits 15:8 as Intel's tables give it) and a `_PPC` method returning 1 to the fake processor `\_SB.CPX0`. The output of `--cst` alone is byte for byte unchanged; `cmp` against `ssdt-cstates.aml` confirmed it.
- **`devices/testdata/ssdt-pstates.aml`** and its README line.
- **`thermal-test.sh` (TheKernel):** boot 3's table is now made with `--cst 1 --pss 1`. Its checks now include the P-state line and the count of processors without `_PSS`.

## Step 2's design (agreed with Track A, mailbox 109)

Track A agreed with five changes (mailbox 109, through the coordinator, 2026-12-10). They are written into the points below and marked *(109)*.

These are the answers to the five open points below, following the coordinator's recommendation. The microkernel rule is the same as for C-states: ACPI stays in `power`, and the kernel receives only a small checked table.

1. **Who chooses the speed: the kernel, per CPU, from load.** Load changes every few milliseconds and is known only inside the scheduler, so a round trip to `power` would always be late.
   - **The choice is a small host-tested function outside the scheduler,** `kernel64::perf::choose(util, entries, limit, policy) -> index`, as `idle::choose` is.
     - `util` is the CPU's busy share of the last window, from per-CPU busy nanoseconds that Track A adds in `threads::charge` *(109: sampling at the tick reads ~100% on a tickless CPU, which only ticks when busy)*.
     - The target is 1.25 × the **current** speed × `util` *(109: not the fastest - `util` is measured at the speed the CPU ran, not scaled to the fastest, so the current speed is what it is a share of)*. The pick is the slowest state at or above the target, within `[limit, last]`.
   - **`power` sets only the bounds and the policy:**
     - `performance`: always the fastest allowed state.
     - `balanced`: the rule above.
     - `saver`: the rule above, capped at the middle state.
     - The existing power profile (K246, ENERGY_INFO's profile word) chooses the policy, so `profile` and thermal-1's passive cooling (which holds `saver`) need no new call.
   - **When the choice runs:** at the scheduler's tick, or at a wake-up after an idle of at least one window. A change is made at most once per window. The window is 10 ms, or 1000 × the table's transition latency if that is longer, capped at 100 ms *(109)*. The change happens on the CPU itself, as one `wrmsr IA32_PERF_CTL` (0x199), and only when the index changes *(109: the cost accepted - about 0.1% at worst, and only on a change)*.
   - **Interactive boost:** when the scheduler actually **chooses** a thread of interactive priority (K-sched's priority classes) to run on a CPU, that CPU goes straight to the fastest allowed state for one window, like Linux's iowait/uclamp boost *(109: on the choice, not on the wake-up - a woken thread may run elsewhere, or not at once)*. Typing never waits for the ramp.
2. **The table reaches the kernel through a checked call on `system.power`:**
   - **The call:** `PERF_STATES(system.power, domain, table, count, limit)`.
   - **The table:** `abi::perf` entries of 16 bytes: MHz, the control value, transition latency (µs), power (mW). There are at most `ENTRIES_MAX` (16) of them, fastest first.
   - **`limit`:** `_PPC`, an index into the table.
   - **Rights:** only `rights::POWER`, like `IDLE_STATES`. All or nothing: the entries taken, or `InvalidArgument`.
   - **The kernel's checks (Intel, step 2):**
     - The CPU has EIST (CPUID.1:ECX.7) and no hypervisor (writes there are ignored or trapped).
     - HWP is off (see point 5).
     - Each control value fits in 16 bits, and its ratio (bits 15:8) lies between MSR_PLATFORM_INFO's minimum (bits 47:40) and its maximum non-turbo ratio. The first entry may also be the turbo request, the one ACPI gives as "max + 1 MHz".
     - Frequencies strictly decrease, latencies are at most 10 ms, and `limit < count`.
   - **Never written:** a value that is not in the table, or a port. `_PCT`'s System I/O registers are refused in `power`, as C3's port read is.
   - **AMD's** fixed-hardware `_PCT` (MSR C001_0062, a P-state number) is refused in step 2 and said as such. It is a later step with its own checks (C001_0061's limit).
   - **Publication:** the table is published as `idle::TABLE` is, a seqlock with `try_read`, which never waits on its writer.
3. **`_PPC` changes are sent again by `power`.**
   - The firmware's Notify 0x80 on a processor already reaches `power` through the SCI path (gpe-1). Power then evaluates `_PPC` again and repeats the call with the new `limit`; the whole table is published again, which is simpler than a second call.
   - A CPU running faster than the new limit drops to it at its next choice, at most one window later. Linux allows the same.
4. **`_PSD` is respected.**
   - **No `_PSD`, or `HW_ALL` (0xFE)**, which is most Intel machines: each CPU writes its own request, and the hardware coordinates them. Step 2 does exactly this.
   - **`SW_ALL` (0xFC) and `SW_ANY` (0xFD):** the request must be made for the whole domain. `SW_ANY` means the fastest request of any of its CPUs, written by one of them. `SW_ALL` means the same value written on every one.
   - In step 2, `power` reads `_PSD`. For SW domains it does not make the call, and says `P-states: software-coordinated domains (_PSD) - a later step`.
   - The call's `domain` argument is already in the ABI (step 2 passes `abi::perf::ALL_CPUS`), so per-domain tables need no new call. Per-CPU and per-domain tables come with the MADT's ACPI processor ids, the same later step as per-CPU C-states.
5. **HWP is preferred where present, with the table only as a fallback.**
   - With HWP (CPUID.6:EAX.7) on, which power-2 already uses for the profile's speed preference, the CPU ignores IA32_PERF_CTL. The kernel therefore refuses the table (`AlreadyExists`), and `power` says `P-states: the CPU chooses its own speed (HWP); _PSS not used`.
   - With HWP, `_PPC` becomes IA32_HWP_REQUEST's maximum: the same limit, written as a ratio. That is part of step 2 too, so `_PPC` is obeyed either way.

**Also:**
- Time spent in each state, per CPU, goes into ENERGY_INFO's longer reply as `IDLE_VERSION` 2 (idle-stats-1's layout, extended), and `energy` shows it.
- AArch64's CPPC (`_CPC`) is out of scope.

**Proposed split:**
- **Track C:** `abi::perf`, the call and its checks, `power`'s side (`_PSD`, the Notify re-send, the HWP limit), and the counters.
- **Track A:** `perf::choose`, the window, the boost, and the `wrmsr` in the scheduler's tick and wake paths, as with idle-loop-1.

## How I checked it

- **`devices` tests:** 56 pass, 3 of them new.
  - The fake table read through the AML interpreter, `_PPC`'s method included, and None for a processor without `_PSS`.
  - Every refusal: not a package, a state of the wrong shape, too many states, `_PCT`'s shape, a non-buffer register, and a short descriptor. Also huge numbers clamped, and I/O and unknown registers.
  - `_PPC` 0 and past the end.
- `cargo check --release --bin power`.
- **Boot tests: for the night** (`thermal64-test`, boot 3).

## Bugs

None found in this step.

## What is still missing

- **Step 2:** the design above, waiting for Track A's review. `_PSD` is read in that step.
- **`_TSS`/`_PTC`** (throttling) are not read yet.

## Testing note

If `thermal64-test` fails only on the P-state line, look at what power said for `\_SB_.CPX0`. "could not be read (_PPC: ...)" means the interpreter failed on the `_PPC` method. That is the one new AML feature used here; the host test covers it with the same table. If the C-state lines fail as well, the table didn't load: check `fake-ssdt.py --cst 1 --pss 1`'s output.
