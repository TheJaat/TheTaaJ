# logd-stop-2: a switch-off's last lines kept - logd writes all it holds when stopped, whole lines a request and bounded in time; the stop order checked on the real files

*Journal entry · TheJat-WSL, 2026-12-27. On usb-hotplug-fix-1 (TheTaaJ 7e016281a, TheKernel a225075b), itself on stack-night-2. TheTaaJ: logd (its stop, the torn last line), the syslog crate (`Lines::close_all`, `write_due`, `line_pieces`, `ends_open`), servicefile's `stop::uses_names_of` (from init) and a host test of the real stop order, init (calls it). TheKernel: kernel64/scripts/log-test.sh (a cut system log before the first boot; a burst before poweroff; every service's stop on the serial log). No kernel code change. vconsole's side - `swap no` and writing what is left in its channel at a stop - is usb-hotplug-fix-1's, taken as it is.*

This replaces logd-stop-1, a first version on stack-night-2 that was never pushed. That version also changed vconsole's stop, which usb-hotplug-fix-1 had already rewritten, and done better: `virtio::console::drain`, one shared 1 s deadline over the drain, `put` and `finish`, all host-tested. logd-stop-1's vconsole drain could reach about 4.5 s, past init's 3 s grace. So this branch starts from usb-hotplug-fix-1 and carries everything of logd-stop-1 except vconsole.rs and vconsole.service. Two more fixes from the review of logd-stop-1 are added: the torn last line (bug 5) and the bounded drain (bug 6).

## Step 0: what was there (no rework)

- K136 (the system log, entry 163), K138 (crash reports, entry 165) and K280 (the virtio console, vconsole-2, entry 979) are Done. logd-space-1 (453) is the full-disk path, stop-order-1 (994) the stop order's `uses` rule, swap-default-1 and k286-2 the "swap" name every service with a heap that may be swapped is given, and the rule that stops each of them before swapd (swapd-safe-1).
- m4-all-1's bug 36 made logd catch SIGTERM and end only once its console's thread has said CARRIED (`end_if_asked`). Nothing wrote the disk's part at that end.
- suspend-lines-1 made vconsole catch SIGTERM and write the batch in hand before ending (`finish`); what was still in its channel "stays for the next one" - right at a resume, wrong at a switch-off, where there is no next one.
- usb-hotplug-fix-1 (pushed, on stack-night-2) found the same vconsole-before-logd order from its usb64-test and fixed vconsole's side. Its `what_must_not_swap_says_so` now lists vconsole. The stop-order test here is a different check: the whole order from init's rule, not one file's line.
- No branch has worked on logd's stop: `git branch -r | grep -i 'logd\|logstop'` finds only logd-space-1 (merged); `git log --all --grep` for logd and stop-order finds the entries above.

## Why

A review of logd found that a SIGTERM ends it with up to two seconds of the system log not written: what it had read and held for the log's quiet moment, what came after its last read, the writers' open lines and a crash report still in pieces. Those are a switch-off's last lines - the ones that say why the machine went off.

And stack-night-2's `make thermal64-test` failed under KVM, 4 of 4 for the K243 lane and again here (boot 6: "the close was not seen"), passing under TCG. Those checks read the serial log, not system.log, and the review had said the console was complete. It was not: boot 6's serial log went from `lid: on close: off` straight to `[process] 64 "logd" exited` - power's lid line, init's "switching off" and every "stopped" line before logd's were missing. system.log on the test disk ended even earlier, at `[shell] ran "lid off"`.

## The cause (found, not guessed)

Two causes, one for each log.

**The serial log: vconsole was stopped before logd.** The stop order is the reverse of the start order, plus "each service before what it uses" (stop-order-1). Since k286-2, every service whose heap may be swapped uses swapd's "swap", so every one of them is stopped before swapd. swapd starts after logd, so all of swapd's users are stopped before logd too. vconsole did not say `swap no`, so it was one of them (on stack-night-2; usb-hotplug-fix-1 added the `swap no`). Boot 6's surviving lines show it: after logd only fs, blk and the registry say stopped, and `[init] stopped vconsole` is nowhere. A thermal64-test boot 6 from before k286-2 (2026-12-22) has `stopped logd`, then `stopped vconsole`, which is the order before k286-2.

