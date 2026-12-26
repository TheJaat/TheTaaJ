# m6-sched-1 (K255, K257, K258, K228): a third tier of cores and ACPI's GICC classes; short wakers packed without hyper-threads; 16-128 CPUs measured and one per-wake scan dropped; the tap A/B and multi-queue's numbers

*Journal entry · TheJat-WSL, 2026-12-25 (M6, lane C; the items agreed with MaK-WSL in mail 552). On main 831046758, TheKernel e5ffca9. TheKernel: kernel64/src/topology.rs, fwcfg.rs, sched.rs, threads.rs, devicetree.rs (a test), main.rs (AArch64's boot), arch/aarch64/smp.rs. TheTaaJ: virtio/src/multiqueue.rs, virtio/src/lib.rs. MaK-WSL's k252-wake-2 and k254-fpu-1 were not needed and are not merged in.*

## Step 0: what was there

- **K255:** `hybrid-place-1` (entry 1005, merged) places threads by two kinds; `dt-capacity-1` (1057, merged) reads the device tree's `capacity-dmips-mhz` on AArch64. Its "still missing": ACPI's GICC efficiency class (no MADT GICC read on AArch64), a third tier, a real board.
- **K257:** `sched-10` wrote `set_energy_saving`, `energy-pack-1` (1006, merged) turned it on under the saver, `sched-29` (942) made it pack onto an awake core's idle hyper-thread. Both left "packing without hyper-threads", which needs power-2's wake counts (655: per process, `threads::count_wakeup`).
- **K258:** scale-1 (947) measured 16/64/128 CPUs on sched-28; scale-2 (1002, merged) made a choice look only into the queues with a thread waiting. Its "measured tonight" run was never written into a journal: no 16/64/128 numbers since scale-2.
- **K228:** k228-1, k228-2, k228-tso64-1, k228-rx-1 and k228-notes-1 all merged (main has them since 1018f5ba1 and 985d1af66). Left in the row: the branches' A/B over the tap, multi-queue, steps 2 and 6. `tools/nettap/tap-bench.sh` already takes `QUEUES` (QEMU's side); the driver (`user/src/bin/nic.rs`) has one queue pair only.
- No branch named for any of the four.
- **No GIC code was changed** (MaK-WSL's K223 claim): `arch/aarch64/gic.rs` and `kernel64/src/gic.rs` are untouched. The AArch64 changes are in `arch/aarch64/smp.rs` (`TIERS`, `TIERS_FROM`, `GICC`, `set_acpi_madt`, `start`'s tier lines, `kinds`) and `main.rs` (`fwcfg_file`, its call before `smp::start`).

## K255: ACPI's GICC efficiency class, and a third tier

### Why

A phone's chip often has three speeds of core: one or two "prime" cores, a few "mid" ones, and "little" ones. dt-capacity-1 counted every core below the largest as an efficiency core, so mid cores counted with the little ones. And an AArch64 machine described by ACPI (servers, Windows-on-ARM laptops) says each core's kind in the MADT's GICC entry ("Processor Power Efficiency Class", ACPI 6.0 and later), which nothing read.

### What changed (TheKernel)

