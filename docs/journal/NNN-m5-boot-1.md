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
   - Cause: a `Files` past three path requests asks them on its private root, a twin channel the fs of that time made for it. init's hold gives the new fs the root's channel, never the old fs's twins. So every path request after the restart went to a closed channel, and the shell's lookups of `/bin/...` failed.
   - Fix: `PrivateRoot::get` polls the twin before it hands it out. It is answered in place, one call at a time, so between requests nothing waits on it: ready means the fs that made it has ended (or a late answer came). The twin is then retired for good, and the `Files` uses the root's channel again, which the new fs serves.
     - Not closed: another thread may be asking on it at that moment; it goes with the `Files`.
     - Cost: one poll call per path request on a private root - well under the in-place answer's saving (j115-13: about 5 us a request).
   - Proof: see Tests.
3. **boot64-test: "no output matching ... registry: shell gave setting: settings=settings.change settings.admin".**
   - Evidence: the line was there with one name more: `[registry] shell gave setting: settings=settings.change settings.admin swap`.
   - Cause: not a bug in the system. swap-default-1 gives "swap" to every program the shell starts, for its heap, unless its manifest says `swap no`; `setting`, a client, has no reason to refuse. The test's expectation was older than that.
   - Fix: EXPECT_SETTINGS expects `swap` at the end.
4. **aarch64-test: one boot of 13 (smp4-el2v3) panicked: "yield did not hand over the CPU: [98, 98, 98, 97, 97, 97]"** (`bbbaaa`).
   - Evidence: `build/aarch64/smp4-el2v3.log`. irq-time-1 (entry 929) saw the same order once on main (fault-nx's boot) and found none in 120 boots; entry 331's 300 found none.
   - Cause: the test's own. Two threads, a and b, each log their letter and yield, three times. With four CPUs they run on two at once, and a yield there finds nobody waiting on its CPU and keeps it. So `bbbaaa` is a right order whenever the emulator gives a's CPU no time while b runs, which is rare and more so on a loaded host. What the test is for (K99, entry 331) is a yield between two threads on one CPU.
   - Fix: both threads are pinned to CPU 0 (`set_affinity`), and the start barrier also waits until each is there. Nothing in the scheduler changes; M5 changes nothing in it.
   - Proof: by reading (the order can't be `bbbaaa` with one CPU and a working yield, as entry 331 shows), the kernel's `cargo check`, and aarch64-test (below). The race was too rare to show its absence in a run.

## Tests

- Host: `cargo check --release` of fscheck, shell and fs for x86-64 and AArch64 (fscheck and shell), no warnings.
- Boots (alone under the lock, the two files in the test tree at 3f39d806e): see the lines below, added when they ran.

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
