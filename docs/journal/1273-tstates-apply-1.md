# tstates-apply-1 (M7, K157): the T-states applied - IA32_CLOCK_MODULATION written

*Journal entry · TheJat-WSL, 2026-12-23. On `main` (80f402666); TheKernel tstates-apply-1 on TheKernel's main (6212584). K157 (CPU power) with K243 (temperature): what tstates-1 (journal 1066) left out - "applying the limit needs a kernel call for IA32_CLOCK_MODULATION (an ABI change, later)". TheKernel: abi (call 106 THROTTLE_STATES, `abi::throttle`), kernel64 (throttle.rs, new; ipc.rs, syscall.rs, energies.rs, arch/x86_64/energy.rs, lib.rs), scripts/thermal-test.sh, scripts/python-tools-test.sh. TheTaaJ: devices/src/acpi_pstate.rs (`throttle_table`), devices/testdata (ssdt-tstates.aml, README), user/src/lib.rs (the wrapper), user/src/bin/power.rs, tools/fake-ssdt.py (`--tss 1`), fuzz (throttle_table), tools/fuzz.sh (its seeds), docs/items/era-27.md (K157's and K243's rows). No .service or .manifest change: power already holds "system.power" with the POWER right (idle-states-1).*

## Why

tstates-1 reads each processor's `_TSS`, `_PTC`, `_TPC` and `_TSD`, and energy-cap-1 turns `_TPC`'s share into the kernel's speed cap (a P-state ceiling). The throttling register itself, IA32_CLOCK_MODULATION (MSR 0x19A), was never written. A machine whose P-states the kernel cannot set had no brake at all: one with HWP and no `_PSS` handed over, or one where `_PSS` was refused. The firmware's `_TPC` then did nothing.

A T-state is the CPU's clock gated for part of the time, at the same voltage. It is the last brake firmware uses when a zone is too hot. It saves little power, but it always slows the CPU down. It is also the only brake left on a CPU whose P-states are already at their slowest.

## What changed

- **abi**: `call::THROTTLE_STATES = 106` (`LAST` raised to it), and `abi::throttle` with its entry layout: percent, control, latency us, power mW, 16 bytes. Also ENTRIES_MAX 16, LATENCY_MAX_US 10 ms, CONTROL_ENABLE (bit 4). The call takes (system, table, count, limit) on the system handle **with POWER**, as PERF_STATES does. 106 is the first number free on every TheKernel branch; the mailbox has no claim on it.
- **kernel64/src/throttle.rs** (new, host-tested):
  - `parse`: the table's bytes as entries.
  - `duty`: the share a control value runs the CPU at, or None if the CPU does not take that value. The duty cycle is in eighths (bits 3:1), or in sixteenths (bits 3:0) where CPUID leaf 6 EAX bit 5 says the extended duty cycle is there. Refused:
    - bits past the five;
    - duty bits with modulation off;
    - a duty of 0 with modulation on (reserved);
    - bit 0 without the extended duty cycle.
  - `check`: the whole table or none. Refused:
    - a CPU that is not Intel's;
    - no clock modulation (CPUID leaf 1 EDX bit 22);
    - **a hypervisor**: no hypervisor passes the MSR through, the same rule PERF_STATES has;
    - a limit that is not an entry;
    - a first entry that is not (100 %, 0);
    - a share of 0, or one not below the share before it;
    - a latency over 10 ms;
    - a later entry with modulation off;
    - **a duty cycle more than half a step from the share its entry says.** A table cannot slow a CPU more, or less, than it claims to.
  - `describe`, and `Applied`: the value in force and how many times it was set, read lock-free. Each CPU writes the value when its own count is behind, and nothing is written before a table was ever taken.
- **ipc.rs `throttle_states`**: copies the table in, parses and checks it, and says why if it refuses. NotFound means a CPU it cannot modulate, InvalidArgument a table it refuses, UnknownCall anything that is not x86.
  - It sets `Applied` to `limit`'s control value. It logs only when the value in force changes: `[throttle] every CPU: 100 %, 75 %, ...; the clock modulated to 75 % (state 1, IA32_CLOCK_MODULATION 0x1c)`, or `... the full clock (state 0)`.
  - `count` 0 takes the table back, with every CPU at the full clock. Before any table was taken, it touches nothing.
- **energies.rs**: in `on_tick`, each CPU writes its own MSR when `Applied` is ahead of it (x86 only). `apply_again` (an S3 wake) also marks the T-state to be written again, because a wake resets the MSR to the full clock.
- **arch/x86_64/energy.rs**:
  - `throttle_features` (CPUID);
  - `set_clock_modulation`: the low five bits written, the rest of the MSR kept.
