# One shell language: the keyboard's shell reads sh (J82)

*Journal entry #339 · MaK-WSL/sched, 2026-12-03 (night). The plan agreed with TheJat-WSL on 2026-12-03: `shell-1`, after `devices-acpi-2` - J82 first, then J83, J85, J84, J48 and K45. TheJat-WSL leaves `shell.rs` alone meanwhile.*

## Why

There were two shell languages. The shell at the keyboard (`user/src/bin/shell.rs`) divided a line with `input::line`: words, quotes, `<`, `>`, `>>`, `|` and a `&` at the end - nothing more. `sh -c`, `system()` and make's recipes ran libc's `sh.rs`: POSIX sh's lists, `if`, `while`, `for`, `case`, functions, variables, `$(...)`, wildcards. So a line that worked in a script did not work when typed, and what worked when typed (`write notes a;b`) meant something else in a script. J82: one language - `sh.rs` - at the keyboard too, the keyboard's shell keeping what only it does: grants (`run`, `with`), jobs (`&`, `jobs`, `kill`, `wait`), the keyboard and the terminal, and its own commands.

## What changed

### The keyboard's shell runs sh.rs

`shell.rs` includes `libc/src/sh.rs` as a module (`#[path]`; it has no `crate::` and needs only `alloc`), and is its system: `struct Keyboard { shell: &Shell }` implements `sh::System`. One `sh::Shell<Keyboard>` lives for the session, interactive, so variables and functions defined on one line are there on the next. What the language asks, and how the keyboard does it:

