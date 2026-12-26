# j99-system-2 (J99): C programs start a package's programs by name from /system/bin - found where the shell finds them, given what the shell gives them

*Journal entry · MaK-WSL, 2026-12-25. On `j99-system-1` (596c8412c; TheKernel 567cd2a). TheTaaJ: `libc/src/command.rs` (new), `libc/src/spawn.rs` (`start`, `search_path`, `find_command`, `ask_init`, `package_registry`, `system`), `libc/Cargo.toml` (lineedit), `taaj::signed::package`, `user/manifests/sh.manifest`, the `Makefile` (libc-test, packages64-test), `docs/app-guide.md`, J99's row. TheKernel: `scripts/packages-test.sh` (e3ddb53).*

## Why

j99-system-1's "Not done": the shell, the terminal and the menu start a package's program by name from `/system/bin`, but libc's exec family - `posix_spawnp`, `execvp`/`execvpe`, `system()`, `popen`, and libc's `sh`, which starts every command through the same `start` - looked only in `/` and `/bin`. A C program (a Makefile's command, `sh -c`, `xargs`) could not start what the shell started by the same name.

## What was there

- **One path for every C start** (`spawn::start`): a name is searched when `command` is set (posix_spawnp, the `p` execs, system/popen's commands, sh's) and it has no '/'; the directories are PATH's or, with no PATH (TheTaaJ sets none), `["/", "/bin"]` (`search_path`); the first that has a file wins. `find_command` (sh's `command -v`, `type`, `hash`) used a copy of the same loop. `system()` ran `sh -c` only if `/sh` or `/bin/sh` was there - a third copy of the list.
- **What a C program's child is given** (`ask_init`): its starter's whole registry, duplicated (`SEND | DUPLICATE | TRANSFER`), and every one of its starter's mounts (J62: each mount's directory channel, on the descriptors channel) - Unix's way: a program's children act for it. Only a child in a tree of its own (`posix_spawn_file_actions_addroot_np`) got less. No manifest was ever read: libc has none, and init never reads a program's file.

Had `/system/bin` simply been added to the default, a package's program started from C would have run **with all of its starter's names** - `sh`'s `init`, `files`, `tmp`, or an administrator's program's `mnt` - and with bytes never compared with anything signed. The shell refuses both (j99-system-1). Not a way past the starter's own rights (it could already start any file it can read with all of them), but a hole in what j99-system-1 promised of a package's program: that it gets its package's names, and none if its bytes are not the ones signed.

## Design

**One list** (`libc/src/command.rs`, `search_path`): with no PATH the directories are the shell's own, `lineedit::complete::COMMAND_DIRECTORIES` (`""`, `bin`, `system/bin`), each from the root: `/`, `/bin`, `/system/bin`. libc now depends on lineedit for that constant (it was already in every C program through `taaj`). The system's programs first, so a package adds commands and never takes one. `find_command` and `system()`'s look for sh use the same functions (`candidates`, `first_file`), so the three copies are one. "." and ".." are not commands (`searched`), as in the shell's `command_file`. What is pure is in `command.rs`, which `make libc-test` compiles alone; its test reads `COMMAND_DIRECTORIES` from lineedit's source, so the two cannot drift apart unnoticed. (One difference stays: in the root the shell takes anything of the name, libc only a file - libc never took a directory, and starting one fails either way.)

**The same check** (`start`): after the image is read - by name or by path, any file in `/system` - `taaj::signed::package` is asked, the shell's own function: GRANTS read (`taaj:grants`, the signed SHA-256 and the manifest in one answer), the image sealed and hashed and compared with the signed hash, the manifest parsed, every name one a package's program may have (`pkg::system::ALLOWED`), "swap" unless `swap no`. Never anything compiled into libc or the shell: a package's `greet` is never the system's.

- **Signed:** the child's registry is narrowed (`package_registry`) to the manifest's names **that the starter has** (`command::granted`, by each name's second half - the starter's name, `files.look` in `uses files from files.look`). Nothing can be handed on that the giver does not hold (the registry refuses it anyway); the shell cuts to a session's names the same way. "imaged" goes with "init" if the starter has it, as the shell gives it (K216). In a tree of its own (addroot), the file services are left out too, as `sandbox_registry` does.
- **Not signed** (no GRANTS, bytes not the signed ones, a name not allowed): started with no names, and the starter's standard error says why, in the shell's words: `pbad: not signed (...): started with no names`. As the shell: the program still starts (a user sees why it cannot do anything), it just holds nothing.
- **No mounts handed down** to a package's program: a mount is a directory's channel, a right of its own - handed down, the starter's `/tmp` (or an administrator's `/mnt`) would reach a program whose names do not include them. It mounts what its own names give (`taaj::with_mounts` at its start), exactly as when the shell starts it.

