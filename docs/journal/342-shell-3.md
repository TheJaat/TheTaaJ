# A pager, and help a command at a time (J48)

*Journal entry #342 · MaK-WSL/sched, 2026-12-04. Branch `shell-3`, after `shell-2` (J85, whose raw mode the pager stands on). Item J48 of `docs/items/thejat-vm.md` (J91's last part).*

## Why

`help` had grown to 52 lines: on a 31-row screen its top scrolled away before it could be read - the item's note, "`help` is at the screen's limit". And there was no way to read a file longer than the screen but `cat` and the scroll-back.

## What changed

Two answers, as the item asks:

- **`help` lists the names** - every command, and the language's words (`if`, `|`, `&&`, `$?` ...), as many to a row as the terminal is wide - **and `help NAME` shows what there is on NAME** (`help disk`: its five forms). The text is the old one, cut into a table of entries (`HELP` in `shell.rs`), each found by its names. An unknown name: "help: nothing on NAME", status 1, as bash's `help` fails.
- **`less FILE`** (`libc/programs/less.c`, on every disk with C programs): a file a screen at a time - Space, f, PgDn on; b, PgUp back; Enter, j, Down a line on; k, Up a line back; g, Home the start; G, End the end; `/TEXT` Enter the next line with TEXT, `n` and `N` the next and the one before; `h` the keys; q or Ctrl+C done. It sets the terminal raw (J85: no ICANON, ECHO or ISIG) and puts it back.