- **`topology::Tier`** (Prime, Mid, Little) and **`tiers(ranks)`**: from one rank per CPU, bigger being faster, the largest rank is Prime, the smallest Little, anything between Mid. Two ranks give Prime and Little, exactly the two kinds of before. Equal, partial or empty ranks give None, as before.
- **`tiers_of_started`**: each started CPU's tier, found in the firmware's list by its MPIDR name (psci::name), as dt-capacity-1 did. A CPU not listed is Prime. `efficiency_by_capacity` is now "not Prime" of it.
- **The MADT's GICC entries (`gicc_entries`, `gicc_ranks`)**: type 0x0B; flags at 12 (enabled or online-capable), MPIDR at 68, the efficiency class at 76. An ACPI 5.1 entry (76 bytes) has no class, so nothing is said. The class is the rank: ACPI says a lower class is more efficient, so a higher class is faster.
- **Where AArch64 gets a MADT:** this kernel boots AArch64 by device tree only, but QEMU's `virt` also builds ACPI tables for firmware, in fw_cfg's `etc/acpi/tables`. `main.rs` reads that file through the data register (`fwcfg_file`) before `smp::start`. `fwcfg::acpi_table` finds the "APIC" table by walking the headers; checksums and links are the firmware loader's to fill, so they are not looked at. `smp::set_acpi_madt` keeps the GICC list and says one line. `start` takes the tiers from the device tree's capacities first and the GICC classes otherwise.
- **The scheduler:** each CPU's `tier` (was `efficient: bool`), the set of tiers present, and `set_tier` (`set_efficiency` is now two tiers). `offer`'s passes on a hybrid CPU:
  - a background thread: little cores, then mid, then any idle CPU;
  - any other thread: prime cores, then mid, then any.
  - A tier no CPU has is skipped, so a two-kind machine makes the same two passes as before.
- `kinds`' boot line: the old words for two tiers; for three, `[smp] hybrid CPU: 1 prime, 3 mid and 4 little cores (...)`.
- x86 is unchanged: CPUID 0x1A has two kinds.

### Tests and boots

- New host tests:
  - `ranks_make_two_or_three_tiers`
  - `a_madt_s_gicc_classes_give_each_started_cpu_its_tier` (5 CPUs of 3 classes in answer order, one disabled entry, an unlisted CPU, QEMU's uniform classes, ACPI 5.1's entries)
  - `a_cut_or_short_madt_gives_what_is_whole`
  - `an_acpi_table_is_found_in_qemu_s_blob_by_its_header`
  - `a_tree_of_three_capacities_gives_three_tiers`
  - sched's `three_tiers_place_threads_fastest_or_slowest_first` and `two_tiers_are_the_two_kinds`
  - hybrid-place-1's two tests pass unchanged.
