# init-watchdog-1: init's watchdog under memory pressure - memory counts as short until it has been calm for a while, a stop by init is no death of the request in hand; services' NAMES_AT heaps not swapped until reclaim knows recency; reclaim's list behind an IrqLock (K287, K148, K286)

*Journal entry · TheJat-WSL, 2026-12-27. On stack-night-2 (ac9c354c8; TheKernel 6e6690ec), so that round 3 merges cleanly. Cause I of MaK-WSL's mail 626 (docs/stack/stack-night-2.md, "I."). TheTaaJ: `servicefile/src/pressure.rs` (new), `servicefile/src/crashes.rs` (`forgiven`), `servicefile/src/tests.rs`, `user/src/bin/init.rs` (the watchdog's loop), `user/src/lib.rs` (`NAMES_AT_HEAPS`). TheKernel: `kernel64/src/reclaim.rs` (PAGED).*

## Before starting

- **Rows:** K287 (more time for a slow service while memory is short) and K148 (a request a service died serving twice is refused) are done on main. No open row names this.
- **Journals read:**
  - 1226-k287-1: the grace, and its 60 s cap;
  - 830-crash-count-1: a stop forgiven, "a watchdog's stop still counts: the request may be what hung it";
  - 297-services-2: the record itself.
- **Branches:** no other branch touches `Watch::short_of_memory`, `memory_short`, `crashes::stopped` or reclaim's PAGED.

## Why

MaK-WSL's full test64 of stack-night-2 failed swap64, memmanager64, aarch64-swap and aarch64-swaplimit on cause I:
- init stopped tmp, dev, proc or packages ("has not answered for 2 s") one look after it had said "slow to answer ... while memory is short - given up to 60 s more";
- each restarted service then said "the last one died serving a request (7ca95aa5577b9faf)", the same request in every one;
- after the second time, K148 refused that request for good, and swapcheck got "no swap memory".

MaK's analysis: a stop by init is not a crash, and the grace should not end on one look.

## Reproduced on the base

Under KVM, on stack-night-2 as it is:
- **swap64-test failed** (782 s). net, packages, tmp, proc, dev and efi were stopped 30 times, all one or a few looks after a "slow to answer" line. Then packages said "the last one died serving a request (7ca95aa5577b9faf): 2 times now: refused from now on", and "a request it died serving 2 times: refused" 9 times. fs and proc each counted one death of the same request. swapcheck 160 took 35297 ticks.
- **aarch64-swap-test failed** (1065 s): packages, proc and dev were stopped, and packages refused the same request from then on. swapcheck 160 never finished.
- memmanager64-test passed (98 s): it is timing-dependent, as MaK's run under load shows.

## What the request is

7ca95aa5577b9faf is FNV-1a of `[72, 0 x 10]`: fileserver's ACCESS with an empty path. That is init's own watchdog ping for every file service (`FILES_PING`). It is not a shared or stale request ID:
- Each service writes the hash of the request it begins (`Crashes::begin`), and `serve`'s loop clears it after every request (`end`), on every return path checked.
- The services were simply slow while serving the ping, their heaps in swap (k286-2), when init stopped them.
- The next process counted the ping as a death. After two, a file service refused init's ping, and with it any client's ACCESS on an empty path.

## Design

**1. Memory counts as short until it has been calm for a while** (`servicefile::pressure`):
- `Pressure::look(now, short)` is called once each time round init's loop, not only when a service is silent. It notes when memory was last seen short and how many looks since found it not short.
- `Pressure::short(now)` holds until both are true:
  - CALM_FOR (10 s) has passed since memory was last seen short;
  - and at least CALM_LOOKS (3) looks since found it not short, each at least CALM_SPACING (1 s) after the last one counted.
- So neither a single look nor a burst of passes after init was away can end it. (The first version counted every look, so three passes within 20 ms after init was away for a minute counted as calm. Found in review and fixed in a later commit on this branch.)
- Before, the grace held only while the kernel's pressure handle was ready at the very look that found the service silent. Memory hovers at the swap level: fs's own log flips between "memory runs low" and "memory is no longer short" many times a second.