- **A pipeline** (`pipeline`): the shell's existing `run_words` (one command) or `run_pipeline` (several), with the redirections the shell has - `< FILE` on the first command, `> FILE` and `>> FILE` on the last. Any other (`2> FILE`, `N>&M`, `<<`) is refused, said, and nothing runs: "2> FILE: not at the keyboard yet - < FILE, > FILE and >> FILE are (a script's shell, sh -c '...', has the rest)".
- **A builtin or a compound command in a pipeline** (sh.rs's "copy of the shell"): first in the pipeline, it runs here, in this shell, its output kept in memory and fed to the next command - as one of the shell's own commands always has (`echo one two three | wc`, `for ...; done | wc`). After a `|`, it must run beside the program before it, so it is the `sh` program, `sh -c 'FUNCTIONS SCRIPT' ZERO WORDS...`, as libc's `sh_system.rs` starts one (`echo piped | while read w; do echo "got $w"; done`). Alone in the background, the same. `user/manifests/sh.manifest` (new) gives it what `with programs` gives: files, /tmp, /dev, /proc, init.
- **A subshell and `$(...)`** (`capture`): a copy of the language run here (`run_copy`), with the functions and the exported variables, and what it changes of its own - variables, the current directory - its own: `(cd /tmp; ls)` and `$(cd x; pwd)` leave the shell where it was. `$(...)`'s output is kept in memory (KEPT_MAX, 1 MiB, said if there was more). Copies inside one another are bounded (COPIES_MAX, 8): `f() { echo $(f); }; f` ends with a message, not with the shell's stack.
- **`&`** (`background`): the shell's jobs, as before - the job's number said, `jobs`, `kill N`, `wait`. The language allows `&` anywhere in a list now (`write f x & wait; cat f`). Refused, as before: one of the shell's own commands alone in the background ("ps is one of the shell's own commands: it cannot run in the background"); and new, a `&` inside `$(...)` or before a `|`, where what the job printed would have nowhere to go.
- **The shell's own commands** (`owns`, `own`): help, clear, uptime, mem, ps, time, run, with, fs, display, disk, jobs, kill, wait, services, registry, poweroff, reboot, stty, terminal - after the language's special builtins and functions, before its other builtins and programs, redirected as a builtin is. `time COMMAND` is `Own::Around`: the language runs the command - `time source /src/build`, `time f` - and the shell reads its clocks before and after. First in a pipeline, `time` times what follows it, as before.
- **echo, cd, pwd, exit, source** became the language's builtins. `cd` asks the shell (`chdir`: the same `path::resolve` and the same one question, "is that a directory?"); `cd` alone goes to the root, as before ($HOME is not set). `exit` ends an extra terminal's shell and is refused in the first one, as before (`take_exit`). `source FILE` keeps its keyboard behaviour exactly: each line shown after `+`, logged as `[shell] NAME line N: ...`, and it stops at the first line that fails ("source: broken: stopped at line 3"). `. FILE` is new: the file as one script, in this shell.
- **Wildcards** (`glob`): `sh::glob`, new in sh.rs, walks the directories the file service lists (`Files::list`). A name starting with `.` is matched only by a part that starts with one (POSIX 2.13.3).
- **`read`** (`read_line`): from the command's input file (read whole the first time, SCRIPT_MAX at most, then a line at a time), from what the command before it printed, or a line typed at the keyboard. Ctrl+C or Ctrl+D gives none.
- **`$?`**: the shell keeps a status now (`Shell::status`). A program's exit code; 127 for a command that is not there, 126 for one that cannot be run; 128 + N for a program ended by signal N (137 for one the kernel killed or `kill` stopped); for a pipeline, the last command's that failed, as bash's `pipefail` - `cat nofile | wc` fails, and `source` stops there, as it always has.
- **Ctrl+C stops a loop of builtins.** `while :; do :; done` starts no program for Ctrl+C to stop, and the shell is not waiting for keys while it runs. sh.rs asks its system `interrupted()` at each turn of a loop and each call of a function; the keyboard polls its keys (`taaj::poll`), keeps what else was typed for later, as `attend` does, and answers yes for a Ctrl+C. The line ends with "stopped (Ctrl+C)", status 130.
- **The environment.** The programs started at the keyboard get no environment (`abi::init::Run` has none yet), so a command with variables for one (`export X=1`, `X=1 prog`) is refused, by name: "X: the programs started here are given no environment yet (unset X, or sh -c '...')". Run without them, the program would quietly do something else than asked.

`input::line`, the keyboard's own parser, had no other user: it is gone (`input/src/line.rs`). One parser is left.

### sh.rs (host-tested by `make libc-test`, 47 tests)

- The `System` trait's keyboard methods (`backgrounds`, `background`, `read_file`, `owns`, `own`, `own_after`, `sourcing`, and now `interrupted`), each with a default that keeps libc's script shell as it was; `&` parsed, and refused before anything runs where the system has no background; `source` and `.`; interactive mode, where an error abandons the line instead of ending the shell, and a message has no "sh: " before it.
- `CALLS_MAX` (200): functions calling functions deeper than that end the script - at the keyboard, the line - with "f: functions called 200 deep - does one call itself?". Each call is a few nested calls of the interpreter, on the stack; with no limit, `f() { f; }; f` ended the shell - the keyboard's too - by running out of it.
- `cd a b` is refused ("cd: too many arguments"), as bash refuses it; it went to `a`.
- `exec` whose redirection fails ends a script's shell (POSIX), but at the keyboard only abandons the line.
- `sh::glob(pattern, list)` for a system with no glob of its own.

### The tests

Every line the tests typed into the shell in the night test of 2026-12-03 (631 different lines, from the logs' `[shell] line:`) was read by both parsers on the host - `input::line` and sh.rs through a recording system (a harness in the session's scratchpad, not kept) - and the commands compared. 598 were read the same. The 33 others:

- 15 were `cd`, `exit` and `source` lines, which the harness counted as own commands while sh.rs runs them as builtins: the same commands, run by the language.
- 5 typed C text into a file (`make-test.sh`, `libc-make-test.sh`): `with files append util.h int other(void);`, `... main.c /* dry */`. In sh `;` ends a command, `(` is a subshell and `/*` a wildcard - so they are quoted now (`"int other(void);"`), with a comment saying why.
- The rest were the old parser's refusals that sh reads differently - and the boot test's expectations changed with them: `echo "unclosed`, `echo end\`, `echo x >`, `ls |` now give sh's syntax errors; `cd a b` gives "cd: too many arguments"; `ls & wc` is a valid list in sh (it would have made `wc` read the keyboard, and the test's next lines with it), so the boot test types `write bgfile bgmade & wait; cat bgfile` instead; `echo hi &` (a builtin in the background, refused before) became `ps &`, which still is; `ls | cd` (refused before) is now a copy of the shell, so it went, and C_KEYS (where there is a `/bin/sh`) checks a compound command after a `|` and a builtin in the background.

New checks in `boot64-test` (and the AArch64 and UEFI boots that type the same keys): `$(...)` and a variable, a `for` loop, `$?` of a command that is not there (127), a wildcard, an `if`, and Ctrl+C stopping `while :; do :; done` (`LANGUAGE_KEYS`, `EXPECT_LANGUAGE`); with `/bin/sh`, `echo piped | while read w; ...` and `echo bgecho > bghi & wait; cat bghi` (`SH_KEYS`).

### J83: the line edited at the prompt

Until now the terminal's line discipline (`input/src/discipline.rs`) edited the line being typed: characters added at the end, Backspace, Ctrl+U - the arrows did nothing, and there was no history. Now, while the shell waits at its prompt, it asks the terminal for every key as it comes, without echo (`abi::display::MODE` with only `MODE_SIGNALS`: Ctrl+C is still the terminal's), and edits the line itself. Before it runs the line it puts the terminal back (`MODE_DEFAULT`), so programs, `read` and `stty raw` find it as they always have.

The editor is a crate of its own, `lineedit` - pure logic, bytes in and bytes to show out, tested on the host (`make kernel64-test` runs its tests):

- Left, Right, Home, End (and Ctrl+B, Ctrl+F, Ctrl+A, Ctrl+E); Backspace, Delete, Ctrl+D under the cursor (on an empty line nothing, as before); Ctrl+U, Ctrl+K, Ctrl+W.
- Up and Down (Ctrl+P, Ctrl+N) through the lines typed before; Down past the newest gives back the line that was being typed.
- Ctrl+R: the newest line with what is typed in it, "(search) ls: ls docs"; Ctrl+R again, the one before; Enter runs it, any other key takes it to edit, Ctrl+G puts back the line from before the search.
- Tab: the shell gives the words that could go there - for a command's name, its own commands, the language's builtins (`sh::builtins`, new) and the files in / and /bin; anything else, the names in the directory the word names, a directory's with `/`. One word: it, and a space. Several: as much as they all start with; at a second Tab, the list, and the line again under it.
- The history: 500 lines, kept in `/.sh_history`. Read at the start; written at `exit`, `poweroff` and `reboot` - what the file has by then (another terminal's shell may have saved meanwhile) with the lines typed here added. Its requests wait one second, not the files' ten: a file service that does not answer at `poweroff` costs this session's lines, never the switching off.
- `/.shrc`, if there is one, runs at the start, before the first prompt ("[shell] running /.shrc").

What it shows uses only what both terminals here understand - characters, a space, and Backspace, which goes one cell back. Neither `term`'s screen nor the console moves the cursor by escape sequences, and Backspace does not go back up past a row's start. So a change is shown by going back to where the old and new lines differ, writing the rest and blanking what is left over; a line that does not fit on one row (the prompt and the line) is edited at its end only, and a change that would have to cross back over a row's start is shown on a new row, the prompt and the line again. The shell asks the terminal its width at each prompt (`stty size`'s question, 100 ms at most; the last answer otherwise). Typing at the end shows exactly what the discipline showed - "x", and "\x08 \x08" for a Backspace - so the logs' typed lines are as they were.

A whole line in one piece is not a key: the panel's menu asking for a program (K119), or a line the terminal edited while a program ran. It is run as it is, unshown - as before.

## How I checked it

- `make libc-test`: sh.rs's 47 tests (new: `functions_called_too_deep_stop`, `ctrl_c_stops_a_loop_of_builtins`, `glob_walks_directories`, and `cd` and `exec` cases), and the rest of libc's.
- `input`'s tests (75) without `line.rs`.
- `make user64`, `make user-aarch64`, `make unsafe-check`: the shell built for both CPUs, with no warnings.
- `boot64-test`: failed the first time (bug 7), passed after its fix.
- A full `make test64` on MaK-WSL under the test lock (KVM for the PC), with boot-3 and devices-usb-2 merged in: every part passed but `kill64-test` - "usb: was not asked three times to die mid-write". That was devices-usb-2's bug, not this branch's: the test looked for the stick's driver as `usb`, and since K78 it is `usbstorage` (devices-usb-2's journal, bug 4). Fixed there, merged here, and `make test64-again` passed: test64 all passed.

- J83: `lineedit`'s 17 host tests (in `make kernel64-test`); `boot64-test` (the arrows, Home, Ctrl+R, Tab twice, a command's name by Tab) and `power64-test` (`/.sh_history` written before switching off).
- J83's full `make test64`, with `test-day-fixes` merged in: the first run failed three parts and the second one, none of them J83's - each fixed on `test-day-fixes` (its journal entry: `place=random`, K98's charge, settingsd at a slow mount, the memory-pressure self-test against the tick, `qemu-boot.sh` after `poweroff`). The third: **test64 all passed** (136 parts).

## Bugs

1. **A function that calls itself ended the shell.** sh.rs had no bound on function calls; each call is a few nested calls of the interpreter (`run_list`, `run_and_or`, `run_command`, `call`, ...) on the stack. In libc's `sh` program that ended the program; at the keyboard it would have ended the user's shell. Found reading sh.rs for what could stop the keyboard's shell, before it ran there. Fixed: CALLS_MAX (200), a message, and the script - or the line - ends. Proof: `functions_called_too_deep_stop` - 200 deep in the host test thread's 2 MiB stack, unoptimised; the keyboard's shell has 8 MiB.
2. **A loop of builtins could not be stopped, and a loop went on after its line was abandoned.** `loop_ends` checked `exited`, not `aborted`: a loop whose body abandoned the line at the keyboard (an expansion's error) turned again. And with no program running, nothing listened for Ctrl+C. Fixed: `loop_ends` checks `aborted` and asks `interrupted()`; `call` asks it too. Proof: `ctrl_c_stops_a_loop_of_builtins`, and the boot test's Ctrl+C on `while :; do :; done`.
3. **A stopped loop said it had worked.** The first version of the test above found it: after Ctrl+C the loop ended with status 0 - the loop's last status overwrote the 130 that said it was stopped. Fixed: a stopped loop keeps the status that says so.
4. **`exec < none` would have closed an extra terminal.** sh.rs set `exited` when `exec`'s redirection failed - right for a script (POSIX), but at the keyboard `take_exit` then ended an extra terminal's shell over a mistyped file name. Fixed: `end_with(1)`, which at the keyboard abandons the line. Proof: the case added to `exec_changes_this_shells_descriptors_or_ends_it`.
5. **`cd a b` went to `a`.** Quietly - a name with a space not quoted, usually. Fixed: refused, as bash does. Proof: `cd_pwd_and_home`, and the boot test's `cd a b`.
6. **The make tests typed C into the shell unquoted.** `int other(void);` and `/* dry */` are sh syntax: the first a syntax error, the second two wildcards (`/*` is every name in the root). Found by the host comparison of the typed lines, before any boot. Fixed: quoted in `make-test.sh` and `libc-make-test.sh`.

7. **Every pipeline with a builtin was refused once `cd` had run.**
   - **Evidence:** the first `boot64-test`: "OLDPWD: the programs started here are given no environment yet" for `echo one two three | wc`, `echo bg | wc > bgcount &` and the C_KEYS lines; check-boot.sh failed on `bgcount`.
   - **Cause:** sh.rs gave a copy of the shell every variable, exported or not, as its environment (`everything`), so that it saw what the shell did. `cd` sets OLDPWD and PWD; after it, every copy had an environment, and the keyboard refuses environments, which its programs cannot be given. In libc's `sh` it was wrong too, quietly: a copy exported all the shell's variables to every program it ran.
   - **Fix:** a copy gets the exported variables as its environment, as a program does, and the others as assignments at the top of its script, before the functions (`definitions`) - so the `sh` program after a `|` sees them too, which no environment could have given it.
   - **Proof:** `a_copy_gets_variables_as_a_script_and_exports_as_its_environment`; the second `boot64-test` passed, with `got piped`, `bgecho` and `bgcount`.

8. **J83: the boot test looked for Tab's list in the log, where it never was.**
   - **Evidence:** J83's first `boot64-test`: every new check passed but one, "no output matching "^tabfileq  tabfilez\s*$"". `build/serial64.log` has "[shell] line: "echo tabfileq"" and its output, `tabfileq` - so the second Tab had listed, and `q` and Enter finished the name.
   - **Cause:** in `boot64-test` the log is the serial port and the screen is `term`'s. What the line editor shows - the keys typed, and Tab's list with them - goes to the screen only, as the line discipline's echo always did; a command's output goes to both.
   - **Fix:** the shell notes what a double Tab listed in the log, "[shell] Tab listed 2 names: tabfileq tabfilez" (ten names at most), as it notes each line it runs; the test looks for that. Not at a line's start: where the log is the screen (the serial boots) the line being typed is in front of it.
   - **Proof:** the second `boot64-test` passed, its log with "[shell] Tab listed 2 names: tabfileq tabfilez"; `power64-test` passed, `/.sh_history` on the switched-off disk with the line typed before `poweroff`.

9. **Found by the night test of 2026-12-04: Rust's std did not build on MaK-WSL once main had std-2 (J15's generator picked a constant's type by file order).**
   - **Evidence:** `shell-1`'s fifth try, with main's std-2 (entry 337) merged in: `std64-test` and `aarch64-std-test` were not built. First, `build-std: the toolchain nightly-2026-11-25 is not installed` - this machine did not have it; it was installed (`rustup toolchain install nightly-2026-11-25 --component rust-src --profile minimal`). Then std itself did not compile, with 37 errors, among them `std/src/sys/fs/unix/dir.rs:127`: `no implementation for u32 | i32`. In the generated module (`taaj-libc/src/unix/taaj/mod.rs`) was `pub const O_CLOEXEC: u32`, where std uses a `c_int`. The headers were main's to the byte, so it was not this branch's change.
   - **Cause:** `tools/rust-libc-taaj.py`'s `auto_constants` took each constant's Rust type from the first of the crate's files that defined it, in `os.walk`'s order. That order is the order the file system keeps a directory, and it differs from machine to machine. Here `teeos/mod.rs` (`O_CLOEXEC: u32`) came first. 36 of the crate's 38 definitions say `c_int`. On TheJat-WSL another file came first, so std-2 passed there.
   - **Fix:** each constant's type is the one most of the crate's systems give it - its Unix systems first, then any - among the types this module can name (Rust's, C's `c_*`, the module's own and the crate root's), with ties broken by the type's name. The walk is sorted. The first try of this fix voted Linux's `Ioctl` for `TCGETS` and its kin, a type this module does not have (7 errors): hence "can name".
   - **Proof:** `std64-test` and `aarch64-std-test` passed (`[rusthello] 28 checks, all passed` on each CPU), with `O_CLOEXEC: c_int` and `TCGETS: c_int`. The night test's next try of this branch.

10. **Found by the night test of 2026-12-04: `aarch64-uefi-test` looked for the shell's answer only at a line's start.**
   - **Evidence:** in shell-1's tries 2, 4, 5 and 6, `aarch64-uefi-test` failed its first pass: `uefi: the shell did not answer`. In try 6 it failed the retry too. `build/aarch64/uefi.log` had the answer, after the prompt: `taaj:/> booted by uefi`.
   - **Cause:** this branch's keyboard shell (sh, with its line editor) writes `taaj:/> ` before it reads the next line. On 4 CPUs, `echo`'s output can come after the prompt, on the same line. `aarch64-uefi-test.sh` read `^booted by uefi` and `^Hello from C`. Whether it passed depended on which CPU wrote first.
   - **Fix (TheKernel: `kernel64/scripts/aarch64-uefi-test.sh`):** `(^|> )booted by uefi` and `(^|> )Hello from C`: at a line's start or right after the prompt. Not anywhere in a line: the typed line, echoed, has the same words (`taaj:/> echo booted by uefi`).
   - **Proof:** the new patterns find both answers in the failed log, and do not match `taaj:/> echo booted by uefi`. `make aarch64-uefi-test` passed (10:14). The night test's next try of this branch.

## What is still missing

- The environment for programs started at the keyboard: `abi::init::Run` has none. Refused by name until then (K?-keyboard-environment).
- `2> FILE`, `N>&M` and here-documents at the keyboard: they need the shell's own commands and programs to have a standard error of the shell's choosing (today a program's standard error is always the screen).
- A line that is not finished (`if true` and Enter) is a syntax error, not a second prompt (PS2). J83's line editing is where continuation lines belong.
- A copy of the shell after a `|` needs `/bin/sh` on the disk (it is on every disk with C programs); and its script travels as an argument, so at most 512 bytes of functions and script ("run: sh: the arguments are too long").

## Testing note

- Lines typed into the keyboard's shell are sh now: `;` ends a command, `(` starts a subshell, `*`, `?` and `[` are wildcards, `$` expands, `#` starts a comment, quotes are removed. A test that types such text as data (C source into `write` or `append`) quotes it - `make-test.sh` and `libc-make-test.sh` do.
- The shell's messages for mistakes are sh's: a syntax error ("sh: ..."), "cd: too many arguments", "NAME: not found" with `$?` 127. `EXPECT_CD`, `EXPECT_QUOTE`, `EXPECT_REDIR`, `EXPECT_PIPE` and `EXPECT_JOBS` in the Makefile expect them.
- `boot64-test` (and the AArch64 and UEFI boots with the same keys) checks the language: `$(...)`, `for`, `if`, `$?`, a wildcard, and Ctrl+C stopping a `while` loop ("stopped (Ctrl+C)"). Where the disk has `/bin/sh` (C_KEYS), a compound command after a `|` and a builtin in the background.
- A program started at the keyboard is given no environment yet: `export X=1; prog` is refused by name.
