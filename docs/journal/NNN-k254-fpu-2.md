# k254-fpu-1's boot tests, a stress of the vector registers, and the measure (k254-fpu-2, K254)

*Journal entry #NNN · MaK-WSL, 2026-12-25. Branch `k254-fpu-2`: k254-fpu-1 with TheTaaJ's and TheKernel's main (round 4) merged in; the kernel's change is test programs only (`vector.c`, `vector-test.sh`, `schedbench.c`). No change to the kernel itself.*

## Why

k254-fpu-1 (journal NNN-k254-fpu-1) moved each thread's vector registers from the switch frame into a block of its own, saved by XSAVEOPT, whose modified optimization skips a part unchanged since the block was loaded on that CPU. That is right only if nothing but the save writes the block and every CPU loads it before it saves to it - the entry's "Every reader and writer" list. Its boot tests and its measure were never run (a full test was running). This entry runs them, adds a stress that would show a mix-up of two threads' registers, proves the stress catches one, and measures the switch before and after.

## The merge

TheKernel's main (e5ffca9, round 4: `sched`, swap, reclaim levels) merged into k254-fpu-1's kernel (5264c5b) without a conflict; TheTaaJ's main into the branch, the only conflict the `kernel` pointer.

## What was added

- **`vector.c`'s mixed phase** (`kernel/kernel64/scripts/vector.c`, checked by `vector-test.sh` in both of its boots): 8 threads on 4 CPUs, 400 rounds each. Each round a thread puts values of its own in all sixteen vector registers (YMM with AVX, else XMM), in MXCSR (its own rounding) and the x87 control word (its own precision and rounding), then in one `asm` - nothing of the compiler's in between - either yields, sleeps one tick (`abi::call::SLEEP`: it may wake on another CPU), spins about 300000 times (long enough to be cut by the tick), or yields 20 times in a row with nothing written between (Bug 2), and reads them all back. Meanwhile SIGALRM comes every 2 ms; the main thread blocks it, so it lands in the workers, and its handler puts its own values in the vector registers, MXCSR and FCW. Any other thread's or the handler's values afterwards is a failure, printed with the thread, the round and which of the four kinds it was. It ends `vector: mixed (AVX): 8 threads x 400 rounds (yield, sleep, preempted, 20 yields), N signals in them, YMM MXCSR FCW kept` (N counted in the workers, must be more than 0), or `mixed (SSE) ... XMM ...` on QEMU's usual CPU, which before ran no check at all.
- **`schedbench switch ROUNDS`** (`schedbench.c`): only yield, a new `yieldfp` (the same, each thread changing a vector register between its yields, so every save has a changed part to write) and handoff and pipe, ROUNDS times - the measure below in a few seconds a boot.

## Bugs

1. **My own, in the new stress (first boot): `vector` killed by an invalid opcode on QEMU's usual CPU.** Evidence: `vector: no AVX here`, then `[process] invalid opcode at 0x4177e937b5 in user mode`. Cause: the SIGALRM handler was built with `target("avx")` (as before, when it ran only with AVX), and with `pattern()` inlined the compiler used VEX instructions in it; the mixed phase now runs on a CPU without AVX too. Fix: the handler is plain; only `load()` (called only when AVX is on) is built for AVX. Proof: the next `vector64-test` passed, both boots.