**2. The grace's cap is 5 minutes, not 60 s** (`SHORT_PATIENCE`):
- With (1) alone, swap64 still stopped net, packages and dev with memory short at every look: each had gone 60 s unanswered.
- A temporary build that said how long each answer took after its time ran out showed every service did answer: 7148 ticks at most in one run, 9026 (90 s) in another.
- They are slow, not hung, so 300 s. One hung while memory stays short is still stopped, 5 minutes later.
- The stretch still ends with any answer, and with a restart.

**3. A watchdog's stop on its own ping is no death of the ping** (`crashes::forgiven(code, watchdog_ping, in_hand)`):
- Stopped by someone other than its watchdog (SIGKILL, SIGTERM, STOPPED): forgiven, as crash-count-1 made it.
- Stopped by its watchdog: forgiven only if the request in the record (`crashes::in_hand`) is the hash of that watchdog's own ping. init reads it in `forgive_if`, with the record mapped as `forgive` mapped it.
- Any other request in hand at a watchdog stop still counts (crash-count-1: "the request may be what hung it"), and so does a fault, a panic, an abort or an exit mid-request.
- **Why not every watchdog stop**, as the first commit had it: the review found a regression. A request that deadlocks a service would never be refused, and the restart limit (5 in 30 s) does not trip when each cycle takes the watchdog's 6 s, let alone 300 s under pressure. That service would hang and restart for ever.
- **Not forgiven for memory being short at the stop**: by then the grace (up to 300 s) has run out, and in every stop seen under pressure (stack-night-2's, and the base here) the request in hand was the ping anyway. A client's request that the watchdog stops twice under pressure is refused only after two stops, each up to 300 s.

**4. The services k286-2 gave a swapped heap keep a reserved one for now** (`taaj::NAMES_AT_HEAPS`, off; a commit of its own):
- With (1)-(3), nothing was stopped or refused, but swap64 still failed, and every service took 10-90 s to answer its ping all through the swap (below, "What made swap slow").
- An A/B on the same tree, the heap's NAMES_AT path alone turned off: swap64-test passed in 174 s, swapcheck 160 in 5460 ticks (29209 with it on), no service slow even once.
- So `heap_names` reads NAMES_AT only while NAMES_AT_HEAPS is on. init still gives these services their names and says where, and `Hold::find` still skips that handle. Turning swap back on for them is that one constant, once reclaim can tell a page just used from one long idle.
- The services with `uses` (swap-default-1's 12) and every program the shell starts with names still swap their heaps, as before k286-2.

**5. Reclaim's list of paged objects is an IrqLock** (TheKernel, `reclaim.rs`):
- The kernel switches threads at the end of any interrupt, also in the middle of a system call. A holder of a plain SpinLock that is switched out leaves every other thread that wants the lock spinning until the holder runs again.
- Under pressure, every MEMORY_PAGED (each swapped heap's piece since k286-2, each file mapped shared since j79-shared-1) and every reclaim takes PAGED. MaK's screenoff64 dump had CPUs 1-3 spinning in `paged_made` on it.
- What is done under the lock is short: a pass over the list, then a push or a collect. Interrupts off for it cost little.
- Lock order: PAGED, then the heap's locks (both IrqLocks). Nothing takes PAGED while holding a heap lock.

## Bugs

1. **The memory-short grace ended on one look.**
   - Evidence: base swap64, 30 stops, each a few looks after "slow to answer ... while memory is short".
   - Cause: `memory_short()` was asked only at the silent look.
   - Fix: `Pressure`, above.
   - Proof: the host tests `short_holds_until_calm_for_long_enough_and_often_enough` and `long_enough_but_one_look_is_not_calm`.
2. **K287's 60 s was shorter than a service's page-ins under swap.**
   - Evidence: a temporary build's log ("[init] net: short true since 12860 now 18860"): memory short at every look, the service stopped at exactly 60 s. Given longer, the services answered after up to 90 s.
   - Fix: SHORT_PATIENCE 300 s.
3. **A watchdog stop counted a death of the request in hand, which was the watchdog's own ping.**
   - Evidence: "died serving a request (7ca95aa5577b9faf)" in packages, fs and proc on the base, and packages' "refused from now on". The hash is FILES_PING's (a host test checks it).
   - Fix: `crashes::forgiven`; init forgives a watchdog stop when the ping was in hand.
   - Proof: the host tests `a_service_its_watchdog_stopped_on_its_ping_did_not_die_of_it` and `a_request_its_watchdog_stopped_it_on_still_counts_and_is_refused` (refused after REFUSED_AFTER watchdog stops). In every boot after the fix, no "died serving" line follows a watchdog stop.
4. **Swap ran 5-6 times slower with the services' heaps in swap, and swap64's second half could not be typed.**
   - Evidence: swap64 with (1)-(3) and (5): swapcheck 160 in 29209 ticks, 145 "slow to answer" lines, and the shell reading no line after `swapcheck 160 &` for over 6 minutes (failed). aarch64-swap: no stop, no refusal, 350 "slow to answer" lines, and swapcheck 160 not done in the test's time (failed, as on the base).
   - Cause: k286-2 made 31 more services' heaps swappable. Reclaim takes swap pages with no regard for whether they were just used: a hand per paged object, no accessed bit, and AArch64 maps with the access flag already set. So each service, and the shell's chain (kbd, vconsole, term, shell), had its pages taken again soon after each use, and each page came back through swapd's queue behind swapcheck's STOREs.
   - Fix (interim): NAMES_AT_HEAPS off (design point 4).
   - Proof: the A/B in design point 4, and the boots below.
5. **PAGED was a plain SpinLock in a preemptible kernel.**
   - Evidence: MaK's screenoff64 dump (CPUs 1-3 in `paged_made`).
   - Fix: an IrqLock.
   - Not proven by a boot: the dump came from a single run and did not recur here.

## Tests

- **Host:** servicefile 67 + 7 passed. The new tests: four in `pressure` (one of them on a burst of looks after init was away) and the two named under bug 3. These go through the decision init makes (`in_hand`, `forgiven`, `forgive`) on a real record.
- **Mutants:** 12 hand mutants on the first commit, all caught; then 13 on the review's fixes, each applied alone to a copy of servicefile, all caught:
  - crashes.rs: a watchdog stop always forgiven, never forgiven, forgiven on another request, or by `stopped`; a stop by others always or never forgiven; `in_hand` without the mark check, or without the zero check;
  - pressure.rs: the spacing `>=` to `>`; no spacing at all; `counted_at` not set when short; not set when counted; CALM_LOOKS `<` to `<=`.
- **Builds:** x86_64 and AArch64, no warnings.
- **Boots** (KVM), in the Testing note's table.

## Measured

swapcheck 160's time in swap64-test, one run at a time under the measurement lock:

| | swapcheck 160 | services stopped |
|---|---|---|
| base | 35297 ticks | 30, packages refusing the ping |
| (1)+(3), cap 900 s | 30018 ticks | none |
| (1)-(3) and (5), cap 300 s | 29209 ticks | net, once, at the cap |
| all, NAMES_AT_HEAPS off | 5460 ticks (a second swapcheck 160 in the same boot: 3094) | none, none slow |

The restarts cost about 15%; the services' heaps in swap cost five or six times. Round 1's "3-4x slower" (aarch64-swap at 24400 ticks against 5834-10507) was before k286-2 reached the stack, so it was not this. Its cause is still to be found: aarch64-swap is measured below with this branch.

A global clock for reclaim was tried: each reclaim going on from the object the last one stopped in, instead of always from the oldest object (the services' heaps). swapcheck took 26878 ticks, within the runs' spread, and the services were no faster. It was taken out again.

## Not done

- **Reclaim with recency**, so that NAMES_AT_HEAPS can be on again. Either:
  - a second chance in `take_pages`: test and clear each mapping's accessed bit (x86's A, RISC-V's A; AArch64 would need hardware AF or access-flag faults) and skip a page that was used;
  - or `swap no` for the drivers and the interactive chain, whose devices lose input when they are slow.

  Each changes page-table code on every architecture, or k286-2's design, so it is for the owner's decision.
- **aarch64-swap is slow on its own**: swapcheck 160 takes about 24000 ticks under TCG on a quiet host (load 2.8), and init "looks N ticks late" 14 times. That is round 1's figure, from before k286-2: the guest loses time during swap. Cause not found here.
- **A global clock for reclaim** was tried (each reclaim going on from the object the last one stopped in, instead of the oldest, which are the services' heaps). swapcheck took 26878 ticks, within the runs' spread, and the services were no faster. Taken out.
- **swap64's NMI "in the heap's magazine lock from Paged::mappings under reclaim::run"** (MaK's run) did not recur here in nine swap64 boots, with or without the fix.
  - `mappings()` collects a Vec under the object's `mapped` IrqLock; lock order mapped, then the heap. No path found that takes `mapped` under a heap lock.
  - j79-shared-1 did not change reclaim.rs.
  - No cause found beyond design point 5. With the services' heaps no longer in swap, far fewer paged objects come and go under pressure: the same load that made those dumps is gone.

## Notes for later (from the review)

- **K287's AWAY rule** (`Watch::excused`) gives every service its whole time again when init looks more than AWAY late. If init is late on every pass, a hung service is never found. This is an old hole, not this branch's.
- **With NAMES_AT_HEAPS off**, the 31 services' `names.{name}` registry channels that init makes for their heaps are dead state until it is on again.
- **The other plain SpinLocks taken in system calls** (devices.rs's lists, platform_devices.rs's, the IOMMU maps) can leave other threads spinning on a switched-out holder, as PAGED could. They are hardly contended, so this was not seen; each should become an IrqLock, or its holder should not be switched out.

## Testing note

Start: `make run64` with `MEMORY=192M` and a test disk (`make swap64-test` makes one).

| Type | You should see |
|---|---|
| `swapcheck 160` | `swapcheck: 160 MiB of swap memory: 40960 pages written and read back in N ticks; every page as written`, N about 5000 under KVM; no `[init] ... has not answered` while it runs (a `slow to answer ... given up to 300 s more` line is allowed) |
| (after any `[init] NAME has not answered ... - stopping it`) | no `[NAME] the last one died serving a request (7ca95aa5577b9faf)` (the watchdog's ping); another request named there was in hand at the stop, and counts |

Boots of this branch (KVM, under the shared boot slots):

| Boot | Result |
|---|---|
| swap64-test | Passed twice (163 s, 208 s; swapcheck 160 in 4688 and 7451 ticks). The base failed (782 s). |
| memmanager64-test | Passed twice (79 s, 79 s). |
| aarch64-swap-test | Failed twice (861 s, 845 s). Nothing was stopped or refused, but swapcheck 160 took 25607 and 23482 ticks, and the second swapcheck did not finish in the script's time ("not read back as written across the file service's restart"). The base failed sooner: packages, proc and dev were stopped, the ping was refused, and swapcheck 160 never finished. This is round 1's slowness, not cause I: see Not done. |
| aarch64-swaplimit-test | Passed twice (322 s, 260 s). MaK's run failed at 1894 s. |
| screenoff64-test | Passed (51 s). |
| boot64-test (K148's poisoned, the watchdog's checks) | Passed (848 s). |
| tcp64-test (netsurvive, K148 in net) | Passed (96 s). |
| quickboot64-test | Passed. |
| After the review's fixes: swap64-test, boot64-test (poisoned), quickboot64-test | Passed (128 s, 590 s, 7 s). |

Reviewed: the whole diff, read as a reviewer would.
- `Pressure` saturates its count, and `short` is false before any short look, so the watchdog is as before on a machine that is never short.
- `forgiven` is applied only to a watched service's own end (`stopped_it` is set only by the watchdog's kill and cleared by `restarted`).
- No capability changes.
- The temporary DIAG lines are removed.
- The kernel change is the lock's type alone: every use is `.lock()`, the same API.
- `NAMES_AT_HEAPS` off changes only where `heap_names` looks. A service's own `services()` is untouched, and so is `Hold::find`'s skip.
