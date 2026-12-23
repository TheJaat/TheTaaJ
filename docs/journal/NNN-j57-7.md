# Exec that keeps the pid, step 7: the keyboard handed on by an exec (j57-7)

*Journal entry #NNN · J57's last part (milestone M4). Written on MaK-WSL/sched, 2026-12-21. On sigqueue-1 (102f2b001, its kernel half; not on its libc commit, which waits for TheJat-WSL's review). TheTaaJ only: libc's `spawn.rs` (the exec's `hand_down`, the start request's KEYBOARD flag), `cexec` (a new `typed` mode) and the C programs' boot test. TheKernel unchanged (d5d01bb). **Needs two lines in init.rs (TheJat-WSL's), proposed below and not committed here, and then one line in libc:** without them the exec'd program still starts with no input, as before, and boot64-test's new `cexec typed (kept)` and `cexec: N checks, all passed, after a pipe` lines fail. (The branch is `j57-7`: `j57-6` is already entry 402.)*

## Why

J57's row had one part left: "the console's keyboard as standard input is not handed on (EPERM: typed lines go to whoever asked for them), and the new program starts with no input, as with `posix_spawn` (entry 401)". So a C program run at the shell that `exec`s another - a wrapper script's `exec prog`, a launcher, `env PROG` - left the new program unable to read what the person types. On Unix the terminal stays on descriptor 0 across an exec. Searched first: nothing since entry 401 has done it (`git log --all --grep`, the journals after 401, origin's branches; `j57-6` is init reading the EXEC flag, entry 402).

### How the keyboard reaches a program today

- The shell starts a program in the foreground with no other input by making a channel, keeping one end (the job's `feed`) and sending the other to init as STDIN, with the flag `abi::startup::KEYBOARD` (shell.rs, `start`).
- init gives that channel to the program cut down to **RECEIVE | SEND** (init.rs, `serve_request`): to read lines, and to send `stream::WANT` up the same channel before it waits. Only on WANT does the shell send it the next line typed (`attend`, `Source::Asking`). That is what "typed lines go to whoever asked for them" means: a line typed while nobody asks stays the shell's next command.
- Every other input (a pipe, a file) init gives with **RECEIVE | DELEGABLE** (DUPLICATE | TRANSFER), so that a program can hand it on (journal 079). The keyboard was left out then, when only `posix_spawn` handed things on.
- libc's exec (entry 401) hands on copies, so that a failed exec leaves the caller whole: `standard_for` with `dup2(0, 0)` makes a copy of standard input with `taaj::duplicate`. On the keyboard's handle, which has no DUPLICATE, the kernel says AccessDenied - the "EPERM" of the row - and `standard_for` then starts the program without an input. That is the whole cause: a right check, not a missing path.

### The design

The exec keeps the pid, and the shell tracks the job by its process: the shell's end of the channel (the job's `feed`) stays exactly where it was. So the next self only needs a copy of the same channel and the KEYBOARD flag; it then asks the same shell for its lines, as any program at the keyboard does. Nothing in the shell or the kernel changes.

