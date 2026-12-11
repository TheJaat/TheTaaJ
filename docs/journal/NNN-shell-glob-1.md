# The shell's wildcards and cd reach into /mnt (shell-glob-1)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `main`. Boot tests: for the night.*

## Why

The coordinator found that `echo /mnt/p*` at the shell matched nothing, though `ls /mnt` listed the files. The shell lists directories for its wildcards (and asks for `cd` and `test`) through its own file service. It mounted only /tmp, /dev and /proc there, while every program it starts gets /mnt and /system too (`taaj::file_service`). So for the shell itself, /mnt was the system disk's empty directory.

## What it is

- **One mount table for everyone, `taaj::MOUNTS`** (`user/src/lib.rs`): each place, the service mounted there for a program that may change files, and the one for a program that only reads:
  - /tmp: `tmp`, `tmp.look`;
  - /mnt: `mnt`, `mnt.look`;
  - /dev: `dev`;
  - /system: `packages`;
  - /proc: `proc`.
- **`taaj::with_mounts(files, lookup, look)`** mounts each one the program was given. `file_service` uses it (unchanged in effect), and so does the shell, for both its file services. That replaces its own short list, `with_mounts` in `shell.rs`.
- **The shell mounts only what its namespace has:** it asks the registry for its list once at start (`Services::list`). Asking for a service it was not given (`packages`: /system) would put a refusal in the registry's log at every start.
- `mnt.rs` (TheJat-WSL's) is not touched: the shell resolves paths the way `open()` does in every program, through the namespace's mount table.
- The book (chapter 10) quotes the new table. The quotes of `user/src/lib.rs` and `shell.rs` that moved are renumbered (chapters 06, 07, 11), each checked against the file.

## Bugs

### 1. The shell's own listing missed /mnt

- **Evidence:** the coordinator's finding: `/mnt/p*` matched nothing at the prompt.
- **Cause:** the shell's own mount list was written before /mnt (J67), and never got it; /system (J99) neither.
- **Fix:** one shared table (above).
- **Proof:** the new `mnt-test` steps, at the night test.

### 2. A book quote was already off on `main`

The quote of the `program!` macro (chapter 06) pointed three lines early. It now points at the macro.

## How I checked it

- `shell` and `ls` built for x86_64 and AArch64, with no warnings.
- Every book quote of the two changed files was compared with the file, by script: all match.
- `sh -n mnt-test.sh`.
- **Boot check, written now and run on the next test night** (`mnt64-test`, `aarch64-mnt-test`, both FAT disks):
  - `echo /mnt/h*` must print `/mnt/hello.txt`;
  - `cd /mnt/made; echo in c*; cd /` must print `in copy.txt`.
- Boot tests: for the night (also `boot64-test`: its registry lines, since the shell now sends one List at start).

## Not done

- **/system at the shell:** `shell.service` does not use `packages`, so the shell's own wildcards do not reach /system. The programs it starts do, if given it. Adding it to the shell's namespace is a grant, so it is the user's choice.

## For the coordinator

- Merge on its own: TheKernel `shell-glob-1` (mnt-test).
- Possible conflicts: shell-16/17 do not touch `main()`'s mounts; the book's line numbers may need renumbering again at merge, as usual.

## Testing note

- `shell` and `ls` built for x86_64 and AArch64, with no warnings.
- Every book quote of the two changed files was compared with the file, by script: all match.
- `sh -n mnt-test.sh`.
- **Boot check, written now and run on the next test night** (`mnt64-test`, `aarch64-mnt-test`, both FAT disks):
  - `echo /mnt/h*` must print `/mnt/hello.txt`;
  - `cd /mnt/made; echo in c*; cd /` must print `in copy.txt`.
- Boot tests: for the night (also `boot64-test`: its registry lines, since the shell now sends one List at start).