- **`aarch64-test` passed.** Its boot reads QEMU's real MADT: `[smp] ACPI's MADT (QEMU's fw_cfg): 4 GICC entries, 4 usable, efficiency classes [0]`. All classes are 0, so no tiers and no hybrid line.
- **A three-tier boot:** QEMU's `virt` device tree was dumped (`-M virt,dumpdtb`, 8 CPUs), given `capacity-dmips-mhz` 1024 / 870 x3 / 380 x4 with `fdtput`, and booted with `-dtb`. The boot said `[smp] hybrid CPU: 1 prime, 3 mid and 4 little cores (the device tree's capacity-dmips-mhz); background threads go to little cores first, the rest to prime cores, then mid ones`, and ran on.
- `cargo check --release` for x86_64-unknown-none and aarch64-unknown-none-softfloat: no warnings. `threads::set_tier` is AArch64's only.

## K257: packing without hyper-threads, by each thread's wake-ups

### Why

Under the saver profile, sched-29 packs a woken thread onto an awake core's idle hyper-thread. A machine without hyper-threads (most ARM chips, many laptops' E-cores) had nothing to pack onto. Every wake-up of a thread that wakes often for very little work woke a sleeping CPU: a timer, an audio period, a poll. Waking a CPU costs more than the work itself.

### What changed (TheKernel, sched.rs)

- **Each thread's run per wake-up**, the scheduler's own form of power-2's per-process counts. `Rec` has `ran_ns` (grown by `account` for every non-idle thread), `burst_ns` and `wakes`.
  - At each wake-up (`make_runnable`), `count_wake` folds the run since the last wake-up into the average. The first counts whole, then each new one is one eighth.
  - `short_waker`: at least 8 wake-ups, averaging 100 us or less each. That is two of power-2's weighed wake-ups (`WAKEUP_AS_NS`, 50 us).
- **`enqueue`:** under the saver, on a machine without hyper-threads, a short waker goes first to a busy CPU it may take at once (`busy_victim`: the allowed busy CPU running the least important thread it beats, by key). That CPU is checked again under its lock (`pack_onto`), the thread is queued there, and the CPU is asked.
  - If there is no such CPU, the thread is offered as before, to an idle CPU. So it never waits in a queue while a CPU idles.
- **The displaced thread** (`pick_next_as`) waits on that CPU for the short work, instead of being offered to an idle CPU. Offering it would wake the CPU the packing spared. The CPU is busy, so check_consistent's "a waiting thread has a CPU not idling, or asked" still holds.
- `packed_wakeups()` counts the wake-ups packed.
- With the saver off (the default), with hyper-threads, or for a thread that runs long after its wake-ups, nothing changes.

### Measured (host, the scheduler's own model; QEMU and KVM count no energy)

`short_waker_rounds`: 40 wake-ups of a thread that runs 20 us each time, while CPU 0 runs a long fair thread and CPUs 1-3 sleep.

| | idle CPUs interrupted | wake-ups packed |
|---|---|---|
| not saving | 40 | 0 |
| saving | 7 (the first 7, before the average is known) | 33, onto CPU 0, no interrupt at all |
| saving, 2 ms a wake-up | 40 | 0 |

`a_short_waker_never_waits_while_a_cpu_idles`: the only busy CPU runs a real-time thread the short waker cannot beat, so every wake-up goes to the idle CPU and none is packed.

## K258: 16, 64 and 128 CPUs

### Measured (before the change below)

`TAAJ_CPU=host SCHEDBENCH_CPUS="16 64 128" make schedbench64-test`, KVM on this 24-thread host (shared with other lanes' builds and boots). It **passed** at every size: every step, every check of fair shares, nice, pinning and real time, no KERNEL HUNG (watchdog-128's fix holds).

| CPUs | 16 | 64 | 128 |
|---|---|---|---|
| yield (a switch) | 342 ns | 367 ns | 325 ns |
| hand-off, one way | 9156 ns | 8796 ns | 9953 ns |
| thread made and joined | 60 us | 57 us | 58 us |
| program started and waited for | 658 us | 488 us | 613 us |
| wake-to-run: median/99%/worst | 21/173/181 us | 21/586/761 us | 18/82/130 us |
| 8 threads against 1 | 3.29x | 5.30x | 6.23x |
| wake, every CPU busy at nice 0: median/worst | 21/173 us | 27/6691 us | 43/16847 us |
| busy wake to the same CPU/another/another idle | 12/43/90 us | 15/56/55 us | 24/66/71 us |

- **The yield no longer grows with the CPUs.** scale-1 (947, before scale-2) had 228 / 322 / 361 ns, about 1.2 ns per CPU. It is 342 / 367 / 325 ns now. scale-2's `queued` set did what it said, and the run its journal asked for is this one.
- The worst cases of 7-17 ms at 64 and 128 CPUs are the host's: 64-128 vCPUs on 24 threads that other lanes share.

### A per-wake scan of every CPU, dropped

- **Evidence: by reading `offer`, after the run.** On every wake-up, `offer` first folds every CPU's `idling` and `idle_exit_us` to find the shallowest idle state (idle-depth-1, K157), before it tries any CPU. On a machine with no MWAIT table (QEMU, KVM, AMD without `_CST`), every CPU's exit latency is always 0, so the fold always finds them all alike and its answer is never used. At 128 CPUs that is 128 x 3 loads of lines other CPUs write, for every wake-up.
- **Change:** `depths`, set the first time any CPU says an exit latency above 0 (`set_idle_exit`) and never cleared. Until then the fold is skipped. With a table, nothing changes.
- **Test:** `idle_depths_are_looked_at_only_once_a_cpu_has_one`. idle-depth-1's tests pass (they set depths, so they also prove the scan still runs then). 2 of 2 mutations caught (any `set_idle_exit` turning it on; never turning it on).
- **After:** the same run on the change **passed** at every size. Its numbers cannot show the change: the host's load average was about 40 on 24 threads (other lanes' builds), and paths the change does not touch slowed too. One thread's arithmetic took 60/73/69 ms against 46/42/53, and a sleep already over 1361/738/1547 ns against 561/1755/944. Yield was 737/393/722 ns, hand-off 44/22/70 us, wake-to-run median 27/28/38 us. The change is argued by reading (the fold's answer was never used where every depth is 0), not claimed by a number. A clean before-and-after on an idle host is left for the night.

## K228: the tap A/B, and multi-queue

### The A/B over the tap

`make netbench-tap64` (k228-1's: a tap in a network namespace of the user's own, vhost-net off and on, 256 MiB each way, one CPU, KVM), three rounds each, the two sides taking turns:
- **A:** main at dffd21281, just before k228-tso64-1 and k228-rx-1 came in (k228-2 in).
- **B:** this branch: main with tso64-1, rx-1 and notes-1, plus K255 and K257, which change nothing here (one CPU, no saver).

| MB/s | A: vhost off | A: vhost on | B: vhost off | B: vhost on |
|---|---|---|---|---|
| TCP out | 505, 275, 384 | 417, 355, 403 | 433, 636, 767 | 585, 476, 657 |
| TCP in | 208, 126, 139 | 216, 194, 189 | 271, 368, 454 | 340, 327, 410 |
| loopback (no card: the host's load) | 1211, 949, 967 | 1199, 955, 958 | 944, 1158, 1209 | 1017, 916, 1173 |
| segments TCP took in (256 MiB) | ~251,000 | ~251,000 | ~79,000 | ~79,000 |

- **TCP in: median 191 -> 354 MB/s (+85%).** The card's joined segments (rx-1) arrive as about 79,000 segments instead of 251,000, and each is acknowledged at once (notes-1). Every B run beats every A run.
- **TCP out: median 394 -> 610 MB/s (+55%)**, from 64 KiB segments (tso64-1). The spread is wide on both sides: B's first round is within A's range.
- Loopback, which no card is on, varies as much between rounds (916-1211) as between sides. So the host's load is the noise, not a side.
- Linux in the same QEMU (B's first round): out 3344 / 3125, in 3045 / 3573 MB/s. TheTaaJ is about 5-10x behind. The rest is steps 2 (copies) and 4 (CPUs).
- Nothing was sent again by the guest in any run (0), so CUBIC is still not needed.

### Multi-queue (step 4): the card's side, not yet the driver's

- **`virtio::multiqueue`** (host-tested), what the driver needs to take several queue pairs:
  - MQ only with CTRL_VQ;
  - how many pairs (the card's `max_virtqueue_pairs` within the specification's range, the CPUs, the driver's limit; one without MQ);
  - the queue numbers (receive 2p, transmit 2p+1, the control queue after **every pair the card offers**, 2 x max, not after those turned on);
  - VQ_PAIRS_SET's four bytes and its answer;
  - `pair_for_flow`: the same pair for both directions of a connection, spread over the pairs.
- **Bug found by a mutation:** the first `pair_for_flow` used FNV-1a alone. Its low two bits are almost order-free (odd multipliers keep them, nearly the XOR of the bytes' low bits), so `% 4` hardly spread anything, and a mutant that no longer ordered the ends survived. MurmurHash3's finish now mixes every bit into the low ones. 6 of 6 mutations caught.
- **Not done:** `nic.rs` still takes one pair. Taking N needs:
  - a DMA area per pair (today's 160 pages are one pair's queues and buffers);
  - an MSI-X entry per queue (K79 gives two);
  - the control queue;
  - net sending each connection on its pair.
  - Only with a thread per pair (K203's pool) does a second CPU help. One connection, as netbench measures, gains nothing from it.
  - The measurement waits for that: `QUEUES=4 tools/nettap/tap-bench.sh` with `netbench-parallel`.

## Bugs

1. **FNV-1a's low bits gave flows almost no spread over 2-4 pairs** (K228, above). Evidence: a surviving mutant. Fix: MurmurHash3's finish. Proof: the mutant is caught, and the 400-flow spread test passes.
2. **`offer` scanned every CPU's idle depth at every wake-up on machines with none** (K258, above). Evidence: by reading after the 128-CPU run. Fix: `depths`. Proof: the test, the mutations, and the run after.
3. **My first K257 test accounted the long thread's time to the short one** (a test bug: `account(0, ..)` ran while the short thread was CPU 0's current). Found by the test failing with 38 interruptions where 7 were expected. Fixed in the test.

No other bug was found.

## Tests

- TheKernel host tests: 779 pass (`cargo test --lib`, was 768 on main), under a 3 GB cap.
- `cd virtio && cargo test --release`: passes, 5 new tests.
- Mutations, each applied alone and the file restored:
  - K255: 9 of 9 caught (after a three-tier test was laid out so that a little core comes before a mid one in CPU order, and an unlisted-CPU case was added).
  - K257: 5 of 6 caught. The one not caught drops `busy_victim`'s "beats" test. It is equivalent, because `pack_onto` checks the key again under the CPU's lock and gives up.
  - K258: 2 of 2. K228: 6 of 6.
- Boots, this branch:
  - `aarch64-test`, `quickboot64-test`, `smp64-test` and `schedbench64-test` (1, 2, 4 CPUs) passed.
  - `schedbench64-test` at 16/64/128 CPUs passed, before and after the depths change (above).
  - `quickboot64-test` again at the end, on the last commit: passed, the shell in 2.139 s.
  - The three-tier AArch64 boot (above).
  - `netbench-tap64`, three rounds a side.
- schedbench at 1/2/4 CPUs, this branch: yield 926/606/440 ns, hand-off 6320/8120/6643 ns, wake-to-run median 17/27/16 us. It is in the range of earlier runs; one run on a shared host.

## Not done

- K255: a real big.LITTLE board and an ACPI AArch64 machine with differing classes (only QEMU's uniform classes were read in a boot). Moving a thread later (misfit migration) is still left, as in 1005.
- K257: the energy itself. QEMU and KVM count none, so it needs the real PC or a laptop on battery under `profile saver`.
- K258: 255 CPUs and AArch64 at 64+ CPUs were not run here (scale-1 ran 255 once). Hyper-threaded 128 (`threads=2`, smt-spread-2's cost) was not run.
- K228: the driver's multi-queue (above), and steps 2 and 6.

## The goals

| Goal | Kept? How |
|---|---|
| Fast where it matters | Work someone waits for gets the fastest tier; a woken thread's placement no longer scans every CPU where depths are unknown; TCP in +85%, out +55% |
| Efficient elsewhere | Background work goes to little cores; under the saver, short wake-ups stop waking sleeping CPUs |
| Never at the cost of correctness | A packed thread never waits while a CPU idles; two tiers behave exactly as the two kinds did; firmware tables are bounds-checked and a cut entry ends the walk |
| Portable | The tiers and their placement are common code; ACPI's and the device tree's ranks meet in one function |

## Testing note

Booted on this branch (above): aarch64-test, quickboot64-test, smp64-test, schedbench64-test (1, 2, 4 and 16/64/128 CPUs), netbench-tap64 x3. For the merge: `make test64` as usual. `make kernel64-test` covers the host tests. `cd virtio && cargo test --release`. The three-tier boot is by hand: `qemu-system-aarch64 -M virt,dumpdtb=v.dtb -cpu cortex-a72 -smp 8 -m 512M`, `fdtput -t i v.dtb /cpus/cpu@N capacity-dmips-mhz ...`, then boot `build/aarch64/Image` with `-dtb v.dtb`.
