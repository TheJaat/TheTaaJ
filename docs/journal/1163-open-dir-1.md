# open-dir-1: a directory opened only to read opens, as on Linux

*Journal entry · MaK-WSL/sched, 2026-12-20. On `mak-1222` (d6dec55d2). TheTaaJ: libc's `__taaj_openat` (libc/src/descriptors.rs), the checks in libc/programs/cfile.c and cstdio.c (TheJat-WSL's), docs/who-does-what.md; TheKernel: kernel64/scripts/handles.c and ground2.c. Proposed by TheJat-WSL (k264-1); the user's yes on MaK-WSL's side.*

## Why

k264-1's journal (TheJat-WSL, CPython's own test suite on TheTaaJ), its line 68:

> **`open(directory, O_RDONLY)` is EISDIR** (libc, a choice of std-ground-2, entry 100). POSIX gives EISDIR only to open a directory to write; Linux opens it. CPython's `shutil.rmtree` opens each directory so (its fd-based walk), and `os.fwalk` too: so `tempfile.TemporaryDirectory` cannot clean up, nor `shutil.rmtree` remove anything with a directory in it, on TheTaaJ. Most of test_tempfile's 58 errors and many of test_os's, test_pathlib's and test_subprocess's are this. The fix is libc's (`__taaj_openat`: a read-only open refused as a directory opened as O_DIRECTORY opens it), but four checks say the old behaviour: libc's cfile.c (line 102) and cstdio.c (line 124), and TheKernel's handles.c (line 163) and ground2.c (line 486) - those two MaK-WSL's. Proposed for both lanes together; the first thing for K264's next step.

Where the old behaviour came from. Entry 40 (file descriptors) had descriptors for files only - `open` did a stat and gave EISDIR to any directory, there being nothing a directory descriptor could do. Entry 100 (std-ground-2) brought directory descriptors, and chose to give them only to O_DIRECTORY:

> `open("gdir", O_RDONLY | O_DIRECTORY)` now opens a directory: a descriptor holding its path, as a file's does, whose `read` gives EISDIR. Without O_DIRECTORY, opening a directory still fails with EISDIR, as `cfile` and `cstdio` have always checked.

So the reason was continuity with the checks entry 40 wrote, not a rule: POSIX (open, ERRORS) gives EISDIR to "the named file is a directory and oflag includes O_WRONLY or O_RDWR" (and O_CREAT on Linux, O_TRUNC by its manual), and Linux, glibc and musl open a directory to read with or without O_DIRECTORY. Programs written for them - CPython's fd-based walks above, `find`-like tools, `fopen(dir, "r")` followed by a read that says EISDIR - expect it.

## What changed

- **`__taaj_openat`** (libc/src/descriptors.rs): the open itself became a closure, `open_as(flags)`, unchanged (O_DIRECTORY's open asks to write and falls back to read-only, entry 120's "a directory descriptor can change what is in it"). When an open whose flags are exactly O_RDONLY with none of O_CREAT, O_TRUNC, O_DIRECTORY is refused by the file service with `IsDirectory`, it is asked again as `open_as(flags | O_DIRECTORY)`: the descriptor is the same as one opened with O_DIRECTORY - fstat says S_ISDIR, fchdir, fdopendir and every *at call work through it, read gives EISDIR, close closes it. The file service says `IsDirectory` to an open without its DIRECTORY flag only for a directory (fileserver/src/nodes.rs's `open_node`), so the second request is made only then: a file's open costs nothing more. If the directory became a file between the two requests, the retry's `NotDirectory` is answered by the plain open once more - what an open without O_DIRECTORY would have said. F_GETFL gives the flags as asked (no O_DIRECTORY added).
- **A directory descriptor names where a link leads** (`directory_path`, same file): a descriptor that is a directory - opened by the retry or with O_DIRECTORY - whose path ends in a symbolic link remembers the path the link leads to, so `fstat` numbers it as the directory, not as the link (Bugs 1). One STAT more per directory opened.
- **read and pread of a directory are EISDIR in libc itself** (same file), without asking the service, whose answer differed by where the directory is (Bugs 2).
- **Still refused, as on Linux:** O_WRONLY and O_RDWR on a directory (the service's IsDirectory, EISDIR - on a read-only mount the service's EROFS comes first, as before); O_RDONLY | O_CREAT on a directory, EISDIR; O_CREAT | O_EXCL, EEXIST; O_TRUNC, EISDIR.
- **fopen(dir, "r")** goes through `open` (libc/c/stdio.c), so it now succeeds as glibc's does, and its first read fails: EOF, ferror set, errno EISDIR. Nothing in stdio.c changed. `opendir` already opened with O_DIRECTORY and is unchanged.
- **Rust's std on TheTaaJ** (tools/build-std.sh's std, J15): `std::fs::File::open` on target_os taaj is std's unix `File::open_c`, which calls the libc crate's `open` (only Linux-like targets use `open64`) - the C `open` in libc/c/fcntl.c, so `__taaj_open`. `File::open(dir)` now gives a File, as on Linux, whose reads give `ErrorKind::IsADirectory`. No Rust code here expected the old error (no `IsADirectory`, no EISDIR in ports/rust or user/).
- **The four checks** say the new behaviour, each still one check so the counts in the Makefile's EXPECT_C (`files: 48 checks`, `streams: 52 checks`) stay:
  - cfile.c: `open("/", O_RDONLY)` opens, and a read of it is EISDIR;
  - cstdio.c: `fopen("/", "r")` opens, and `fgetc` is EOF with ferror and EISDIR;
  - handles.c: `open("g", O_RDONLY)` opens (and is closed);
  - ground2.c: `open("/", O_RDONLY)` opens (and is closed).