1. **libc (`spawn.rs`, MaK-WSL's): built here.**
   - `Exec::hand_down`: if descriptor 0 is still this program's own input (not closed, not moved by dup2, not marked close-on-exec) and that input is the keyboard (`keyboard_on_0`), the copy is made with RECEIVE | SEND | DUPLICATE | TRANSFER (`keyboard_copy`), and the `Standard` handed down says `keyboard`.
   - `ask_init` sets `abi::startup::KEYBOARD` in the request's flags for such an input. init already accepts the flag from any asker (it says what the input is, it gives no right) and gives the input RECEIVE | SEND with it.
   - If the copy is refused (today's init), the next self starts with no input, exactly as before: the fallback is `standard_for(&[])`, which never touches the bytes `taaj::Input` holds.
   - `posix_spawn`, `system` and `popen` still give a started child no keyboard: `standard_for` leaves it out of the table, and now also refuses it when an action names descriptor 0 by number (Bugs, 2). `keyboard` is only ever set by the exec.
2. **init (`init.rs`, TheJat-WSL's): two lines in `serve_request`, committed here with TheJat-WSL's yes (mail 351, 2026-12-21).**
   - **P1, the keyboard input with DELEGABLE**, as every other input already has:

     ```
     -            STDIN if flags & flag != 0 && flags & KEYBOARD != 0 => passed.next().map(|handle| (handle, RECEIVE | SEND)),
     +            STDIN if flags & flag != 0 && flags & KEYBOARD != 0 => passed.next().map(|handle| (handle, RECEIVE | SEND | DELEGABLE)),
     ```

     (and its comment: "An input that is the keyboard is also sent on: the program asks for each line (abi::stream::WANT) - and may be handed on, as the others: libc's exec gives it to the program's next self (J57).")
   - **P2, no group for an exec** (Bugs, 3: an exec's request has one handle too many):

     ```
     -    if let Some(group) = asked_group.or_else(|| group_for(run.name, true)) {
     +    if let Some(group) = asked_group.or_else(|| if run.is_exec() { None } else { group_for(run.name, true) }) {
     ```

     (comment: "An exec's next self stays in its asker's family whatever is handed over - the kernel puts it there (process.rs, `prepare`) - so none is made for it.")
3. **libc, after P2 (committed with it; unsafe without it):** `ask_init` makes and sends no group for an exec - `if let Some(group) = (!exec).then(|| taaj::sched_group_create(None).ok()).flatten()`. Before P2 this would make init hand the exec'd program a fresh group among the sessions, outside its own family (K100's share), so it waits for P2 and goes in the same merge.

### The handles in an exec's request

A message carries at most 8 handles (`abi::MESSAGE_HANDLES_MAX`). An exec's request, with a standard input and the descriptors' channel, needs 9 (Bugs, 3) - so handing on the keyboard, the common case, would have broken every exec of a program with a descriptor from 3 up open. The handle not needed is the group: for an exec the kernel decides the group itself. Hence P2 and libc's line.

### The security model, kept

- **The right is the handle.** Only a program holding the keyboard channel can copy it; libc never makes one from nothing. KEYBOARD is a flag that says what an input is; init gives no right for it, and a program setting it on a channel of its own gets its own channel back. A program without the keyboard that execs hands none on (the new test's `close` and `cloexec` cases, and the pipe case: `a terminal 0`).
- **After the exec the old image has none.** The kernel closes every handle of the old program at the swap (`close_all_handles`, entry 400), so one reader of the job's channel goes and one comes.
- **A failed exec leaves the caller as it was** (entry 401's second rule): the copy goes to init with the request and is closed with it; the caller's own handle is never moved. That is why the right needed is DUPLICATE as well as TRANSFER: with TRANSFER alone, the handle itself would go to init and be lost if init refused.
**Why DELEGABLE on the keyboard is safe (TheJat-WSL's review, mail 351).** P1 moves "the keyboard is never handed on" from the kernel's rights check to libc's choice: any holder can now copy it with the raw calls. What bounds that is the shell: it feeds the keyboard only to the foreground job (shell.rs, `job.number != 0` skipped) and closes its end when the job ends. A copy kept by a child the program started only ever sees the channel closed - it cannot read lines typed later for another program. While the program runs, a copy is no more than the program forwarding the lines itself.

- **What DELEGABLE adds.** A program at the keyboard could already read every line the shell gives its job and pass it to anyone (through a pipe). With DELEGABLE it can also give a copy of the channel to a program it starts by hand (raw `taaj` calls; libc's posix_spawn does not). That copy reaches only lines the shell sends to this job, and only while the job runs: when the job ends the shell closes its end (`attend`, PeerClosed for every copy). No other job's lines, and none of the shell's own (a password typed at the prompt), ever go down that channel.
- **The other way considered:** the kernel carrying descriptor 0 itself across the swap (a fourth PROCESS_EXEC argument, moved into the prepared table at the STDIN place), which would keep the keyboard non-delegable. It means the kernel reordering startup handles that init laid out, and setting startup flags itself - much more code in the kernel for the same result to the shell. Not taken; written down in case TheJat-WSL prefers it to the init line.

## What changed

- **`libc/src/spawn.rs`**:
  - `Standard` has `keyboard: bool`: its input is this program's keyboard. Only `Exec::hand_down` sets it.
  - `keyboard_on_0()` and `keyboard_copy()` (above), with comments on why: the right is the handle; the bytes `taaj::Input` holds of a line taken and not read are lost with the program, as a stdio buffer's are on Unix.
  - `Exec::hand_down`: the keyboard first; then descriptor 0 marked close-on-exec handed on as nothing (Bugs, 1); then any other input as before.
  - `standard_for`'s `copy`: this program's keyboard is never copied there (Bugs, 2).
  - `ask_init`: KEYBOARD in the flags for a keyboard input.
  - The module's doc: "a started program gets no keyboard, and an exec's next self gets this program's" (it said a file action could hand one on, which never worked: the copy was refused).
- **`libc/programs/cexec.c`**: `cexec typed [kept|close|cloexec]` leaves descriptor 0, closes it or marks it close-on-exec, tries a failed exec (descriptor 0 and isatty must be as they were), then execs itself as `cexec typed-after MODE ok`, which prints `cexec typed (MODE): a terminal N, read: LINE` or `... no input`.
- **`cexec`'s own line** says `, after a pipe` when its input was not a terminal.
- **Makefile**: C_KEYS types, after `cexec`, `echo piped | cexec` (EXPECT_C: `cexec: N checks, all passed, after a pipe` - Bugs, 3), `cexec typed` then `hello keys`, `cexec typed close`, `cexec typed cloexec`, `echo piped | cexec typed` and `echo piped | cexec typed cloexec`; EXPECT_C wants
  - `cexec typed (kept): a terminal 1, read: hello keys` - the keyboard handed on, the line typed next read by the next self;
  - `cexec typed (close): a terminal 0, no input` and `(cloexec)` the same - none handed on (were it handed on, the next self would read the next command typed as its line, and the line would differ: mutation M3 below);
  - `cexec typed (kept after a pipe): a terminal 0, read: piped` - a pipe is still handed on, and not as a keyboard;
  - `cexec typed (cloexec after a pipe): a terminal 0, no input` - a close-on-exec pipe is not handed on (Bugs, 1).
- **docs/c-programs.md**: the exec keeps the keyboard as standard input.

## Bugs

Three, all in libc's exec as entry 401 left it, and all hidden until now because the keyboard's handle could not be copied. Found by the new test's boots with init's P1 in, as a trial (boot64-test, KVM).

1. **Standard input marked close-on-exec was handed on anyway.**
   - Evidence: `cexec typed cloexec` (0 marked FD_CLOEXEC, then the exec) hung: the next self printed nothing, the test's next keys reached it, and the boot test's Ctrl+C ended it (`[process] 354 "cexec" ended by signal 2 (SIGINT)`, `cexec was stopped`). The boot then failed on a later check (`no output matching "^cat was stopped"`), the keys out of step.
   - Cause: `Exec::hand_down` asks `standard_for` for `dup2(0, 0)`, to hand on this program's own input, which `standard_for`'s table leaves out for a spawn. A dup2 action puts its target in the table unmarked - right for posix_spawn, where POSIX's dup2 action clears FD_CLOEXEC - so the exec ignored the mark on 0. Not only the keyboard: a pipe or file on 0 marked close-on-exec went to the next self too (mutation M1 below shows it: `cexec typed (cloexec after a pipe): a terminal 0, read: piped`).
   - Fix: `hand_down` checks the mark on 0 first, and with it hands on no input (`standard_for(&[])`, whose table drops close-on-exec descriptors).
   - Proof: with the fix, `(cloexec)` and `(cloexec after a pipe)` both say `a terminal 0, no input`; without it (M1) the pipe case reads `piped`.
2. **A keyboard copy without the KEYBOARD flag would have waited for ever.**
   - Evidence: the same hang - the copy went down as a plain input (RECEIVE, no `startup::KEYBOARD`), so the next self waited for lines without asking (stream::WANT), and the shell sends none unasked.
   - Cause: `standard_for`'s `copy` duplicated this program's input whenever an action named descriptor 0 by number (the exec's dup2, or a C program's `posix_spawn_file_actions_adddup2(0, ...)`), relying on the copy being refused for a keyboard. With init's line, it no longer is.
   - Fix: `copy` never copies this program's keyboard (`Ok(None)`, as the refusal gave): a spawned child keeps getting no input, as before, and only `Exec::hand_down` hands the keyboard on, with the flag.
   - Proof: mutation M1 below (fix 1 taken out) sends `(cloexec)` down that path again, and with fix 2 it says `a terminal 0, no input` instead of hanging. posix_spawn's behaviour is otherwise unchanged (boot64-test's other C programs, `cask`'s typed lines among them). No test spawns a child with `adddup2(0, ...)` of a keyboard: What is still missing.

3. **An exec's request can carry one handle more than a message holds (EIO).**
   - Evidence: with P1 in, plain `cexec` (run at the keyboard, a pipe's end open as descriptor 4) said `cexec: the exec of itself failed: the file service or the disk failed` in boot64-test and in aarch64-keys-test, every time; and without P1, on this branch as committed (and so on sigqueue-1), `echo piped | cexec` says the same (a short boot typing only the new test's lines).
   - Cause: `abi::MESSAGE_HANDLES_MAX` is 8, and an exec's request to init carries the image, standard output, the registry, standard input, standard error, the descriptors' channel, a group, the ticket and the reply's channel: 9. The send is refused before init sees it (`call_reply`, not sent), and libc says EIO. Any exec with a standard input (a pipe, a file - or now the keyboard) and a descriptor from 3 up open fails. entry 401's cexec never met it: its input was the keyboard, which was not handed on.
   - Fix (proposed, P2 and libc's line above): no group in an exec's request. The kernel ignores it anyway: `process::prepare` puts an exec's next self beside its asker's group (`requester.sched_group().sibling()`), whatever group came, so the group libc makes for an exec is never used for the placement. Not libc's alone to drop: without P2 init makes the program one among the sessions instead.
   - Proof: with P1, P2 and libc's line in (trial, uncommitted), `cexec` and `echo piped | cexec` both say `cexec: 23 checks, all passed` (the second `..., after a pipe`), in the short boot and in the full tests below.

One more, found by reading and not fixed here (What is still missing): a pipe or file as standard input of which this program has already taken bytes and not read them is handed on through a forwarding thread (`forwarded`, git-ssh-1). An exec ends that thread at the swap (the kernel ends every other thread of the old program), so the next self would get the held bytes and then an early end of input. Found by reading; no test hits it (the new test's pipe case reads nothing before the exec).

## Tests

All on MaK-WSL under KVM, each boot alone under the test lock.

**Before** (this branch's libc and test, init as it is - the same as sigqueue-1 for the keyboard): boot64-test failed on exactly one line, `no output matching "^cexec typed \(kept\): a terminal 1, read: hello keys"`. The log: `cexec typed (kept): a terminal 0, no input`, then `[shell] line: "hello keys"` - the line typed for the next self went to the shell as a command. The other new cases passed (`close`, `cloexec`: `a terminal 0, no input`; the pipe: `read: piped`), as did `cexec: 23 checks, all passed`. A short boot of the committed state (only the new test's lines typed) shows the same, and `echo piped | cexec`: `the exec of itself failed: the file service or the disk failed` (Bugs, 3).

**After** (the committed libc, with P1, P2 and libc's group line put in as a trial, uncommitted):
- `make boot64-test`: **passed** (with smp64-test before it). The new lines: `cexec: 23 checks, all passed`, `cexec: 23 checks, all passed, after a pipe`, `cexec typed (kept): a terminal 1, read: hello keys` (the typed line echoed by the terminal just before it), `cexec typed (close): a terminal 0, no input`, `cexec typed (cloexec): a terminal 0, no input`, `cexec typed (kept after a pipe): a terminal 0, read: piped`, `cexec typed (cloexec after a pipe): a terminal 0, no input`. The rest unchanged: library 691 checks, crypto 111, disk check 10, every C program's line.
- `make aarch64-keys-test` (the same typed session on AArch64, at its serial port): **passed**.

**Mutations** (each a short boot typing only the new lines, with the trial init; every one caught):
- M1, `hand_down`'s close-on-exec check taken out: `cexec typed (cloexec after a pipe): a terminal 0, read: piped` - the close-on-exec pipe handed on (Bugs, 1). The keyboard's `(cloexec)` case still says `no input`: fix 2 holds on its own.
- M2, both fixes out (the first trial boot): `cexec typed cloexec` hung until the boot test's Ctrl+C (Bugs, 1 and 2).
- M3, `keyboard_on_0` not looking at close-on-exec: `cexec typed (cloexec): a terminal 1, read: echo piped | cexec typed` - the next command typed taken by a program that was not to have the keyboard.
- M4, no KEYBOARD flag sent: `cexec typed` (kept) hung, waiting for a line it never asked for; nothing after it ran.

**The committed state, without the trial:**
- `make cprogs64` and `make cprogs-aarch64`: 0 warnings (libc's Rust part, signal.c, cexec.c with `-Wall -Wextra -Werror`).
- `make libc-test`: passed.
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, and with `--target aarch64-unknown-none`: 0 warnings.
- `make aarch64-test`: all passed.
- The kernel is unchanged (d5d01bb): no kernel host tests needed.

## What is still missing

- **A test of `posix_spawn_file_actions_adddup2(0, ...)` with a keyboard** (Bugs, 2's path for a spawn): none yet.
- **Bytes of a typed line taken and not yet read** (a `read(0, buf, 1)` of "abc\n") are lost at an exec. On Unix the terminal would keep them for the next program. Here they are in `taaj::Input`, this program's memory; they could be handed on only by a forwarder, which an exec ends.
- **The forwarder and the exec** (Bugs): a pipe input with held bytes, exec'd, loses the rest of the pipe. The fix is to hand the held bytes on without a thread at an exec (in the descriptors channel, or a pipe filled before the swap when they fit) - spawn.rs, a step of its own.
- **`fork`** is still ENOSYS (not J57).
- **The J57 row in docs/lanes.md** (the `libc` lane's table, TheJat-WSL's) still says "Left: the console's keyboard handed on": theirs to change.

## The goals

Unix's exec as programs expect it: the terminal is still standard input after an exec, so a wrapper that execs its program leaves it able to read the person typing. It keeps the shell's rule that typed lines go only to whoever asks, the capability rule that a right is a handle and only its holder hands it on, and entry 401's rule that a failed exec changes nothing. No kernel change, no protocol change: one right in init, given as every other input already has it, and one group init no longer makes for an exec, which the kernel never used.

## Testing note

How a person checks it: boot TheTaaJ (`make run64`), and at the shell type `cexec typed`, then a line - `hello keys` - and Enter. The program has exec'd itself (same pid) before reading, and says `cexec typed (kept): a terminal 1, read: hello keys`. `cexec typed close` and `cexec typed cloexec` say `a terminal 0, no input` and the next line typed is the shell's again; `echo piped | cexec typed` says `(kept after a pipe): a terminal 0, read: piped`; `echo piped | cexec` says `cexec: 23 checks, all passed, after a pipe`.


The automatic boots that run it: `boot64-test` and `aarch64-keys-test` (the C programs' typed session, C_KEYS / EXPECT_C).