2. **My own, in the new stress: it caught a writer of the block only now and then.** Evidence: the first mutation below (XMM0 in the block overwritten after each load) failed `vector` in one `-cpu host` boot and passed in the next, all three phases "kept". Cause: XSAVEOPT skips a part only if nothing changed it since the load *and* the CPU's tracking still names the block; a thread preempted mid-spin has, on this host, at least the tick's exit to the hypervisor between its load and its save, after which the save writes everything (k254-fpu-1's rule 6) and repairs the block - so the spin hid the hazard, and only a yield right after an arrival showed it. Fix: a fourth kind of round, 20 yields in a row inside one `asm`, nothing written between: each arrival loads the block, and the very next leaving saves it with no change, which is exactly when XSAVEOPT writes no part. Proof: with it, the same mutated kernel failed at once - all 8 threads, each at its first round of 20 yields (`vector: mixed: thread 3, round 0 (20 yields)` ... `ymm0 changed (its lower half)`); the unmutated kernel passed every boot (Tests).

No bug found in k254-fpu-1's design: every boot test below passed, the stress kept every register in every boot, and a hand mutation breaking the rule "nothing but the save writes the block" was caught (below; a second, of MXCSR, turned out not to break it).

Seen, not this change's: `make TAAJ_CPU=host smp64-test`'s 2-CPU boot failed `check-boot.sh`'s clock check, "the PIT measured the TSC +1673 ppm from the rate stated (over 1000)", with the PIT's windows "kept 3+3 of 3+3, spread 9640 ppm", on a host at load 16 (other sessions' tests). The rate in use was KVM's; the 1000-ppm bound holds whenever windows are kept, however far apart they are. Not FP; left to the clock's owner. The rerun is in Tests.

## Measurements

**Method.** One boot per sample set, 1 CPU (`SMP=1`, so every yield is a switch), KVM, on MaK-WSL (WSL2, nested KVM). Two ISOs built in this tree from the same superproject, differing only in the kernel: *before* = TheKernel's main (e5ffca9, XSAVEC in the switch frame), *after* = this branch (XSAVEOPT into the thread's block). The same `schedbench` and `ipcbench` binaries on both disks. Each boot runs `schedbench switch 5` (5 samples of each line) then `ipcbench all` (1 sample). Order: for each round, `-cpu host` before, after, then QEMU's usual CPU before, after - 9 rounds, the 36 boots in two holds of the test lock (rounds 1-3 and 4-9), so no other test's boot ran between a before and its after. Host load average was 1 in rounds 4-9, higher in 1-3. Numbers in ns; quartiles over every sample; p from a two-sided Mann-Whitney test of before against after (samples in one boot are not independent, so it overstates the certainty).

| CPU | Line | Before: p25 / median / p75 (n) | After: p25 / median / p75 (n) | p |
|---|---|---|---|---|
| host (XSAVEC before, XSAVEOPT after) | yield | 836 / **921** / 1002 (45) | 807 / **850** / 927 (45) | 0.05 |
| | yieldfp | 880 / 925 / 1027 (45) | 837 / 921 / 1017 (45) | 0.33 |
| | handoff, one way | 3430 / 3689 / 4118 (45) | 3422 / 3718 / 4157 (45) | 0.67 |
| | pipe, round trip | 6728 / 6757 / 8419 (45) | 6828 / 6868 / 8665 (45) | 0.04 |
| | ipcbench, two programs, median | 6471 (min 5828, max 8500; 9) | 6462 (min 6056, max 8718; 9) | |
| | ipcbench, two threads, median | 5113 (min 4755, max 6204; 9) | 5203 (min 5165, max 7085; 9) | |
| QEMU's usual (FXSAVE both) | yield | 1330 / 1461 / 1556 (45) | 1360 / 1443 / 1573 (45) | 0.77 |
| | yieldfp | 1333 / 1420 / 1598 (45) | 1383 / 1443 / 1564 (45) | 0.47 |
| | handoff | 5699 / 5959 / 6787 (45) | 5633 / 6135 / 6685 (45) | 0.87 |
| | pipe | 10343 / 10516 / 12933 (45) | 10519 / 10636 / 12761 (45) | 0.08 |
| | ipcbench, two programs | 8043 (6415-10106; 9) | 8218 (6803-10316; 9) | |
| | ipcbench, two threads | 7758 (5760-9916; 9) | 7963 (6546-10422; 9) | |

Per-boot medians of the host yield: before 748, 1002, 947, 990, 899, 1114, 874, 843, 836; after 860, 844, 815, 1030, 807, 839, 951, 819, 795.

**What it says.**
- **The plain yield on `-cpu host` is ~70 ns (8%) faster**: the case k254-fpu-1 was for - two threads that changed no vector register since they arrived, so XSAVEOPT writes only the header where XSAVEC wrote x87 and SSE (in use, so not skipped by its init optimization). Just at the edge of what this host's noise shows (p 0.05, quartiles overlapping).
- **`yieldfp`, with a changed part at every save, is the same** (925 against 921): XSAVEOPT writes what XSAVEC wrote; no loss from the standard layout or the block's move to the heap.
- **On QEMU's usual CPU nothing changed** (FXSAVE before and after, in the frame then the record): every line within 2%, none distinguishable.
- **Pipe on `-cpu host` 1.6% slower (p 0.04), and ipcbench's medians within 2% either way:** the paths with more than a switch in them (channels, init's waits) are not measurably faster; the pipe's 110 ns is no larger than the yield's gain and in the other direction, inside the boot-to-boot spread (6105-10265 after, 6274-8838 before). Not taken as a loss; not taken as a gain either.
- These yields are 2-3 times entry 976's (sched-32: 332-860 ns) on the same machine: this host was busier and is nested (WSL2's KVM), and the boots are 1 CPU of 16. The comparison is before against after, interleaved, not against that entry.

## Tests (only what was run, on MaK-WSL, under KVM, each boot under the test lock)