Neither of TheTaaJ's terminals moves the cursor by escape sequences, so `less` draws each screen whole after a form feed (which clears `term`'s screen), breaks long lines itself a column short of the width (never left to the terminal's wrapping, so it knows how many rows each line takes), and edits the search on the status line with Backspace, as the line editor does. Where nobody can page - standard output not the terminal, or standard input not the keyboard (keys come only through standard input here; there is no `/dev/tty`) - it copies the text out whole, as `more` does; so `COMMAND | less` prints everything.

## How I checked it

On the host first: `less.c` built for Linux with AddressSanitizer and UndefinedBehaviorSanitizer, driven in a pseudo-terminal by a script (10 rows, 40 columns) - each key and the status line after it: Space twice (lines 10-18, 19-27 of 300), b, Enter, k, G ("lines 292-300 of 300 (END)"), g, `/150` Enter ("lines 150-158"), n and N ("not found below", "above"), h, an unknown key, q - exit 0, no sanitizer report. An empty file ("empty (END)"), a tab and a control code (shown as eight columns and "^A"), a file without a last "\n", a 500-character line on 12 columns (broken into rows of 11, the screen's first line cut at its foot), output into a pipe (the file copied), standard input a pipe (copied), a missing file (exit 1), a bad option (usage, exit 2).

On MaK-WSL, under the test lock:

| Test | Result |
|---|---|
| `make user64`, `user-aarch64`, `unsafe-check` | built for both CPUs, no warnings |
| `boot64-test` | failed the first time (bug 1); passed after its fix: "less: long: lines 1-30 of 300", "lines 150-179" after `/150`, "lines 271-300 of 300 (END)" after G; `help less` and `help nosuch` as expected |
| `aarch64-tcc-test` | passed: `less.c` built by tcc on AArch64 |
| `make test64` | **all passed** (136 parts) |

## Bugs

1. **`less long` was refused the file.**
   - **Evidence:** the first `boot64-test`: "no output matching "less: long: lines 1-[0-9]+ of 300""; the log has "less: long: this program was not given that (the files, or a port below 1024)".
   - **Cause:** a program started at the keyboard is given the files only if its manifest says so (K105, `user/manifests/NAME.manifest`), and `less` had none.
   - **Fix:** `user/manifests/less.manifest`: the files through the read-only channel, as `cat`'s - a pager only reads.
   - **Proof:** the second `boot64-test` passed, with the three status lines.

## What is still missing

- `COMMAND | less` cannot page: keys come to a program only through its standard input, which is the pipe. A terminal device a program can open beside its input (`/dev/tty`) - with K44's pseudo-terminals - would let it.
- Wide characters (CJK) are counted as one column: a line of them is broken late, and may wrap on the terminal.
- No `-N` (line numbers), `-S` (chopped lines), several files, or a search backwards with `?`.

## Found by the night test (2026-12-05)

Not this branch's code: the night runner's tree lost the host's LLVM 23.

- **Evidence:** `shell-3`'s first try stopped after 1 second. `make test64` began building LLVM 23 for the host again, and `CMake Error: The source directory ".../host-tools/llvm-project-23.1.5.src/llvm" does not appear to contain CMakeLists.txt`. The LLVM built 25 minutes before, for `shell-2`'s run, was gone, and so were most of `host-tools/`'s files.
- **Cause:** llvm-23b (entry 340) put `/host-tools/` in main's `.gitignore`. None of the nine branches left in the queue have that line: they were cut before it. Before each branch, the runner checks it out and runs `git clean -fdq`. With the branch's `.gitignore`, `host-tools/` was untracked, not ignored, so it was deleted. Every older branch would have cost a new LLVM build.
- **Fix (this machine, no commit):** `/host-tools/` in the night tree's `info/exclude`, which `git clean` obeys too. It is the shared `.git/info/exclude` of `~/projects/TheTaaJ`'s worktrees. A scratch repository showed `git clean -fdq` keeping an excluded file. LLVM 23 was built again, once. For the runner (`ci`'s): `git clean` could keep `host-tools/` whatever the branch says.
- **Proof:** this branch's next try, and the branches after it, find LLVM 23 built.

## Found by the night test (2026-12-05): the boot tests' disk was full

- **Evidence:** `shell-3`'s second try: `boot64-test` and `boot64-uefi-test` failed. `clib: FAILED: a file in the new directory`, then `truncate`, `st_mtime` and `utimensat`, every file check. `"typed" does not hold the line typed to cat`. The disk said `TaajFS on the disk, 291 of 3072 blocks free` at boot and `34 of 3072` when clib ran.
- **Cause:** the boot tests' disk is 12 MiB (3072 blocks). With main alone (`shell-2`'s run that afternoon) it already started with 325 blocks free and ended with 53. This branch's `less` and help pages took 34 more, and the session's writes found no room.
- **Fix (Makefile):** `BOOT_TEST_DISK_BLOCKS = 4096`, 16 MiB, for the three boot tests that run the long session (`boot64-test`, `boot64-uefi-test`, AArch64's `aarch64-test-disk`). `EXPECT_DISK`'s size line is worked out from it (`32768 sectors of 512 bytes (16384 KiB)`). Every other test disk stays 12 MiB (`TEST_DISK_BLOCKS`), because the ahci, nvme, usb and aarch64-pci tests check that size.
- **Proof:** `make boot64-test aarch64-test` passed (16:36), with `1374 of 4096 blocks free` at boot. The night test's next try.

## Found by the night test (2026-12-05): no room for rusthello

- **Evidence:** `shell-3`'s second and third tries: `std64-test` failed with `put: no free blocks` and `FAIL: cannot put rusthello on the disk`. That is the step that copies `rusthello-x86_64` (1.1 MiB) onto the test disk before the boot. `aarch64-std-test` passed.
- **Cause:** the same full 12 MiB disk. `std64-test` (std-2, from main) makes the usual test disk with every program on it and then adds rusthello. Main left just enough room; this branch's `less` and help pages left too little.
- **Fix (Makefile):** `std64-test` and `aarch64-std-test` use `BOOT_TEST_DISK_BLOCKS` (16 MiB) too. The AArch64 disk still had room, but it holds the same programs and will run out next. `std-test.sh` does not check the disk's size. This is in std-2's test rules (TheJat-WSL's Era 9), so it is noted for TheJat-WSL in who-does-what.
- **Proof:** `make std64-test aarch64-std-test` passed (17:19): `[rusthello] 28 checks, all passed` on both. The night test's next try.

The same night test's `aarch64-test` failed once on `a53`'s timer line: `10 interrupts in 86 ms (expected 100)`. The check needs 90 to 299 ms. Every other boot in that run gave 96 to 100, and the retry ran it again. That is a host stall in an emulated (TCG) boot, not this branch.

## Found by the night test (2026-12-05): lossy64-test, not this branch (for TheJat-WSL's `network`)

- **Evidence:** `shell-3`'s fourth try failed `lossy64-test` twice, on the first run and the retry: `host: 2 of 3 fetches whole`. In the guest's log, `httpd: 10.0.2.2 sent no request` comes before the two `GET /big.bin` that were served. The test also failed in `shell-1`'s second try and `shell-2`'s first, in the night test of 2026-12-04, so main has the problem too.
- **Cause (not fixed here):** `user/src/bin/httpd.rs` waits `REQUEST_WAIT = 1000` ms for a connection's first request, which is exactly TCP's first retransmission timeout (`net`'s `RTO_FIRST_MS = 1000`; the host's Linux also starts at 1 s). The test drops 10 frames in a hundred each way. When the request's segment is lost, it is sent again just as httpd gives up, and curl's fetch fails. That is about 1 fetch in 10, so about 1 test run in 4.
- **For TheJat-WSL (`network`):** httpd's first-request wait should outlast a few retransmissions (for example 5 s or more), or the test's curl should retry a fetch that was refused this way. Your lane, so left to you.

## Found by the night test (2026-12-05): a passed try not merged

- **Evidence:** try 5 passed (`aarch64-e1000-test` and `net64-test` passed on the retry), and the merge then said `fatal: 'shell-3' is already used by worktree at '/home/kala/projects/TheTaaJ-sched'`.
- **Cause:** to fix try 3 I checked out the branch by name (`git checkout -B shell-3`) in TheTaaJ-sched, which is a worktree of the same repository as the night tree. Git lets only one worktree have a branch checked out, so the runner's `git switch -C shell-3` was refused.
- **Fix:** TheTaaJ-sched detached again (`git switch --detach`). A branch in the night queue is fixed on a detached HEAD and pushed with `git push origin HEAD:<branch>`, never checked out by name.
- **Proof:** the night test's next try merges.

## Testing note

- `less`, on every disk with C programs (C_PROGRAMS, not C_TOOLS: the tools are compared with the host's, and a pager has no host twin to compare with): `boot64-test`'s LESS_KEYS page `long`, search "150", go to the end and quit, each key once the screen before it is drawn (`see:`); the expectations are the three status lines.
- `help less` and `help nosuch` (EDIT_KEYS): the entry's first line, and "help: nothing on nosuch - help lists the names".