**`taaj::signed::package` asks from the root.** It took `path` without the '/' and asked `files.read_attribute(path)`: right for the shell, whose view stays at the root, wrong for libc, whose view is the C program's current directory (and posix_spawn's `addchdir`). It now asks `/path`.

**sh gets `uses files.look`.** sh only ever needed `files`; but what it starts from a package gets only names sh has, and a package's program asking `uses files from files.look` (pcat's, the common case for a reader) would have had no files at all from sh. sh holding the read-only view adds nothing to what it can do. Other C programs that start package programs (make under `with programs`) do not have it: theirs get `files.look` only if they are given it (written in the app guide).

**Unchanged:** a file outside `/system` started from C gets its starter's names and mounts, as before; the K212 path pays nothing for it (`package` is a string test for those). A package's program pays a SHA-256 of its image at each start from C, as from the shell.

## Security

- **The bytes that run are the bytes signed**, from C as from the shell: one function, sealed image, the hash compared before init is asked.
- **A package's program never has more than its manifest grants**, nor more than its starter has; never an administering name (`ALLOWED`); never its starter's mounts.
- **No shadowing**: `/system/bin` last, for C as for the shell; `command -v pkg` from sh says `/bin/pkg` with pshadow in use (booted, below).
- **Through a path that is not `/system/...`** - a link elsewhere naming a package's file, `/bin/../system/bin/x` resolves first and is checked - a file is its starter's program as any other file is: nothing more than its starter's own rights, which it had before. With PATH set by a program, `/system/bin` is wherever it puts it; the check goes by the file, not the search, so it holds the same.
- **A confined program** (a tree of its own) whose tree has a `system/...` of its own: its files there are checked as a package's and, having no GRANTS, start with no names - fail closed; such a program had no packages anyway.
- **What it does not stop**: the starter's own authority. A C program can start any file it reads with every name it has; packages are only held to less.

## Bugs

1. **packages64-test's first run: "never saw \"pcat read /tmp\"".** *Evidence:* `build/packages64.log.x86_64`: `[shell] line: "cat /system/share/pcat/tmpnote > /tmp/note"`, then `unknown command: cat (try help)`, twice; the C steps before it had passed (`c-found`, `/system/bin/pcat`, `/bin/pkg`, `[registry] sh gave pcat: files=files.look packages swap`, `pcat, started by C, read its own file`), and after it `cat: /tmp/note: no such file or directory` and libc's `pbad: not signed (...)`. *Cause:* the test, not the code: the step wrote and read the note with `cat` typed at the shell, and this disk's `/bin` has only pkg, pkgcheck and sh - `cat` is no program there, and not one of the shell's own commands. *Fix:* sh writes the note and reads it back itself (`sh -c 'pcat .../tmpnote > /tmp/note; read line < /tmp/note; echo sh: $line'`: `sh: pcat read /tmp`), and the check is that no line *starts* `pcat read /tmp`. *Proof:* the second run passed (below).
2. **The second run could not have caught sh's mounts handed down.** Not a failure - found reading the second run's log against the design: pcat is a Rust program, and only libc reads the mounts a starter hands down (`abi::startup::DESCRIPTORS`; `taaj::file_service` mounts from names alone). So "pcat cannot read /tmp" proved the names were cut, never that the mounts were withheld. *Fix:* a C program in the package - `bin/psh`, libc's sh again, under pcat's manifest - started by sh, reads `/tmp/note`: `sh -c 'psh -c "read line < /tmp/note; echo psh: \$line"'`; the test fails on a line `psh: pcat read /tmp`. *Proof:* the mutation below, caught at boot, and the third run.

## Tests

**Host:**

