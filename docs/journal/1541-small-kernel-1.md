# Small kernel leftovers: a stop inside a system call, XSAVES, the dump's thread list, AArch64's move test (small-kernel-1: K262, K254, K223, K79)

*Journal entry #1541 · TheJat-WSL, 2026-12-26. Branch `small-kernel-1` (TheTaaJ, from `stack-night-1` caa700246; TheKernel `small-kernel-1`). Four rows' small leftovers, one commit or more each.*

## Step 0: what was left

Read before building: the four rows (era-25 K262, era-17 K254, era-22 K223, era-15 K79), the journals of k262-1 to k262-4, k254-fpu-1 and -2, k223-arm-1 and -2, k79-a64-spread-1 and k79-a64-its-1, and TheJat-WSL's mail 509.

- Every one of those branches is already an ancestor of `stack-night-1`: nothing of theirs to merge, only what their rows leave.
- K262: the row ends "Next: a stop of a program blocked in a system call (it stops when the call returns)". Mail 509 names it among "design leftovers" with no design, so the design is this entry's (below).
- K254: "Still open: XSAVES; the switch's other costs". The other costs were measured and cut in sched-9, -31, -32 and -34; nothing new was named.
- K223: the row's last "Left" item is "the dump's thread list without allocating or locking (`threads::report_all`, both architectures)". The others (the SBSA watchdog booted, a GIC with two security states, a KVM host with counters, steal time) need hardware or firmware this lane has not got.
- K79: "Done (317, 719, 741, 742); one AArch64 move test left": every move path exists (v2m's SPI reroute, the ITS's MOVI), but nothing on AArch64 ever takes a CPU away while its devices' interrupts flow.

## K262: a program waiting in a system call stops there

**Before.** The debugger's STOP set the process's flag; a thread stopped at its next way back to its program (the checkpoint on the return path). A thread asleep or waiting for a message stayed there until its call returned by itself. So `stop` on a program that waits did not stop it, and `debug`'s `wait` hung.

**The choice: wait on in place, no restart.** Two ways to stop such a thread:

1. Cut the wait short and restart the call after the stop, as Linux does with `-ERESTARTSYS`. This is unsafe here. Some calls do something before they wait: CHANNEL_CALL_REGS has already sent its message and only waits for the answer, so running it again would send the message twice. Every compound call would need its own restart rule.
2. **Leave the call waiting and record the stop where it waits.** A debugger sees a stopped thread. Its registers are the ones the call came in with, and its pc is just after the `syscall` or `svc`. Meanwhile the call goes on waiting, and the program never sees a cut-short call.

Option 2 is built:

- Each thread keeps its call frame while it is in a call (`debug::call_begins` and `call_ends` around the dispatch, in x86_64's `syscall.rs` and AArch64's `vectors.rs`). The frame is a pointer and the function that reads a `signal::Context` from it, through the frame type's `UserFrame`.
- STOP now wakes every thread of the process, on the first stop only (`debug::wake_threads`).
- A woken waiter asks `debug::park_due()`. The fast path is one atomic load: `ATTACHED`, the number of processes under a debugger, is 0 on a machine nobody debugs. If a stop is due, the waiter records `Stopped { reason: ASKED | IN_CALL, parked: true }`, wakes the debugger (CHANGED), and goes round its wait again (`debug::park_in_call`). The waits that do this are `sleep_until_ns`, `wait_any_until_ns`, and `wake_and_wait`. `wake_and_wait`'s held thread is let go first, as for an ended wait.
- `kernel64::incall` holds the rules, host-tested. `parks`: the process must stay stopped by j57-4's `stays_stopped`, and the thread must be neither stepping nor already recorded. `after_sleep`: return, park, or sleep again; a sleep that a park interrupted goes on until its own time. `reported_after_park`: the thread reaching the return path while parked replaces its parked record. At first it kept the "reported" mark, so the debugger was not told twice; after the review it is always told again, because the call's answer is now in the registers ("After the review", 3).
- The debug operations on a parked record:
  - CONTINUE drops it, and the wait goes on.
  - STEP drops it and arms a step from its pc. The call finishes when its event comes, and the thread stops right after it ("a system call counts as one instruction").
  - SET_REGISTERS returns InvalidArgument: the call returns into those registers and would overwrite them.
  - A detach lets go of no parked thread, because none is held, so `clear` counts only real stops (Bug 1).
