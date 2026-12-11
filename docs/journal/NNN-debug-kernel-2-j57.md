# The debugger and exec, joined (debug-kernel-2-j57)

*Journal entry #NNN · MaK-WSL/boot (Track D of the MaK-WSL/sched session), 2026-12-11. `j57-6` merged into `debug-kernel-2`, in both TheTaaJ and TheKernel. Test-night preparation: section N of `docs/merge-plans/terminal-shell.md` (branch `terminal-shell-merge-plan`). Built and host-tested, not booted.*

## Why

Track B's trial merge found that `debug-kernel-2` and the J57 stack do not merge mechanically in `debug.rs`.

- `debug-kernel-2` rewrote `checkpoint` around `stop_here` and the steps, and made `pending` a list.
- `j57-4` had written its rule into the old `checkpoint`.

This branch does the join once, by the track that wrote the debugger, so that the night's merge is mechanical. It uses `j57-6`, not `j57-5`: `j57-6` has the fix that `Run::decode` takes `EXEC` off.

## Merge order

In the night's order, in place of both `debug-kernel-2` and `j57-6` (it contains both). Lines 1 to 12 of terminal-shell.md go before it as planned.

## What was done (the conflicts and their resolutions)

- **`abi/src/lib.rs` (`abi::init`):** `EXEC` (0x04, J57) and `STOPPED` (0x08, Track D) are both kept, as separate flags.
  - `what()` and `decode` take both off.
  - `is_exec()` and `stopped()` stay two functions.
  - New host test `exec_and_stopped_are_two_flags_each_read_alone`: all four combinations decode, `what()` is the kind, and each reads only its own bit.
  - STOPPED stays at 0x08, on the coordinator's word. Track A moves its `GROUP` (sched-20) into `Run.flags`.
- **`kernel64/src/ipc.rs` (`spawn_from`):** the exec's early return (`process::prepare`) comes first, then `if stopped { debug::stop_at_entry(...) }`. An exec is never started stopped.
- **`kernel64/src/debug.rs`:** `debug-kernel-2`'s file, with j57-4's rule written into it:
  - `checkpoint` and `stop_here` stop a thread only while `exec::stays_stopped(state.stop, process.must_stop())`. The wait holds it only while the same is true, and while it was not released alone by STEP. So a kill, or an exec stopping its threads, lets every stopped thread go, and the return path then ends it. This replaces `debug-kernel-2`'s `held() && !kill_requested()`, of which it is a superset: `must_stop` is a kill or an exec stopping.
  - `debug::call` refuses every operation with `Interrupted` while the target is not `debuggable()`. That includes STEP, HW_SET and HW_SLOTS: a step would park a thread the exec waits for, just as a STOP would. The check is made under the debug lock before `attached` is set, as j57-4 had it.
- **The exec's detach:** j57-4's `detach_all` gives way to Track D's `debug::detach`, which J57's `detach_for_exec` now calls.
  - `detach` now returns whether a debugger was attached.
  - It clears more than `detach_all` did: steps (and the STEPPING count), hardware slots (and ARMED, with the generation moved so every CPU's debug registers are reloaded), and the whole `pending` list.
  - It logs its usual `[debug] ... detached` line, and `detach_for_exec` adds "replaced by exec".
- **Not a textual conflict, found by the build:** J57's exec starts the new self with `syscall::enter_user(entry, stack, count, argument)`. `debug-kernel-2` gave `enter_user` a fifth argument, `step`. It is `false` here: the new self has no debugger.
- **`user/src/bin/init.rs` (`serve_request`):**
  - An exec's ticket goes to `taaj::prepare_exec`. Anything else goes to `taaj::spawn_from(launcher, image, ..., run.stopped())`, so STOPPED is kept for a spawn and ignored for an exec.
  - The log line says "prepared an exec of" or "started", with ", stopped at its entry" for a stopped spawn.
  - `debug-kernel-1`'s handling is kept: a reply init could not send (the asker gone) closes the process handle.

## Bugs

- **Found at the merge: the exec's `enter_user` call had four arguments** where `debug-kernel-2` takes five. This was a compile error, not a conflict marker, so the trial (which stopped at the conflicts) could not have seen it. Fixed as above.

- **Inherited from `debug-kernel-2`, fixed there and merged up (2026-12-11):** stepcheck failed `boot64-test` at every CPU count (TheJat-WSL's posts 27, 28 and 33). Two bugs caused it: the trap flag in a stepped system call's stop, and the check of x86's watchpoint slot. `check-boot.sh` also asked AArch64 for the PC's `mov ss` line. Evidence, cause, fix and proof are in `NNN-debug-kernel-2.md`'s Bugs. Merged here with no conflict but the `kernel` pointer. The kernel checks clean for x86-64.

## Risks

- **Detaching for an exec now also clears hardware slots and steps.** Before the merge, `detach_all` left them, which would have been a bug: a slot armed on the old program's addresses would have stayed in the CPU's registers for the new program. Nothing tests exec under a debugger with slots set; the night's `debug64-test` has no exec.
- **A STEP refused with `Interrupted` during an exec** is new to the debugger's callers. `debugserver` (TheJat-WSL's) should treat it as "the process went away", as it does for a kill.

## Testing note

- **Host tests:**
  - the kernel library's 356 pass, including `exec.rs`'s, which cover `stays_stopped` and `debuggable`;
  - `abi`'s 67 pass (66 before, plus the new one).
- **Builds:** `make kernel64 kernel-aarch64`, which also builds `user` (init, stepee, stepcheck, cexec) and libc, with no warnings beyond `play.rs`'s known one; `make unsafe-check`.
- **For the night:**
  - `debug64-test` and `aarch64-debug-test` (debug-kernel-1 and 2: stepcheck, the slots);
  - J57's exec tests (`cexec`, the shell's `exec`);
  - `boot64-test`, for init's request path.
