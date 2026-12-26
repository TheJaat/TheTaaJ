# k271-crash-1 (M8, K271): the other panes' shells, and what runs in them, through a crash of the terminal

*Journal entry · MaK-WSL, 2026-12-24. On m8-1 (6b3970017), branch term-m8-2, after k270-budget-1. TheTaaJ: user/src/bin/term.rs, user/services/term.service, gui/src/terminal.rs (the testable part, and its tests), Makefile (TERMINAL_KEYS, EXPECT_TERMINAL), docs/terminal.md, documentation/11, K271's row. TheKernel: kernel64/scripts/check-boot.sh (one check). K271's row left "the other panes' shells and programs through a crash (a new shell each; init would have to keep their channels)".*

## Why

When the terminal (`term`) crashed, init started a new one (K115), and:
- the first pane came back whole. Its grid is init's kept memory, and its shell writes to the terminal's own channel, whose two ends init holds (K44). The shell never noticed.
- the other panes (tabs and splits, K271) came back as text only. Their text was copied into init's memory (term-4, term-28), but their shells had been given to the crashed terminal alone (`abi::display::PANE`: the screen's receiving end and the keys' sending end). Those closed with it. Each shell saw its screen gone and ended, and so did a build or an editor running in it. The new terminal asked the first shell for a new shell for each pane and wrote "[the terminal was restarted: a new shell]" under the old text.

The row says what is needed: init has to keep their channels. init already does this for other services: a service's *hold* (K146) is a channel to init on which the service leaves copies of its clients' channel ends under names, and takes them back when started again. The file service keeps open files that way, the display its windows (K204). The terminal now does the same for its panes' shells.

## What changed

- **term.service** grants `crashes` and `hold` (a crash record, unused here, is what `Hold::find` finds the hold after: K148's order).
- **Kept with init:** when a pane's shell's channels come (`abi::display::PANE`), the terminal leaves copies of both ends in its hold as "pane.N" (`Shells::keep`). N is a number the terminal gives, past every one already held (`gui::terminal::next_shell`). It goes in the pane (`Pane::held`) and in the kept header beside the pane's text (`Kept::save`, the header's last 12 bytes, `gui::terminal::write_shells`). KEPT_MAGIC is "TPN3": a header without the numbers is not read.
- **Taken back after a crash:** a restarted terminal lists its hold's "pane." names (`Shells::find`). For each kept pane, in order, `gui::terminal::shells_back` gives the number to take back, or none:
  - the header named none;
  - the name is not held (the pane was closed after the text was last written down);
  - the number was already given to an earlier pane (a header after a crash may say anything).

  A pane whose shell is taken back is put back without asking anyone (`Want::Restore(Some(..))`, `kept_shells_back`), with its text and in the default mode of the line discipline, as the first pane's after a restart. Any other pane gets a new shell asked of the first, as before. Panes are numbered as they come, so a taken-back pane waits in the queue until every pane before it has come: at the loop's top, and before each new shell's channels are taken in the same batch (see Bugs 2). A held shell that no kept pane names (a pane opened after the text was last written down) gets a tab of its own once the kept panes are back, or is let go past PANES_MAX.
