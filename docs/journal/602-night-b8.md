# The night's batch 8, built (night-b8)

*Journal entry #602 · MaK-WSL (the night's batch builder), 2026-12-11, the test night. Asked for by the coordinator. On `night-b7` (d556fa71, TheKernel 1922ec5, TheBootloader d7f804a), which holds batches 1 to 7. This is `docs/merge-plans/order.md`'s batch 8 (branch `night-order`, 70a45efe): the terminal, the shell and the editor, by `docs/merge-plans/terminal-shell.md` (branch `terminal-shell-merge-plan`) and its resolutions A to K.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order: `terminal-shell.md`'s 1 to 7, then 9 to 12. Line 8, `j57-6`, came in batch 2, and `k45-prep-1` with `k45-shell-1` (batch 2). Every top was where the plan tried it (no branch had moved). Each line was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step `tools/marker-check.py` and `tools/lanes-check.py`; after each IDL change `make idl` then `make idl-check` (clean each time).

1. **`term-24`** (TheKernel 8d0e395). It carries about 60 branches. Not a fast-forward here, because batches 1-7 came first.
   - TheKernel's `abi/src/lib.rs`: the `Run` tests are ours (`j57-6`'s and `debug-kernel-2-j57`'s); term-24 adds none.
   - The Makefile: `EXPECT_PIPE` is term-24's (sh-1's `1 line, 2 words, 10 bytes`). `EXPECT_JOBS` is ours (K45's `[2]-`, `[3]+`, `killed` and the Ctrl+Z, fg and bg lines).
   - `idl/abi.lock`: both sides' lines (`window Motion 12`, `display Directory 25`). `make idl` wrote the generated files again; `display.md`'s Directory text was stale on term-24.
   - `lineedit/src/tests.rs` and `docs/using-taaj.md` (the `primes &` and `history` rows): both sides.
   - The rows (D): term-24's MaK-WSL/desktop row, which holds ours. Ours had the row twice (its old form from a merge base with markers of its own): one kept.
   - `user/src/bin/shell.rs`: **not in the plan.** The plan was tried on a `main` without K45. Here `k45-shell-1` (batch 2) meets `shell-5` to `-17`, so this was resolved by hand, both sides kept:
     - the builtins' list has `fg`, `bg` and `history`;
     - `help` has `history`'s entry, then K45's jobs entry;
     - `run_pipeline`: K45's `Waited` (a stop returns), then `shell-*`'s `let mut last` for POSIX's last-command status;
     - `kill`: `shell-7`'s `-SIGNAL` arm, then K45's job-spec arm;
     - the wait: `stop-2`'s signal-ending wait with the grace deadline;
     - `Source::Bin` (`shell-13`'s watches) and K45's process events;
     - a closed terminal: HUP's trap and SIGHUP to the jobs (`stop-1`), then K45's `end_stopped_jobs`, then the EXIT trap;
     - `exit`: after SIGTERM (`stop-2`) `end_children`. Otherwise K45's warning, once, about stopped jobs. Then `end_stopped_jobs`;
     - the `begin_line(language, false)` calls; `exit_warned` reset.

     Bug 1 below.
2. **`edit-9`**: `fuzz/Cargo.lock` lists both `ntfs` (batch 5) and `pattern`.
3. **`sh1-keys-1`**, 4. **`term-18-private`**: the `kernel` pointer only.
5. **`desktop-19`** (TheKernel 15d7af4): A, B, C, D as the plan says.
   - A: `REDUCE_MOTION` 24, then `DIRECTORY` 25.
   - B: `gui-test.sh`'s waits after the crash are `next:`.
   - C: the IDL keeps both, then `make idl`.
   - D: desktop-19's row.
6. **`reader-queue-term-1`** (TheKernel 5f256ba): A, C, D, E.
   - A: `TOUCH` 26 after `DIRECTORY`. Its comment "(25 is taken on another branch)" now names term-18's DIRECTORY.
   - C, E: as the plan says.
   - D: one row with both sides' new sentences and names: desktop-19's, then `ime-3` to `reader-queue-1`'s.
7. **`chooser-edit-1`** (TheKernel 3002e9c): F, G, H, D as the plan says.
   - The Makefile keeps both: our `DISK_PROGRAMS` lines, then `video` and `paint` and the test film's rule.
   - F, `edit.rs`: one `[name] | [_, name]` arm, with `edit-3`'s place and FILE:LINE split. `open_given` takes the place.
   - G: `CHOSEN` 21, and chooser-edit-1's catch-alls.
8. **`cat-stall-3`**: the rows only. Track D's two `cat-stall` rows and cat-stall-3's, each placed after the row before it on their side.
9. **`shell-glob-1`** (TheKernel b68b971):
   - I: `taaj::with_mounts(..., mount, false)`, then `command_watches`.
   - TheKernel's `mnt-test.sh`: our keys (the 100-character names, `df`), then shell-glob-1's wildcard keys; both checks.
   - J: the quotes renumbered in the merged file.
     - `program!`: chapter 6, 1727-1735.
     - `startup_handle`'s rights test: chapter 7, 1529-1544.
     - `set_startup`: chapter 6, 1590-1607; chapter 7, 1589-1607.
     - Chapter 10's mount quote is shell-glob-1's `MOUNTS` (1510-1511).
10. **`shell-4b`** (TheKernel 2b8ebf9): K.
    - `pipe-test.sh`: the `missing` part and its checks dropped; the `posix` part, then `background`.
    - `EXPECT_C`: ours, with `waited 0`, `bgstatus 1`, `unknown 127`, `jobs a` after `bgecho` (R8). `C_KEYS` is ours; shell-4b's was the base's.
    - `sh.rs`: `REGULAR` is sh-1's 16, plus `wait` and `jobs` (18), with shell-4b's comment.
    - `sh_system.rs`: both sides' methods.
11. **`shell-bytes-1`**: merged with no conflict.

**The startup handles** (night-b1's rule): audited, no change needed.
- The new readers by position are `display` (handles 10 and 11), `chooser` (0 and 1) and `term` (0 to 5; its kept text looked for in 4 and 5). All use `taaj::startup_handle(n)`, which skips a group handed over.
- No program here counts or lists the handles it holds.
- The shell hands a group to a job as `startup::GROUP`, the last handle, as before.

## Bugs

- **`boot64-test` looked for "-c  bytes", which the log never has (found by TheJat-WSL, booting this batch).** The shell draws the notes beside Tab's names with `screen_only`; shell-9's check expected one in the log. Removed: the check before it, on the log's own line ("Tab listed 3 names, 3 with what they do: -c -l -w"), stays. By TheJat-WSL's boot of this batch, every other check of `boot64-test` passes.
- **`boot64-test`, `boot64-uefi-test` and `aarch64-keys-test` could not have passed on this batch (found by TheJat-WSL, 2026-12-12, before its night test).**
  - Evidence: "/bin/sh: cannot create ;^got inner...: File name too long", and a stray file in the tree's root.
  - Cause: shell-8's two patterns in `EXPECT_LANGUAGE` had a `"` in them. The recipes pass `EXPECT="$(TEST_EXPECT)"`, so the quote ended the string, and the shell took the `>` after it as a redirection. The second pattern's `$` would also have reached grep bare, as an end of line.
  - Fix: `.` in their place, and a comment at the variable.
  - Proof: the variable passed through the real Makefile and a shell matches both lines as the shell's `println!` writes them. The batch's full test is the first boot.
- **`unsafe-check` would have stopped here: `term.rs`'s write of SETTINGS had no safety comment of its own** (TheJat-WSL too). Added.
- **`kill -s HUP $$` printed `kill`'s usage, and the CHLD trap's test started no program (both found by TheJat-WSL, booting `night-b19`, 2026-12-12).**
  - *Evidence:* `boot64-test`: `FAIL: no output matching "^got hup\s*$"`; the log has the usage line for `kill -s HUP $$`, and "unknown command: hello".
  - *Cause:* in `shell.rs`, one pattern served `kill -NAME TARGET` and `kill -s NAME TARGET`, and its guard wanted a dash on the name in both; with `-s` the name has none, so it never matched. And shell-7's test typed `hello &`: `hello` is a boot module, not a program on the test's disk, so nothing started and no SIGCHLD came.
  - *Fix:* a pattern for each form, both through `signal_named`. The test types `wc welcome &`.
  - *Proof:* `boot64-test` booted on the fixed batch (2026-12-12): `got hup` and `got chld` are in its log.
- **Three more checks of `boot64-test` looked in the log for what is only drawn.** Every pattern of the test was run over that boot's log, not only up to the first miss.
  - *Evidence:* `33m'q q'`, `41m|` and "syntax error: '|' where a command should be" are in no PC log.
  - *Cause:* as "-c  bytes" above: shell-10, -12 and -14 draw the line being typed with `screen_only`.
  - *Fix:* they are `EXPECT_SH1_DRAWN`, set for `aarch64-keys-test` alone: its terminal is the serial port, so its log is the screen.
  - *Proof:* `aarch64-keys-test` booted: all three are in its log.
- **`cexec` fails on this batch until main is merged in** (both boots): `/cexec` for `/bin/cexec`, and an exec'd program reading its signal mask from the wrong place. Both are `night-b2`'s fixes (4427604d), on main.

1. **term-24's shell did not compile with K45's.**
   - Evidence: after the textual merge, `cargo check` of `shell` gave three errors:
     - `watch` takes three arguments: K45 made the wait list `[handle, kind]` pairs, and `shell-13`'s `Source::Bin` watch gave two;
     - `object_wait_or_signal` takes plain handles, not pairs;
     - the `Job` that the terminal's "open with" makes has no `stopped` or `told_stopped`.
   - Cause: the two branches changed the shell's wait loop and its `Job` independently. The plan's trial ran on a `main` without K45.
   - Fix:
     - the watch is `abi::wait::READY`;
     - the wait is `taaj::object_wait_for_or_signal`: the same signal-ending wait, for pairs;
     - the Job has both fields, nothing stopped;
     - `kill -SIGNAL JOB` reads K45's job specs (`%%`, `%-`, `%NAME`) through `job_named`, as `kill JOB` does. shell-7's own parse took only `N` and `%N`.
   - Proof: `user` checks clean for x86-64, AArch64 and RISC-V; `lineedit`'s host tests pass. Not booted: `shell64-test`, `pipe64-test`, `boot64-test`'s jobs part and `aarch64-keys-test` are the night's.
- **A boot that stopped in its self-tests left nothing to find the cause by (open).**
  - Evidence: `packages64-test`'s x86_64 boot, night-b5's test of 2026-12-12 20:17: the last line is "a thread that never yields was preempted", the next is sleep(5)'s; nothing more in 150 s, while the PC was short of memory and its other machines stood still for up to 1.8 s and went on. The sleep and the one-shot timer, read through, showed no fault.
  - Done: `qemu-boot.sh`'s report on a stall (registers, interrupt controllers, the kernel's dump) was made only when a typed line did not run. It is now one function, `cpus_now`, called for a boot that stops too. No test that passed on 2026-12-12 ends that way, so none is sent the keys or the NMI.
  - Proof: the register part, against a stand-in machine that says one line and stops. The cause waits for the next such stop.

## Risks

- **The shell's K45 and shell-5 to -17 merge (line 1)** was not in a plan, so it is a judgement. The choices:
  - a hang-up sends SIGHUP to the jobs and then ends the stopped ones;
  - `exit` after SIGTERM does not warn about stopped jobs.

  Track B should read it. The boot tests that exercise it are `shell64-test`, `pipe64-test`, `boot64-test` (EXPECT_JOBS), `aarch64-keys-test` and `gui64-test`.
- **The `set_startup` quotes** in chapters 6 and 7 point at the function, but their text is from before `sched-20`'s group lines. They are left for the book's renumbering after the night (the plan's J).
- **`term-24` is about 60 branches in one merge** (order.md).
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings.
- **`libc`:** checked for x86-64, AArch64 and RISC-V. `rustc --test libc/src/sh.rs`: 61 pass (K's `REGULAR`).
- **Host tests:** `console` 50, `fileserver` 157, `gfx` 19, `gui` 255 (with `toolkit_api`), `image` 24, `input` 120, `lineedit` 126, `pattern` 14, `protocols` 43, `script` 19, `servicefile` 13, `speech` 19, `ttf` 24.
- **Scripts:** `bash -n` on `gui-test.sh`, `mnt-test.sh`, `pipe-test.sh` and `tools/fuzz.sh`.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (`terminal-shell.md`'s table):
  - `gui64-test` and `aarch64-gui-test` (the terminal, and desktop-19's crash step with B's `next:` waits);
  - `aarch64-keys-test`, `edit64-test` (with F's `edit +LINE FILE` and `FILE:LINE`), `shell64-test`, `speech64-test`;
  - `chooser64-test` (step 6: `edit` with no FILE), `languages64-test`;
  - `pipe64-test` (`background`), `mnt64-test` and `aarch64-mnt-test` (the wildcards, and our `df`);
  - `boot64-test` (`EXPECT_JOBS`, `EXPECT_C`'s four lines), `aarch64-test`.

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b7`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict; this batch's test disks are BOOT_TEST_DISK_BLOCKS, which main keeps.

## A safety comment missing (2026-12-13)

- Evidence: `make unsafe-check` on `night-b19` (TheJat-WSL's post 61) refuses `term.rs`'s write of `SETTINGS`: "unsafe block missing a safety comment". The line is term-13's, in this batch first.
- Cause: one comment named both statics, but the check wants one above every block.
- Fix: the second block has its own. `quota.rs` and `descriptors.rs`, refused with it, have theirs from `main` and `night-b7`.
- Proof: the same clippy lints on `user` for x86-64: clean.

## The shell did not link for RISC-V (2026-12-13)

- Evidence: this batch's ready-check on `main` with `night-b7` (3 minutes in, no test run): `rust-lld: undefined symbol: taaj_shell_signal_entry`, building `shell` for `riscv64gc-unknown-none-elf`.
- Cause: shell-7's signal entry is assembly, written for x86-64 and AArch64; the RISC-V programs (K169) are built from the same list as AArch64's. `cargo check` and clippy do not link, so they say nothing.
- Fix: the same entry for RISC-V: the signal's bit set in `CAUGHT` (`amoor.d`), then `signal_return` with the context - the registers are the kernel's convention (`traps.rs`: a0 the signal, a1 the context, the call's number in a7).
- Proof: `make user-riscv64` links every program; the instructions read back from `shell`. No boot traps a signal in the shell on RISC-V: the entry is built there, not run.

## What the first full test found (2026-12-13, try 2: 16 parts failed)

Faults in the system: 1, 2, 3, 9 and 10. The others are the tests' own. Each failed at its own check, with the PC's memory free.

1. **settingsd kept the channel of a watcher that had ended (a leak).**
   - Evidence: `boot64-test` and `boot64-uefi-test`, the same in both: "running programs left processes, threads or channels behind": 104 channels at the first `ps`, 105 at the last; `settingsd` 5 handles, then 6, and no other program differs.
   - Cause: a watcher's channel was let go of only when a change of what it watched could not be sent to it. The display watches `desktop.reduce-motion` (desktop-18), which the test never changes; the test ends the display, the new one watches too, and the old one's channel stayed. Any program that watches and ends did the same.
   - Fix: settingsd's wait takes the watchers' channels too, and closes one whose other end has gone. At most `WAIT_HANDLES_MAX` in one wait; the rest go at a change, as before. A handle that cannot be waited on is refused at `Watch`, as it would end the wait for every client.
2. **init did not start a program for the shell while it waited for the shell's end.**
   - Evidence: `power64-test`, pc-off: `[registry] shell gave write`, then nothing for 3 s, `[init] shell needed SIGKILL`; no `termsaved` on the disk.
   - Cause: the shell's TERM trap runs `write`, and programs are started by init, which at a shutdown only waited for the shell: each waited for the other. stop-1 and stop-2 were not booted before this batch.
   - Fix: `end_gently`, at a shutdown, serves the shell's requests while the grace lasts. The process is looked at first: once it has ended, nothing more is started. `stop_service` (one service stopped) is as it was. From `night-b13` on `shut_down` has a third caller, which needs the new argument when main is merged into it.
3. **A closed terminal's HUP trap had its own program hung up on.**
   - Evidence: `gui64-test`: the HUP trap's `notify` ended before its notification was shown.
   - Cause: with the terminal gone, `attend` sends SIGHUP to every job each time it finds it gone, so also while the trap's own command ran.
   - Fix: `hung_up`: once the hang-up has been dealt with, what the trap starts is left alone.
4. **gfx's `blend` was not tested on a format whose channels are not bytes.**
   - Evidence: `coverage`: `gfx` below its floor of 100% (desktop-17's `else`, two lines).
   - Fix: a blend on 5-6-5, against the value worked out by hand. Proof: 626 lines, none uncovered.
5. **`chooser64-test` counted 6 file choosers; its steps open 8** (chooser-edit-1's `edit` with no FILE came after the count was written). The count is 8.
6. **`gui64-test` typed the wallpaper's command into the counter.** After the display's crash the terminal is window 7, and one Alt+Tab reaches window 6. Two now.
7. **`usb64-test` took poweroff for a crash.** It refused any `[init] usb ended`, and since stop-1 init says `ended on SIGTERM` of every service it stops. It looks for `ended with code`, as a crash says. The other scripts with such a check do not switch off.
8. **`debug64-test`, every step passed, failed on an NMI the boot script sent.**
   - Evidence: `forever` exits with code 0 and the shell runs on, then `CPU EXCEPTION 2: non-maskable interrupt`, the CPU idle; `qemu-boot: the last line typed did not run`.
   - Cause: the last line, `x 0 1`, is typed to `debug`, not to the shell, so the shell never says it ran it. The script took that for a stall - harmless while it only read the registers; `cpus_now` also sends an NMI, which this kernel reports as a crash. The bug section above says none that passed ends that way: this one does, by the other way into the same function.
   - Fix: no stall if the shell has run a line since the last Enter. Of the logs since 2026-12-12 18:00, this test's alone ends so.
9. **The terminal drew a row with any character beyond ASCII without its styles.**
   - Evidence: `languages64-test` and `aarch64-languages-test`: "term did not load DejaVuSansMono-Bold.ttf", nothing in 90 s; in the last picture the three `é` (bold, bold italic, italic) are the same plain letter, pixel for pixel.
   - Cause: such a row is drawn by `draw_row`, which laid the styles aside since K269 ("the bitmap font's alone"). term-14 marked the faces wanted in `cell`, where only ASCII rows go: in the bitmap face its fonts could never be asked for. Underlines were lost there too.
   - Fix: `Glyphs::draw_line_styled`, a style per item; `draw_row` gives each item's, the ASCII ones' too, and draws the underlines. Host test: a line of two `é`, the second bold.
10. **The editor's second question came only at the next key, which was lost.**
   - Evidence: `edit64-test`: Ctrl+R, "line", then "LINE" typed: `the dialog answered: INE`; the question "replace this one" never came.
   - Cause: `answered` gave the editor the answer but did not look whether it now asks something else; only the next key's `feed` did, and took that key. edit-1 as written: not the merge's, and not booted before.
   - Fix: `answered` asks at once, after a text and after Replace.
11. **`video64-test` measured the film's sound as 0 Hz.**
   - Evidence: the recording is 440 Hz, 12000 high, 3000 ms; `wav-tones.py` says 0 Hz.
   - Cause: it counted a change of sign only as a loud step between neighbouring samples, as a square wave makes; a sine's step at zero is 752 at most, under the 1638 asked for.
   - Fix: counted between loud samples. That recording: 440 Hz. `audio64-test`'s five tones stay within their limits (the mixed one 441 Hz, 465 to 469 before).
12. **`aarch64-gui-test` took the light theme's picture too early.** 50516 pale pixels of 100000 asked for; the picture shows the terminal drawn pale down to a quarter of its rows. The terminal says the theme is on before it draws. The picture is now taken eight times, 0.2 s apart, the last kept. `gui64-test`'s own picture had 195668.
13. **`idl-check`: `docs/protocols/chooser.md` was written before `text16` had its sentence** (ntfs and the chooser came from different lines). `make idl` again; the Rust and the C were as they should be.
14. **`edit64-test` and `aarch64-edit-test` typed `+` and `:` as the names of keys.** QEMU refused them (`Parameter 'data' does not accept value '+'`), so edit-3's `edit +2:3 utf8` and `edit utf8:9` were never typed; bug 10 failed the test first. Its keys come from `key-names.py` now.
15. **Replacing one match at a time never ended if what was put in matches again.**
   - Evidence: `edit64-test`, booted with bug 10's fix: "line" replaced with "LINE", then `asked in a dialog: replace this one` at the same place, again after each answer.
   - Cause: `find` goes round the text, and a search in small letters takes any case: it found the "LINE" it had put in. edit-1's tests replaced with words that do not match.
   - Fix: `next_to_replace` goes round once, to where it began (counted from the text's end after the turn, as what is replaced before that place moves it). Host test: three matches from the middle, longer and shorter; one replaced by itself.
16. **`gui-test.sh` looked for `has the keys (Right)` with the brackets bare**, a group to `grep -E`, so a line that was there did not match. Escaped. Found in the retry of try 2, which got past fault 3 by its timing.
17. **`gui-test.sh` counted window 6 as open at the picture**: the counter for the crash is started right after it, and stays. The check reads the log up to that start now. With 16 and 17, every check of the first two boots passes over the saved files of one run (the script's checks alone, none stopping at the first failure).
18. **`aarch64-gui-test` looked in the log for what the shell writes to its window** (`raw: 1b 5b 30 6e` and three more, term-6, -8 and -12). On AArch64 the log is itself a screen, and `tell` writes to one place. The PC's boot checks the four; the AArch64 one no longer looks.
19. **`gui-test.sh`'s third boot typed `cat osc8` in the wrong directory**: the pane with the keys is one the terminal puts back in `/bin` (term-18, as it should), and the files are in `/`: "osc8: no such file or directory". Typed by their whole names now.
20. **`gui-test.sh` took `cat`'s own output for the terminal logging a link's address** (term-24): the PC's log has what a program writes, as it is. Only the terminal's and the display's own lines are looked at now.

**Not fixed here: `aarch64-thread-test` hung once (K65).** `threadcheck`'s `lent_priority`: its four threads at nice 5 hold the four CPUs (the registers in `thread.log.stall`, at the busy threads' loop in the program's code), the client waits for an answer that never comes. Read in the kernel: a server gives its loan back (`served`) before it is in the queue of those who wait; if it loses its CPU in between, the next call finds nobody to lend to, and at nice 19 it never runs again. The scheduler is not this batch's; the fix goes on a branch of its own, with a test.

**Proof.** Booted with the fixes, each part alone under the test lock, on this batch with main merged in (2026-12-13, 04:17Z to 05:31Z): `idl-check`, `debug64-test`, `power64-test`, `usb64-test`, `edit64-test`, `languages64-test`, `video64-test`, `audio64-test`, `chooser64-test`, `boot64-test`, `boot64-uefi-test`, `coverage`, `gui64-test`, `aarch64-languages-test`, `aarch64-gui-test` and `aarch64-edit-test` pass. In `boot64-test` the first and the last `ps` count the same channels. The whole `make test64` is the batch's third try.

**For the next batch of this kind:** one fault hid the next in three of these tests. Their checks run over the saved files of a boot with none stopping at the first failure (`fail` only saying so, the boots left out) named four more at once, with no boot.

**Not fixed here: OSC 52 never sets the clipboard (term-17).** With `terminal.clipboard-write=allow` the terminal says "program set the clipboard: 5 bytes" and shows its notice, and the display refuses the copy in the next line: "offered a copy nobody asked for". Since K120 the display takes a copy only from a window it has asked (`copied`, `copy_asked`), and the terminal hears nothing back. It fails closed: nothing reaches the clipboard that should not. `gui-test.sh` looks at the terminal's line alone, so it passes. To be decided: how the display knows that the user allowed it (it can read the setting itself), an answer to the terminal, and a test that pastes the five bytes.
