# m5-boot-1: m5-all-1's first boots - fscheck's link on the RAM store, and a private root left on an fs that ended

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1. TheTaaJ: `user/src/bin/fscheck.rs` (step 13d), `user/src/files.rs` (`PrivateRoot::get`), `Makefile` (EXPECT_SETTINGS); bugs 7-9: `user/src/files.rs` (`exchange_here`, `wait_here`), `user/src/bin/ptytest.rs`, `user/src/bin/settingsd.rs`. TheKernel: `kernel64/src/selftest.rs` (the yield self-test).*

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

The full test64 of m5-all-1 (82384d19c, TheKernel bfb1242) found three more. Its logs: `build/serial64.log`, `build/serial64-uefi.log`, `build/aarch64/keys.log` of that run.

7. **boot64-test: "the watchdog stopped a service that was not stalled"** (from j115-13, M5).
   - Evidence: five `has not answered` lines where the check allows four (fs, blk, display, kbd: the test's own stalls). The fifth is `[init] auditd has not answered for 2 s - stopping it`, right after `with files survive`. Before it, `with files poisoned` had crashed fs twice. The auditd started again numbers `registry: shell gave survive` as its record 0, so the stopped one never took that record. It had hung on an earlier one, `shell gave poisoned`, whose writes went to fs while poisoned's CRASH did. The fix agent saw the same once before, in an earlier boot64 run.
   - Cause: auditd's path requests go to its private root (bug 5) and are answered in place (j115-13). A request the dying fs had already taken is gone with it. The channel it was asked on is not: init's hold keeps every open node's channel for the next fs (K146), and the next fs never saw the request. Nothing closes, so the client waits its whole patience (ANSWER_WAIT, 10 s), and init's watchdog gives a service 2 s. The old way's answer channel had its far end in fs's own handle table, which fs's end closes: PeerClosed at once.
   - Fix (`user/src/files.rs`, `exchange_here`, `wait_here`): the in-place call waits HERE_PROBE_AFTER (0.5 s) at most. After that the client asks the old way, on the same channel, for the node's STAT. The service receives one channel's requests in turn and sends a group's answers in the order it served them. So once the STAT's answer has come, the in-place answer is either already there or never coming: PeerClosed, as the old way said it, and the line is lost, as after any failed wait. A STAT whose channel closes unanswered (the process that took it died too) is asked again after another 0.5 s. A service that is only slow (a stall) answers the STAT after the request, and the wait runs to the deadline as before. A patience under 0.5 s (fscheck section 9's 30 ticks) is never asked about. Cost: one old-way STAT, and only for a request slower than half a second.
   - Not changed: the check. A service waiting on a file must not be stopped because fs died under it.
8. **boot64-uefi-test: `ptytest: FAIL: the shell's channels did not close`** (1 of 22; from pty-2, M4, on main - not M5).
   - Evidence: `[process] 408 "shell" exited with code 0`, then the failure. The client's last bytes end with `exit` and pastes turned off, so the check before it ("exit did not finish the session") passed: the screen had closed.
   - Cause: a race in the test. As a process ends, the kernel closes its handles one at a time, in slot order (`close_all_handles`), and each close wakes its waiters. The shell's screen is given before its keys (start.rs: STDOUT, SERVICES, STDIN). ptytest, on another of the four CPUs, saw the screen closed in a step whose two `send_keys` both ran before the keys were closed. Its `until` stops at `finished()`, and `keys_closed()` was read once, at once. The session is right: it notices the keys at its next step.
   - Fix (`user/src/bin/ptytest.rs`): after `finished`, ptytest steps on with the same patience until both channels are seen closed. This is the same kind of fix as m4-all-1's bug 33 (waiting for the paste switch). The check is wrong by design here: it asked for two closes in one moment, where only the outcome matters.
   - The `*** KERNEL STACK OVERFLOW` lines just before it in the test's output are aarch64-test's `fault-stack` and `fault-thread-stack` boots. They overflow on purpose, and `aarch64-test: all passed` follows.
9. **aarch64-keys-test: "running programs left processes, threads or channels behind"** (from j115-13, M5; bug 5's leak on a machine without a window).
   - Evidence: `keys.log`'s two `ps`: 162 channels, then 163. settingsd 5 → 6, fs 26 → 27 (the fs started again in the test), keeper 270 → 271. Every other handle count is equal (the shell's are not counted).
   - Cause: settingsd's private root was opened lazily, at its fourth path request, which falls in its first save (MKDIR etc, the name looked up, WRITE_WHOLE, RENAME). Then the twin's server end in fs and its copy in the hold (keeper) came too. x86 boots have a window, whose terminal saves its directory (`terminal.directory.0`) before the first `ps`, so the twin was already there: boot64's settingsd has 11 handles at both. AArch64's serial session first saves at `setting set time.zone utc`, after the first `ps`.
   - Fix (`user/src/bin/settingsd.rs`): settingsd opens its private root when it starts (`Service::new`), as bug 5 did for auditd and packages. The check is unchanged.
   - The other long-lived services with a `Files` (logd, swapd, imaged, keyd, logind, chooser, mnt) were equal at both `ps`, here and on x86. They were not changed.

## Tests

- boot64-test with bugs 5 and 6 fixed (the fix agent's run 5): **passed**; smp64-test passed in it. Runs 2-4 before the fix, and with traces, failed as bug 5/6 describe.

- Host: `cargo check --release` of fscheck, shell and fs for x86-64 and AArch64 (fscheck and shell), no warnings.
- Boots (alone under the lock, the two files in the test tree at 3f39d806e): heapswap64-test passed; boot64-test failed (bug 5); aarch64-test failed (bug 4's second form, disk-level).
- With all six fixes: boot64-test and aarch64-test to run again, then the full test64.
- The full test64 of 82384d19c: failed in boot64-test, boot64-uefi-test and aarch64-keys-test (bugs 7-9). With their fixes, host only: `cargo check --release` of auditd, settingsd, ptytest, fscheck and shell for x86-64, and of auditd, settingsd, ptytest and fscheck for `aarch64-unknown-none`: no warnings. Not booted yet. To prove them: boot64-test (bug 7: no auditd stopped, poisoned and survive as before; bug 7's race is timing, so one pass shows no harm rather than proof), boot64-uefi-test (bug 8), aarch64-keys-test (bug 9: settingsd, fs and keeper equal at both `ps`).

## Not done

- No test makes bug 7 happen on purpose: fs dying with an in-place request taken. `with files survive` crashes fs on its own request, not under another program's. A test would have a second thread ask in place while the CRASH goes, and time the answer.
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
