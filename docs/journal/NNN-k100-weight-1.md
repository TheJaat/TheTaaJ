# A group's own weight: SCHED_GROUP_WEIGHT and a service file's `weight N` (k100-weight-1)

*Journal entry #NNN · k100-weight-1, written on MaK-WSL, 2026-12-24. The `sched` lane, for K100 (fairness between groups of processes): the first thing k100-spawn-1 (entry NNN) left, named in entry 365's "Not done".*

## Why

Since `sched-17` (entry 365) groups of processes share one fair share, and groups sit inside groups. But every group, at every level, got exactly one share: entry 365 left "a group's own weight" as Not done. Linux's cgroups have `cpu.weight` (default 100, 1 to 10000): a group of weight 200 gets twice what a sibling of 100 gets. Without it, a background service (an indexer, a backup) got as much of the services' share as the file service did, and nothing could say otherwise.

Earlier work, from `git log --all -S'weight' -- kernel/kernel64/src/sched.rs` and the K100 journals: nothing on any branch weighs groups. `policy::Groups` (entry 254) is a two-level model with equal groups; nice weights (`policy::weight`, K99) are per thread, not per group.

## What it is

- **The kernel's scheduler (TheKernel, `kernel64/src/sched.rs`):**
  - Each `Group` has a weight, 100 unless set. Its runnable count and its weight are one word (`state`: `weight << 32 + count`, wrapping, the count read as signed).
  - A parent keeps, beside its count, the sum of the weights of its members that have a runnable thread (`weights`). `up` and `down` carry the member's weight out on the same 0-to-1 and 1-to-0 changes that carry the count; `set_weight` carries the difference if the group is counted.
  - `Group::share` returns the count's product (as `scale` did, the same caps) and a **weighing**, fixed point (`WEIGHING_ONE` = 2^32): at each level out, the mean weight of the parent's runnable members over the group's own. `account` multiplies `more` by it.
  - At the default weights each level's factor is exactly 1 and is skipped, so the weighing stays exactly `WEIGHING_ONE` and `more` is bit for bit what it was.
  - A level whose parent's sum is out of its possible range (count × 1 to count × 10000; a moment's race, as the count's own) is weighed as 1. A group at the top is not weighed: no parent shares among it.
  - The weighing is kept within 1/16384 to 16384 (`WEIGHING_RANGE`).
