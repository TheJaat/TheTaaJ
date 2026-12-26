# j78-cache-2 (J78): the review of `j78-cache-1` - reads through `&self` made sound, a miss that keeps nothing older, and MaK-WSL's j115-commit-2 merged in

*Journal entry · TheJat-WSL, 2026-12-26. Branch `j78-cache-2` in TheTaaJ, from `j78-cache-1` (554ecdccb), with MaK-WSL's `j115-commit-2` (TheTaaJ 3ba573338, TheKernel dc98808) merged in; TheKernel's branch `j78-cache-2` is j115-commit-2's kernel (dc98808), unchanged. TheTaaJ: `taajfs` (`cache.rs`, `volume.rs`, `sync.rs`, `format.rs`, `tests/yield_hook.rs` new), the `taajfs` fuzz target (one line), J78's row; the Makefile by MaK-WSL's cherry-picked ce4468170. The code says `j78-cache-2` where it explains itself.*

## Before starting

- **J78's row** (era-14): step 1 built by `j78-cache-1` (TheJat-WSL, pushed, not merged): reads through `&self`, the cache in 16 shards with a generation per entry, `taajfs::View`. Left: epochs (step 3), fs's readers (4), their count (5), several disk reads in flight (6).
- **Branches**: `j78-cache-1` is the only `j78-*` branch; not in main. This branch builds on it, nothing redone.
- **`j115-commit-2`** (MaK-WSL, pushed, not merged; journal `NNN-j115-commit-2`): discards told while fs is idle, and a commit's writes with Force Unit Access where the disk takes it - `BlockDevice::write_runs_durable`, the cache's flush as one durable write of what it holds (a flush with nothing held still the device's flush), the block protocol's `WRITE_MANY_FUA` (13) in TheKernel. Both branches sit on `j115-files-1`, so both changed the cache's write-back.
- **The review of `j78-cache-1`** (the coordinator's reviewer) named five findings; each is fixed below with a test that fails without the fix.

## The merge

One conflict, `taajfs/src/cache.rs`: j115-commit-2 changed the single cache's `write_back` into `write_back_as(durable)` and the flush into `write_back_as(true)`; j78-cache-1 had replaced that `write_back` with one over every shard (each shard's held blocks gathered and sorted, so neighbours in different shards are one run). Both designs hold now: the sharded `write_back_as(durable)` gathers every shard's held blocks as before and writes them through `write_held(.., durable)`, which is `write_runs_durable` for a flush and `write_runs` otherwise; with nothing held, a flush is still the device's flush (MaK-WSL's rule: what the cache wrote early to make room is on the medium only then). A shard full of held blocks writing to make room stays a plain `write_runs`. MaK-WSL's test (`a_flush_with_nothing_held_still_flushes_what_was_written_before`) runs on the sharded cache (its looks through the lock-free `d()` and the shard's `s()`). `volume.rs`, `device.rs` and `fs.rs` merged without conflict. The kernel moves to dc98808 (blkcheck's 393 checks). Also cherry-picked: MaK-WSL's ce4468170 (Makefile: pagedprog only on the paged tests' disks; below).

## The review's findings, fixed

**1. `Volume::read_held(&self)` aliased the device.** On a device without reads through `&self` (`MemDevice`, `Sealed`, tfstool's), `DevCell` takes the device as `&mut D` for each read, while `Volume::device()` hands out `&D` through `&self` - so `let d = v.device(); v.read_held(..)` held both at once: undefined behaviour, whatever `taken` says. `read_held` was the one `pub` method of `Volume` that reads through `&self` (checked: every `pub fn ...(&self` of `Volume`, and no other module takes `&Volume`). It takes `&mut self` again (as it did before J78); `View::read_held` reads through a private `held_read(&self)`, and a `View` exists only on a device with shared reads (`view_at`'s `const` assert on `D::SHARED`). `DevCell`'s rules now say it: no `pub` method of `Volume` that reads takes `&self`; outside code reads through `&self` only by `View`. And the device is given back however a read ends (a drop guard): before, a read that panicked left `taken` set, and every read after a caught panic panicked too.

**2. `view_at` with a stale root.** A view's read mends a bad metadata block from its copy - a write. Given the root of a tree since replaced and whose blocks were given out again, that mend would write the old tree's block over a block the live tree uses now. Nothing outside the crate can know which old roots are still whole until epochs (step 3), so `view_at` is crate-private; `Volume::view()` (the tree the volume reads as now, safe for as long as the `&Volume` lives) stays `pub`.

**3. A miss kept older bytes.** A miss lets its shard go while it reads the device. If meanwhile a reader mended that block (held to be written), and the shard then filled with held blocks, wrote them back and let the block go, the miss came back, found the block absent, and kept the device's bytes from *before* the mend - given to every read after, while the disk had the mended ones. Each shard now counts the blocks put in it to be written (`Shard::writes`); `fetch` notes the count under the lock before it reads the device and keeps what it read only if the count is the same when it comes back, else reads again. The count is the shard's, not the block's, so mends of *other* blocks could keep a miss reading again: after `FETCH_TRIES` (4) it gives the bytes as read but keeps nothing (nothing older stays; only a mend comes between, and a reader given the bytes from before it finds them bad again and mends). `fetch_run` the same per block of its run (a block whose shard saw a write is read again alone through `fetch`); and a run's block found kept meanwhile is now given from the cache, as `fetch` gives it - before, the run gave the device's older bytes for it.

**4. No yield in `no_std`.** `sync.rs`'s lock spins and then calls the hook `set_yield` sets; with none set (every program but the host's tests), waiters spin out whole time slices. The rule is now written in `sync.rs`: a program sets the hook before any thread but one can reach a lock - before its first `View` and before it shares a `Cache` or a `Volume`. `Volume::view` asserts it (`sync::yield_set`). fs makes no view yet (its readers are step 4), so it needs none today; the fuzz target, which walks a view, sets std's.