- **devices `acpi_pstate::throttle_table`**: a `TStates` as the kernel's table. `_TPC` past the last state means state 0. It refuses, with a reason:
  - a `_PTC` in System I/O;
  - no `_PTC` (the processor block's P_CNT, not read);
  - more than 16 states;
  - a control value past 32 bits.
- **power, the policy**:
  - `tstates_text` also builds one table for every CPU (`kernel_tstates`). Every processor with a `_TSS` must have the same one, all of it read, coordinated by the hardware; otherwise it says why. A `_TSD` domain coordinated by software is a later step, as `_PSD`'s.
  - `Firmware::apply_throttle` runs first in `apply_cap`: at start, and after each Notify 0x82 re-read. It hands the table and `_TPC` over once per change, and takes a held table back when the T-states go away.
  - Where the kernel holds the table, it modulates the clock to `_TPC` itself, and **`_TPC` is no longer part of the speed cap**. Both at once would throttle twice. Where the kernel refuses the table (a VM, no clock modulation, a table it does not take), `_TPC` stays the speed cap, as energy-cap-1 made it. Each answer is said once.
- **tools/fake-ssdt.py `--tss 1`**: CPX0 gains `_PTC` (the MSRs), `_TSS` at 100, 75, 50 and 25 % (control 0, 0x1C, 0x18, 0x14), and a `_TPC` method that returns 1. `devices/testdata/ssdt-tstates.aml` is made from it.
- **thermal-test.sh, boot 3**: the C-states SSDT is now made with `--tss 1`. The boot checks:
  - power says the T-states;
  - QEMU's own processors are counted as having no `_TSS`;
  - the kernel refuses the table (`[throttle] a table refused: this CPU's clock is not modulated through IA32_CLOCK_MODULATION here`);
  - power says so and keeps `_TPC` as the cap (`... capped at 75 % (the firmware's throttling limit (_TPC))`);
  - no `[throttle] every CPU` line appears.
- **python-tools-test.sh**: runs fake-ssdt with `--tss 1` too.

## Bugs

- **A table could have slowed the CPU more than it said** (found in design, before writing): PERF_STATES checks each ratio against MSR_PLATFORM_INFO, but a T-state's only claim is its percent. A `_TSS` saying 62 % with control 0x14 (25 %) would have been taken. `check` now compares each control's duty cycle with its share (`Refusal::Duty`), within half a step. Test: `every_refusal`'s 62 %/0x14 case.
- **An S3 wake would have left the CPU at the full clock** while the kernel believed `_TPC`'s state was in force. The MSR is reset by the wake, and the per-CPU count still said it was up to date. That is the same bug s3-msrs-1 fixed for HWP, so `apply_again` now marks the T-state too.
- **`_TPC` would have throttled twice**: once as energy-cap-1's speed cap and once as modulation. Power now drops `_TPC` from the cap while the kernel holds the table.
- Mutation testing found one test missing: `Applied::due` without its "a table was ever taken" check was caught only for count 0, not after a wake (`u64::MAX`). A test was added. It also found a check that could never fire: `percent > 100` was redundant after the first entry must be 100. It was removed.
- None found in the code this builds on (tstates-1, energy-cap-1).

## Tests

- Kernel host tests (`cargo test --lib --target x86_64-unknown-linux-gnu` in kernel/kernel64): 735 pass, 3 ignored. 6 are new in throttle.rs:
  - `a_firmware_table_in_eighths_is_taken`
  - `every_refusal`
  - `the_duty_cycle_is_read_as_the_cpu_runs_it` (half a step, at its edges)
  - `bytes_become_entries`
  - `each_cpu_writes_each_value_once_and_none_before_a_table`
  - `what_is_said`
- abi: 100 pass, including the test that `call::LAST` is the highest call.
- devices: 159 pass. 2 are new:
  - `t_states_become_the_kernels_table`: every refusal, `_TPC` past the end, ENTRIES_MAX exactly;
  - `the_t_states_are_read_from_the_table_and_handed_over`: fake-ssdt's table, through the AML interpreter.
- Mutants (scratchpad mutants3.py): 27 on throttle.rs and `throttle_table`. All are caught but one, which cannot be caught: `> half` against `>= half`. A duty cycle is a multiple of 12.5 % (or 6.25 %), so it is never exactly half a step from a whole percent.
- Fuzz: `tools/fuzz.sh run 300 throttle_table` (new target, FUZZ_JOBS=2). Every table taken must hold: the MSR's bits only, the full clock first, shares falling, modulation on, duty within half a step. Coverage 105, corpus 30, 0 crashes; both seeds (eighths, sixteenths) are taken tables.
- `cargo check --release` of the kernel for x86_64-unknown-none, aarch64-unknown-none-softfloat and loongarch64-unknown-none-softfloat: 0 warnings. It was built with empty stand-ins for the user programs the kernel embeds, removed after. power: `cargo check --release` for x86_64-unknown-none and aarch64-unknown-none, 0 warnings; clippy finds nothing in the new lines (power's three older warnings are elsewhere).
- thermal-test.sh: `sh -n`, and the new patterns checked against the lines the code prints.
- Not booted.

## What is still missing

- `_PTC` absent: the processor block's P_CNT (FADT's DUTY_OFFSET and DUTY_WIDTH) is not written.
- Per-CPU tables, and software-coordinated `_TSD` domains (one request per domain).
- Passive cooling choosing a T-state itself below the slowest P-state (Linux's processor cooling device). The kernel and the call are ready for it. Today only `_TPC` sets the state.
- AMD's equivalent (no IA32_CLOCK_MODULATION; AMD uses P-states and the `_TSS` I/O form) is refused, as NotThisCpu.

## Testing note

Not booted.

- Host: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu throttle`; `cd devices && cargo test acpi_pstate`; `tools/fuzz.sh run 300 throttle_table`.
- Boots:
  - `thermal64-test`, boot 3: the five new lines, and no `[throttle] every CPU` line;
  - `power64-test`, `suspend64-test`, `boot64-test`, `aarch64-boot-test`: no change expected, since there is no `_TSS` there and power hands nothing over.
- By hand, on a real Intel laptop (K3), with `_TSS` in the firmware:
  - at boot the log says `[power] T-states: the kernel took N states for every CPU (clock modulation), _TPC 0 in force - no longer a speed cap`;
  - after a load heavy enough to pass `_PSV`, the firmware's Notify 0x82 gives `[throttle] every CPU: ...; the clock modulated to NN %`, then `the full clock` when it cools;
  - `rdmsr 0x19a` (from Linux on the same machine, for comparison) shows the same duty.
