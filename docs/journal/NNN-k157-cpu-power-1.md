# k157-cpu-power-1 (K157): the CPU's power policy in user space, the kernel's narrow right, idle states from CPUID leaf 5

*Journal entry · TheJat-WSL, 2026-12-27. On stack-night-2 (9171fd579); TheKernel on its stack-night-2 merge (08de3a2d). K157 with K72 and K24.*

## Before starting (no rework)

- **Rows read in full:** K157 (era-27.md), K72 (era-13.md), K24 (mak-wsl.md). K72 and K24 are done (idle CPUs stop their ticks, one-shot timers); K157's row is long and partly stale, and git says more than it.
- **Branches searched** (`git branch -r` for k157, cstate, pstate, cpufreq, cpupower, idle, power, hwp, cppc): cst-1, idle-states-1, idle-loop-1, idle-stats-1, pss-1, pss-2, perf-loop-1, cpu-notify-1, idle-depth-1, mwait-poll-1, tstates-1, tstates-apply-1, energy-cap-1, top-idle-1, m7-power-1, power-1..5, power-setting-2 are all ancestors of this base. Only `small-power-1` is not, and it is not K157's (device power). Nothing named cpupower, cpufreq or hwp exists.
- **Journals read:** 674-cst-1, 675-idle-states-1, 676-pss-1, 677-cpu-notify-1, 678-pss-2, 692-idle-loop-1, 694-idle-stats-1, 695-perf-loop-1, 1003-idle-depth-1, 1004-mwait-poll-1, 1067-energy-cap-1, 1273-tstates-apply-1, 1241-top-idle-1, NNN-m7-power-1 (its K157 section), and big-pm-1's (device power management: it uses neither IDLE_STATES nor PERF_STATES, so nothing here clashes with it). The S3 journals 1028-s3-msrs-1 and 1029-s3-perf-1: an S3 wake resets IA32_HWP_REQUEST, and `energies::apply_again` makes every CPU write it again; whatever this branch adds to that request must ride on the same path.

**What already exists (so it is not built again):**