- `make libc-test`: passed in full (its Rust modules, the C library's ASan/UBSan host tests, the ld128 bounds), the new `command-test` among them. `rustc --edition 2021 --test libc/src/command.rs`: 7 passed - with no PATH the shell's order, read from lineedit's source; PATH split at ':' (an empty part is here); one candidate per directory in order, "/" giving "/name"; the first file wins and no more are asked; ".", "..", "" and paths are not commands; a package's program gets only what its starter has (by the second half, never files for files.look); imaged with init only if the starter has it, never twice.

**Mutations made by hand** (on a copy, each caught, then put back):

1. The default without the leading '/' (`format!("{directory}")`): 3 tests.
2. A directory's '/'s at the end not taken off: 2 tests.
3. The last file found, not the first (`rposition`): `the_first_file_wins_and_no_more_are_asked`.
4. ".." taken as a command: `dots_empty_and_paths_are_not_commands`.
5. `granted` filtering by the first half (the name asked) in place of the starter's: `a_package_s_program_gets_only_what_its_starter_has`.
6. `granted` not filtering at all: the same.
7. imaged given without the starter having it: `imaged_goes_with_init_if_the_starter_has_it`.
8. lineedit's `COMMAND_DIRECTORIES` reordered (`/system/bin` before `/bin`): 3 tests.
9. PATH split at ';': `a_path_is_split_at_colons_an_empty_part_is_here`.

**Built:** `make libc64`, `make iso64 user64 user-aarch64 kernel-aarch64 tfstool-rs cprogs64 cprogs-aarch64`, no warnings.

**Booted** (each `flock /tmp/taaj-test64.lock nice -n 19 make packages64-test`, one at a time; the target boots both CPUs - there is no separate AArch64 packages target):

- **First run: failed** (bug 1: the test's `cat`). Everything libc does was already right on both CPUs.
- **Second run: passed**, before psh was added (bug 2).
- **A mutation at boot:** `None if grants.is_some() => Vec::new(),` taken out of `ask_init` (sh's mounts handed to a package's program), libc and the C programs built again, the test run: **failed**, as it must: `FAIL: x86_64: a C program from a package, started by sh, read /tmp/note: sh's mounts were handed down` - the log had `[registry] sh gave psh: files=files.look packages swap` and then `psh: pcat read /tmp`: names cut, and the handed-down `/tmp` still reached. Put back, built again.
- **Third run: passed**, on both CPUs. x86_64's log, in order: `/system/bin/pcat`, `/bin/pkg` (command -v from sh); `[registry] sh gave pcat: files=files.look packages swap`, `pcat, started by C, read its own file`; `sh: pcat read /tmp`; `cat: /tmp/note: no such file or directory` (pcat from sh: no tmp); `[registry] sh gave psh: files=files.look packages swap`, `sh: /tmp/note: no such file or directory`, `psh:` (empty: psh has no /tmp); `pbad: not signed (the manifest of its package asks for "mnt", which no program from a package is given): started with no names` - libc's line, on the terminal. AArch64's the same. j99-system-1's own steps all still passed (the shell's pcat, Tab, `type`, pshadow, pbad).

Not booted: the exec family (`execvp`) and `system()`/`popen` - they reach the same `start` as sh's spawns, with `exec` set; no test program execs a package's program.

## The other gap: a boot step for "bytes not the ones signed"

Looked for and not added. The only way to make `/system` serve bytes other than the signed ones is to change a package's file in place after the service checked it (packagefs reads the file's bytes from the package at each read). The service watches `/packages`: the change wakes it at once, it waits 0.2 s (`SETTLE_TICKS`) for the rest of a change, then reads the list again, sees the file's new stamp, checks the package again and drops it. A start that lands inside that window sees the mismatch (`its bytes are not the ones its package signed`); one after it finds no such program. A boot step would race the service's thread: under TCG on AArch64 a start (read, hash) and the service's re-check take comparable times, so the step would pass or fail by timing. A test that passes by timing checks nothing; it is left out, and the comparison - one line in `taaj::signed::package`, the same for shell and libc - stays read in review. A step that writes the byte and accepts either outcome would prove only that nothing changed ran with names, which the two refusals already show.

## Testing note

- `make libc-test`: `command-test` (libc/src/command.rs, 7 tests).
- `make packages64-test` (x86_64 and AArch64): `/bin/sh` is now libc's sh (`build/c/sh`, `build/c-aarch64/sh`), signed in `/bin/signed`; pcat's package carries `share/pcat/fromc`, `share/pcat/tmpnote` and `bin/psh` (libc's sh again). After j99-system-1's steps: `sh -c 'echo c-found; command -v pcat; command -v pkg'` (`/system/bin/pcat`, `/bin/pkg`); `sh -c 'pcat /system/share/pcat/fromc'` (`[registry] sh gave pcat: files=files.look packages swap`, `pcat, started by C, read its own file` exactly once in the log); `sh -c 'pcat /system/share/pcat/tmpnote > /tmp/note; read line < /tmp/note; echo sh: $line'` (`sh: pcat read /tmp`); `sh -c 'pcat /tmp/note'` (`cat: /tmp/note: no such file or directory`: not given tmp); `sh -c 'psh -c "read line < /tmp/note; echo psh: \$line"'` (`[registry] sh gave psh: files=files.look packages swap`, and never `psh: pcat read /tmp`: sh's mounts not handed down); `sh -c 'pbad /system/share/pcat/fromc'` (libc: `pbad: not signed (... "mnt" ...): started with no names`). The x86_64 boot's limit is 180 s (was 150), AArch64's 480 (was 400), for the six steps more.
- On TheTaaJ: `pkg add FILE.pkg`, then `sh -c NAME` or any C program's `posix_spawnp`/`system`.