- **Let go of on purpose:** Ctrl+Shift+W, or a pane whose shell ended, now goes through `let_go`. It forgets the name in the hold, so init closes its copies, and closes the terminal's two handles. Otherwise init's copy of the keys would keep the shell from ever seeing its hang-up (stop-1's `trap ... HUP` in gui-test). See Bugs 1 for the ended shell's handles.
- **When the hold is asked:** only when a terminal ran before this one (init's memory is not blank), or when there is no kept memory to tell. At the first start nothing can be held, and init, still starting the other services, would answer late (Bugs 3).
- **The log:**
  - `[term] 1 more panes were kept through the crash: 1 with their shells, a new shell asked for 0`
  - `[term] window N: pane 1 put back, its text kept (N bytes), its shell kept` (or `, a new shell`)
  - `[term] window N: pane 2 opened for a shell left with init, in tab 3`
- **The pure parts are in `gui::terminal`**, host-tested: `shell_name`, `shell_id` (any text from the hold gives an answer), `next_shell`, `shells_back`, `write_shells`, `read_shell`.

What happens to a shell, and to the pane, in each case:

| Case | Before | Now |
|---|---|---|
| `term` crashes | the pane's shell and its programs end; a new shell | the shell and its programs go on; what they wrote meanwhile is read |
| init restarts `term` on a new screen mode | the same: a new shell each | the shell goes on |
| `exit` in a pane | the pane closes (its two handles left open) | the pane closes, its handles closed, the hold's copy forgotten |
| Ctrl+Shift+W | the pane closes, the shell hangs up | the same, once init has let go of its copy too |
| init gives up on `term` (too many crashes) | (nothing to let go) | init lets the hold go (`let_go_of_hold`): the shells hang up |
| `service stop term` | the shells end | the shells wait, held, until `term` starts again |

## Bugs

1. **A pane whose shell ended was taken away with its two handles still open.**
   - Evidence: found in review. `close_pane` removes the `Pane` (which has no `Drop`), and the `PeerClosed` arm called it without closing `text` and `shell_keys`; only Ctrl+Shift+W closed them. Each `exit` in a pane left its screen channel's receiving end and its keys' sending end in the terminal.
   - Cause: the Ctrl+Shift+W path closed its handles itself, and the shell-ended path was written later without that.
   - Fix: both paths go through `let_go`.
   - Proof: by reading only. gui64-test's `exit` in pane 3 runs this path, but no check there counts the terminal's handles. Not run here.
2. **A pane whose shell was taken back could be overtaken by a new shell's channels in the same batch.**
   - Evidence: found in review of the first version, in which only the loop's top put back the panes whose shells were taken back. The terminal takes up to BATCH messages before going round. With kept panes 1 (a new shell asked) and 2 (its shell taken back), and then a Ctrl+Shift+T, the first PANE message is pane 1's. A second one in the same batch would have popped pane 2's queue entry as its own want, leaving pane 2's handles unused and the panes misnumbered against their text.
   - Fix: `kept_shells_back` puts such panes back before every PANE message's want is taken, and at the loop's top. The PANES_MAX check comes after it, so the count includes them (in the first version it came before, and a new pane could make five).
   - Proof: by reading only. term.rs is not host-testable, and the order is only exercised by a crash with two kept panes, one of them unheld.
3. **The first start of the terminal would have waited for init.**
   - Evidence: found in review. `Hold::list` waits up to ANSWER_WAIT (1000 ticks, 10 s) for init's answer, and init answers holds only in its main loop, after starting every service. The display asks its hold at its start too, but the terminal starts the shell's screen.
   - Fix: asked only when a terminal ran before (`restarted`), or when there is no kept memory to say so.
   - Proof: by reading only. The boot tests that start the terminal (boot64-test and the rest) would show a late window.

## Tests

- `cd gui && cargo test --release`: 302 pass in the library (298 before), and the doc and other targets' tests as before. New in `terminal::shells`:
  - `a_shell_is_named_by_a_number_and_read_back`: 1, 7 and 4,000,000,000 round-trip. "pane.0", "pane.", "pane.x", "pane.-1", "pane.+3", an overflow, "window.3", a trailing blank and "" are none.
  - `a_new_shell_never_takes_a_held_name`: also at u32::MAX.
  - `each_kept_pane_takes_its_own_shell_back_once`: kept and orphaned; a closed pane's shell forgotten; a number named twice; nothing kept.
  - `the_kept_numbers_are_written_and_read_whole`: the bytes exactly; fewer numbers than room, and more; a number cut short.
- Mutants, by hand (a script replacing one expression in gui/src/terminal.rs, running `cargo test --release`, putting the file back): 9 tried, 9 caught. They were: the digits check dropped, 0 accepted, `next_shell` giving the highest held, a number given twice, a forgotten one given, a missing number written as 1, 0 read as a number, the orphans unsorted, and u32::MAX's fallback.
- `cd servicefile && cargo test --release --test user_files` (make user-files-check's test, every service file read): 5 pass.
- In user/:
  - `cargo check --release --bin init` (the service files are built into init) builds;
  - `RUSTC_BOOTSTRAP=1 cargo clippy --release --bin term` gives the same warnings as m8-1's term (counted and diffed, identical);
  - `cargo check --release --target aarch64-unknown-none --bin term` and `--bin init` build.
- `RUSTC_BOOTSTRAP=1 cargo clippy --release --all-targets` in gui: no warning in terminal.rs. The first version had one: `chunks_exact_mut` with a constant size, now `as_chunks_mut`.
- check-boot.sh: `bash -n` passes. The new check, run alone on three made-up logs:
  - the same process before and after: quiet;
  - processes 41 and 57: fails with "process 41 before, 57 after";
  - neither line (aarch64-keys-test): quiet.
- **Not booted.** A full test was running on this machine.

## What is still missing

- Links' addresses through a crash (the row's other "left").
- A pane's own line discipline state (a half-typed line, raw mode) is not kept: the shell's program asks for raw keys again, as the first pane's always did.
- A shell that crashes (not the terminal) closes its pane, as `exit` does. The terminal cannot tell a crash from an exit (the shell's process is the first shell's child, not the terminal's). The first pane's shell is init's, and init restarts it.
- The order fix (Bugs 2) and the handles' closing (Bugs 1) are proven only by reading until a boot runs them.

## The goals

The microkernel's goals: no change in the kernel. A service's clients surviving its crash through init's hold is K146's own design, now used by the terminal. The terminal gets no new right: it keeps copies of handles it already held, under its own names, in a hold only it and init see. Usable by default: a build in a split pane survives a bug in the terminal.

## Testing note

Not booted. Boot tests to run:
- `make boot64-test`, `boot64-uefi-test`, `intremap64-test`: TERMINAL_KEYS types `echo same shell` in tab two after the crash. EXPECT_TERMINAL wants the new log lines, and check-boot.sh fails unless that line's shell process is the one that ran `echo kept in a tab` before it (TheKernel's check-boot.sh).
- `make gui64-test`: tabs and panes; `exit` in pane 3, and Ctrl+Shift+W with a HUP trap, now let go through the hold.
- `make mode-test`: init restarts the terminal on a new mode, and the hold is asked.
- `make aarch64-keys-test`: no TERMINAL_KEYS; the new check stays quiet.

By hand, in `make run64` (or `make gui64`):

| Do | You should see |
|---|---|
| Ctrl+Shift+T, then `x=still-here` and `sh -c 'i=0; while [ $i -lt 100000 ]; do echo $i; i=$((i+1)); done'` | tab 2 counting |
| Ctrl+Page Up, then `display crash terminal` | the window goes for a moment and comes back; the log says `1 more panes were kept through the crash: 1 with their shells, a new shell asked for 0` and `pane 1 put back, ... its shell kept` |
| Ctrl+Page Down | tab 2 still counting (or finished, past where it was), with no "[the terminal was restarted: a new shell]" line |
| `echo $x` in tab 2 | `still-here`: the same shell |
| Ctrl+Shift+W in tab 2 | the pane closes, and its shell ends (`ps` no longer shows a second shell) |