**5. `Guard<'_, T>` was Sync whenever `T` was Send** (its one field, `&Lock<T>`, is Sync for `T: Send`), so a guard shared between threads gave each `&T` at once - two threads in a `Cell` through one guard. A `PhantomData<&'a mut T>` makes it Sync only where `T` is, as std's `MutexGuard`.

Also: `block_check`'s CPU probes (CPUID, AArch64's system register) answer "none" under Miri, which has neither, so the cache's and the device's tests run under it.

## Measured

j78-cache-1 left "a quiet host's fsbench, base and branch in turn" open. The host was not quiet this time either: 8-10 other lanes' builds and boots (load average 2.7-16.6 at the runs' starts). The runs: x86-64 under KVM on 1 CPU, one boot each, `with files fsbench all` typed twice and the *second* run counted (the first pays the VM's first touch of its memory); base and branch in turn, four of each. Base: this branch's images with `taajfs/src` and `fs.rs` as in `j115-commit-2` (3ba573338) - so the only difference is J78's cache and these fixes. Small file read and names looked up in us each, big file read into memory in MB/s:

| Round (load) | Base: small read / looked up / big read | Branch: small read / looked up / big read |
|---|---|---|
| 1 (2.7 / 8.7) | 25.6 / 20.3 / 4591 | 25.6 / 18.2 / 5761 |
| 2 (16.6 / 14.0) | 23.3 / 17.4 / 3055 | 19.1 / 20.0 / 5500 |
| 3 (12.0 / 10.4) | 25.2 / 19.4 / 5978 | 22.9 / 28.0 / 3000 |
| 4 (9.7 / 10.3) | 37.7 / 24.4 / 4142 | 24.1 / 27.0 / 2631 |

Medians: small read 25.4 base, 23.5 branch; looked up 19.9 and 23.5; big read 4367 and 4250 MB/s. Every column of either side spans the other's (looked up: base 17.4-24.4, branch 18.2-28.0), so no cost of the shards' locks shows above this host's noise - as j78-cache-1's host measurement (TaajFS alone, no noise) found. Writes (small file made 404-731 us, removed 472-1193) move the same way on both sides. The extra work this branch adds is one counter bump per block held and one compare per miss. `make fsbench64-test` (the branch, all four machines) is in the Tests below.

## Bugs found by review

The five above, each in `j78-cache-1`'s code (not yet merged, so in no release):

1. *Evidence:* the reviewer's reading of `DevCell` against `Volume::device`; *cause:* a `pub` read through `&self` on a device taken as `&mut`; *fix:* `read_held(&mut self)`, reads through `&self` behind `View`; *proof:* the `compile_fail` doctest on `View` (a `&Volume<MemDevice>`'s `read_held` does not build; mutant M11 makes it build, and the doctest fails), and Miri on the device and held-file tests.
2. *Evidence:* review; *cause:* a public `view_at` taking any root; *fix:* crate-private until epochs; *proof:* the `compile_fail` doctest (M12).
3. *Evidence:* review, then the test `a_miss_keeps_no_older_bytes_after_a_mend_written_back_and_let_go`, which reproduces it (the read gives, and the cache keeps, the bytes from before the mend) with the check taken out (M1, M3); the same for a run (M2). *Fix:* `Shard::writes`, checked in `fetch` and `fetch_run`.
4. *Evidence:* review; *cause:* the hook left to "fs, once it has readers" with nothing to make sure of it; *fix:* the rule written, `Volume::view` asserts it; *proof:* `tests/yield_hook.rs` (built without `cfg(test)`, as a program uses the crate: a view refused, then the hook set and the view reading) and `a_view_before_the_yield_hook_is_refused` (M8, M9).
5. *Evidence:* review; *cause:* `Guard`'s auto traits from `&Lock<T>`; *fix:* `PhantomData<&mut T>`; *proof:* `a_guard_is_sync_only_where_its_value_is` (M10).