- `make vector64-test`: passed (after Bug 1's fix). Boot 1, QEMU's usual CPU: `by FXSAVE (512 bytes)`, `vector: mixed (SSE): 8 threads x 400 rounds (yield, sleep, preempted), 122 signals in them, XMM MXCSR FCW kept`. Boot 2, `-cpu max`: `[cpu] each thread's registers: x87 SSE AVX, by XSAVEOPT (832 bytes)`, threads 8 x 300 kept, 20 AVX signal handlers kept, `mixed (AVX) ... 134 signals in them, YMM MXCSR FCW kept`.
- `make boot64-test` (QEMU's usual CPU, with `smp64-test` before it): passed. `[selftest] fpu: new threads start with the reset FP state; two threads on one CPU kept their 16 vector registers and rounding modes across 8 and 8 switches`; `cfloat` 1-4 "0 wrong".
- `make thread64-test`: passed. `make TAAJ_CPU=host thread64-test`: passed, the log saying `by XSAVEOPT (832 bytes)`.
- `make schedbench64-test`: passed (1, 2, 4 CPUs; it builds the changed `schedbench.c`).
- `make aarch64-thread-test`: passed.
- `make TAAJ_CPU=host smp64-test`: failed once on the clock check (Bugs, "Seen"); rerun (with the final `vector`): passed, all three boots (20, 2, 1 CPUs), `by XSAVEOPT`, the PIT within +383 ppm.
- `make TAAJ_CPU=host boot64-test` (and its `smp64-test` again): passed. `[cpu] each thread's registers: x87 SSE AVX, by XSAVEOPT (832 bytes)`; the FP self-test as above; `cfloat` 1-4 "30000000 rounds, 0 wrong".
- **The stress, repeated** (`vector` alone in a boot, a scratch script around `qemu-boot.sh`, the *after* ISO). Before Bug 2's fix (three kinds of round): `-cpu host` 1 boot, `by XSAVEOPT`, all three phases kept (130 signals in the workers); QEMU's usual CPU 1 boot, `mixed (SSE)` kept (125). After it (four kinds): `-cpu host` 2 boots (94, 99 signals), QEMU's usual CPU 2 boots (100, 84), all kept. With `vector64-test`'s two runs (before the fix: SSE 122, AVX 134 signals; after: 83 and 86), 10 boots, 5 of them XSAVEOPT, no register ever another thread's or the handler's. (Three more stress boots were cut short when the session was stopped and are not counted.)
- `make vector64-test` again, after Bug 2's fix: passed - `mixed (SSE) ... 83 signals`, `by XSAVEOPT`, threads and signals kept, `mixed (AVX) ... 86 signals ... YMM MXCSR FCW kept`.
- **Mutations, by hand, each in a kernel built for it and booted:**
  - after `fp_enter`'s `xrstor64`, XMM0's 16 bytes in the block overwritten (a writer of the block between the load and the save, which the design's list says does not exist). `-cpu host`, before Bug 2's fix: caught in 1 boot of 2 (`vector: threads: ymm0 changed (its lower half)`), missed in the other. After the fix: caught, all 8 threads at their first round of 20 yields. On QEMU's usual CPU (FXSAVE): not caught, rightly - FXSAVE writes XMM0 again at every save and the scribble is gone; only XSAVEOPT's skipped save keeps it, which is the hazard the list guards against.
  - after `fp_enter`'s `xrstor64`, MXCSR in the block set to round toward zero (0x7F80): not caught in 2 `-cpu host` boots (before and after the fix), the mixed phase checking MXCSR in every round. So the save wrote MXCSR every time, the scribble overwritten, as XSAVE writes MXCSR whenever SSE or AVX is asked for (SDM vol. 1, 13.7); the hand mutation is not a hazard, so it is not one the stress should catch.
- No host test: no kernel code changed. The kernel's xstate host tests were run again on the merged tree: `cargo test --lib --target x86_64-unknown-linux-gnu xstate`: 5 passed, 1 ignored (as before).
- Not run: `boot64-uefi-test`, `gdb64-test`, `suspend64-test`, `hibernate64-test`, `aarch64-test`, the signal tests other than `vector`'s (k254-fpu-1's Testing note lists them for the full test before a merge).

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Measured: the plain switch on a CPU with XSAVEOPT ~8% faster, a switch whose thread changed its registers no slower; on a CPU without XSAVE unchanged |
| Safe | The stress keeps every thread's registers, MXCSR and FCW across yields, sleeps, preemption, runs of yields and signals on 4 CPUs (10 boots), and catches at once a writer of the block that the design rules out |
| Microkernel | Test programs only |
| Portable | `schedbench switch`'s `yieldfp` changes a vector register on x86_64 and AArch64, nothing elsewhere |

## Testing note

- `make vector64-test`: both boots end with a `vector: mixed (...)` line - `(SSE)` on QEMU's usual CPU, `(AVX)` on `-cpu max` - "8 threads x 400 rounds (yield, sleep, preempted, 20 yields), N signals in them, ... MXCSR FCW kept", N more than 0. On `-cpu max` under KVM the kernel's line is `by XSAVEOPT`.
- To measure a change to the switch: `with programs schedbench switch 5` on a machine booted with 1 CPU prints yield, yieldfp, handoff and pipe five times; boot the before and after kernels in turn, several rounds, and compare medians.
