# k45-tty-1: the terminal's special characters honoured, and posix_spawn into a sibling's process group

*Journal entry · TheJat-WSL, 2026-12-25. On `k45-2` (TheTaaJ f0100b118, TheKernel f0e0df2c, which sits on `k45-k253-1`), with origin/main merged (both already contained it). K45 (job control): MaK-WSL's leftovers of k45-2 (mailbox 587), claimed as k45-tty-1. TheKernel: abi only (`display`: MODE's long form - CHARS, CHAR_*, DISABLED, CHARS_DEFAULT, `mode_message`, `mode_of_message`, `timed_read`; `stream`: INTERRUPT, QUIT, SUSPEND, END, `is_word`). TheTaaJ: input/src/discipline.rs, input/src/pty.rs, user/src/bin/term.rs, serial.rs, shell.rs, user/src/lib.rs (`Input::read_for`); libc/c/termios.c, signal.c, include/termios.h, signal.h, src/terminal.rs, descriptors.rs, spawn.rs, system.rs, programs/ctty.c; the Makefile (CTTY_CC_KEYS, EXPECT_C); K45's row.*

## What was there (step 0)

- K45's row and the journals NNN-k45-k253-1 and NNN-k45-2 ("Not done"): both items were MaK-WSL's open leftovers - `c_cc` (TheJat-WSL's mail 453) and SETPGROUP of another group (mail 461) - handed over in mail 587.
- Branches: every `k45-*`, `j65-tty-1`, `python-tty-1`, `k253-rr-1` is merged except `k45-k253-1` and `k45-2`; no branch touched `c_cc`, VMIN/VTIME or SETPGROUP (`git branch -r` for termios, vmin, pgroup, pgrp, spawn: only the merged spawn-* and k100-spawn-1). origin/k45-2 already contained origin/main in both repos: the merge was a no-op.
- `small-libc-clock-1` (TheJat-WSL's, unmerged) defines `_POSIX_VDISABLE` in unistd.h; this branch defines the same, spelled the same, in termios.h under `#ifndef` - no conflict, and the two definitions agree.
- The terminal already had: the mode's three switches (abi::display::MODE, one byte); fixed keys in `input::discipline` - Ctrl+C and Ctrl+Z under signals, Ctrl+D, BS/DEL, Ctrl+U, Ctrl+W in the canonical mode; in a raw mode only Ctrl+C and Ctrl+D marked LITERAL. Nobody sent SIGQUIT (pty.rs said so). termios.c kept `c_cc` for tcgetattr only.
- posix_spawn: SETPGROUP 0 taken (each child is started in a K100 group of its own anyway), any other group EPERM. A child's number is libc's own (from 2 up, `NEXT_ID`), not the kernel's pid.

## The special characters

**The message.** abi::display::MODE has a long form: the mode byte, then CHARS (9) bytes - VINTR, VQUIT, VERASE, VKILL, VEOF, VSUSP, VWERASE, VMIN, VTIME (`CHAR_*`). `[MODE, mode]` alone still means the mode, now with CHARS_DEFAULT: that is what the shell sends to put the terminal back after a job, so a program that changed its keys and ended leaves the defaults behind - as before for the mode. `mode_of_message` takes either size and nothing else; `term`, `serial` and the pty all go through it (`Discipline::mode_message`).

**The discipline** (`input::discipline`, one piece of logic for `term`, the serial driver and the pty):

- Under signals, the key that is VINTR, VQUIT or VSUSP - whatever key it is - drops the line, is echoed as typed (`^X`, Linux's ECHOCTL; `caret`), and is sent as the shell's word for its signal: "\x03", "\x1c" (new) or "\x1a" (abi::stream's INTERRUPT, QUIT, SUSPEND). The shell never needs to know which key it was.
- In the canonical mode VERASE, VKILL, VWERASE and VEOF are whichever characters `c_cc` says; VEOF on an empty line sends the shell's END word ("\x04") whatever the key. A printable special character ('#' as VERASE) is no longer text; with the defaults it is text again. The Backspace key's two codes, BS and DEL, are one key for VERASE when it is either (keyboards and serial lines send either; both erased before, and a VERASE of DEL - the default - must not stop BS from erasing).
- DISABLED (`_POSIX_VDISABLE`, '\0') is no key's: a lone zero byte (Ctrl+Space) is still a key.
- In a raw mode every key that alone would be one of the shell's words is sent marked (LITERAL): Ctrl+\ and Ctrl+Z too, and Ctrl+C when VINTR is another key. Before, a raw Ctrl+Z without signals reached the shell bare and stopped the job (Bugs).
- VMIN and VTIME are kept, and timed by the reader: see below.

**VMIN and VTIME** are the reader's: the terminal sends each key as it comes in a raw mode, and only the reader knows when its read began. libc's `read` of the keyboard (standard input as the keyboard, or /dev/tty) in a raw mode its tcsetattr set with anything but VMIN 1 VTIME 0 goes through `taaj::Input::read_for`: POSIX's four cases - VMIN 0 VTIME 0 what is there now; VMIN 0 VTIME T at the first byte or 0 after T from the read's start; VMIN M VTIME 0 at M bytes; VMIN M VTIME T the byte timer, started at the first byte. The rules are `input::discipline::timed_read_done`/`timed_read_deadline` (host-tested); which modes are timed is `abi::display::timed_read`. The keyboard is asked once (WANT) as `read` asks it: an asking left over from a read that timed out brings the next key in for the next read - nothing is lost. A file or a pipe as standard input is never timed, as on Linux.

**libc.** tcsetattr sends the long form (`__taaj_tty_mode_chars`) and remembers VMIN/VTIME for its reads; tcgetattr gives back what was set (it always did). `_POSIX_VDISABLE` in termios.h. termios.h says what is honoured and what is not (VSTART/VSTOP, VLNEXT, VREPRINT, VDISCARD, VEOL: no keys here).

**The shell.** "\x1c" alone is SIGQUIT for the foreground job, as "\x03" is SIGINT (Ctrl+\ was a key nobody turned into anything). All three signal keys now go through the job's group when it has one (`signal_foreground`: JOB_TERMINAL's SIGNAL, k45-2's), as POSIX's terminal signals its foreground process group - `make`'s compiler, `sh -c`'s child get Ctrl+C too; a job with no group (a terminal's or a shell's grant) as before, to the shell's own process handles. `wait` is interrupted by Ctrl+C only, as before (an interactive shell ignores SIGQUIT).

## posix_spawn's SETPGROUP

POSIX: a child started with POSIX_SPAWN_SETPGROUP and a group of 0 leads a new group; with a group number it joins that group, which must exist in the caller's session (else EPERM).

**No kernel call.** The kernel's group of processes (K100's `sched::Group`) is already POSIX's process group for signals: k45-2 made JOB_TERMINAL's SIGNAL reach every process in a group and in the groups inside it, by a group handle with KILL, and every child libc starts is started in a group. What was missing was a way to name the group a child leads - and a kernel lookup from a pid could not be the way: a child's number is libc's own (posix_spawn's, from 2 up), not the kernel's pid. So libc keeps the handles (`spawn.rs`, `GROUPS`): for each child started with SETPGROUP, its number, its group's number, and this program's handle to the group (KILL).

- SETPGROUP 0: a new group beside this program (as every child's is), the child its leader - this program keeps the group handle; the child is handed a copy without KILL (`ask_init`'s `group`).
- SETPGROUP N, N a group of this program's children with a member not yet waited for: the child is started in that group (a copy); the member's entry keeps a duplicate of its own, so the group lives on - killpg still reaches it - after its leader is waited for, while any member is not.
- SETPGROUP of the caller's own group (`getpgrp`): every child starts inside it already - taken (since the review's round kept as OWN, as a child without the flag).
- Anything else - a child started without the flag (it leads no group: POSIX's child is in its parent's), a number that is no child, any other program's group - EPERM. Holding the group handle is the session rule: only a group of this program's own children can be named at all, so a group in another session cannot be joined.
- `killpg(N, sig)` and `kill(-N, sig)`: through the group (`__taaj_signal_group`); signal 0 asks only whether it is there; ESRCH once every member is waited for. `waitpid(-N)`: its members only. `getpgid(child)`: the group it was started in. (The review's round widened all of this to the caller's own group: The review's round, above.)

A process's own `getpgrp` is still its pid and `setpgid` still refuses anything but its own group: a running child cannot be moved between groups (the kernel moves no process between groups), so `setpgid` on a running child is not done (Not done).

## The review's round (second commits)

An independent review of the first commits (TheJat-WSL's coordinator, 2026-12-25) found no escape of authority - KILL is checked in the kernel, the child's copy of a group lacks it, and kill(-N) names only groups this program holds - but one real bug and nine gaps. Each is fixed in new commits on the same branch, with a check that failed first (Bugs found by review; Tests):

- **Children's numbers apart from pids.** libc numbers its children from `CHILD_FIRST`, 2^30, up (`spawn.rs`): above every pid the kernel gives (they count up from 1), so a child's number, a group's number and this program's pid/pgrp (getpid, getpgrp) can never be taken for each other - kill(P), kill(-P), killpg, SETPGROUP, waitpid(-P), getpgid.
- **One table for every child.** Every child of posix_spawn now has an entry in `GROUPS` with the handle (KILL) of the kernel group it starts in - its own beside this program, as before, made by `process_group` now and handed to `start`, which passes a copy without KILL. A child started without SETPGROUP (or with SETPGROUP getpgrp()) is in this program's own group (`OWN`), whose number is getpgrp(). So:
  - kill(0), kill(-getpgrp()), killpg(0) and killpg(getpgrp()) reach this program's own group: its children in no other group and everything they started (through each one's kernel group), then the program itself, last (signal.c).
  - getpgid(child) says getpgrp() for a child in no group of its own; waitpid(0) and waitpid(-getpgrp()) wait for those children only; waitid(P_PGID, N) is waitpid(-N) (0: the caller's own).
  - setpgid(child, the group it is in) succeeds (a job-control shell's setpgid after SETPGROUP); any other move is EPERM, as before.
- **The race.** `adopt` enters the child's group before it lists the child for waitpid: no waitpid can find a child without its group, and none that reaps it can leave an entry behind (the first commits' after-the-fact check is gone).
- **A group lives while a process is in it.** An entry stays after its child is waited for while its kernel group still has processes (a grandchild) and no other entry holds that group; `prune` closes it once the kernel says none is left. The kernel's JOB_TERMINAL SIGNAL op now answers how many processes of the group had not ended, and with signal 0 only counts them (the one kernel change of the round; no new call). A kernel before it refuses signal 0: then libc cannot tell and keeps the group.
- **VMIN 0 VTIME 0's first read.** In a raw mode timed by VMIN and VTIME, libc keeps one asking (WANT) ahead: sent when tcsetattr sets such a mode and again after each timed read, so the keys typed until the next read are already on their way - a poll finds them at its first try, and a VTIME read does not spend its time on the asking. A new `abi::stream::UNWANT` takes the asking back when the mode is no longer timed, and before an exec; the shell then keeps what is typed for whoever asks next.
- **Ctrl+Z, then fg.** The terminal tells its shell the long MODE message a program sent (`abi::stream::MODE_TOLD`, from `Discipline::mode_message`; never a key - the shell takes it before anything else, and a reader skips what is not DATA). The shell keeps it with the foreground job (`Job::mode`) and sends it to the terminal again when `fg` brings the job back, before it continues it - a POSIX job-control shell's tcsetattr at a resume. READ_TIMED is the program's own (libc's), untouched by the stop.
- **The discipline:** VERASE, VKILL and VWERASE are checked before VEOF (Linux's order); VWERASE is a key only with IEXTEN (termios.c sends it DISABLED without); BS and DEL are told apart when the other is a special character itself (VERASE DEL with VKILL BS: BS kills) and stay one key for VERASE otherwise (a PC sends BS for Backspace, a serial line DEL); a signal key from 0x80 up is echoed "M-" and its low half (`cat -v`'s).
- **An old receiver.** tcsetattr sends the short MODE form, then the long one: a terminal that knows only the short form takes the mode from it and leaves the other - POSIX's tcsetattr succeeds when any of what was asked could be done - and one that knows both ends with the long form's characters, nothing typed sent twice (the same mode both times; host test `the_short_form_then_the_long_one_is_the_long_one`).

## Bugs found by review

- **A child's group could take this program's group's number (REAL).** Evidence (the boot of the first commits with the new checks, ctty group): after children 2..160, the next child with SETPGROUP 0 got 161 = ctty's pid - `ctty: group: FAILED: review: a leader's number is not this program's group`, and kill(-getpgrp(), SIGUSR1) ended that leader (`[process] 161 "forever" ended by signal 10 (SIGUSR1)`) instead of reaching ctty: `FAILED: review: kill(-getpgrp()) reached this program`. Cause: child numbers from 2, pids from 1, the same numbers. Fix: CHILD_FIRST. Proof: `ctty: group: 43 checks, all passed`; mutant "child numbers from 2 again" caught.
- **getpgid of a child without SETPGROUP said the child's number.** Evidence: `FAILED: review: getpgid of a child without SETPGROUP is this program's group`. Fix: every child in GROUPS, OWN's number getpgrp(). Proof: the same check; mutant "getpgid says OWN's 0" caught.
- **kill(0)/kill(-getpgrp())/killpg(0) did not reach the program's own children** (kill(0) was the program alone; kill(-getpgrp()) ESRCH or a colliding child's group). Fix and proof: as above, checks `kill(-getpgrp()) reached this program / the plain child / not the other group` and the same three for killpg(0); mutant "kill(-getpgrp()) only itself" caught.
- **waitid(P_PGID) was EINVAL; waitpid(0) waited for any child.** Fix: P_PGID taken, waitpid(0) the own group. Proof: `review: waitid(P_PGID) waits for the group's child`, `review: waitpid(0) with only another group's child: ECHILD`; mutant "waitid refuses P_PGID" caught.
- **A group was gone once its members were waited for, though a grandchild was still in it.** Evidence: the review's reading; the check `review: its group lives on in the grandchild` (a helper with SETPGROUP 0 leaves a waiter and ends). Fix: entries kept while the kernel group has processes (`prune`, SIGNAL's count). Proof: the check, and `review: the group is gone once the grandchild ended` after killpg; mutant "a waited group closed at once" caught.
- **The spawn/wait race** (the review's reading): fixed by construction in `adopt` (the group entered before the child is listed). Not tested: the window is a few instructions wide, and no check reaches it reliably.
- **VMIN 0 VTIME 0 missed every key at the first read.** Evidence: the review's reading (the first read sent WANT with a deadline of 0); the check `poll: 1 byte at the first read`. Fix: one asking kept ahead. Proof: the check on TheTaaJ (boot) and Linux; mutant "no asking ahead at tcsetattr" caught.
- **After Ctrl+Z and fg the program's raw mode and characters were gone.** Evidence (the first commits' image, `ctty stop` alone): after `fg`, ctty's read of one key never returned - the terminal was canonical again, `q` waited for Enter (`[dump] thread 310 "user" of ctty (process 80): blocked (waiting)`). Fix: MODE_TOLD, Job::mode, set again on fg. Proof: `ctty: stop: back - raw, key 71`, `ctty: stop: SIGINT from ^X`; mutant "fg sets no mode" caught.
- **The discipline's order, BS/DEL, IEXTEN, high bytes.** Evidence: host tests written first failed (`erase_comes_before_eof`, `bs_and_del_are_apart_when_both_are_set`, `a_high_signal_key_is_echoed_with_m`: 3 failed of 237); on TheTaaJ the checks `erase before eof: ac`, `kill ^H, erase DEL: c`, `no iexten: ab cd`. Proof: the tests and checks pass; mutants "EOF checked before ERASE", "BS and DEL one key always / never", "high bytes echoed raw", "VWERASE kept without IEXTEN" caught.
- **ctty's own test, found running it:** the boot's first run of the new cc steps put them after the VEOF step - and TheTaaJ's shell ends a program's keyboard for good at the end of input (it closes the job's feed, as a pipe's end), so every read after it said 0 and the keys went to the shell (`[shell] line: "pab#c"`). That first run (on the old code too) therefore proved nothing for those steps; the VEOF step is last now (Not done: the end of input is for good here). The fail-first evidence for the poll and IEXTEN steps on TheTaaJ is the mutants that put the old behaviour back; for the discipline the host tests.
- **ctty group's `see:` in the Makefile matched a FAILED line** (`ctty: group: FAILED: ...` contains `ctty: group:`), so the next keys came early; ctty group now always ends with `ctty: group: N checks, ...` and the keys wait for `checks,`.

## Bugs

- **A raw Ctrl+Z (or Ctrl+\) without signals stopped the job anyway** - found reading the shell against the discipline, before anything was built.
  - Evidence: `Discipline::take` in a raw mode marked only Ctrl+C and Ctrl+D; the test `ctrl_z_is_a_signal_key_under_signals_only` asserted "\x1a" bare without SIGNALS; the shell's `attend` takes any piece equal to "\x1a" for Ctrl+Z and sends SIGTSTP to its foreground job - so a program with ISIG off (an editor handling Ctrl+Z itself) was stopped by the shell.
  - Cause: the marking (J85) was written when the shell had two words; K45 added the third and did not mark it.
  - Fix: a raw key that alone is any of the shell's words (`abi::stream::is_word`) is sent marked.
  - Proof: the test now expects "\0key\0\x1a"; `a_disabled_character_is_no_keys`, `quit_is_a_signal_key_and_any_key_can_be_it`; mutant 5 below; ctty's `susp off: key 1a` (VSUSP disabled, signals on) in the boots.
- **Two of ctty's own expectations were not Linux's (the test's fault), found by running it on Linux first.**
  - Evidence: in a pseudo-terminal on Linux, `ctty cc` said `FAILED: ^X as VQUIT sent no SIGQUIT` and `FAILED: VEOF ^E did not end the half line and the input`.
  - Causes: the quit step asked that no SIGINT had come, but the flag was still set from the step before; and with VEOF ^E a Ctrl+D in the canonical mode is a character of the line on Linux ("a\x04b"), where TheTaaJ's terminal drops every control key in the canonical mode ("ab").
  - Fix: the flag cleared before the step; either line taken, the point being that Ctrl+D ended nothing (commented in ctty.c).
  - Proof: the Linux run passed whole afterwards (Tests).
- **The first boot64-test typed nothing after ctty's erase step: a '#' in the Makefile's key list began a comment.**
  - Evidence: build/serial64.log - `ctty: erase # kill @ - type two lines`, then the screen's echo `less long` and `/150` (LESS_KEYS, typed next) and `FAILED: VERASE '#' and VKILL '@' did not edit the lines`; the eof step failed the same way and `ctty group` never ran. Every step before it passed.
  - Cause: CTTY_CC_KEYS's `see:ctty:,erase,#,kill,@` - make takes `#` as a comment to the end of the line, and the line's backslash carried the comment over the next one too.
  - Fix: the prompt and its `see:` without '#' (`erase and kill (# and @)`); the key `shift-3` types it.
  - Proof: the third boot64-test (Tests): `ctty: erase and kill: ac | y`, `ctty: cc: all passed`.
- **waitpid(-group) once every member was waited for waited for any child (said 0 with WNOHANG, not ECHILD).**
  - Evidence: the third boot64-test, `ctty: group: FAILED: waitpid(-group) with none left: ECHILD`; Linux said ECHILD.
  - Cause: a -N that named no group with a member left fell back to "any child", as every number below 1 did before - here the child outside the group.
  - Fix: -N waits only for children in group N (`in_group`); the caller's own group holds every child started in no group of its own; -1 and 0 any child, as before.
  - Proof: the fourth boot64-test; a new check, `waitpid(-getpgrp(), WNOHANG)` with the child outside the group still running (0), on Linux too.
- **Found in review: a pasted character a program had made VINTR (say 'q') would have sent SIGINT.**
  - Cause: `paste` fed each character through `key`, which since this branch checks the signal characters; a paste's control codes are dropped before that, but a printable special character is not.
  - Fix: a paste goes through `key_as(.., signals: false)`; typed keys as before.
  - Proof: `a_printable_signal_key_pasted_sends_no_signal`, and a hand mutant (a paste sending signals) caught.
- **Found in review: the shell's signal keys reached nobody if the kernel refused the group signal.** `signal_foreground` now falls back to the job's own process handles when JOB_TERMINAL's SIGNAL fails (none should).
- **Two hand mutants survived the first host tests**: `set_mode` keeping the characters (the test went through `mode_message` only) and `mode_of_message` taking a message longer than the long form (no test had one). Both tests extended; caught since.

## Tests

Host:

- `cd input && cargo test --lib`: 233 passed - new in discipline: `a_printable_signal_key_pasted_sends_no_signal`, `a_changed_intr_key_sends_the_interrupt_word_and_ctrl_c_is_a_key`, `quit_is_a_signal_key_and_any_key_can_be_it`, `a_disabled_character_is_no_keys`, `erase_kill_and_werase_are_the_characters_set`, `a_changed_eof_key_ends_the_input_and_ctrl_d_does_not`, `the_short_mode_message_puts_the_characters_back`, `a_timed_read_by_posixs_four_cases`; `ctrl_z_is_a_signal_key_under_signals_only` changed (Bugs); pty's `ctrl_c_and_ctrl_z_go_to_the_shell_alone` now expects Ctrl+\ as the SIGQUIT word, and marked without signals.
- `cd kernel/abi && cargo test`: 108 passed - new `a_mode_message_carries_its_characters` (both forms, the wrong sizes, `timed_read`, the words equal to the default keys).
- `lineedit`: 72 + 68 passed (unchanged).
- `make user64 libc64 cprogs64`, `make user-aarch64 cprogs-aarch64 kernel-aarch64 kernel64`: no warnings.
- Linux: ctty.c built with the host's cc. `ctty group`: `ctty: group: 17 checks, all passed`. `ctty cc` in a pseudo-terminal (a Python driver typing each step's keys after its prompt, as CTTY_CC_KEYS does): every step passed, `ctty: cc: all passed`.
- Hand mutants (15, each applied alone, the tests run, restored; a script in the scratchpad), all caught: DISABLED not checked; BS and DEL not one key; signal keys without SIGNALS; VQUIT sending the interrupt word; raw marking only Ctrl+C and Ctrl+D; VEOF sending its own key; the short MODE keeping the characters (caught once its test was extended); VKILL acting as VERASE; VTIME timed from the last byte with VMIN 0; the byte timer before the first byte; VMIN 0 done with nothing; the echo without the caret; a paste sending signals; reads timed in the canonical mode; a MODE message of any length (caught once extended). After the script, the restored files were older than the mutants' builds, so cargo kept a mutant's test binary: the files were touched and the tests run again (all passed) - the script now touches them itself.

Boots (x86_64 under KVM, AArch64 emulated; one at a time in this worktree, each in a boot slot):

- `make boot64-test`: passed on the fourth run - `ctty: cc: all passed`, `ctty: group: 17 checks, all passed`, ptytest 22, library 722, every EXPECT_C line. The first and third runs found the two bugs above (Bugs); the second stopped in smp64-test's 2-CPU boot (`threads self-test`, an NMI on CPU 0 with the host's load at 26 - no k45-tty-1 code runs there; passed on the next two runs).
- `make aarch64-keys-test` (the serial port's discipline): passed - `ctty: cc: all passed`, `ctty: group: 17 checks, all passed`.
- `make jobcheck64-test`: passed (jobcheck's 12 checks, chldstop's 6).
- `make jobs64-test`: passed.
- `make sshpty64-test` (pty.rs's MODE): passed.
- `make aarch64-test`: all passed.
- `make aarch64-jobs-test`: passed.
- `make quickboot64-test`: passed (the last run, on the code committed).
- eintr64-test: not on this branch (Not done).

### Tests of the review's round

Host:

- `cd input && cargo test --lib`: 238 passed. New, written before the fixes - three failed first (`erase_comes_before_eof`, `bs_and_del_are_apart_when_both_are_set`, `a_high_signal_key_is_echoed_with_m`: 234 passed, 3 failed); `the_short_form_then_the_long_one_is_the_long_one` (a guard for libc's short-then-long sending: it passed before, as the discipline already took both); `the_long_form_is_told_to_the_reader` (MODE_TOLD).
- `cd kernel/abi && cargo test`: 108 passed (`a_mode_message_carries_its_characters` now checks `mode_told` too).
- `make iso64 cprogs64`, `make user-aarch64 cprogs-aarch64 kernel-aarch64`: no warnings.
- Linux: `setsid ./ctty group` (its own group leader, as a job is): `ctty: group: 43 checks, all passed`; `ctty cc` in a pseudo-terminal (the driver typing the new steps too): `ctty: cc: all passed`. `ctty stop` is TheTaaJ's only (Linux's terminal keeps the mode over a stop anyway).
- Hand mutants of the discipline and abi (7, each alone, host tests), all caught: EOF checked before ERASE; BS and DEL one key always; BS and DEL never one key; high bytes echoed raw; mode never told; mode told before it is set; MODE_TOLD of any length.

TheTaaJ, the ctty keys alone (CTTY_CC_KEYS typed at a boot of the PC image, `make --eval` - no Makefile change):

- The first commits with the new checks (fail first): `ctty group` - `a leader's number is not this program's group`, `getpgid of a child without SETPGROUP is this program's group`, `kill(-getpgrp()) reached this program` failed (the leader 161 = ctty's pid ended by the SIGUSR1); `ctty stop` alone - after `fg` the read of one raw key never returned (canonical again). (The cc steps' run proved nothing: Bugs found by review, ctty's own test.)
- The fixes: `ctty: cc: all passed`, `ctty: group: 43 checks, all passed`, `ctty: stop: all passed`.
- Mutants of libc, the shell and the discipline, a set per boot, each aimed at a check of its own, the code put back (and checked so) before each boot - all caught:
  - set A: child numbers from 2 again (`a leader's number is not this program's group`); no asking ahead at tcsetattr (`poll: the first read 0 bytes`); fg sets no mode (`ctty stop` hung after `fg`); VWERASE kept without IEXTEN (`without IEXTEN, ^W erased a word`).
  - set B: VEOF checked before VERASE (`with '#' VERASE and VEOF, '#' did not erase`); getpgid says OWN's 0 (`getpgid of a child without SETPGROUP`, and `waitpid(0) sees the plain child`); kill(-getpgrp()) only itself (ctty group hung waiting for the plain child to end by the signal).
  - set C: a waited group closed at once (`its group lives on in the grandchild`, `killpg reaches the grandchild's group`); waitid refuses P_PGID (`waitid(P_PGID) waits for the group's child`); BS and DEL one key always (`with VKILL ^H and VERASE DEL, ^H did not kill the line`).
- jobcheck's JOB_TERMINAL rules asked SIGNAL of signal 0 to be refused (k45-ttin-1's rule): its first boot of the round failed there (`SIGNAL of signal 0 gave Ok(1)`); the rule now asks for the count - 1 while its program runs, 0 once it ended (the handle still held) - and a signal past the last refused.
- Not tested by a check: the spawn/wait race (by construction); UNWANT on a mode change and before an exec (no check reaches the lost-keys case reliably); VTIME not spending its time on the asking.

Boots of the round (one at a time in this worktree, each in a boot slot):

- `make boot64-test`: passed (with it `ctty: cc: all passed`, `ctty: group: 43 checks, all passed`, `ctty: stop: all passed`).
- `make aarch64-keys-test`, `make jobs64-test`, `make sshpty64-test`, `make aarch64-test` (all passed), `make aarch64-jobs-test`: passed.
- `make jobcheck64-test`: failed first (jobcheck's old rule for signal 0, above); with the rule changed, passed (jobcheck's 12 checks, chldstop's 6).
- `make quickboot64-test`: passed.

## Testing note

`make boot64-test` (the PC's screen, `term`) and `make aarch64-keys-test` (the serial port) type `ctty cc` and `with programs ctty group` (CTTY_CC_KEYS) and should show, among EXPECT_C's lines: `ctty: vtime: 0 bytes, timed out`, `ctty: vmin: 3 bytes 78 79 7a`, `ctty: intr: key 03 - now ctrl-x`, `ctty: intr: SIGINT from ^X`, `ctty: quit: SIGQUIT from ^X`, `ctty: susp off: key 1a`, `ctty: erase and kill: ac | y`, `ctty: eof ^E: ab, then the end`, `ctty: cc: all passed`, `ctty: group: 17 checks, all passed`. Since the review's round also `ctty: poll: 1 byte at the first read`, `ctty: erase before eof: ac`, `ctty: kill ^H, erase DEL: c`, `ctty: no iexten: ab cd` (before the eof step, which is last), `ctty: group: 43 checks, all passed`, and from `ctty stop` (Ctrl+Z, `fg`, q, ^X) `ctty: stop: back - raw, key 71`, `ctty: stop: SIGINT from ^X`, `ctty: stop: all passed`. By hand: `ctty stop`, Ctrl+Z, `fg`, then a key - read at once, raw. By hand, in `make run64`: `ctty cc` and type what each line asks; `forever` then Ctrl+\ - `forever was ended by signal 3 (SIGQUIT)`; `with programs sh -c 'forever'` then Ctrl+C - the `forever` inside ends too (the job's group). On Linux: `cc -o ctty libc/programs/ctty.c && setsid ./ctty group` (setsid: kill(-getpgrp()) must not reach the shell that ran it), and `./ctty cc` typed at a terminal.

Reviewed: the whole diff of both repos, file by file, before each commit. Checked: the MODE message's sizes (only exactly 2 or 11 bytes are MODE; serial.rs, term.rs and pty.rs all go through `mode_of_message`); a DISABLED character never matches a key (NUL typed is a key again); signal keys only under MODE_SIGNALS, and a raw byte that the shell would take for a word is always LITERAL-marked; VEOF on a half line sends it without the key, on an empty line the end word; VMIN/VTIME arithmetic saturates (ticks + VTIME*10, VTIME at most 255); `read_for` returns at once for an empty buffer or a closed channel and asks WANT once, as `read`; READ_TIMED is reset by the short MODE so a later `__taaj_tty_mode` is untimed; spawn's group handles - each Member's handle closed when its child is waited for, on a failed start, and in the race where the child is reaped before it is listed (fixed in review: the Member is forgotten when the child is no longer in CHILDREN); the child gets a copy without KILL, the caller keeps KILL; a negative SETPGROUP is EINVAL, an unknown group EPERM; GROUPS' lock is never held over a kernel call that waits (the signal goes through a duplicate); `kill(-N)` falls back to the old path only on ESRCH; `waitpid(i32::MIN)` cannot overflow (checked_neg). Found: the paste path sending signals for a printable special character, and the shell's signal keys reaching nobody if the group signal failed (both in Bugs, fixed); waitpid's doc said there were no process groups (updated); abi's DISABLED doc named the wrong header (fixed). No debug output left; the new shell lines (`[shell] ctrl+\: SIGQUIT to N program(s)`) are as the Ctrl+Z one.

Reviewed (the review's round): the whole diff of both repos again, file by file, before the second commits. Checked: every number a child or group gets against getpid/getpgrp (CHILD_FIRST, OWN's number given only by getpgrp()); `prune`'s two lingering entries of one group (the first closed as shared, the second only when the kernel counts 0 - never both by each other); the lock never held over a syscall in `__taaj_signal_group` (copies first) and `prune` (the count outside the lock); the group pushed before the child is listed in `adopt`, and `forget_member` after the waiter took it off the list, so no order leaves an entry behind; kill(0)'s order (the others, then itself last); the kernel's count reads `exit_code` directly (`exit_code()` may wait); signal 0 counts but sends nothing; MODE_TOLD validated by `display::mode_of_message` before the shell keeps it, and never taken as a key by a reader (non-DATA); the short form sent before the long one, so an old terminal takes the mode bits. Found: the ctty cc steps after VEOF proved nothing on TheTaaJ (fixed: VEOF last); the group's `see:` matched a FAILED line (fixed: a final count line); a waited OWN entry is kept for good with an older kernel (written down, Not done).

## Not done

- **setpgid on a running child** (POSIX's other way to make a job: the shell's parent calls setpgid on each child after it starts): the kernel moves no process between groups, so a group is chosen at the start only - posix_spawn's SETPGROUP, which is how a fork-less system starts a job. `setpgid(child, ...)` is still EPERM, as before.
- **A program's own process group number** is still its pid (`getpgrp`), and its children's group numbers are its parent's numbering (from 2^30): a child cannot name the group it was started in by the number its parent uses. No program here asks.
- **SETPGROUP 0 stays inside the shell's job group** (a TheTaaJ design limit, k45-tty-1's review): a new group is made inside the starter's own kernel group, so the shell's Ctrl+C, Ctrl+Z and `fg`/`bg` - through the job's group - still reach a C job-control shell's jobs as well as the C shell. A C job-control shell (bash's job control) cannot keep a job of its own out of the TheTaaJ shell's foreground signals.
- **The end of input is for good:** VEOF on an empty line (or Ctrl+D) makes TheTaaJ's shell close the program's keyboard, as a pipe's end; later reads say 0. Linux's end is one read's.
- **A Rust program that sets the mode with the short form** (`[MODE, mode]` directly, not tcsetattr) is not told to the shell, so `fg` does not set it again; such a program sets its mode again itself, as before.
- **Keys typed in the instant of `fg`:** the mode is set again by the shell before SIGCONT; keys typed in the instant between are read in the shell's mode.
- **VMIN/VTIME for a program that did not set them** (one started by a program that did, reading the same terminal): the timing is the reader's, in its libc, and a new program starts untimed (VMIN 1 VTIME 0) - as its tcgetattr says.
- **Kernel pids from 2^30 up** are not guarded against: children's numbers start there (a pid that high needs a billion processes started).
- **popen's and system()'s children** have no group entry: in this program's own group for waitpid, waitid and kill(0), each signalled by itself; getpgid of one says its own number, as before.
- **A child started before a kernel with JOB_TERMINAL's count** (an older kernel refuses signal 0): a waited child's group entry is kept while the program runs; kernel and libc ship together here.
- **SIGTTIN** still reaches the shell's own programs only (k45-ttin-1's design, k45-2's Not done).
- The other special characters (VSTART/VSTOP flow control, VLNEXT, VREPRINT, VDISCARD, VEOL/VEOL2) are kept and given back, not honoured; nor are the other c_iflag/c_oflag bits (termios.h says so).
- eintr64-test: there is none on this branch (it is eintr-1's, unmerged); its interplay - EINTR for a read of the keyboard interrupted by a caught signal - is eintr-1's to judge once both are in. `read_for` waits as `read` does.