What followed: logd's console thread kept sending batches to vconsole's channel, and the sends succeeded, because init keeps its end of the channel for the next vconsole after a resume. logd then said CARRIED for them. When logd ended, the kernel took the console back "from the place last said carried" (`holder_ended`). Everything sent into the dead channel was on neither the host's log nor COM1. The window began a few milliseconds before vconsole's stop: the last batch it had not yet taken from its channel, because its SIGTERM path did not empty the channel. The window ended at logd's end. Under KVM the whole shutdown is a few hundred milliseconds, so power's lid line and init's first lines fell inside it. Under TCG the stops are slower. The kernel's one-second silence rule took the console back sooner, and the channel filled first (QueueFull stops CARRIED), so less was lost and the lines the test checks survived.

Proof: the new host test `logd_is_stopped_late_and_before_what_it_writes_through` computes the real order from init.conf and the service files. Without vconsole's `swap no` it fails with exactly this order: `... proc, vconsole, dev, efi, tmp, igfx, bochs, term, wm, swapd, settingsd, auditd, logd, fs ...`. The extended log64-test fails on the unfixed build: "init's stop of display is not on the serial log".

**system.log: logd's SIGTERM ended it where it slept.** `end_if_asked()` was called after the "not quiet yet" branch and after each write. Either way, `taaj::exit(0)` ran with `out` (read, held up to QUIET 300 ms or LATEST_WAIT 2 s), the ring's unread tail, the open lines (only `flush_older(OPEN_FOR)` ran) and `reports` all dropped. Proof: the new log64-test burst on the unfixed build has `kept: 0 of 400`. None of the 400 lines written just before poweroff were in system.log, nor was the `[shell] line:` that ran them.

## Design

**logd's stop** (user/src/bin/logd.rs):
- Each pass of the main loop reads `taaj::stop::asked()` *before* reading the ring. A pass that sees the TERM therefore reads every line written before the TERM.
- After the read: a report in pieces is finished (`keep_report`), and `Lines::close_all` keeps every writer's open line as it is.
- `syslog::write_due(quiet, overdue, first, stopping)` is true when stopping. Nothing waits for a quiet moment that will never come.
- The reports are written, then `out`, then `end()`: wait (a second at most) for the console thread's CARRIED, then exit. That wait is bug 36's, unchanged.
- **The bound:** a thread (`start_stop_watch`) registers with `taaj::stop::serve_here` and waits on a channel nobody writes on until the TERM. It then waits `STOP_MOST` (1.5 s) and ends logd if the main thread has not, saying so. A write the file service never answers cannot be cut short from the thread that waits on it, so the bound has to be a second thread. 1.5 s is half of init's grace (`stop after`'s default, 3 s), so a stuck disk never holds the shutdown to the SIGKILL. Whatever logd could not write is on the serial line anyway.
- The console thread is unchanged. It settles at the TERM, and lines after its last turn (logd's own, init's "stopped logd") are written on COM1 by the kernel's `holder_ended`.

**The last line whole** (logd-stop-2, bug 5):
- A WRITE request is applied whole by fs or not at all, but `Files::append` splits data past a message's room into several requests. The stop watch can end logd between two of them, leaving half a line, and the next boot's `--- the system started ---` would be glued onto it.
- **At a stop:** the text goes as `syslog::line_pieces(text, STOP_PIECE)`, pieces of whole lines of at most 8 KiB. Each is one `keep` and so one request; a const assert holds 8 KiB plus a margin under `write_max(FILE)`. A forced end between two pieces leaves the file on a line's end.
- **At the start:** until the log has been written once in this boot, logd reads the file's last byte (`ends_open`: `size`, then a 1-byte `read_from`). If it is not a newline, logd writes one first. This also covers a machine that lost power during a write.
- **Crash reports** are not split: each is one `write`, a single WRITE_WHOLE request when it fits a message (16 KiB less header and name), so it is whole or absent. Only a report over ~16 KiB goes as TRUNCATE plus several writes and could be cut; reports are a few KiB (registers, a stack scan, a memory map, 10 lines). Noted, not fixed.

**The stopping pass's read is bounded** (bug 6): at most `STOP_READ_MOST` (8192) records and `STOP_READ_TICKS` (300 ms). A writer flooding the ring cannot keep the reader from ever reaching Empty and so spend all of STOP_MOST before anything is written. If the bound stops the read, a warning line says so; the rest is on the serial line. 256 KiB of ring is fewer records than the cap, and reading it takes milliseconds.

