# P-states handed to the kernel: PERF_STATES, its checks, and power's side (pss-2: K157)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `cpu-notify-1`. TheKernel: `pss-2`. Track C's half of the step-2 design in `NNN-pss-1.md` (agreed with Track A, mailbox 109); Track A builds its half (`perf::choose`, `BUSY_NS`, the window, the boost, the `wrmsr`) on this branch.*

## Why

pss-1 only read and logged the firmware's P-states. Step 2 lets the kernel choose each CPU's speed from its load. For that, the kernel needs a table it can trust. As with the C-states, ACPI stays in `power`: the kernel receives only a small checked table, and never writes a value that is not in it.

## What changed

- **TheKernel, `abi`:**
  - `call::PERF_STATES` (81, `PERF_STATES(system.power, domain, table, count, limit)`) and `abi::perf`.
  - Each entry is 16 bytes: MHz, the IA32_PERF_CTL value, latency in µs, power in mW. There are at most 16 entries, fastest first.
  - `ALL_CPUS` is the only domain for now. `HWP` is the answer's flag.
- **TheKernel, `kernel64::perf` (new, host-tested):**
  - **`parse` and `check`** take the whole table or none of it. A table is refused when:
    - the CPU is not Intel with EIST, or runs under a hypervisor (`NotFound` to the caller);
    - the limit is not an entry;
    - frequencies do not strictly fall;
    - a latency is over 10 ms;
    - a control value is past 16 bits;
    - a ratio is 0, or outside MSR_PLATFORM_INFO's range. The first entry may go over the non-turbo maximum only when it is ACPI's turbo entry, 1 MHz over the next.
  - **`Published`** is the table as a seqlock, like `idle::Published`. `try_read` returns None while a writer is in the middle, so the scheduler never waits. `version()` tells a reader holding a copy whether to read again.
  - **`with_hwp_max`** sets IA32_HWP_REQUEST's maximum to `_PPC`'s ratio. The value is kept inside IA32_HWP_CAPABILITIES' range and never set under the request's own minimum.
  - **`Residency`** holds each CPU's time at each entry, plus its change count. The scheduler calls `switched(cpu, index, now)` when it writes a new speed. The counts are cleared for a new table.
- **TheKernel, the call (`ipc::perf_states`):**
  - The checks run against `arch::energy::perf_features`. MSR_PLATFORM_INFO is read only on an Intel CPU with EIST and no hypervisor.
  - **Under HWP,** the table is not used. `limit`'s ratio becomes HWP's maximum on every CPU at its next tick, applied together with the profile's preference: energies' `set_hwp_max`, with `set_epp` now `set_hwp(epp, max)`. The answer is `HWP | ratio`.
    - *A change from the design, which said `AlreadyExists`:* the call does something under HWP, so it answers with what it did rather than an error. abi's `Error` also has no `AlreadyExists`.
  - **Otherwise** the table is published, the counts cleared, and the result logged: `[perf] every CPU: 2601 MHz (turbo) .. 800 MHz, 4 states, the fastest allowed 2600 MHz`.
- **`devices::acpi_pstate`:**
  - **`kernel_table`** builds abi::perf's entries. It refuses a control register that is not the CPU's MSRs (System I/O: not the kernel's to write), more than 16 states, and a control value past 32 bits. A `_PPC` past the end becomes 0.
  - **`_PSD`** is read: `parse_psd` and `read_psd` return a `Dependency` whose `per_cpu()` is true for HW_ALL or a domain of one CPU.
- **`taaj::perf_states`.**
- **`power`'s `say_pstates`:**
  - After saying each processor's table as before, it hands one table for every CPU to the kernel, but only when every processor's `_PSS` is the same and no domain is coordinated by software.
  - It says what came back: taken, HWP, not this CPU, no POWER right, or refused.
  - It runs again on Notify 0x80 (cpu-notify-1) with the new `_PPC`, so a lowered limit reaches the kernel.
- **`thermal-test.sh`, boot 3:** in QEMU the kernel refuses the fake table, since there is no EIST and there is a hypervisor. The test checks both the kernel's line and power's line.
- **pss-1's journal:** the design now carries Track A's five changes.

## How I checked it

- **`kernel64::perf` host tests (6):**
  - a firmware table with a turbo entry is taken;
  - every refusal;
  - bytes to entries, and MSR_PLATFORM_INFO's ratios;
  - HWP's maximum clamped, never above the CPU's highest or under the request's minimum;
  - `try_read` returns None in the middle of a write, and the table again after;
  - residency per entry, NONE, out-of-range CPUs, and clearing.
- **`devices`** (60, 2 new): the fake firmware's table as kernel bytes (2400 MHz, 0x1800, 10 µs, 35000 mW), I/O, too many states, a wide control value, `_PPC` past the end, and `_PSD`'s three coordination types, its shapes and a one-CPU domain.
- **`cargo check`:** the kernel for x86_64 and aarch64, and `power`.
- **Boot tests: for the night** (`thermal64-test`, boot 3).

## Bugs

None found in this step.

## What is still missing

- **Track A's half:** `perf::choose`, `BUSY_NS`, the window, the boost and the `wrmsr` (on this branch, next).
- **The counters in ENERGY_INFO's longer reply** (`IDLE_VERSION` 2): this needs idle-stats-1, which this branch does not yet sit on. `perf::RESIDENCY` is ready for it.
- **Software-coordinated `_PSD` domains, per-CPU tables, and AMD's `_PCT`.**
- **A real PC:** QEMU and KVM have no EIST, so only the refusal is ever seen in a boot.

## Testing note

In QEMU, `[perf] a table refused: this CPU's speed is not set through IA32_PERF_CTL here` is expected, followed by power's `P-states: not handed over - the kernel cannot set this CPU's speed`. On a real Intel PC with HWP, expect `the CPU chooses its own speed (HWP) - _PSS not used`. Without HWP, expect `[perf] every CPU: ...`. Any other refusal there means the firmware's table disagrees with the CPU: the line names the entry.