- `abi::debug::reason::IN_CALL` (bit 16) is documented in the ABI.
- `debug` prints "stopped as asked, in a system call" for IN_CALL and "after a step" for STEP, and has a `step` command. `forever nap TICKS` sleeps once and says whether the sleep was whole.

**The test, `debugwait-test.sh`** (`make debugwait64-test`; on AArch64 `make aarch64-debugwait-test` through `tools/on-aarch64.sh`):

- `debug forever nap 800`: stop (in the call), regs (the same pc), cont, stop again, step (stops just after the call), cont. The nap must be whole and exit 0.
- `debug forever wait`: stopped twice inside its receive, never cut short, then killed.

## K254: XSAVES

`kernel64::xstate::how` now prefers XSAVES where CPUID 0xD,1:EAX bit 3 says the CPU has it. The order behind it is unchanged: XSAVEOPT, XSAVEC, XSAVE, FXSAVE. What XSAVES brings:

- **XSAVEOPT's two optimizations**, but in the compacted layout.
- **XRSTORS** to load it, whose tracking (XRSTOR_INFO) is what XSAVES' modified optimization uses. k254-fpu-1's rules hold unchanged: one block per thread at one address, and every reader and writer of it listed in context.rs.
- **Room for the supervisor parts.** IA32_XSS (MSR 0xDA0) is written on every CPU, in `enable_fpu` and `enable_fpu_here`, from `xstate::SUPERVISOR`, which is 0: the kernel turns on no Processor Trace or CET state yet. The block's size is CPUID 0xD,1:EBX, read after IA32_XSS is written, so turning a part on later is one bit.

A new thread's header is XSTATE_BV x87|SSE, and XCOMP_BV is bit 63 | XCR0 | SUPERVISOR, which XRSTORS requires: a missing bit 63, or a part outside XCR0|XSS, is a #GP. The hibernation path saves its stack block with xsavec64 for XSAVES, as for XSAVEC, because AREA is the compacted size; xrstor64 loads it. The next XSAVES after the wake writes every part, because the tracking no longer names the thread's block. `vector-test.sh` accepts `by XSAVES`.

**Measured** (method of k254-fpu-2, smaller): one boot per sample set, 1 CPU, KVM, `-cpu host` on TheJat-WSL. *Before* is this branch's kernel with XSAVEOPT, the ISO built just before the XSAVES change. *After* is this branch, with XSAVES. Each boot ran `schedbench switch 5`. Six rounds, before then after in each, in one hold of the boot slot. Numbers in ns, as quartiles (25%/median/75%) over 30 samples. p is a two-sided Mann-Whitney test, which overstates certainty because samples in one boot are not independent.

| | before (XSAVEOPT) | after (XSAVES) | p |
|---|---|---|---|
| yield | 461 / 546 / 731 | 519 / 577 / 754 | 0.21 |
| yieldfp (a vector register changed) | 515 / 560 / 690 | 518 / 598 / 688 | 0.53 |
| handoff, one way | 1839 / 2252 / 3136 | 2138 / 2758 / 3209 | 0.07 |
| pipe, round trip | 4484 / 5810 / 8054 | 4647 / 5624 / 8022 | 0.97 |