- **New checks**, handles.c's `opens_a_directory_to_read` (19): a directory with a file in it; open(dir, O_RDONLY) opens; fstat says S_ISDIR; openat(fd, "inside") reads the file; read and pread on it are EISDIR; fdopendir lists the file (closedir closes the descriptor); through a symbolic link to it: opens as a directory, fstat is the directory's number and not the link's (lstat's), openat through it finds the file, the same with O_DIRECTORY; O_WRONLY, O_RDWR, O_RDONLY|O_TRUNC, O_RDONLY|O_CREAT are EISDIR; O_CREAT|O_EXCL is EEXIST; open and close again; rmdir after. handles-test.sh counts `check(` itself.

## Bugs

1. **shutil.rmtree would have emptied a directory through a symbolic link.** Found by the first "after" run of CPython's test_shutil (k264-1's `python64-suite`, with only the retry in place): `test_rmtree_fails_on_symlink_onerror` and `_onexc` failed with `<built-in function rmdir> is not <function islink>` - before the change they failed at `os.open` (EISDIR). CPython's fd-based rmtree (`_rmtree_safe_fd_step`, Lib/shutil.py) does `orig_st = os.lstat(name)`, `topfd = os.open(name, O_RDONLY | O_NONBLOCK)`, and goes on into the directory only if `os.path.samestat(orig_st, os.fstat(topfd))`: the guard against deleting through a link (CPython's GH-46010). Here the error came from `rmdir`, so samestat had said yes for a link: rmtree listed the directory the link leads to and removed what was in it (the test's directory was empty, so nothing was lost there). **Cause:** libc numbers a file by its path (status.rs's `inode`, a hash of it); `fstat` of a descriptor uses the path it was opened by - for one opened through a link, the link's path, so the link's number, which `lstat` of the link says too. Before this branch the guard was never reached, as the open failed. **Fix:** `directory_path` (libc/src/descriptors.rs): a descriptor that is a directory (opened with O_DIRECTORY, or by the new retry) whose path ends in a symbolic link remembers where the link leads (`Files::follow` on the namespace), so `fstat` says the directory's number, not the link's - as on Linux; `fchdir` and `fdopendir` (which go by the path) go to the same directory. A link only higher up the path changes nothing: `lstat` of the whole path says the same number as before, so rmtree of `/tmp/x` with `/tmp` a link is not refused. One STAT more per directory opened. **Proof:** handles.c's new link checks (fstat through `odlink` is `od`'s number, not the link's; openat through it finds the file; the same with O_DIRECTORY), and test_shutil's two symlink tests pass in the "after" run (Tests).

2. **A read of "/" opened to read said EINVAL, not EISDIR.** The first boot64-test with the change: `cfile: failed: opening a directory to read; reading it (errno 22: not a valid argument)` and `cstdio: failed: fopen of a directory; reading it (errno 22 ...)` - `files: 47 checks, 1 FAILED`, `streams: 51 checks, 1 FAILED`. ground2's read of `gdir` (a directory on TaajFS, opened with O_DIRECTORY) had always said EISDIR; the namespace's root, read on its channel, answers otherwise. **Cause:** libc's read passed a directory's read to the service and took whatever it said. **Fix:** read and pread say EISDIR for any descriptor that is a directory (its `kind`), before asking - as Linux does for every file system. **Proof:** cfile and cstdio's checks in the second boot64-test (Tests); handles.c's read and pread checks.

One thing decided on the way: the retry is made on the service's refusal, not by a stat first. A stat before every open would cost every file's open a second request; the refusal costs only a directory's open one more, and is the same answer under a race (the retry's NotDirectory handled as above).

## Tests