**The stop order:**
- vconsole.service says `swap no` (usb-hotplug-fix-1's line). It is therefore not one of swapd's users, and reverse start order stops it right after logd (it is started right before logd).
- The order after the fix, from the host test: everything else, then `logd, vconsole, fs, usbstorage, usb, disk, registry`. logd is now later than before k286-2, since swapd's users (dev, efi, tmp, term, wm, display, ...) are stopped before it, and still before fs, which its `grant files.out` already ensured.
- The files' part of init's `uses_names_of` (swap, granted handles, `uses` lines) moved to `servicefile::stop::uses_names_of`, so the host test orders the real files with init's own rule. init keeps the USB stick's names, which come at run time. Behaviour is unchanged: the old expression was `uses.any(serves || (usbstorage && stick))`, which is `uses.any(serves) || (usbstorage && uses.any(stick))`.
- A general rule ("a writer is stopped before its channel's reader") was considered and not taken. The service files pair `.tx`/`.rx` grants both ways between display and wm, and such a rule would put cycles in the order.

**vconsole's stop** is usb-hotplug-fix-1's (`virtio::console::drain` under one 1 s deadline), not changed here.

## Bugs

1. **A switch-off's last lines were missing from the serial log** (thermal64-test boot 5 or 6 under KVM, 4 of 4 for the K243 lane, 1 of 1 here): vconsole was stopped before logd (k286-2's swap rule), and logd said CARRIED for batches sent into its dead channel. vconsole's side is fixed by usb-hotplug-fix-1 (`swap no`, the drain at its stop). This branch adds the host test of the real order.
2. **A SIGTERM lost up to 2 s of system.log** (the review): fixed by logd's stopping pass, as above. log64-test: `kept: 0 of 400` before, `kept: 400 of 400` after.
3. **A stuck disk could hold logd until init's SIGKILL**: bounded at 1.5 s by the stop watch thread. Before, logd never wrote at a stop, so it never waited on the disk then either. The bound is what makes writing at the stop safe.
4. **The test's own count missed AArch64's lines**: `log -a -s shell` found none there, where the echo is the serial terminal's. It now counts `log -a` whole. Only lines that end in `logstop N of 400` match, so the typed command lines (`$i`, `[0-9]`) are not counted.
5. **A forced end mid-write tore the last line** (the review of logd-stop-1): system.log could end in half a line, and the next boot's first line was glued onto it. Fixed at both ends: whole lines a request at a stop, and a newline first at the start if the file ends open. log-test now puts a cut system log on the disk before its first boot and checks that the cut line and the three start lines each stand alone.
6. **The stopping pass's read was unbounded** (the same review): a flood could spend the whole stop budget reading. It is now capped by records and time.
7. **Lines twice on the serial log under TCG** (log-test's burst found it; not caused here): see What is next. The serial check counts distinct burst lines, since it is losses it looks for.

## Tests

- **Host:**
  - `cd syslog && cargo test --release`: 17 passed. Four are new: `at_a_stop_every_open_line_is_kept_as_it_is`, `at_a_stop_what_is_held_is_written_at_once`, `at_a_stop_the_text_goes_in_pieces_of_whole_lines`, `a_log_cut_inside_a_line_is_seen`.
  - `cd servicefile && cargo test --release`: 62 + 9 passed. `stop::tests::what_a_file_says_orders_the_stop` and `logd_is_stopped_late_and_before_what_it_writes_through` are new; usb-hotplug-fix-1's `what_must_not_swap_says_so` and `every_name_fits_the_registry` are kept as they are.
  - `cd virtio && cargo test --release`: 130 passed (usb-hotplug-fix-1's drain tests).
- **Boot test** (log-test.sh, used by log64-test and aarch64-log-test):
  - Before the first boot, a system.log ending in a cut line with no newline is put on the disk.
  - The first boot ends with one typed line: a 400-line numbered burst, then `poweroff`, with no pause.
  - On the serial log it checks: all 400 distinct lines; every service in init's `started:` line except power has its `[init] stopped NAME`; logd is stopped before vconsole.
  - On the second boot it checks: the cut line is kept as a line of its own; the three start lines each stand alone; `echo kept: $(log -a | grep -c ...)` says `kept: 400 of 400`.
  - The first boot's limit is raised from 60 s to 90 s.
- **Hand mutants**, each applied alone and then restored by a script. 16 of 17 were killed:
  - `close_all`: no `remember`; iterating in reverse; skipping the crash writer's line; a copy instead of a take (fails to compile).
  - `write_due`: without `stopping`; without `first`.
  - `uses_names_of`: without `user_has_names`; without `user.swap`; without the granted rule; without the `uses` rule; a grant compared with the served name.
  - `line_pieces`: cut before the newline; at the first newline instead of the last; one byte over the bound. `ends_open`: true when empty; true for a newline.
  - **Survived:** `line_pieces` with `<` for `<=`. This is equivalent: a rest of exactly `most` bytes is cut at its last newline instead, and the pieces stay within the bound and still end on lines.
  - **Boot mutants:** vconsole.service without `swap no` fails the real-order test. logd with the start-side newline turned off fails log64-test: "the cut line left by an earlier stop was not kept whole, or this boot's first line was glued to it".
- **Boots on this branch** (final code unless said):
  - log64-test passed under KVM 4 times and under TCG once. The first KVM pair ran before the cut-line check was added; the second pair and the TCG run used the final script.
  - aarch64-log-test passed with the final script.
  - thermal64-test under KVM passed 2 of 2, all ten boots each.
  - usb64-test passed (usb-hotplug-fix-1's hot-plug test). quickboot64-test passed twice, power64-test once.
  - An earlier TCG log64 run failed with "800 of the 400 lines" (bug 7). The serial count now counts distinct lines.
- **On logd-stop-1** (stack-night-2, the same logd code without bugs 5 and 6), before this branch:
  - On the unfixed stack, log64-test failed on the serial check and with `kept: 0 of 400`, and thermal64-test failed at boot 6.
  - With the fix, thermal64-test passed 4 of 4 under KVM, and quickboot64, boot64 and power64 passed. In power64, logd ended in 0-50 ms after SIGTERM and the watch thread never fired.
- **Reviewed** (the whole diff):
  - Found and fixed in logd-stop-1: the watch thread's tick subtraction could wrap.
  - Checked and fine:
    - `stopping` is read before the ring.
    - A TERM that comes mid-pass is handled one period later.
    - The watch's wait ends only on the TERM.
    - The read cap's warning is only a log line.
    - Each stop piece is at most 8 KiB, under one request's room (a const assert).
    - `ends_open` costs two requests per write, and only until the first write of the boot succeeds.
    - No capability changes. No debug output left.

## What is next

- Lines twice on the serial log under TCG (bug 7, from before this branch): a virtio console that falls behind a burst fills its channel. logd then says no CARRIED for a second, the kernel takes the console back and replays from the place last said, and the batch logd sent just before is written by vconsole too. Nothing is lost. An acknowledgement from vconsole per batch (below) would end this as well.
- A crash report over ~16 KiB could be cut by the stop watch (see The last line whole).

- logd still cannot tell a vconsole that has ended from a slow one. init keeps its end of the channel for the next driver, so logd's sends succeed and it says CARRIED. If vconsole crashes outside a shutdown, the batches sent before the restarted driver reads them are still delivered. But if it is given up on, up to a channel's worth is lost before QueueFull stops CARRIED and the kernel's one-second rule takes the console back. One fix: init tells logd when vconsole ends for good, or logd says CARRIED only when vconsole acknowledges a batch (a reply per batch, which costs a message each way).

## Testing note

```
cd syslog && cargo test --release
cd servicefile && cargo test --release     # the real stop order: logd late, before vconsole and fs
make log64-test                            # 400 lines before poweroff: all on the serial log and in system.log
make aarch64-log-test                      # the same on AArch64 (the echo is the serial terminal's there)
make thermal64-test                        # under KVM: boots 5 and 6 failed on stack-night-2
make usb64-test quickboot64-test power64-test
cd virtio && cargo test --release          # usb-hotplug-fix-1's drain
```

The bug shows only under KVM (TAAJ_ACCEL=kvm, the Makefile's default where /dev/kvm opens). Under TCG the shutdown is slow enough that the lines the tests check survived. log64-test's serial checks fail on the unfixed build under KVM, and its system.log check fails under both.