- **The call, SCHED_GROUP_WEIGHT (108)** (`abi::call`, `kernel64/src/ipc.rs`, `syscall.rs`): `(group, weight)` sets the weight (needs WRITE on the handle) and returns the old one; `weight` 0 only reads it (no right). InvalidArgument past 10000, WrongType for a handle that is not a group. `abi::sched::WEIGHT_DEFAULT`, `WEIGHT_MIN`, `WEIGHT_MAX`: 100, 1, 10000. `call::LAST` is 108; 106 (THROTTLE_STATES) and 107 (PORT_REPLY_RECEIVE) are other branches' being merged today, so 108 does not collide with them.
- **Who may weigh:** SCHED_GROUP_CREATE gives WRITE only to the maker of a group *inside a group it holds* (a parent handle named). A group made beside its maker (parent 0) gets none. A group handed over at a start (`startup::GROUP`, the last handle) is kept by the program without WRITE, whatever its starter asked (`ipc.rs`'s spawn).
- **`taaj::sched_group_set_weight` and `taaj::sched_group_weight`** (`user/src/lib.rs`).
- **A service file's `weight N`** (`servicefile`, `init`): 1 to 10000, 100 if not said. init makes each service's group inside the services' group, which it holds, and sets the weight before the service starts in it (`start_weighed`). No shipped service file says one: the boot is unchanged.
- **fuzz:** `NUMBERS` 112 -> 113, past the new `call::LAST` + 4 (its own compile-time check).
- **Docs:** `documentation/05-threads-and-scheduling.md` (the weighing, a decision row), `documentation/08-services-and-supervision.md` (the `weight` line), the `servicefile` crate's line list, K100's row in `docs/items/era-17.md` and its line in `docs/lanes.md`.

## Design decisions

| Decision | Why |
|---|---|
| The mean of the siblings' weights over the group's own, multiplied into the existing count's scale | The count's way (entry 315, sched-17) is kept: no second level of queues. A member's rate becomes `count × mean / weight`; the members' rates add up to the count's, so the parent still moves as one thread does and weights only split its share. The same formula reduces to 1 at equal weights, whatever they are. |
| The sum kept in the parent, carried on the 0/1 changes | `share` runs at every tick; walking a parent's members there would need a list and a lock. One more atomic add on the changes that already carry the count. |
| Count and weight in one word | So that a change of weight and a thread going runnable are ordered: each carries out exactly what it changed (the weight read from the word it changed), and the parent only adds, so its sum is exact whatever order the changes reach it in - as the count is (entry 365). A separate weight word would let a 0-to-1 add the old weight and the matching 1-to-0 take away the new one, and the sum would stay wrong for good. |
| The count read as signed in decoding the weight | A count a moment below zero (entry 365's race) borrows from the bits above it. Read with a bias of 2^31, the weight comes out unchanged, and the next change gives the borrow back. |
| WRITE only inside a held parent; stripped at a start | Weighing a group up takes from its fellows. Inside a parent the maker holds, those are the maker's own to split (it could already start more programs there). Beside the maker, in a group it does not hold, they are other people's; and a program must never weigh up the group it was put in. |
| A new call, not a second argument to SCHED_GROUP_CREATE | Programs built before would pass whatever their second register held. And a weight given only at creation could never change while a service runs; a call on the handle can. |
| Weights at the top not applied | Nothing at the top is held by anyone who could weigh it (init's two top groups are made with parent 0), and nothing there shares a parent's sum. Weighing init's services against its sessions is left (below). |
| The weighing capped at 16384 either way | One level of the widest weights (10000 to 1) fits; a chain of extreme weights cannot run a thread's virtual time to nothing or to the end of a u64. |
| A service file key, not a shell command | The smallest way that works today: init already holds the parent of every service's group. The shell makes its jobs beside itself (parent 0), so it holds no group it could weigh in; a `nice`-like command for jobs would first need the shell to hold its session's group. |

## Bugs

- **SCHED_GROUP_WEIGHT's errors in the wrong order** (found reading the diff, before any boot). Evidence: the first `sched_group_weight` asked the handle table for the object with WRITE needed (`get(group, Rights(WRITE))`), and `get` checks rights before anyone looks at the type - so a handle that is no group and has no WRITE (a channel's, say) got AccessDenied, where abi's comment promises WrongType. Cause: the right was folded into the lookup. Fix: the object taken with no right, its type matched first (WrongType), then `rights(group)` checked for WRITE (AccessDenied) - reading, with `weight` 0, needs neither. Proof: not host-testable (the kernel's binary crate has no host tests); the x86_64 kernel built with it; a boot's caller of the call is init alone, with a group handle that has WRITE.
- Clippy's two notes on new lines, fixed: `>>` after `*` without brackets in `account`, and a doc line beginning `- ` in `up`'s comment (read as a list item).

## Tests

All run on MaK-WSL, capped (`systemd-run --user --scope -p CPUQuota=100% ... nice -n 19`, `cargo -j 1`), as a full test was running on the machine. No boot was run.

- **Kernel host tests, the scheduler** (`cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched::`): 112 passed, 0 failed (107 before, 5 new; 79 s). The new ones:
  - `groups_share_their_parent_in_proportion_to_their_weights`: one CPU, `run_ticks` (the kernel's `account` at each 10 ms tick). Weights 300 and 100: within 2.7-3.3 to 1 (8000 ticks). 200, 100 and the default, with 3, 2 and 1 threads: each within 0.04 of 1/2, 1/4, 1/4 (12000 ticks). 10000 to 1: the light one under a thousandth of the heavy one's.
  - `a_weighed_parent_still_gets_one_share`: a parent of weights 300 and 100 beside a lone thread: the parent's time over the thread's within 0.85-1.18; the heavy member 0.70-0.80 of the parent's.
  - `default_weights_change_nothing`: the weighing exactly `WEIGHING_ONE` at three levels, a count below zero too; a whole run with every weight set to 100 by hand ticks exactly as one with none set (each thread's count of ticks equal).
  - `a_weight_reaches_the_parents_sum_once`: set while not counted, nothing; counted, the weight; set again, the difference; a second thread changes nothing; the exact weighings 5/8 and 5/2.
  - `a_parents_weights_are_exact_after_racing_changes`: 8 host threads, 4 members, 20000 up/down rounds each, 4 of them setting weights between: every weight in range, the counts exact, the parent's sum exactly the two runnable members' weights.
  - The existing group tests (`a_group_of_three_gets_what_a_group_of_one_gets`, `a_group_of_processes_gets_what_one_thread_gets`, `a_process_counts_in_its_group_while_one_of_its_threads_runs` with its wrapped count, `a_groups_count_is_exact_after_racing_changes`) pass unchanged.
- **Kernel host tests, all** (`cargo test --lib --target x86_64-unknown-linux-gnu`): 749 passed, 0 failed, 3 ignored (744 before, on k100-proc-group-1; 66 s).
- **abi** (`cd kernel/abi && cargo test`): 102 passed (101 before). New: `calls_have_numbers_of_their_own_and_weights_their_range` - no two calls share a number (a merge that numbered two alike fails it), 108 is SCHED_GROUP_WEIGHT, the weight range is 1/100/10000 and fits under 2^31. `last_is_the_highest_call_number` holds with `LAST` 108.
- **servicefile** (`cd servicefile && cargo test`): 55 + 5 passed. New: `a_weight_is_read_within_its_range` (100 unsaid; 1, 250, 10000 read; 0, 10001, a word, none, two refused).
- **Hand mutations**, each made alone, its tests run, the file put back: 10 of 10 caught.
  - kernel (`sched::tests::`, 1 or 2 of 112 fail each, 8 of 8): the weight decoded without the bias (`state >> 32`); `down` taking away the weight read after its change; `set_weight` not carrying the difference; carrying it when the count is 0 too; the mean without dividing by the count; `account` ignoring the weighing; the parent's weight used as the group's own; groups made with weight 50 (`<< 31`).
  - abi: SCHED_GROUP_WEIGHT numbered 105 (SIGNAL_TAKE's) - caught by the new test.
  - servicefile: the range check `1..10000` (10000 refused) - caught.
  - Not host-testable: `ipc.rs`'s `sched_group_weight` and the WRITE rules in `sched_group_create` and spawn (the kernel's binary crate has no host tests), and init's `start_weighed`. Read by the boot tests below.
- **`make user64`** (capped, `CARGO_BUILD_JOBS=1`): built, 0 warnings (its three cargo builds 11m48s, 10m52s, 10m23s).
- **The x86_64 kernel** (`cd kernel/kernel64 && cargo build --release`, with that build's programs): built, 0 warnings. **AArch64:** `cargo check --release --lib --target aarch64-unknown-none-softfloat` (the scheduler is in the library): clean, 0 warnings. The binary's check stops before reaching this branch's code: it includes `wlan` and `btsim` from `user/target/aarch64-unknown-none/release`, which this tree has not built (`make user-aarch64` was not run, for the load); `ipc.rs`'s changes have nothing per CPU.
- **Clippy:** no warning on a changed line in kernel64 (`cargo clippy --release`; the warnings it prints are on lines this branch does not touch), abi and servicefile (`--tests`), or user's `init`, `fuzz` and library (`cargo clippy --release --bin init --bin fuzz`). The two it found on new lines are under Bugs. After those fixes the scheduler's tests were run again: 112 passed.
- `python3 tools/journal-check.py` and `python3 tools/lanes-check.py`: passed.

## Testing note

- **Boot tests to run before merging:** `make thread64-test` and `make aarch64-thread-test` (`threadcheck share 3 &` against `threadcheck share 1`: the shell's job groups, all at the default weight, must still share 1 to 1 - the default path is the one every boot takes); `make schedbench64-test`; `make jobs64-test` (job groups made and handed over: the spawn's new WRITE strip on the group handle); `make basics64-test` (libc's `posix_spawn` groups, 40 spawns, no handle left behind); `make boot64-test` and `make aarch64-boot-test` (every service started through `start_weighed`, each with a group handle, none with a weight set); `make fuzz64-test` (`NUMBERS` 113: call 108 drawn with random arguments).
- **By hand, on a booted TheTaaJ:** add `weight 25` to a service's file that can be kept busy, rebuild, boot: init prints nothing about weights (a failure prints `could not give NAME weight 25`). Then two busy services of weights 25 and 100 should get about 1 to 4 of the services' share in `top`.

## Refreshed onto main (2026-12-25, main 831046758)

Merged TheTaaJ's main (831046758, night-r5-1) into this branch, and the kernel's main as TheTaaJ's main points at it (TheKernel e5ffca9) into k100-weight-1's kernel, on MaK-WSL, so the coming stack test meets fewer conflicts.

- **Conflicts.**
  - TheKernel `abi/src/lib.rs`, `call`: main added THROTTLE_STATES (106, tstates-apply-1) and PORT_REPLY_RECEIVE (107, k251-port-1) where this branch added SCHED_GROUP_WEIGHT (108). All three kept, in number order; SCHED_GROUP_WEIGHT's comment no longer calls 106 and 107 other branches'. `call::LAST`: main's PORT_REPLY_RECEIVE against this branch's SCHED_GROUP_WEIGHT - kept SCHED_GROUP_WEIGHT (108, the highest); abi's `last_is_the_highest_call_number` and `calls_have_numbers_of_their_own_and_weights_their_range` pass. `syscall.rs` and `ipc.rs` merged without conflict (each call dispatched once).
  - TheTaaJ: only the kernel pointer (to the merged kernel). `user/src/bin/fuzz.rs` merged cleanly with `NUMBERS` 113 (main's 112 + this call); its comment now names 106 and 107.
- **Host tests after the merge:** abi 104 passed; kernel64 `cargo test --lib --target x86_64-unknown-linux-gnu` 774 passed, 3 ignored, 0 failed; servicefile 55 + 5 passed.
- **Builds:** `make user64 kernel64`, `iso64 cprogs64 libc64`, `kernel-aarch64 user-aarch64`: no new warnings.
- **Boots** (each under the test lock, KVM for x86_64): `thread64-test` passed (the share check: 3 busy threads 20160 against 1 thread 19982), `schedbench64-test` passed, `jobs64-test` passed, `basics64-test` passed, `fuzz64-test` passed (call 108 drawn), `boot64-test` passed, `aarch64-thread-test` passed, `aarch64-test` passed. The Testing note's `aarch64-boot-test` is no make target: `aarch64-test` is the AArch64 boot, run in its place.