- `make libc-test` (host) passes; `make cprogs64`: 0 warnings; `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, x86_64 and `--target aarch64-unknown-none`: no warnings; libc's `cargo check --release`: clean.
- `handles64-test` and `aarch64-handles-test`: `open files as handles: 64 checks ... passed` (45 before: the changed one, 19 new).
- `ground2-64-test` and `aarch64-ground2-test`: 88 checks passed (the changed one included).
- `boot64-test` (cfile and cstdio): the first run found Bugs 2 (`files: 47 checks, 1 FAILED`, `streams: 51 checks, 1 FAILED`); with the fix `files: 48 checks, all passed` and `streams: 52 checks, all passed`. That run failed one unrelated check - `no output matching "^dev started"`: the line was printed as `dev started[dev] ready: ...`, the dev service's own log line joined to it (EXPECT_SERVICE). Run again: boot64-test passed whole.
- `aarch64-test`: all passed.
- `std64-test`: not run - it started building clang for the LLVM toolchain under the test lock (an hour or more) and was stopped. std's `File::open` is libc's `open` (above); nothing in the tree's Rust expected the old error.
- **CPython, before and after** (k264-1's tree, `python64-suite`, x86_64 under KVM; "after" = k264-1 with this branch's libc/src/descriptors.rs applied):

| Module | Before: ran / failures / errors | After: ran / failures / errors |
|---|---|---|
| test_tempfile | 118 / 1 / 58 | 118 / 1 / 3 |
| test_shutil | 218 / 10 / 28 | 222 / 8 / 10 |
| test_os | 375 / 10 / 49 (k264-1's journal) | 375 / 24 / 25 |

  "is a directory" appears 65 times in test_tempfile's output and 16 in test_shutil's before, 0 in all three after. test_tempfile's three errors left are k264-1's: 32 descriptors (test_basic_many), test_noinherit, fork (test_process_awareness). test_shutil's two symlink rmtree tests pass after Bugs 1's fix (they failed with `rmdir` - the walk went through the link - in the run with the retry alone). test_os's failures rose by 14 because os.fwalk now runs (before, it errored at the open): its walks of a tree with an absolute symbolic link to a directory (FwalkTests and BytesFwalkTests' walk_topdown, walk_prune, walk_bottom_up, walk_symlink, dir_fd, compare_to_walk, file_like_path) see the link as a file, not a directory - a stat through a directory descriptor (`fstatat(dirfd, "link")`) does not follow a link whose target is absolute (below, What is still missing).

## What is still missing

- **A stat through a directory descriptor of a link with an absolute target** says the link does not lead to a directory (os.fwalk's 14 failures above): `at.rs` asks the directory's own channel, and `Files::linked` resolves the target against that channel's root, not the namespace's. Before this branch, fwalk never got that far. For the files lane.
- **O_NOFOLLOW is not looked at** by `__taaj_openat` (it is in fcntl.h, never in libc/src): `open(link, O_NOFOLLOW)` follows the link instead of ELOOP. Rust std's `remove_dir_all` opens children with O_NOFOLLOW | O_DIRECTORY, but decides by `d_type`/lstat first, so only a race is open there. Before this branch as well.
- A directory descriptor of a program that has no namespace (only a directory's channel) is not given the link's target path (`directory_path` falls back to the path as opened).
- `posix_spawn_file_actions_addopen` of a directory to read (libc/src/spawn.rs's file actions call the service's open with `open_flags`, not `__taaj_openat`) is still EISDIR; Linux opens it. No program here is known to do it.
- O_WRONLY on a directory on a read-only mount says EROFS, where Linux says EISDIR (the service checks the mount before the kind; before this branch as well).
- k264-1 changes other functions of libc/src/descriptors.rs (read, write, writev, flock); its hunks do not touch `__taaj_openat`, so the two merge without a conflict there - to be confirmed when both are merged.

## The goals

POSIX and Linux compatibility where programs depend on it - CPython's shutil, tempfile and os.fwalk work unchanged - with nothing given that was not before: the descriptor is the one O_DIRECTORY already gave, carrying no right the program's file service did not already grant it; writing to a directory is still refused.

## Testing note

Boots: `handles64-test` and `aarch64-handles-test` (handles.c: 64 checks, 19 of them new - a directory opened to read, read/pread EISDIR, through a symbolic link fstat is the directory's number, the refusals), `ground2-64-test` and `aarch64-ground2-test` (ground2.c), `boot64-test` (cfile's and cstdio's counts unchanged, 48 and 52), `std64-test` (std's File::open goes through the same `open`). CPython: k264-1's `make python64-suite PYTHON_SUITE="test_tempfile test_shutil"` - no "is a directory" in either output; test_shutil's test_rmtree_fails_on_symlink_onerror and _onexc pass. By hand on TheTaaJ: `python3 -c "import tempfile, os; d = tempfile.TemporaryDirectory(); os.mkdir(d.name + '/s'); open(d.name + '/s/x', 'w').close(); d.cleanup(); print(os.path.exists(d.name))"` prints `False`.
