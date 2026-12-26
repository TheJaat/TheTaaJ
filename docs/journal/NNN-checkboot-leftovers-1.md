# checkboot-leftovers-1: check-boot's leak check takes each known difference away on its own

*Journal entry · MaK-WSL, 2026-12-26. On main (831046758, TheKernel e5ffca9b). TheKernel: kernel64/scripts/check-boot.sh (the leak check's rules moved out), kernel64/scripts/ps-leftovers.awk (new: the rules), kernel64/scripts/ps-leftovers-test.sh (new: their host test). TheTaaJ: Makefile (kernel64-test runs that test), documentation/18-observability-and-debugging.md (section 11). From TheJat-WSL's mails 501 and 503.*

## Why

boot64-test types `ps` before any program runs and again after the last. It fails with "running programs left processes, threads or channels behind" unless the two totals lines (processes, threads, channels) are the same, or the difference is one of the known harmless shapes:
- a log write on its way at one `ps` (entries 173, 179; night-c2);
- writes in flight at the first `ps`, done by the last (m4-all-1, entry 1206);
- power's watch of its settings made after the first `ps`, when settingsd answered late (full-1220-fix-2, entry 1019).

Each shape was a separate rule, and each was written as "this difference and nothing else": every other process's handles the same at both `ps`. Two of TheJat-WSL's lanes failed on branches that do not touch any of this. In both, two normal differences came in the same boot, and neither rule could let the pair through.

## What changed

- **The rules are in `kernel64/scripts/ps-leftovers.awk`**, which check-boot.sh runs on the log (it was three awk programs inline). It compares the first table with the last and prints a line for each known difference it takes away, then `pass` or `leak: ...`. check-boot.sh says each line used (`check-boot: ... - not a leak`, the wording as before). On a leak it prints `check-boot: left over: ...`, both tables, and fails as before.
- **Each known difference is recognised on its own and taken away, and what is left is judged as if it had never been there:**
  1. **Power's late watch.** Power's "watched again" line between the two `ps`, power +1 and settingsd +1: those two handles and one channel are taken away. No longer "one channel more and nothing else".
  2. **The restarted fs's program images (new).** This applies only when the restart was the test's own:
     - an fs process in the first table is gone from the last;
     - every "[init] fs ended ... restarting it" between the two `ps` came after the test asked for it ("[fs] asked to crash" or "[fs] asked to stall" since the restart before).

     Then exactly 4 (`FS_RESTART_IMAGES`) is taken from fs's handle difference. Whatever is left of it is judged like any other process's: +5 leaves one handle unaccounted for. An fs that ended unasked is a crash. It is not excused, and with a channel difference it fails.
  3. Then what is left must be one of these:
     - nothing (no channel more or fewer);
     - the log-write shape;
     - the writes-in-flight shape.

     These shapes are as narrow as before.
- **Where a channel difference was let through, every handle must be accounted for**, as each rule wanted before: no process's handles may differ but the shell's (its kept images, images-1). With no channel difference, handles are still not compared, as before. Only processes, threads and channels count as left behind.
- **`ps-leftovers-test.sh`** feeds the rules made-up tables in the real format. `make kernel64-test` runs it.

## Bugs

1. **Power's late watch and the restarted fs in the same boot failed boot64-test.**
   - **Evidence.** TheJat-WSL's mail 501: two lanes' boot64-test runs failed "left processes, threads or channels behind" on branches that do not touch it. Mail 503 gave the tables (k251f2-boot64-fail, k251-rings-1's base, TheKernel d9d93897):
     - 183 channels at the first `ps`, 184 at the last, the same 29 processes and 37 threads;
     - power 17 → 18 and settingsd 11 → 12 handles;
     - fs pid 58 with 27 handles at the first `ps`, pid 423 with 31 at the last;
     - nothing else changed.

     Every boot64 log on this machine since 2026-12-25 shows the fs part on its own: 33 logs from 2026-12-25 and 2026-12-26 in this session's scratch directory and the worktrees' `build/serial64.log`, from many branches and the night stack. In each, the first fs (pid 58) holds N, the restarted one (pid 423 or 437) N + 4: 27 → 31, or 28 → 32 in swap's and the night stack's boots. The second fs (pid 59, files in memory) holds 8 both times. Summed by name that is TheJat-WSL's "35 to 39". The one exception was k225-boot (29 → 31): its first fs held 2 more than usual, with the channels equal. AArch64's keys-test logs show the same +4 (27 → 31, 2026-12-25, wt-m4fix and wt-m5). The channel counts are equal in all of them, so they pass, because handles are not compared without a channel difference. bug13-boot64 (2026-12-23 17:10), from a tree without k212-shared-images-1, shows 27 → 27.
   - **Cause.**
     - The late-watch rule (2026-12-18) let one channel more through only if no process but power, settingsd and the shell had changed. On 2026-12-18 a restarted fs held what the first one did.
     - k212-shared-images-1 (entry 1233, merged 2026-12-23) gives every spawner its program's image from fs's MAP cache. fs keeps that sealed copy, a memory object, until the cache lets it go. TheJat-WSL's k212-images-2 journal (entry 1289) already named "the program images its MAP cache now keeps" as the restarted fs's extra handles.
     - The first `ps` comes before any program runs, so the first fs has kept no copies.
     - fs's restarts there are the test's own steps, not crashes:
       - `with files poisoned` (EXPECT_POISON) has fs crash three times on a request (`[fs] asked to crash (fileserver::protocol::CRASH)`, `[init] fs ended with code -2 - restarting it`);
       - `fs stall 6` (EXPECT_GIVEN, which wants every line of it) stalls fs until init stops and restarts it (`[fs] asked to stall: answering nothing for 600 ticks`, `[init] fs has not answered for 4 s - stopping it`, `[init] fs ended with code -1001 - restarting it`).

       That is pid 58 to 423 in the PC's logs, and the same steps on AArch64.
     - After that last restart and before the last `ps`, four programs are started from the disk, so the new fs keeps four sealed copies: four memory objects, none a channel.
     - **Confirmed by a boot.** This branch's boot64-test was run once (KVM, 2026-12-26) with a temporary line in fs's `map` (user/src/bin/common/serve.rs, not committed) saying each copy kept, and it passed:
       - before the first `ps`: no copies (fs 35 summed);
       - after fs's last restart and before the last `ps`, exactly four: `bin/ls`, `bin/write`, `bin/rm` and `bin/forever`;
       - the last `ps`: fs 39 (8 + 31), the channels 184 both times;
       - `bin/cat` came fifth, after the last `ps`.

       The four are not the four "shell gave" lines (`shell` is not among them, and `forever` has no such line). That is why the count is not worked out from those lines; on AArch64 three of them and the same +4 agree with this list.
     - So since 2026-12-23 every boot64 has the fs difference, and a late watch in the same boot always failed.
   - **Fix.**
     - Each difference is taken away on its own merits. The late watch no longer needs "no one else changed".
     - The restarted fs's images are a known difference of their own: exactly 4, only for fs, and only when fs was restarted between the two `ps` by the test's own steps (each restart after an "asked to crash" or "asked to stall" line). The coordinator asked for this check, on mail 503's data.
     - Not a wider rule: no range, no "small changes". The rules for the other shapes are no wider than before.
     - The count stays a constant (`FS_RESTART_IMAGES`), not worked out from the log. No line names fs's copies, and the registry's "shell gave" lines name other programs (see the cause). If the test's steps after fs's last restart start another program from the disk, the constant changes with them. Until then only a boot with a late watch would notice, and it fails safe: "fs holds +1 handles beyond the known differences".
   - **Proof.**
     - On the real logs, the old rule (check-boot.sh's lines at e5ffca9b, run alone) and the new one give the same verdict for every log found:
       - 76 logs with two `ps` tables with handles (the scratch directory and every worktree's `build/`);
       - the 57 passes pass, and the 19 fails fail;
       - the Dec 23 failures (m4-all-1's and m5-all-1's hunts, before their fixes) and k252b-t-boot64-test-2 (net and e1000 one handle fewer, one channel fewer: not a known shape) still fail.
     - **TheJat-WSL's failing pair, built from a real log:** refresh-live2-boot64-test.log (a passing boot64, 2026-12-26), with the first table changed to match mail 503 (power 17, settingsd 11, 183 channels) and power's "watched again" line put after it.
       - The old rule says FAIL, and the new one passes. It says both differences: "one channel more - power's watch ..." and "4 handles more in the restarted fs ...".
       - The same log with net +1 at the end: leak ("net holds +1 handles beyond the known differences").
       - With power +2 (19): leak (+1 channel).
       - With the restarted fs +5 (32): leak ("fs holds +1 handles beyond the known differences").
     - **`ps-leftovers-test.sh`, 23 cases, all as wanted.** They pass:
       - each difference alone;
       - the watch with the restarted fs, with and without the shell's images;
       - a log write on its way with the restarted fs, with and without the watch;
       - writes in flight with the restarted fs, with and without the watch.

       They leak:
       - one channel more without power's line;
       - the pair with net +1;
       - net one channel more;
       - power +2;
       - settingsd +2;
       - power and settingsd +2 each;
       - the watch with the restarted fs at +5;
       - the restarted fs at +5 with one channel more;
       - fs +4 not restarted, with the watch;
       - the pair with fs's restart unasked (a crash);
       - the test's restart followed by an unasked one;
       - a new fs pid with no restart logged;
       - fewer at the end with net among them;
       - a process more;
       - a thread more.
     - Mutants of the rules, by hand: 10 tried, 10 caught. They were:
       - the count 5 and 3;
       - power's line not needed;
       - settingsd's +1 not checked (caught only once the settingsd +2 case was added);
       - power's +1 not checked;
       - "restarted" true whenever fs is there;
       - the every-handle check dropped;
       - the processes and threads check dropped;
       - the unasked-restart check dropped;
       - the asked-restart check dropped (caught once the no-restart-logged case was added).

## Testing note

Automated:
- `make kernel64-test`: runs `kernel/kernel64/scripts/ps-leftovers-test.sh`, which ends `ps-leftovers-test: passed`.
- `make boot64-test`: passed on this branch (KVM, 2026-12-26; the one boot of the cause's diagnostic, whose extra fs line is not committed). `boot64-uefi-test`, `intremap64-test`, `aarch64-keys-test`: not booted here. They use the same check and should pass as before. When a known difference is used, they say it, `check-boot: ... - not a leak`. A late watch with the restarted fs's images now passes.

By hand, on any boot64 log (`build/serial64.log`): `tr -d '\r' < build/serial64.log | awk -f kernel/kernel64/scripts/ps-leftovers.awk` prints `pass`, after any `excused:` lines it used.