Found while fixing them: a first version of the miss's re-read looped for ever in its own test, where every read again met another mend in the shard - the reason for `FETCH_TRIES` and its test, `a_miss_beside_endless_mends_ends_and_keeps_nothing` (M5). No other bug found.

## Tests

- **taajfs** (`cargo test --release`): 452 lib tests (445 after the merge, 437 in j78-cache-1), 24 + 22 + 8 + 1 (the new `tests/yield_hook.rs`) integration tests, 4 doctests (two `compile_fail`). New: `a_miss_keeps_no_older_bytes_after_a_mend_written_back_and_let_go`, `a_run_keeps_no_older_bytes_after_a_mend_written_back_and_let_go` (unchecked and checked runs), `a_run_that_finds_a_block_kept_meanwhile_gives_the_kept_copy`, `a_miss_beside_endless_mends_ends_and_keeps_nothing` (cache); `a_view_before_the_yield_hook_is_refused`, `a_device_taken_for_a_read_that_panics_is_given_back` (volume); `a_guard_is_sync_only_where_its_value_is` (sync); MaK-WSL's flush test on the sharded cache.
- **Miri** (`cargo +nightly miri test`, under the 3 GiB cap): the device test (the `&mut D` taking, a panic inside it and the drop guard), the lock test, the Guard test and the five cache tests above ran clean - no undefined behaviour reported. `a_held_file_reads_as_it_was_whatever_happens_to_it` (volumes formatted and committed many times) did not finish under Miri within 40 minutes and was stopped; the aliasing case itself no longer builds (the doctest), so what Miri can check of it is the device test.
- **fileserver** (`cargo test --release`): 248 + 7 + 3 passed (`read_held` through `&mut` builds unchanged). **clippy** on taajfs: 67 warnings, none in this branch's lines (one is j115-commit-2's; the Guard test's constant asserts allowed).
- **Hand mutants: 14, all caught**, each applied alone and restored: M1 `fetch` keeps what it read whatever the count (3 tests), M2 `fetch_run` the same (1), M3 a write never counted (3), M4 a run's block kept meanwhile not given from the cache (1), M5 `fetch` never gives up (the test hangs; stopped by its timeout), M6 `fetch` gives up and keeps (1), M7 the device not given back on unwind (1), M8 `view` not asking for the hook (1), M9 `yield_set` true without a hook (`tests/yield_hook.rs`; the unit test, built with `cfg(test)`, cannot see it - why the integration test exists), M10 `Guard` Sync whatever `T` (`PhantomData<fn() -> T>`; a first try, `PhantomData<&T>`, is the same as the fix for Sync and was rightly not caught), M11 `Volume::read_held` on `&self` (the `compile_fail` doctest), M12 `view_at` public (the other), M13 the cache's flush not durable (MaK-WSL's test), M14 a flush with nothing held doing nothing (the same).
- **MaK-WSL's ce4468170** (mail 601), cherry-picked with `-x`: pagedprog and pagedcheck only on the paged tests' disks, so boot64's disk is not nearly full. No disk made bigger. `make paged64-test` and `make aarch64-paged-test` pass with it.
- **Boots** (the branch's images, one at a time under the boot slots, load 7-19): `make fsbench64-test` passed (x86-64 and AArch64, 1 and 2 CPUs); `make faults64 FAULTS_RUNS=6 FAULTS_KINDS=power`: 6 of 6 recovered; `QUICK=1 make smallfiles64-test` passed; `make nvme64-test` passed (every commit there with FUA); `make boot64-test` passed; `make paged64-test` passed on its second run (the first stopped in the kernel's thread self-test, before any service: "CPU 0 had no tick for 300 ms" and the watchdog's NMI at load 10 - the host, not this branch, whose change is in fs); `make aarch64-paged-test` passed; `make aarch64-test` passed (all); `make quickboot64-test` passed. The first `fsbench64-test` run never reached the kernel ("[stage2] cannot load the kernel"): this worktree's `bootloader` was checked out at another lane's commit; checked out at the recorded one, everything above ran.

## Left

- Epochs (step 3); then `view_at` can be public again for roots an epoch keeps, and a view's mend can go to the writer as the design says.
- fs's readers (step 4): fs then calls `taajfs::sync::set_yield` with TheTaaJ's yield before its first view (the assert makes sure).
- `Shard::writes` is per shard: a miss beside mends of other blocks of its shard reads again up to four times. Mends are rare (a block found bad, once); a count per block would cost a map's entry per write.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `fsbench` | its table, with no error |
| `smallfiles 1000` | every file made, read and removed, with no error |

Automated (run for this entry): `cargo test --release` in taajfs and fileserver, Miri on the tests named above, 14 hand mutants, `make fsbench64-test`, `make faults64 FAULTS_RUNS=6 FAULTS_KINDS=power`, `QUICK=1 make smallfiles64-test`, `make nvme64-test`, `make boot64-test`, `make paged64-test`, `make aarch64-paged-test`, `make aarch64-test`, `make quickboot64-test`, and the fsbench comparison above.

Reviewed: the whole diff (`git diff --cached`) before each commit - the merge against both designs (every shard's held blocks in one durable write, the empty flush still the device's); the lock order in the new miss paths (one shard at a time, the shard let go before `fetch` is called from `fetch_run`, the device lock never held under a shard there); that a miss can neither keep older bytes nor loop for ever; every `pub fn (&self` of `Volume` for reads that take the device; the drop guard on every way out of a read; the yield assert in the one place views are made. Found: the re-read without a bound (fixed, `FETCH_TRIES`) and a run block kept meanwhile given as the device's bytes (fixed); nothing else.
