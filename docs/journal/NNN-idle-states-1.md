# The kernel takes the CPUs' idle states from the power service (idle-states-1: K157 step 2, our half)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `cst-1` (its step 2's design, agreed with Track A in mailbox 96). TheKernel: branch `idle-states-1` on cst-1's `c5e6ba7`.*

**Yes: mailbox 19.** TheJat-WSL agreed to the rights word `power` in `servicefile` (asked in mailbox 99). It is added here with its test, and `power.service` grants `system.power power`.

## Why

K157's step 1 (cst-1) read the firmware's idle states. This step hands them to the kernel. The coordinator's rules, agreed with Track A:
- ACPI stays in `power`, and the kernel gets a small table it checks itself;
- one privileged call that only power's capability allows;
- no state entered by a port read;
- halt stays the default.

Track A writes the idle loop's half (choosing and entering a state) on this call. This branch is the call, the checks, the lock-free table, and power's side.

## What changed

- **`abi`:**
  - `rights::POWER` (bit 8), **not in `rights::ALL`**, and `rights::KNOWN` (ALL and POWER), which is what a duplicate may ask for.
  - `call::IDLE_STATES` (80; 79 is shlib-3's, the highest on any branch).
  - `abi::idle`: entries of 16 bytes (kind, mwait hint, exit latency µs, least stay µs). The kinds are halt and mwait only; there is no kind for a port read.
- **`kernel64::idle` (new, host-tested):**
  - `parse` reads the bytes into entries.
  - `check` tests every entry against the CPU and refuses the whole table on any failure. The `Refusal`s, each said in the log:
    - an unknown kind;
    - a halt with a hint;
    - mwait without MONITOR;
    - a hint that leaf 5 does not list, or one past 8 bits;
    - deeper than C1 without ARAT, or without an invariant TSC;
    - a latency over 10 ms, or a stay shorter than the latency;
    - shallower than the entry before.
  - `Published` keeps the table without a lock, as Track A asked:
    - a sequence count, made odd while a writer writes; writers take turns on the count itself;
    - every word an atomic, so nothing is ever freed under a reader;
    - a reader retries if the count was odd or changed.
  - `TABLE` is one table for every CPU, and `describe` gives the log line.
- **`ipc::idle_states`:**
  - needs the system handle with POWER, and only `ALL_CPUS` for now;
  - copies the table in, checks it against `arch::energy::idle_features()` (CPUID leaves 1, 5, 6 and 0x80000007), and publishes it;
  - logs `[idle] every CPU: C1 halt (1 us); C2 mwait 0x10 (50 us)` or `[idle] a table refused: entry 1: mwait, and this CPU has no MONITOR/MWAIT`.
  - On AArch64 it is UnknownCall.
- **The kernel's boot (`main.rs`, two lines):** init's system handle carries ALL and POWER, since ALL alone leaves POWER out. `HANDLE_DUPLICATE` accepts `KNOWN`.
- **`init`:**
  - "system.power" is init's own handle, and only `power.service` is granted it.
  - "system.debug" is now a copy with ALL. Before, it was init's own handle, which now also carries POWER.
  - If a copy fails, the narrower handle stands in, never the one with POWER.
- **`devices::acpi_cstate::kernel_table`:**
  - builds the kernel's table from a processor's states: halt, and Intel's mwait without bus-master avoidance;
  - leaves out a port read, an unknown register, a bus-master-avoidance state, or more than four, and says why for each;
  - sets the least stay to three times the latency.
- **`power`:**
  - after saying the states, hands the first processor's table to the kernel, if every processor with a `_CST` has the same one. Otherwise it says the tables differ, since per-CPU tables are a later step.
  - It logs the result: taken, refused (the kernel's log says why), or "no POWER right (power.service's grant)".
- **`taaj::idle_states`:** the wrapper.

- **After the yes (mailbox 19):**
  - `servicefile` has the rights word `power` (`abi::rights::POWER`), with the test `the_power_right_is_a_word`.
  - `power.service`'s `grant system none` became `grant system.power power`. It stays in the same place, so power's `startup_handle(2)` is still the system handle, and ENERGY_INFO and SUSPEND work with it as before.
  - In `thermal-test.sh` boot 3 (TheKernel), the table must have been handed over. The kernel either takes the 2 states (where the CPU has MONITOR/MWAIT) or refuses them (TCG, most KVM guests). Power must never report that its handle has no POWER right.

## How I checked it

- `servicefile`'s tests: 12 pass.

- **`kernel64`, `cargo test --lib`, the idle tests:**
  - a good table taken and described, and the empty one ("halt only");
  - sizes that are not a table;
  - each refusal: the port-read kind, the halt hint, no MONITOR (TCG), each bad hint, no ARAT, no invariant TSC, the latencies, the order, five entries;
  - the published table read whole and taken back;
  - three reader threads that never see a torn table while a writer replaces it at least 20000 times.
- **`devices`, `cargo test`:** 53 pass. `the_kernels_table_has_no_port_reads`:
  - the fake `_CST` gives halt and mwait 0x10, and C3 is left out as a port read;
  - five states, a bus-master one and an unknown one: four taken, three left out, each said.
- **`cargo check`:** clean, with no warnings, for the kernel (`--release`), `power` and `init`.
- **Boot tests: for the night**, after TheJat-WSL's yes and `power.service`'s grant:
  - `thermal64-test` boot 3: under TCG, `[idle] a table refused: entry 1: mwait, and this CPU has no MONITOR/MWAIT`, and power says the kernel refused;
  - under KVM with `-cpu host` (where MONITOR, ARAT, an invariant TSC and leaf 5 are there): `[idle] every CPU: C1 halt (1 us); C2 mwait 0x10 (50 us)`.
  - The check must accept either line, as the machine decides.

## Bugs

**1. The concurrency test failed on a loaded host: the readers had not run yet.**
- **Evidence:** `readers_never_see_a_torn_table` panicked at `r.join().unwrap() > 0`. The sweep was running beside it at nice 19.
- **Cause:** the writer's 20000 publishes ended before any reader thread was scheduled, so nothing was tested.
- **Fix:** the writer goes on until the readers have read at least 20000 times as well, within 20 s, and the test asserts that they did.
- **Proof:** it passes, in 0.3 s.

## What is still missing

- **Track A's half** is on `idle-loop-1`, and the counters in ENERGY_INFO are on `idle-stats-1`.
- **Per-CPU tables:** the MADT's ACPI processor ids, and power sending one per UID.
- **Sending again** when `_CST` is notified (0x81).

## Added by the idle loop's half (idle-loop-1, Track A)

- **`Published::read` spins while a writer is at it.** The idle loop reads the table with interrupts masked. A writer preempted half way through `publish` would keep that CPU spinning until the writer ran again, and the masked CPU could not take it. Agreed with the coordinator: the idle loop never waits on a writer.
- So `Published::try_read` was added to this module, in Track A's stacked branch `idle-loop-1`. It reads once and gives None if a writer is at it, before or during the read. On None the idle loop halts as if there were no table, and reads again at its next round.
- Its host tests: `a_read_during_a_write_returns_none` (an odd count gives None at once), and `try_read_never_sees_a_torn_table` (200,000 reads against a writer alternating two tables: never a mix).
- `read` is kept for callers that may wait.

## Testing note

Under TCG the table is always refused: there is no MONITOR. Under KVM it depends on the host's CPUID, and a host without ARAT or an invariant TSC refuses C2. Read the `[idle]` line first, then power's. If power says "no POWER right", `power.service` still has `grant system none`: the servicefile word and that line belong together.