| The ask | Where it is |
|---|---|
| MWAIT hints from ACPI `_CST` | `devices::acpi_cstate` (cst-1) reads them; power hands one table to the kernel (IDLE_STATES, call 80, on `system.power` with rights::POWER); `kernel64::idle::check` refuses a hint leaf 5 does not list, deeper than C1 without ARAT or without an invariant TSC, and any port-read state |
| HLT when there is no MWAIT | the idle loop halts with no table, or when `choose` picks none (idle-loop-1) |
| The ARAT issue | refused in `check`: no state deeper than C1 without ARAT (there is no broadcast timer, so no deep state at all without ARAT) |
| Per-CPU residency counters | per state, entries and TSC time of the mwait states (idle-loop-1), read through ENERGY_INFO's longer reply (idle-stats-1), shown by `energy` and `top` (top-idle-1) |
| AArch64 idle | WFI; PSCI CPU_SUSPEND not done |
| Frequency | the legacy `_PSS`/`_PCT`/`_PPC` → PERF_STATES (call 81) and a kernel governor (perf-loop-1: from each CPU's load, per window, with a boost); HWP with the profile's EPP and `_PPC`/the thermal cap as its maximum; `_CPC` (CPPC) read and said, not driven (m7-power-1) |
| A policy chosen by user space | the power profile (saver, balanced, performance, auto) through ENERGY_INFO; the shell's `profile` and Settings switch it; the governor's rule and HWP's EPP follow it |

**What is missing, and what this branch builds:**
1. **Idle states when the firmware gives no `_CST`** (QEMU, and many PCs whose firmware leaves C-states to the OS): nothing is offered, so every idle CPU halts. Build a table from CPUID leaf 5's sub-states.
2. **The idle-state limit is a constant** (`IDLE_LATENCY_MAX_US`, 200 µs). Only a policy may change it, so the kernel needs a narrow way to set it.
3. **No per-CPU speed limits or EPP:** the profile is one word for every CPU, and EPP is fixed per profile. Neither a floor (the "performance" mode's) nor a per-CPU ceiling can be set.
4. **No policy service:** the profile is a preference word that the kernel turns into a policy itself. Nothing in user space decides idle limits or speed limits from it.
5. **Halts are not counted:** with no table (every QEMU boot), the residency counters stay empty, so nobody can see the idle loop working.

## The design (written before the code)

**The mechanism lives in the kernel; the policy lives in user space.** The kernel keeps what must react within microseconds: entering a state, the per-window speed choice from load (a user-space governor would have to wake every 10-100 ms on every CPU, which is the power cost K157 exists to remove). User space decides the limits that mechanism works inside, and only one program may set them.

### The narrow right: the cpu-power handle

- **A kernel object `Object::CpuPower`,** offered to init as "cpu-power" at boot, as the jit and linker handles are (jit-1, shlib-8). init serves it under that name. `servicefile` knows the fact `cpu-power`, and only `cpupower.service` is granted it (`grant cpu-power none if cpu-power`). A servicefile test checks that nobody else is granted it and that no manifest uses it.
- **One call, `CPU_POWER(handle, op, cpu, value, out)`** (call 116, the next free number on every branch), refused with WrongType for any other handle, the system handle with POWER included. The power service keeps what it has (the firmware's tables and the thermal cap); the policy's levers are not its.
  - `GET`: `abi::cpu_power::WORDS` words for `cpu`: the profile in force, the idle limit, HWP or not, the P-state table's size and its fastest and slowest MHz, the thermal cap, this CPU's speed limits and EPP, and its halts (count, ns).
  - `IDLE_LIMIT` (`cpu` = ALL_CPUS): the longest exit latency an idle CPU may take, in µs, 0..=abi::idle::LATENCY_MAX_US. 0 means halt only. It replaces `IDLE_LATENCY_MAX_US`, and its default stays 200.
  - `SPEED` (a CPU, or ALL_CPUS): the lowest and highest speed in percent of the fastest, and an EPP or "the profile's". Refused when min > max, max = 0, or anything is over 100.
- **What "nothing else may set frequency" means here:** the thermal cap (power, `system.power`) stays a ceiling over everything, since it is protection. The profile stays a preference word that the user's `profile` command and Settings set. The per-CPU floor, ceiling and EPP, and the idle limit, are this handle's alone.

### The kernel's side

- **`kernel64::cpupower` (new, host-tested):** the stored limits (atomics, one row per CPU, lock-free for the tick and the idle loop), `parse_speed`, and the pure mappings:
  - `floor_count(entries, limit, min_percent)` truncates the P-state table at the slowest entry at or above `min_percent` of the fastest, never above `limit`. The governor's range `[limit, last]` then never goes below the floor, and the floor never lifts a thermal cap or `_PPC`.
  - The ceiling is `perf::capped` with `min(thermal cap, max_percent)`.
  - `hwp_min_ratio(lowest, highest, min_percent)` gives HWP's minimum. `perf::with_hwp_min` writes it into the request, never over the request's maximum.
- **The governor** (threads.rs `choose_speed`): reads the CPU's row each window and passes the truncated, capped table to `decide`, as the thermal cap already is. It never waits, and a change takes effect within one window.
- **HWP** (energies.rs `on_tick`): the EPP is the row's when set, else the profile's; the maximum is `hwp_ceiling` under `min(cap, max_percent)`; the minimum comes from the floor. These go to `arch::energy::set_hwp` with the minimum in bits 15:8 of its ratio argument. Only x86_64 has HWP and reads them; the other architectures' functions are untouched, since other lanes own those files. A change bumps `SET`, so every CPU writes its request at its next tick and again after an S3 wake (`apply_again`, unchanged).
- **The idle loop** (threads.rs): `choose(entries, time_to_timer, cpupower::idle_limit_us())`. Every halt (no table, no state chosen, or a halt entry) adds to `HALTS[cpu]` and `HALT_NS[cpu]`. The time is the halt plus the interrupt that ends it, which is said as such. The cost is two relaxed adds per idle on all architectures.
- **No latency hint exists** from the scheduler or audio (no PM-QoS-like request: idle-loop-1 lists one as a later step). So the policy's idle limit is the only guard, and the performance mode keeps idle CPUs in C1-class states. A real-time thread's wake-up latency is bounded by the limit the policy sets (200 µs balanced). The note stays in "left".

### Idle states from CPUID leaf 5 (power, when no processor has `_CST`)

- `devices::acpi_cstate::leaf5_table(monitor, substates, arat, invariant_tsc)`, pure and host-tested:
  - nothing without MONITOR/MWAIT, so the kernel keeps halting;
  - C1's sub-states (hint 0x00, 0x01, ...) with Linux intel_idle's C1/C1E numbers (1/2 µs and 10/20 µs exit/residency), safe everywhere since the LAPIC timer runs in C1;
  - deeper C-states' first sub-state (hint (n-1)<<4) only with ARAT and an invariant TSC, at conservative exit latencies (C2 100 µs, C3 200 µs, deeper 400 µs) and a residency of 3x, at most `ENTRIES_MAX` (4) entries.
  
  Without per-model tables, the guesses err deep: the idle loop then takes them less often, never wrongly.
- power hands it over through the existing IDLE_STATES, and the kernel checks it as any table.

### The policy service: `cpupower`

- `devices::cpu_policy` (pure, host-tested): the mode from the profile word (saver, balanced, performance; auto has already been resolved by the kernel into one of them, and passive cooling holds saver), then each mode's settings:
  - **performance:** idle limit 20 µs (C1/C1E only), speed 50-100 %, EPP 0;
  - **balanced:** idle limit 200 µs (as before), speed 0-100 %, EPP the profile's (0x80);
  - **powersave:** idle limit 10 ms (the deepest that pays), speed 0-100 % (the governor's saver rule already holds it to the middle), EPP the profile's (0xC0).
- `user/src/bin/cpupower.rs` runs in two ways.
  - **As the service** (startup handle 0 is cpu-power): it applies the settings of the profile in force at its start, then looks once a second (one GET) and applies again only when the profile changes. Each change is logged once: `[cpupower] balanced: idle states up to 200 us, speed 0-100 %, the profile's EPP`.
  - **From the shell** (its manifest says `uses system`): it tries GET on the system handle, is refused, and says so. To switch modes, use the shell's `profile` command or Settings.
- `cpupower.service`: `grant cpu-power none if cpu-power`, started from init.conf before power (which stays last).

### AArch64

CPU_POWER works there too: the limits are stored and GET reads them back. WFI has no depths and the kernel takes no P-state table on AArch64, so nothing changes in how the CPU runs. PSCI CPU_SUSPEND is left: it needs the firmware's idle-state description (the device tree's `idle-states` or ACPI LPI), which no machine here gives.

### Tests planned

- Host: `kernel64::cpupower` (parse, floor, HWP minimum, the rows), `idle::choose` under the limit, `perf::with_hwp_min`; devices `leaf5_table` and `cpu_policy`; servicefile (the grant). About 10 hand mutants.
- Boot (`cpupower64-test`, new): TCG with `-cpu max` (MONITOR, leaf 5 and ARAT if QEMU gives them; the line says what it took), `profile performance` and back, the cpupower lines, `energy`'s idle counters rising between two reads, and `cpupower` from the shell refused. A second boot on QEMU's default CPU (no MONITOR) checks the halt path's counters.
- quickboot64 measured before and after; boot64, aarch64-test, and the S3 and hibernate boots.
- Real hardware's frequency changes are out of scope (real hardware comes later).

## What changed

**TheKernel:**
- **`abi`:** `call::CPU_POWER` (116; `call::LAST` raised to it) and `abi::cpu_power`: the ops GET, IDLE_LIMIT and SPEED, `speed(min, max, epp)`, GET's 14 words, and `IDLE_LIMIT_DEFAULT_US` (200).
- **`kernel64::cpupower` (new, host-tested):** `Speed` and `parse_speed`, `floor_count`, `hwp_min_ratio`, `hwp_word`/`HWP_SET_MIN`, and `Limits` (the idle limit and one row per CPU, all atomics; `floored` and `changes` say whether HWP's minimum and maximum must now be written).
- **`kernel64::perf::with_hwp_min`:** HWP's minimum, kept inside the CPU's range and never over the maximum the same write sets (or the request's own maximum).
- **`ipc`:** `Object::CpuPower`, `offer_cpu_power` (beside `offer_jit` in both of main.rs's boots), and `cpu_power`. Any other handle gets WrongType, the system handle with POWER included. A CPU past the last, ALL_CPUS for GET, one CPU for IDLE_LIMIT, or a bad value gets InvalidArgument.
- **`threads.rs`:** the idle loop chooses under `LIMITS.idle_limit_us()`. Every halt is counted per CPU (`halts_on`). `choose_speed` gives `decide` the table capped by `min(thermal cap, ceiling)` and cut at the floor.
- **`energies.rs`:** each CPU's HWP request takes the row's EPP (or the profile's), the ceiling with the cap, and the floor once one was ever set. `apply_all` makes every CPU write it again at its next tick. The S3 wake's `apply_again` is unchanged and covers all of it.
- **`arch/x86_64/energy.rs`:** `set_hwp` reads the floor from bits 15:8 of its ratio word. The other architectures' `set_hwp` (no HWP) are untouched.
- **`idle.rs`:** `IDLE_LATENCY_MAX_US` is now the default, taken from abi.
- **`programs.rs`:** cpupower is built in (both lists).
- **`scripts/cpupower-test.sh`** (new).

**TheTaaJ:**
- **`devices::cpu_policy`** (new, host-tested): `for_profile`, `CpuPolicy::describe` and `speed`, `changed`.
- **`devices::acpi_cstate::leaf5_table`** (host-tested). `idle_stats`' heading now says "the firmware's or CPUID's".
- **`user/src/bin/cpupower.rs`** (new): the service and the shell's refusal. **`cpupower.service`**, **`cpupower.manifest`** (`uses system`), `start cpupower` in init.conf (before sshd and power), and both lists.
- **`power`:** `leaf5_cstates` when no processor has a `_CST`.
- **`init`:** takes "cpu-power" from the kernel, puts it in its named handles (186) for `grant cpu-power`, and adds the fact `cpu-power`. It is never served.
- **`servicefile`:** the fact `cpu-power`, and a test that only cpupower is granted it (at handle 0) and nobody serves or uses it.
- **`taaj`:** `cpu_power_get`, `cpu_power_idle_limit`, `cpu_power_speed`.
- **`fuzz`:** `NUMBERS` raised to 124 (past CPU_POWER).
- **Makefile:** `cpupower64-test` (in test64's list), and `cpupower` on the test disks (`DISK_PROGRAMS`), as hibernate and kernels are both built in and on disk.

## Seen in the boots

QEMU's TCG with `-cpu max` emulates MONITOR/MWAIT but lists no sub-state in leaf 5, and no QEMU property sets leaf 5. KVM on this host gives its guests no MWAIT at all, since the host CPU's flags have no `monitor` under WSL. So no QEMU boot here can take an mwait table, and the kernel's check rightly refuses hints leaf 5 does not list. Every boot takes the halt path, said:

```text
[power] C-states: 2 of 2 processors have no _CST
[power] C-states: no _CST - from CPUID leaf 5: leaf 5 lists no C1 sub-state - halt only
[cpupower] holding the cpu-power handle: 2 CPUs, 0 idle states, no speed control here
[cpupower] balanced: idle states up to 200 us, speed 0-100 %, the profile's EPP
[cpupower] cpu0 so far: 2375 halts, 7.312 s halted
[cpupower] performance: idle states up to 20 us, speed 50-100 %, EPP 0
[cpupower] cpu0 so far: 2858 halts, 9.790 s halted
[cpupower] balanced: idle states up to 200 us, speed 0-100 %, the profile's EPP
[cpupower] cpu0 so far: 3346 halts, 11.786 s halted
cpupower: refused (WrongType) - the CPUs' power limits are the cpupower service's alone; switch them with `profile saver|balanced|performance`
```

On QEMU's own CPU: `no _CST - from CPUID leaf 5: no MONITOR/MWAIT - halt only`. On AArch64 (aarch64-top-test): the same three cpupower lines, `0 idle states, no speed control here`.

## Bugs

**1. `cpupower` from the shell was "unknown command" (the first cpupower64-test run).**
- **Evidence:** `unknown command: cpupower (try help)` in the boot's log, where the refusal was expected.
- **Cause:** programs built into the kernel are only for init to start. The shell runs what is on the disk, and cpupower was not in `DISK_PROGRAMS`.
- **Fix:** `DISK_PROGRAMS += cpupower`, the way hibernate and kernels are both built in and on the disk.
- **Proof:** the second run said `cpupower: refused (WrongType) ...` and passed.

**2. The test assumed TCG's `-cpu max` would give an mwait table.**
- **Evidence:** `leaf 5 lists no C1 sub-state - halt only`.
- **Cause:** QEMU 10's emulated MWAIT has leaf 5's EDX at 0.
- **Fix:** the test accepts either outcome and checks the mwait entries rising only when a table was taken. Boot 2 checks the halt counts rising. The script's header says so.

**3. `init`'s named-handle array has a written length,** so it failed to compile with the new entry (185 → 186). The compiler caught it on the first build.

**4. Two `unsafe` blocks around `__cpuid` in power** were unnecessary: it is a safe function in this Rust. The build warned, and they are gone.

**Not this branch's: `hibernate64-test` fails at its boot 3** with "a wrong passphrase was not refused at resume".
- Boot 2's `hibernate resume tea-for-two` with 2 CPUs now puts the one-CPU image aside as `/var/hibernate.failed`. That is review bug 5 of k220-k245-1 (42d13e65c, "a resume that can never succeed ... puts the image aside").
- So boot 3 finds `no image in /var/hibernate`, while hibernate-test.sh still expects the image to be there.
- Boots 1 and 2 passed: the image was written with this branch's idle loop and cpupower running, and checked after power-off. The test script needs the k220-k245 review's behaviour; that is hibernate's lane, so it is reported rather than changed here.

## Testing note

- **Host tests:**
  - kernel64 `cargo test --lib --target x86_64-unknown-linux-gnu`: 1321 passed, 3 ignored. New: `cpupower` 4, `perf::hwp_minimum_under_the_maximum_and_inside_the_range`.
  - abi: 145 passed (`call::LAST` checked against the highest call).
  - devices: 337 passed. New: `acpi_cstate::leaf_5_gives_c1_everywhere_and_deeper_only_with_arat`, and `cpu_policy` 3.
  - servicefile `cargo test --release`: 61 + 7 passed, including the cpu-power grant check, run before committing the .service/.manifest changes.
- **Hand mutants: 12, each applied alone and restored, all killed.**
  - `parse_speed`'s `max == 0` dropped; its `min > max` made `>=`; the EPP-without-flag refusal dropped.
  - `floor_count`'s `max(limit)` dropped (a floor lifting a cap).
  - `floored` set by a ceiling.
  - `set_idle_limit`'s `>` made `>=`.
  - `hwp_word`'s minimum always written.
  - `with_hwp_min`'s clamp under the maximum dropped.
  - `leaf5_table`'s ARAT check dropped; its truncation to four dropped.
  - `cpu_policy::changed` inverted; performance's idle limit 20 made 200.
- **Boots:**
  - `make cpupower64-test`: passed (two TCG boots: `-cpu max`, then QEMU's own CPU).
  - `boot64-test`: passed (smp64-test with it).
  - `suspend64-test`: passed (S3 from the shell and the lid, 1 and 4 CPUs, the watchdog boot).
  - `aarch64-test`: all passed. `aarch64-top-test`: passed, with cpupower's lines.
  - `hibernate64-test`: boots 1-2 passed. Boot 3 fails on the stack's own mismatch (Bugs, the last item), not on this branch.
- **quickboot64 (KVM), alternating builds of the same tree on a host shared with other lanes:**
  - this branch: 1.750, 1.724; 2.316, 1.892, 2.016;
  - the base (stack-night-2, 9171fd579 / 08de3a2d), right after: 3.159, 2.732, 2.548 (load around 9);
  - this branch again, right after that: 1.440, 1.443, 1.458 (load 5-6).

  The spread is the host's, and no regression shows. cpupower is started after the shell (init.conf), so it is not on the way to it.
- `cpupower64-test` passed again on the final build (halts 2390, then 3508).
- **Reviewed:** the whole diff was read again before each commit.
  - Capability rules: CPU_POWER takes only `Object::CpuPower`. init never serves it, so no manifest or shell can reach it; servicefile's test pins it to cpupower at handle 0. GET needs it too, so even reading the limits is the handle's.
  - Bounds: CPUs past the last are refused, and the idle limit is capped at LATENCY_MAX_US. The percent fields and the EPP flag are refused whole, and HWP ratios are masked to 8 bits.
  - Ordering: the rows are written before `SET`'s Release; `on_tick` reads `SET` with Acquire, then the rows.
  - A floor never lifts the thermal cap or `_PPC`, in both the governor (`floor_count` under the capped limit) and HWP (`with_hwp_min` before `with_hwp_max`, clamped to the new maximum).
  - The S3 wake's `apply_again` re-applies the per-CPU request.
  - No debug output is left. The other architectures' `set_hwp` are untouched.
- **Out of scope:** speed changes on real hardware (HWP's floor and EPP, `_PSS`'s floor, a real mwait table from leaf 5 or `_CST`). The user said real hardware comes later; QEMU and KVM here give neither EIST, HWP nor an MWAIT leaf 5.

## What is still missing

- **A latency hint** from the scheduler or the sound services (a PM-QoS-like request). None exists, so the policy's idle limit is the only bound on a wake's exit latency.
- **AArch64:** PSCI CPU_SUSPEND, which needs the firmware's idle-state description. CPPC's desired level is not written on either architecture.
- **Per-CPU tables, `_CSD`, and leaf-5 latencies per CPU model** (Linux's intel_idle tables); the conservative guesses stand in for now.
- **A real PC:** the `[power] C-states: the kernel took N states from CPUID` line and `energy`'s mwait counters; with HWP, the floor and EPP in IA32_HWP_REQUEST under `profile performance`.

## After the independent review

The review was clean on security and correctness. It raised four points, fixed in later commits:

1. **CPUID leaf 5 ECX bits 0 and 1 were never checked.**
   - The idle loop's `mwait_masked` passes ECX = 1. That raises #GP where leaf 5 ECX bit 0 (the extensions are listed) is clear. Without bit 1 (an interrupt ends MWAIT while interrupts are masked), a CPU would sleep through its wake-up.
   - `kernel64::idle::Features` now has `break_on_interrupt` (ECX & 3 == 3, read in `arch::energy::idle_features`). `idle::check` refuses any mwait entry without it (`Refusal::NoBreakOnInterrupt`), so a `_CST`'s table is covered too, not only CPUID's.
   - `devices::acpi_cstate::leaf5_table` gives halt only without it, and power reads the bits.
   - Host tests are added for both. Two hand mutants (each check dropped) are killed.
2. **The halt counters shared cache lines.**
   - Before, every CPU added to two words packed beside its neighbours' at every idle. Now they sit in one `#[repr(align(64))]` row per CPU, as the governor's rows are (k252-wake-2).
   - The two extra `now_ns()` reads per halt are gone. `IdleHere::halt` already reads the clock before and after the sleep for `IDLE_LAST_NS` (tick-keep-1), and `sleep` now returns whether it halted, so the counters take that same length.
   - The time counted therefore also includes the state choice before the halt: a few loads.
3. **cpupower still looks once a second.**
   - Nothing signals a profile change. `profile` and Settings set it in the kernel through ENERGY_INFO, which wakes nobody; power polls it as well (`PROFILE_LOOK_TICKS`, 5 s, "nothing tells power").
   - Passive cooling's saver comes from power's own THERMAL_SLOW, but the kernel folds the profile in force from four sources (the choice, `auto`, the power source, passive cooling), and none of them can be waited on.
   - So the poll stays: one CPU_POWER GET a second, with up to 1 s of lag after a change.
   - A waitable profile is the fix, either a kernel event on ENERGY_INFO's `SET` or a message from power on each change it makes. It would serve power's disk profile as well, and is left for a later step.
4. **Merge note: init's named-handle table length.**
   - clean-pager-1 also raises `let named: [(&str, Handle); 185]` to 186 (it adds clean-pages), as this branch does (it adds cpu-power).
   - git merges both entries without a conflict, and then the build fails on the length. Whoever merges second sets it to 187.

**Tests after the review's fixes:**
- Host: kernel64 1321 passed, 3 ignored; devices 337 passed. The refusal, the halt-only line and its message are asserted inside the existing idle and leaf-5 tests.
- `cpupower64-test`: passed (halts 2164, then 3305). QEMU's `-cpu max` lists ECX bits 0-1, so its line is still "leaf 5 lists no C1 sub-state"; the test also accepts the new halt-only reason.
- `quickboot64-test`: 1.276 and 1.236 s (KVM).
- `boot64-test`: passed.
- `aarch64-test`: all passed.
