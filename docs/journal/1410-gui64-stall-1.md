# gui64-stall-1: gui-test's warnings - a wait after the wrong key, a last line that never ends, and a 2-second race

*Journal entry · MaK-WSL, 2026-12-25. On main (831046758; its kernel e5ffca9). TheKernel `gui64-stall-1` (951ae2c3): `kernel64/scripts/gui-test.sh` (the panel step, the attention step, view's end, the typer's waits checked), `kernel64/scripts/typed_line.py` (Ctrl+Esc), `kernel64/scripts/qemu-boot.sh` (a `next:` wait that ran out says whether its text came before the key; silence judged by whether QEMU was run; the stall path's NMI only for a machine that does not answer the keys) and `kernel64/scripts/qmp-type.py` (the same `next:` line).*

## Why

`gui64-test` passed, but nearly every boot of it printed

```
qemu-boot: never saw "[counter] window" after the last key
qemu-boot: the last line typed did not run (each CPU's registers: build/gui64.log.cpus)
qemu-boot: more on the stall in build/gui64.log.stall, and any [dump] lines in build/gui64.log
```

and left a 6,746-byte `build/gui64.log.stall` and a Ctrl+Alt+SysRq state dump at the end of `build/gui64.log`. `aarch64-gui-test` printed the same pair as `qmp-type: never saw '[counter] window' after the last key` and `qmp-type: the last line typed did not run`. A flaky or odd result is never ignored: this entry finds why.

## Evidence

- The scratchpad's logs of other branches' runs (`/tmp/claude-1000/s/435332006540/scratchpad/`, 2026-12-24 and 25): 27 logs of this test's main boot (x86 and AArch64), all 27 with the `[counter] window` warning, 22 also with "the last line typed did not run". The five without it (`capi-gui64-{1,2,3}.log`, `k125-gui64{d,e}.log`) are branches with steps of their own; not looked into further. Branches: k229-compose-1 (`compose-b-gui.log`), window-frames-1 (`frame-boot-*`), k270 (`k270c-*`), j99 (`j99-*`), k275-capi-1 (`capi-*`), k232, k279, k125, kms, virgl, dpi, ime. Every tree's `build/gui64.log.stall` is 6,746 bytes (TheTaaJ-sched's of 2026-12-18 too).
- The stall report (`build/gui64.log.stall`, this tree, 17:29): CPU 0 halted in the idle loop (`HLT=1`, interrupts on), nothing pending at the I/O APIC or the local APIC, the timer counting. The dump at the end of `build/gui64.log`: every thread blocked, sleeping or ready, `view` (process 96) "blocked (waiting)". Nothing is stuck.
- Where in the keys: in `capi-gui64-1.log` the next warning after `[counter] window` is "settings - chosen terminal", the menu-search step just after the panel's click (`gui-test.sh`: `go 40 90 ... $(click) see:the,panel,asked,for,counter next:[counter],window`). The other `next:[counter],window` (`counter attention 2 &`) waits after its Enter.
- A boot of main with one change: `qemu-boot.sh`, when a `next:` wait runs out, says whether the text is in the log *before* the mark (log `gstall-diag.log`, boot log `gstall-diag-gui64.log` in the scratchpad):

  ```
  qemu-boot: never saw "[counter] window" after the last key
  qemu-boot: "[counter] window" was in the log before the last key (at byte 36479): the step waits after the wrong key
  ```

  Byte offsets in that boot's log: `left button at (40, 90)` at 35834, `the panel asked for counter` at 36004, `[counter] window 4 open` at **36343**; the mark, taken as the release was sent, at **36479**. The window opened before the release.
- The code: `gui/src/desktop.rs`'s `Desktop::pointer` closes an open menu on any *press* and launches the entry under it then (`response.launch = chosen.filter(|_| pressed & LEFT != 0)`). The typer sends `!mouse_button,1`, sleeps 0.2 s, takes the mark, sends `!mouse_button,0`. The start - menu, terminal, shell, init, counter's window - took less than those 0.2 s in every run in the scratchpad, x86 under KVM and AArch64 under TCG alike.
- The last line: `gui64.log.lines` (typed_line.py's lines) ends with an empty line - the x86 boot's last Enter is `view /www/look/tile.png`'s, typed after `alt-tab`, so its text is not known and the wait is for one more `[shell] ran` than at the Enter. view runs in the terminal's foreground and is never ended (`w`, `W` and two pictures each, then the keys end), so no `ran` comes, and `qemu-boot.sh` reports a stall. On AArch64 (no view step) the last Enter is the menu search's (`ctrl-esc`, `calc`, `ret`), which typed_line.py took for the shell line `calc`: `[shell] ran "calc"` never comes - the shell runs `calc &`.
- History (TheKernel): `next:` came with focus-check-1 (561d52a1, 2026-12-10); the stall report with cat-stall-1 (1d5261c3, 2026-12-10); the menu search's `calc` as the boot's last step with desktop-12 (ff634d53, 2026-12-10) and view's wallpaper after it with desktop-13 (f0f57727, 2026-12-10). All on main. No journal mentions either warning.

## Bugs

1. **The panel step waited for counter's window after the release, but the menu starts its program at the press.**
   - Evidence: above (byte 36343 before mark 36479).
   - Cause: `$(click)` is press-then-release; `next:` looks only after the last key or monitor command, which is the release. The menu acts on the press (deliberately: any press closes it), so the window can open in the 0.2 s between the two. Under KVM it nearly always did; the wait ran out after 10 s and the step went on - harmless to the result (the checks after the boot look for the lines anywhere), so the test passed with a warning and 10 s lost.
   - Fix (gui-test.sh): `$(press) see:the,panel,asked,for,counter next:[counter],window $(release)` - the wait's mark is the press, and the release comes after the window is open (the order nearly every run had already).
2. **The boot's last line never ended, so every x86 boot ended with a false stall report.**
   - Cause: desktop-13 put `view ...` last and left it running; qemu-boot.sh's end-of-keys wait (`has_run`, then "did not run" and `cpus_now`) took the machine for stuck: the stall report, Ctrl+Alt+SysRq, 10 s more.
   - Fix (gui-test.sh): `q next:[shell],ran,"view` - view's `q` ends it, the shell runs the line, and the last wait is met.
3. **typed_line.py took the keys after Ctrl+Esc for a shell line** (AArch64's false "the last line typed did not run").
   - Cause: a `ctrl-` key reset the line as Ctrl+C does; Ctrl+Esc opens the desktop's menu instead, whose Enter starts the found program through the shell as `NAME &`.
   - Fix: after `ctrl-esc` the line is not plain - its Enter is waited for by the count of lines run, as for any line whose text is not known. Checked by hand: `lines(['ctrl-esc','c','a','l','c','see:calc','ret'])` is `[None]`; `c a l c ret` alone still `[shell] ran "calc"`; `ctrl-c` still resets.
4. **The attention step gave the typer 2 s, and a loaded host's typer took longer** (the one failing run of these, desktop-k232-2's).
   - Evidence: desktop-k232-2's run `dpi-gui64-test-1.log` (scratchpad) failed `FAIL: the display did not mark counter's button (K126)`, after `never saw "asks for attention"` and `never saw "attention answered"`, with about a dozen boots queued on the lock. Its boot log `dpi-gui64-boot-1.log`: `[counter] asked for attention` (line 743) comes *before* `[display] left button at (600, 500)` (744) and `[counter] lost the focus` (746) - counter asked while it still had the focus, and the display rightly marks only a window without it. The next run, `dpi-gui64-boot-2.log`: the click (740) and `lost the focus` (742) before `asks for attention` (743): passed.
   - Cause: `counter attention 2 &` asks 2 s (200 ticks) after counter starts; the steps after its window opened were `go 600 500`'s five pointer moves (0.2 s each, from the panel at (40, 90)) and the click - about 1.5 s of the 2 on a quiet host, more on a loaded one. A race in the test, not in the desktop.
   - The `[clock] CPU 0 had no tick for 450 ms` lines in that run (8 of them; lines 557-954) are host load starving the vCPU: they are not at the attention step, not checked by gui-test, and not the cause of the `[counter] window` warning - that warning is in the run without any (`dpi-gui64-boot-2.log`: 0) and in this entry's diagnostic run on a quieter host (2 such lines, at the start). Host load only made the typer slower than 2 s.
   - Fix (gui-test.sh): the pointer moves to (600, 500) before `counter attention` is typed, so only the click is left after the window opens, and counter waits 4 s.
5. **The stall path judged a boot by the host's clock, and its NMI stops the kernel** (TheJat-WSL's data point, mail 468: in stack-g7-1, gui64-test once died early on an unclaimed NMI (exception 2) in `publish_current`, during the boot's thread self-test; the rerun passed. Their log is on TheJat-WSL and was not read here).
   - Is it the same path as this entry's stall report? The same function (`qemu-boot.sh`'s `cpus_now`: registers, PIC, APICs, then Ctrl+Alt+SysRq, and `nmi` if no `[dump] done` came in 2 s), but not the same trigger. This entry's reports come from the end of the keys ("the last line typed did not run", Bug 2) - long after the self-tests. During the self-tests no key has been typed; the only way there is the other caller: `wait_for` gave up after LIMIT seconds (90 for gui-test's main boot) in which the serial line grew by nothing, "nothing new on the serial line ... killed". That verdict is final - QEMU is killed 0.3 s after `cpus_now` - so the NMI did not turn a passing boot into a failing one; the 90 s silence had already done so. The NMI only made the end look like a kernel exception.
   - Why the NMI is fatal: `idt.rs` returns from an NMI only if the watchdog's counter (`watchdog::on_nmi`) or a dump in progress (`dump::on_nmi`, `WANTED`) claims it; any other NMI goes on as a CPU exception and stops the kernel. That holds at any time, not only before a "dump handler is armed": QEMU's `nmi` outside a dump always stops the kernel. It is meant as the last resort, for a machine whose CPUs do not answer the keys.
   - Why the detector fires under load: `wait_for` counts silence in wall-clock tenths of a second. A vCPU thread that is ready to run but waits for a host CPU (a dozen boots on the lock's queue, plus builds; TheJat-WSL's host was at load 34 that day) makes no progress and prints nothing, and that counted as a hang. Whether the thread self-test was truly stuck in `publish_current` or only starved cannot be told without their log; with this change a starved one is waited for and a stuck one still reported.
   - Fix (qemu-boot.sh), silence judged in the guest's time: `starve_mark` notes each QEMU thread's run_delay (`/proc/PID/task/TID/schedstat`, the time it was ready to run and waited for a CPU) whenever the log grows; when a wait runs out, `starved` looks at how long the most-delayed QEMU thread waited since then. More than a quarter of the wait: the machine was not run, not stopped - the wait is given again, at most twice, with a note on stderr (`qemu-boot: note: 90s waited, but QEMU was kept waiting for the host's CPUs N ms of it ...`). A spinning hang gets its CPU and a halted one asks for none: neither is starved, so both are still reported after LIMIT seconds. The same for the end-of-keys wait (`has_run 100`). And in `cpus_now`, if the keyboard's driver logged the Ctrl+Alt+SysRq line - the kernel is running, the dump only slow - the dump is waited for up to 10 s more before any NMI.
   - Proof, host (by hand, the functions cut out of qemu-boot.sh into a scratch script, the target a shell loop or a sleep): a busy process sharing one CPU with four others - starved (it waited 1604 ms of 2 s); a busy process alone on its CPU - not starved; a sleeping process - not starved; `starve_left` counts down. Not wired into a make target. On AArch64, `aarch64-boot.sh` has its own silence loop and no NMI; not changed here.
6. **The warnings were only warnings.** A wait that runs out says something the test meant to see did not come, or came at the wrong time; printed and passed, this one went unread across ten branches.
   - Fix (gui-test.sh, the test that would have caught it): the main boot's typer output is kept in `$LOG.waits` (and shown as before); any `never saw`, `did not run` or `stall` line in it fails the test (`FAIL: a wait of the typer ran out: ...`). The one exception is AArch64's shell lines (`'reading N keys'`, `'raw: ...'`): there the shell writes them to its window, not the log, and those waits are the keys' pauses on purpose (night-b8, `shell_said`). Checked against the old runs' typer lines: the diag run's x86 lines and `k279-a64gui.log`'s give the failure; the AArch64 pauses alone give none.
   - Also: `qemu-boot.sh` and `qmp-type.py` now say, when a `next:` wait runs out, whether the text was in the log before the last key - the line that found Bug 1, kept for the next one.

## Tests

All boots under `flock /tmp/taaj-test64.lock nice -n 19 make TARGET` on MaK-WSL (x86 under KVM, AArch64 under TCG), builds capped (`systemd-run --user --scope -q -p CPUQuota=300% -p IOWeight=50 -p MemoryMax=5G nice -n 15 make -j3`).

- Main with only the `next:` diagnostic (before the fix): `make gui64-test` passed with the two warnings, the diagnostic line above, and a stall report.
- One more `make gui64-test` with every fix but Bug 5's (qemu-boot.sh's starvation check and SysRq wait came after it): passed, no `qemu-boot:` line, no stall report, `[shell] ran "view /www/look/tile.png"` at the end (`gstall-pre-gui64-1.log`). Then stopped: the proof below is of the final scripts.
- Host, Bug 5's `starve_mark`/`starved` (by hand, as described there): 3 of 3 cases as expected.
- Host, typed_line.py (by hand): `ctrl-esc c a l c see:calc ret` gives `[None]`; `c a l c ret` and `ctrl-c e c h o ret` unchanged.
- Host, the new check of the typer's lines against old runs' output: the diagnostic run's x86 lines and `k279-a64gui.log`'s fail it; AArch64's shell pauses alone do not.
- The branch as committed, one after another (logs `gstall-gui64-{1,2,3}.log`, `gstall-a64gui-1.log` and their `.boot.log` in the scratchpad), with 8 to 16 other boots queued on the lock:

  | # | Target | Result | `qemu-boot:`/`qmp-type:` lines | stall report | `[dump]` lines | counter's attention marked |
  |---|---|---|---|---|---|---|
  | 1 | `gui64-test` | pass | none | none | 0 | yes |
  | 2 | `gui64-test` | pass | none | none | 0 | yes |
  | 3 | `gui64-test` | pass | none | none | 0 | yes |
  | 4 | `aarch64-gui-test` | pass | only the shell's five pauses (`'reading 2 keys'`, `'reading 1 keys'` x3, `'raw: 1b 5b 4d 43'`) | - | 0 | yes |

  No `qemu-boot: note:` (no wait was given again for a busy host) in any of them; `build/gui64.log.waits` holds only QEMU's own lines.

## Testing note

1. `make gui64-test`: passes with no `qemu-boot:` line but QEMU's own warnings; `build/gui64.log.stall` is not written; `build/gui64.log` has no `[dump]` lines and ends with `[shell] ran "view /www/look/tile.png"` after view's `the wallpaper taken away`.
2. `make aarch64-gui-test`: passes; its only `qmp-type:` lines are the shell's pauses (`never saw 'reading 2 keys'`, `'reading 1 keys'`, `'raw: 1b 5b 4d 43'`), no `[counter] window` and no "did not run".
3. A wait of the typer that runs out now fails both: `FAIL: a wait of the typer ran out: ...`, the typer's lines in `build/gui64.log.waits` (`build/aarch64/gui.log.waits`).

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`.
