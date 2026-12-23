# m5-boot-1: m5-all-1's first boots - fscheck's link on the RAM store, and a private root left on an fs that ended

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1. TheTaaJ: `user/src/bin/fscheck.rs` (step 13d), `user/src/files.rs` (`PrivateRoot::get`), `Makefile` (EXPECT_SETTINGS). TheKernel: `kernel64/src/selftest.rs` (the yield self-test).*

## Why

j115-13 was built on a day without boots ("Not run" in its entry). The first boots of m5-all-1 found two bugs in it: the K245 agent's runs in its own tree, and my M5 targeted tests (heapswap64-test, swap64-test, stopped after those two failed the same way). Every boot of m5-all-1 panicked in its self-test, and after fs was restarted the shell could run nothing.

## Bugs

1. **Every boot panicked in the kernel's self-test.**
   - Evidence: `build/heapswap64.log`: "[fscheck] FAILED: and a link", fscheck exited 473 (the line of the check), "KERNEL PANIC: panicked at kernel/kernel64/src/selftest/user.rs:181" (the self-test requires fscheck's 0). The same in swap64-test and in every boot of the K245 agent's tree.
   - Cause: the self-test runs fscheck against a fresh fs on the RAM store, which has no symbolic links and answers SYMLINK with BadRequest. Step 13d (j115-13's private root) made a link to check that one is followed the same.
   - Fix: the link is made where the store makes links. On the RAM store BadRequest is accepted, and the link's checks (followed, in the listing, removed) are passed over; the rest of 13d runs as before.
2. **After fs restarted, the shell found no program.**
   - Evidence (the K245 agent's boot64-test on m5-all-1): `with files poisoned` crashes fs twice, init restarts it, and from then on every command run from a file is "unknown command" (`survive`, `service`, `cat`, `given`). The check stops at `^given: arguments .a. .b.`.
   - Cause, **as first written, wrong:** "init's hold gives the new fs the root's channel, never the old fs's twins". In fact a twin is an open node like any other, kept in the hold and served again by the next fs. The twins found closed were ones the next fs's take-back let go: bug 6, found later in this branch. A `Files` past three path requests asks them on its private root, so with its twin let go every path request went to a closed channel, and the shell's lookups of `/bin/...` failed.
   - Fix (kept, as a guard for a twin that is really gone; bug 6 is the cause's fix): `PrivateRoot::get` polls the twin before it hands it out. It is answered in place, one call at a time, so between requests nothing waits on it: ready means the fs that made it has ended (or a late answer came). The twin is then retired for good, and the `Files` uses the root's channel again, which the new fs serves.
     - Not closed: another thread may be asking on it at that moment; it goes with the `Files`.
     - Cost: one poll call per path request on a private root - well under the in-place answer's saving (j115-13: about 5 us a request).
   - Proof: see Tests.
3. **boot64-test: "no output matching ... registry: shell gave setting: settings=settings.change settings.admin".**
   - Evidence: the line was there with one name more: `[registry] shell gave setting: settings=settings.change settings.admin swap`.
   - Cause: not a bug in the system. swap-default-1 gives "swap" to every program the shell starts, for its heap, unless its manifest says `swap no`; `setting`, a client, has no reason to refuse. The test's expectation was older than that.
   - Fix: EXPECT_SETTINGS expects `swap` at the end.
4. **aarch64-test: "yield did not hand over the CPU: [98, 98, 98, 97, 97, 97]"** (`bbbaaa`), twice in two runs: first smp4-el2v3 (four CPUs), then disk-level (one CPU).
   - Evidence: `build/aarch64/smp4-el2v3.log` and `build/aarch64/disk-level.log`. irq-time-1 (entry 929) saw the same order once on main.
   - Cause: the test's own, twice over.
     - **On several CPUs** the two threads run at once, and a yield finds nobody waiting on its CPU.
     - **On one CPU too** (my first fix, pinning both threads to CPU 0, missed this): the first thread spins at the start barrier while the second is made, so it has used more time, and the fair scheduler lets the second catch up. With three turns each, the second can take all three before the first runs again.
     So `bbbaaa` is a right order, and a three-turn test can't tell it from entry 331's bug: a yield that gives nothing away.
   - Fix: both threads stay pinned to CPU 0. They take TURNS (20) each, and the check is that the turn changed hands at least four times. A yield that keeps the CPU gives one change; a catch-up only delays the alternation. Nothing in the scheduler changes, and M5 changes nothing in it.
   - Proof: by reading, the kernel's `cargo check`, and aarch64-test (filled in when it runs).

5. **boot64-test: "running programs left processes, threads or channels behind"** (169 channels at the first `ps`, 172 at the last; auditd 4→5 handles, packages 9→10, init 347→348).
   - Evidence: `build/serial64.log` of the rerun, and traces (temporary prints, removed) of private roots opened, swap sessions opened and init's pressure handle made.
   - Cause: three handles that are bounded, one each, but opened lazily, after the check's first `ps`:
     - auditd's and packages' private roots (j115-13), opened at their fourth path request: auditd's at its second record, packages' at its second reading of the set. The shell's too: the channel total counts it, though the check ignores the shell's own handles.
     - init's memory-pressure handle (k287-1), made at the first silent service: after fs's stall in the test.
     - Swap sessions were ruled out: no long-lived service opened one.
   - Fix: each made at the start. `Files::open_private_root` is called by auditd, packages and the shell (`files` and `look`). init calls `memory_short()` once before it supervises. The lazy open spares a short-lived `Files` an OPEN and a close; a service's one `Files` pays it either way. The check is unchanged: nothing is excused.
   - Proof: boot64-test passed (below).
6. **A restarted fs lost open files when it took them back (from K146, not M5).**
   - Evidence: traces of the hold's list, take and keep at the second fs restart of boot64-test. It took `node.5` and kept it again as `node.2` before the old `node.2` was taken, so the old one was let go; it then "took" node.2 (node.5's copy) and kept it as node.3, and so on. 3 of 6 open nodes lost, one served 4 times, while the log said "6 open files and directories ... 0 gone". The clients' twins read as closed and retired (bug 2), and the channel counts varied from run to run.
   - Cause: `serve.rs`'s take-back keeps each node under `node.{next_id()}`, and a new fs's numbers start at 0 again. The hold lists in no order, and a keep under a name it already has lets the one kept there go.
   - Fix: `ids_past` moves `next_id` past every number in the held `node.`, `watch.` and `live.` names before anything is taken back, and the three lists are read up front. net and display already kept their names apart.
   - Proof: boot64-test passed, with take-backs of 6, 6, 8 and 6, each `0 gone`, and the channels, keeper's and fs's handles equal at both `ps`.

## Tests

- boot64-test with bugs 5 and 6 fixed (the fix agent's run 5): **passed**; smp64-test passed in it. Runs 2-4 before the fix, and with traces, failed as bug 5/6 describe.

- Host: `cargo check --release` of fscheck, shell and fs for x86-64 and AArch64 (fscheck and shell), no warnings.
- Boots (alone under the lock, the two files in the test tree at 3f39d806e): heapswap64-test passed; boot64-test failed (bug 5); aarch64-test failed (bug 4's second form, disk-level).
- With all six fixes: boot64-test and aarch64-test to run again, then the full test64.

## Not done

- A twin retired is not opened again from the new fs. That program asks the old way until it ends: correct, only without j115-13's saving. Opening it again needs the `Files` to drop the old `File` safely while other threads may hold it.

## The goals

Reliability: the file service's restart, which init does after a crash, is invisible to programs again.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `with files poisoned` | fs restarted by init |
| `ls /bin` | the programs, still found after the restart |

Automated: `make boot64-test` (the self-test's fscheck, and the poisoned restart).