No difference was found. That is expected on this host: with XCR0 = x87|SSE|AVX the standard and compacted blocks are the same 832 bytes, and both instructions skip the same parts. XSAVES pays on a CPU with AVX-512 (2496 bytes rather than 2688, k254's xstate tests) and once a supervisor part is on. The handoff medians lean slower, but the quartiles overlap widely and p is 0.07 over correlated samples. More rounds on a quiet host would settle it (Not done).

## K223: the dump's thread list allocates nothing and waits for no lock

Before this branch, `threads::report_all` collected every thread's line into a `Vec` under the table's lock, and asked the scheduler for each state with locks it may wait for. A dump from a CPU that holds one of those locks, such as an NMI or a hang, could hang in the dump itself, and a heap in trouble could fail it.

Now:

- Eight threads at a time are read into a buffer of `Line`s on the stack: id, the first 32 bytes of the name cut at a character boundary, and the state. Each batch is taken under `THREADS.try_lock`, with about 20M spins at most, and resumes from the last id with a `range`.
- The guard is dropped before printing.
- Each state comes from `Scheduler::state_for_report(id)`. It uses `threads.try_lock`, clones no `Arc`, and reads a sleeper's time with `settings.try_lock`, so a held lock gives "not read" rather than a wait.
- `Reported`'s texts include "sleeping, with no time to wake" for a deadline near the end of time. A saturated "forever" printed as 18446744073709 ms before.

`sysrq-test.sh` checks every thread listed once and in ascending order, more than one batch, on x86_64 and on AArch64. A host test runs `state_for_report` with the directory's and a record's locks held, and counts no look-ups.

## K79: the move test on AArch64

`cpuoff=cycle` (K256's cycle on the PC) now runs on AArch64:

- CPU 1 is switched off with PSCI CPU_OFF and started again three times, once its lines fire under load.
- Each round checks two things: CPU 1's lines are taken on other CPUs while it is off, and on CPU 1 again after it is back.

What it needed:

- **Per-line and per-CPU counts on AArch64** (`arch::platform`, `device_fired` in the SPI and LPI branches, `interrupts::source_fired_line`).
- **Each message line's home**, kept when its message is made (`controller::HOMES`, `home_of_line`, for v2m and the ITS).
- **The cycle's thread started on AArch64.** The common `start_init` path for non-x86 machines never called `cpuoff::start` (Bug 2).
- **The PC-only parts gated.** The sleep variant and "the interrupt left pending on CPU n" are x86-only. The round line keeps its PC wording, so cpuoff64-test's check is unchanged.
- **`gic.rs` reports each move**, for the test: "[irq] CPU 1 leaving: N shared interrupt(s) rerouted to the boot CPU, M ITS event(s) moved (MOVI)" and "back: ... routed home", said only when something moved. `its_rehome` returns its count.

The test, `aarch64-cpuoff-test.sh` (`make aarch64-cpuoff-test`):

- **The machines:** two `virt` boots with four CPUs: GICv2 with v2m, then GICv3 with an ITS. Each has NVMe on a PCIe root port (four queues, entry n on CPU n) and a virtio-net card on PCI (transmit on entry 1, so on CPU 1).
- **The load:** 40 pings in the background and 8 rounds of disk check, copy and count.
- **The checks:** three rounds passed; at least three moves of the right kind for the machine (SPIs rerouted with v2m, ITS events moved with the ITS); NVMe's entry 1 raised on CPU 1; every disk check passed and every copy read back whole; every ping answered.

## After the review

An independent review of the branch found nothing certain. It asked for four changes before merge, made in new commits:

1. **AMD's erratum 1386.** On family 17h (Zen 1 and Zen 2), XSAVES may fail to save the XMM state, and Linux clears XSAVES on every family-17h AMD CPU ("x86/cpu/amd: Disable XSAVES on AMD family 0x17", 2023). This is from memory: no Linux source or AMD revision guide was on this machine to check. `xstate::how` now skips XSAVES when `xsaves_erratum` holds: vendor AMD (CPUID 0) and family 0x17 (CPUID 1, with the extended family, as `energy::Cpuid::from_leaf1` reads it). It falls back to XSAVEOPT, then XSAVEC. Those parts have no supervisor state, so nothing is lost. Hygon ("HygonGenuine") family 18h is skipped as well, a conservative choice. It is the same Zen 1 silicon, and whether Linux covers it was not checked offline. The fallback costs nothing measurable, while being wrong the other way corrupts XMM registers. Host test: `no_xsaves_on_amd_family_17h` covers these cases:
   - Zen 2 gets XSAVEOPT.
   - Zen 3 keeps XSAVES.
   - Zen 2 without XSAVEOPT gets XSAVEC.
   - Hygon 18h gets XSAVEOPT.
   - Hygon "17h", AMD "18h" and an Intel "17h" all keep XSAVES.
2. **The XSAVES block's size is checked, not trusted.** `xstate::compacted_size` adds up the parts of XCR0 | IA32_XSS from their own sub-leaves 2..62: EAX is the size, and ECX bit 1 means the part starts on a 64-byte boundary. `xsaves_area` takes the larger of that and 0xD,1:EBX, rounded to 64. If EBX is 0 or smaller than the sum, it gives None. `enable_fpu` then does not use XSAVES and logs "[cpu] XSAVES not used: CPUID gives its block N bytes, its parts add up to M". Host test: `the_xsaves_size_adds_up` covers AVX (832), AVX-512 (2432), an aligned part after an odd end, the larger taken, and EBX 0 or short refused.
3. **K262:**
   - A parked stop replaced at the call's return is now always told again (`reported_after_park` is false). The debugger's copy of the registers is stale: the call's answer is now in them, and they are now writable. The ABI's IN_CALL doc says so.
   - The ABI's STEP doc said a signal delivered meanwhile makes the step stop at the handler's first instruction. For a thread stopped in a call this was wrong: its step is already trapped, so the checkpoint on the call's way back stops it before any signal is delivered, and the handler runs once it is let go. The doc and the code's comment now say so. The sentence for other threads is the one from before this branch.
   - GDB and LLDB register writes (`G`/`P` through debugserver) on a thread stopped in a call are refused: SET_REGISTERS returns InvalidArgument until the call returns.
4. **IA32_XSS on the S3 wake.** A reset clears IA32_XSS. That is harmless while `SUPERVISOR` is 0, but once a supervisor part is on, XRSTORS of a block holding it would #GP. Writing it back is cheap, so it is done now. `suspend.rs` saves IA32_XSS before the sleep when the switch uses XSAVES (`context::uses_xsaves`), and `s3_wake` and `s3_ap_wake` write it back with `wrmsr` right after XCR0's `xsetbv`, before anything is loaded.

Mutants of these changes, each applied alone: 10 in all, 9 caught. The erratum's condition gets three (AMD only, family only, never), and one more for the check left out of `how`. The size computation gets five: no alignment, part 2 skipped, the short-EBX refusal removed, the zero-EBX refusal removed, and no rounding or max. The last one is `reported_after_park` reverted. The survivor is the zero-EBX refusal removed, and it is equivalent: the sum is never below 576, so an EBX of 0 is always refused as short.

## Bugs

1. **Mine: a detach counted parked threads as let go.** Evidence: the first debug64-test run with K262 failed, "debug ended, and the kernel did not detach the second forever". The test expects exactly two `"forever" detached: 1 stopped threads let go` lines, and the session that stopped `forever wait` inside its call printed a third. Cause: `clear` counted every record, parked ones included, but a parked thread is never held, so there is nothing to let go. Fix: `clear` drops parked records first and counts only real stops. Proof: debug64-test passed after the fix, and so did debugwait64-test, whose second session ends with `quit` on a parked thread.
2. **Mine: the AArch64 cycle never ran.** Evidence: the first aarch64-cpuoff-test showed "cpuoff=cycle: ... (K256)" from the option, but no `[cpuoff]` line at all, not even FAILED after 180 s. Cause: `cpuoff::start()` was only called from the PC's `kernel_main`; the device-tree machines' path goes straight to `start_init`. Fix: started before init on AArch64 when threads run. Proof: the next run printed rounds 1-3 and "done" on both machines.
3. **Mine: one machine's lines hardly fired on CPU 1.** Evidence: in the first design (NVMe only), queue 1 rarely got a command: the shell's copies go through slot 0 almost every time, so CPU 1's line seldom fired. Fix: a virtio-net card on PCI, whose transmit is entry 1 on CPU 1, with 40 pings in the background, as cpuoff64-test does on the PC. Proof: rounds took 3-4 interrupts elsewhere each, on both machines.
4. **Mine, in the test: kernel lines inside the shell's echo.** Evidence: a run with every move and round right failed "CPU 1's shared interrupts were not routed home", because the line read `taaj:/> [irq] CPU 1 back: ...`. Fix: the `[irq]` and `[cpuoff]` checks are not anchored at the line's start. Proof: the checks rerun on that run's logs passed, and so did the next full run (Testing note).
5. **A test gap, found by a mutant:** `Reported`'s "no time to wake" text was tested only with `u64::MAX`, so "until == u64::MAX" survived in place of "until > u64::MAX / 2". A saturated deadline is just short of it. Fix: the test now also asserts `u64::MAX - 1000` and `u64::MAX / 2`. Proof: the mutant is caught.

## Not done

- **The switch's other costs (K254):** sched-9, -31, -32 and -34 measured the switch's path and cut what they found. No new cost was named, and nothing was taken on here.
- **XSAVES measured where it can pay (K254):** a host with AVX-512, or with a supervisor part turned on, and more rounds on a quiet host for the handoff's lean.
- **A K262 step that is not the whole call:** STEP on a thread parked in a call lets the call finish, however long it waits. Interrupting the call for the debugger (option 1 above) stays refused for the compound calls.
- **K223's other leftovers:** the SBSA watchdog booted, a GIC with two security states, KVM's steal time, and a KVM host with counters. They are hardware and firmware, not code here.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | K262's check is one atomic load on an undebugged machine. K254 measured no slower within noise. K223 touches only the dump. |
| Safe | No call is cut short or restarted by the debugger. SET_REGISTERS is refused where it would be lost. The dump waits for no lock and allocates nothing. XRSTORS gets the header it requires. |
| Microkernel | The kernel keeps the stop and its registers; `debug` and lldb's server stay programs. |
| Portable | K262 and K79 work on x86_64 and AArch64, and K223's dump on both. XSAVES is x86_64's, and every other CPU keeps its own form. |

## Testing note

Reviewed: the K262 diff was re-read as a reviewer before commit, checking the wait paths' order ("announce, then look"; park looked at after the waiter is marked), interrupts on when `park_in_call` takes the debug lock, `wake_and_wait`'s held thread released, and detach/continue/step/set-registers on a parked record. Found: Bug 1 by boot, not review. The K254 diff was checked against the SDM's XRSTORS rules (bit 63, the parts allowed, size after IA32_XSS) and the hibernation save. The K79 diff was checked for the PC's cpuoff line wording kept and no x86 code reaching AArch64. The K223 diff was checked for no allocation and no blocking lock on the dump's path.

Tests run (TheJat-WSL, KVM for x86_64, TCG for AArch64):

- `cargo test --lib` (kernel64, host): 1189 passed, 3 ignored.
- Hand mutants, each alone and restored: 18 in all, 18 caught after Bug 5's test (17 before). Seven are incall's rules (park conditions, stepping, recorded, cut, time came, the again case, the reported mark); five are state_for_report (blocking locks instead of try_lock, the running CPU, the record look-up, the forever text); six are XSAVES (chosen, its CPUID bit, its size, its header's bit 63, its XCOMP_BV, the supervisor parts). Not host-testable, and noted: XRSTORS against XRSTOR on this block (XRSTOR also loads a compacted user-only block, so no boot catches it), and IA32_XSS left unwritten (reset leaves it 0).
- `make sysrq64-test` passed: "4 CPUs and 38 threads reported; the system went on; the USB keyboard's too; and AArch64's virtio keyboard's".
- `make debugwait64-test` passed: stopped in its call at 0x2e386a1885, the nap of 800 ticks whole (838).
- `make aarch64-debugwait-test` passed: at 0xc9ed6768e8, the nap whole (814).
- `make debug64-test` passed, after Bug 1's fix.
- `make kill64-test` passed.
- `make vector64-test` passed: `by XSAVES (832 bytes)`; mixed (SSE) with 308 signals, mixed (AVX) with 299 signals, every register kept.
- `make TAAJ_CPU=host thread64-test` passed, `by XSAVES`.
- The A/B measure above: 12 boots, `-cpu host`.
- `make aarch64-cpuoff-test` passed on both machines after Bugs 2-4.
- `make cpuoff64-test` passed (the PC's line unchanged).
- `make quickboot64-test` passed.

After the review's fixes, rerun:

- `cargo test --lib` (kernel64, host): 1191 passed, 3 ignored.
- The 10 mutants above.
- `make vector64-test` passed: `by XSAVES (832 bytes)`; mixed (SSE) with 321 signals, mixed (AVX) with 299, every register kept. The host is not an AMD family 17h, so XSAVES stays on, and CPUID's sizes add up, so no "XSAVES not used" line.
- `make TAAJ_CPU=host thread64-test` passed, `by XSAVES`.
- `make debugwait64-test` passed: stopped at 0x583fec4885, the nap whole (892).
- `make debug64-test` passed.
- `make quickboot64-test` passed (2.190 s).
- Hygon added to the erratum's skip: the host tests again (1191 passed), the mutant that drops Hygon's clause caught, and `make vector64-test` again, which passed: `by XSAVES (832 bytes)`, mixed (SSE) with 291 signals and mixed (AVX) with 365, every register kept.
- Not booted: the S3 path's IA32_XSS write-back. suspend tests were not run in this round, and with XSS 0 it writes what the reset left.

To try it by hand:

- **K262:** `debug forever nap 800`, then `stop`, `regs`, `step`, `cont`. The nap ends "was whole".
- **K254:** a `-cpu host` boot's log says `by XSAVES` where the CPU has it.
- **K223:** Ctrl+Alt+SysRq lists every thread once, in order.
- **K79:** boot AArch64 with `-append cpuoff=cycle` and NVMe or virtio-net on PCI. The log shows "[irq] CPU 1 leaving: ..." and "[cpuoff] round N ...".
