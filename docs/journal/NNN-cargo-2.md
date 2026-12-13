# cargo: incremental builds, and rustc built here (cargo-2)

*Journal entry #NNN · cargo-2, written on TheJat-WSL, 2026-12-12. Two items from cargo-1's Not done; stacked on locks-2 (which has cargo-1 and the file locks), in the `ci` lane. Repos: TheTaaJ and TheKernel (the boot test).*

## Why

cargo-1 left cargo on TheTaaJ with two gaps:
- **No incremental builds.** rustc locks its incremental session directory, and TheTaaJ's files kept no locks (ENOLCK). So cargo-1 turned incremental off on TheTaaJ, as cargo does on CI. locks-1 and locks-2 have since given the file service locks: FLOCK (105) and fcntl's records (LOCK, 106), through libc's `flock`, `fcntl` F_SETLK/F_SETLKW and `lockf`.
- **rustc from another tree.** cargo64-test used TheJat-night's stage 2 rustc, read-only. Building rustc here needed 15 GB that C: didn't have then.

Now incremental is on again by default, and an edit to one crate on TheTaaJ rebuilds that crate alone, faster than a full rebuild, with the same program. rustc for TheTaaJ is built in this tree, so the test depends on no other.

## What it is

**std's file locks on TheTaaJ** (`ports/rustc/rustc-taaj.patch`, `library/std/src/sys/fs/unix.rs`): `File::lock`, `lock_shared`, `try_lock`, `try_lock_shared` and `unlock` use `flock`, as on Linux and the BSDs. Before this, they said Unsupported on TheTaaJ. That mattered in two places:
- **rustc** (`rustc_data_structures::flock`) takes an Unsupported `try_lock` as its cue to fall back to `fcntl(F_SETLK)` (its `unix` fallback). That would have worked with locks-1's fcntl too. With flock it now takes the lock std's way, one lock per open file, which is what its code is written for (`Lock::FdLocked`).
- **cargo** (`src/util/flock.rs`, `try_acquire`) takes an Unsupported lock as *granted* ("filesystems that look like they don't implement file locking"). So on TheTaaJ, cargo-1's cargo took none of its own locks (the build directory's, the package cache's), without a word. They are real locks now.

**The libc crate's `LOCK_SH`, `LOCK_EX`, `LOCK_NB`, `LOCK_UN`** (`tools/rust-libc-taaj.py`): `sys/file.h` is now among the headers it reads. The crate already declares `flock` for every Unix but Solaris. The constants were the only thing missing. The module written for TheTaaJ differs by those four lines and nothing else, which I checked by diffing it before and after.

**cargo's incremental default** (`ports/cargo/cargo-taaj.patch`): cargo-1's change to `workspace/profiles.rs` (incremental off on TheTaaJ unless asked for) is gone. So cargo decides as everywhere: on for the workspace's own crates in the dev profile, off for dependencies and on CI.

**rustc built in this tree:** `make rustc64` (tools/build-rustc.sh, `RUSTC_JOBS` 4) gives `host-tools/rustc-1.100.0/build/x86_64-unknown-taaj/stage2/bin/rustc`, 178 MB. The Makefile's `CARGO_RUSTC` and `CARGO_RELEASE` already looked there first. It took about an hour, and C: went from 69 GB free to 61 GB (the tree is 15 GB, with the release source and Rust's LLVM).

**cargo64-test** (`scripts/cargo-test.sh`), after cargo-1's build, run and second build:
- **edited:** `with files append src/main.rs "// edited"`, then `cargo build --offline`, then the program.
  - cargo compiles hello again, and not itoa (a dependency, never incremental);
  - the program says the same: `hello: 42 is 42`, and `lots:` the same number as the first build.
- **cold:** `append src/main.rs "// cold"`, then `cargo build --offline --config profile.dev.incremental=false`, then the program. The same rebuild of hello without incremental is the time the edited build is checked against: the edited build must be faster.
- **The lock and the session:** after the boot, on the disk, `target/debug/incremental/hello-*` holds a finished session `s-...`, not one left `-working`, beside its lock file `s-....lock`.
- **No lock refused:** none of "incremental compilation", "could not create/lock", "lock file", "database is locked", ENOLCK or "No locks available" in the whole log.
- hello now has a module of 1000 small functions (`src/lots.rs`, written by the script), each with its own closures and iterators. A full rebuild of hello is then long enough for incremental's saving to show (Bugs, 3).
- The disk gets std's own files only, named by x.py's `.libstd-stamp` (Bugs, 1).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How rustc and cargo lock | std's `File::lock` by `flock`, for TheTaaJ as for Linux | Leaving std Unsupported: rustc would fall back to fcntl, which works, but cargo would go on taking no locks at all, and say nothing |
| What "faster" is measured against | The same edit, rebuilt with `--config profile.dev.incremental=false` | The first build: it compiles itoa too, and starts from nothing. A second edit with incremental: it measures nothing |
| How big the test crate is | 1000 functions in one module | 300: rustc's fixed costs per run on TheTaaJ hid the saving (Bugs, 3). Timing a pass inside rustc: needs `-Z` flags, which stable rustc refuses without `RUSTC_BOOTSTRAP` |
| How it is timed | cargo's own `Finished ... in N s`, for each build | A clock in the test script: it would count the typing and the shell too |
| AArch64 | x86_64 only | rustc for AArch64 TheTaaJ: tools/build-rustc.sh builds x86_64 only. Another stage 2 build, and another 15 GB, is a branch of its own (cargo-1's Not done) |

## Bugs

1. **The test disk filled up:** "put: no free blocks" on `libthorin-....rmeta`. The test put every `.rlib` and `.rmeta` from the stage 1 sysroot's `x86_64-unknown-taaj/lib`. In this tree that is 284 files and 405 MB, because x.py leaves the stage 2 compiler's own crates there (rustc-dev). TheJat-night's tree held 53 (117 MB). Fix: the test puts only the files x.py's std stamp names (`stage1-std/x86_64-unknown-taaj/dist/.libstd-stamp`, 52 files, given as `STD_STAMP`). All 52 are in the sysroot; I checked each one.
2. **`cargo64-test` didn't build what its disk needs:** "pkgtool: build/c/chello: No such file or directory". `make-test-disk` installs the C programs as packages, and the rule didn't depend on `cprogs64`. It always ran after something that did, until it ran in a fresh `build/`. It now depends on `cprogs64` (and on `user64`, for `append`).
3. **Incremental, but not faster:** with a 300-function module, the edited build took 9.48 s and the cold one 8.83 s. To see why, I ran the test once with `-Zincremental-info -Ztime-passes` for rustc (cargo's `[env]` giving it `RUSTC_BOOTSTRAP=1`):
   - **Incremental did its work.** No "ignoring cache" message (the command line and the file format were accepted). In the edited build, `codegen_crate` took 0.39 s against 1.76 s, `LLVM_passes` 0.08 s against 1.38 s, and the session was saved (`serialize_dep_graph`, `copy_all_cgu_workproducts_to_incr_comp_cache_dir` 0.07 s, `incr_comp_finalize_session_directory`).
   - **What both builds paid:** `expand_crate` about 1.5 s (mostly reading std's metadata), `finish_ongoing_codegen` about 1 s, `link` 1.1 to 1.3 s. Outside rustc's own timing, about 4.5 s more: cargo, and starting a 178 MB rustc. rustc's whole run for hello was 5.2 s against 5.9 s, and cargo's times were within noise of each other.

   On the host, the same project with rustup's 1.100.0 rebuilds in 0.3 to 0.5 s incrementally and in 1.0 to 1.3 s without. Fix: a 1000-function module. Then the edited build took 9.6 to 10.6 s and the cold one 12.6 to 13.7 s, in three runs.
4. **cargo-1's cargo took no locks of its own** (What it is). It wasn't visible: cargo says nothing when it skips a lock that the system says is unsupported. locks-1's journal counts 27 locks taken in cargo64-test, "its own flocks and SQLite's". From cargo's and std's code, I think those were SQLite's fcntl locks alone: std's `try_lock` could not reach `flock` on TheTaaJ before this branch. I haven't counted the locks taken now.

## How I checked it

- `make rustc64` in this tree: x.py's stage 1 and std, rustc's LLVM for TheTaaJ (71 libraries), and the stage 2 compiler, with 4 jobs. C: stayed above 61 GB.
- The patched std, from the tree x.py built: all five lock functions have `target_os = "taaj"` (`library/std/src/sys/fs/unix.rs`, lines 1341 to 1461).
- `rust-libc-taaj.py`, run on the release's vendored libc 0.2.189 before and after: four lines more, `LOCK_EX = 2`, `LOCK_NB = 4`, `LOCK_SH = 1`, `LOCK_UN = 8` (as `sys/file.h`).
- **`make cargo64-test`**, passed three times in a row:

  | Run | First build | Nothing to do | Edited (incremental) | Cold (no incremental) | cargo test |
  |---|---|---|---|---|---|
  | 1 | 20.84 s | 0.72 s | 10.27 s | 13.18 s | 6.76 s |
  | 2 | | | 10.61 s | 13.73 s | |
  | 3 | | | 9.64 s | 12.6 s | |

  Each time, the edited build compiled hello alone, the program said `hello: 42 is 42` and the same `lots:` number after the first, edited and cold builds, rustc's session was finished beside its lock file, and no lock was refused.
- The boot tests, one at a time under the test lock:
  - `rustc64-test`: the rustc built here. `rustc -vV` is the host's, and taajfs compiled on TheTaaJ in 2.56 s is the host's rustc's output byte for byte.
  - `std64-test` and `aarch64-std-test`: std-1's std, with the libc module written by the changed `rust-libc-taaj.py`.
  - `boot64-test` and `aarch64-test`: the two touched-parts always picks.

## Not done

- **AArch64:** rustc and cargo for AArch64 TheTaaJ (tools/build-rustc.sh builds x86_64 only): another stage 2 build.
- **rustc's fixed cost per run on TheTaaJ:** several seconds that incremental can't save (Bugs, 3). Starting the 178 MB program, reading std's metadata, and linking are where to look.
- **The nightly's std** (`ports/rust/std-taaj.patch`, std-1, for TheTaaJ's own Rust programs) still has the lock functions Unsupported. The same five lines would do.
- **Two cargos at once:** that cargo waits for another's lock ("Blocking waiting for file lock") is not tested. TheTaaJ's shell runs one at a time.
- From cargo-1, still: proc-macros (K216), network sources, and std's `Command` with a changed PATH.

## Testing note

- `make rustc64` first: about an hour, 15 GB in `host-tools/rustc-1.100.0`, and a host LLVM in `host-tools/llvm-23.1.5`. Then `make cargo64` and `make llvm64` (for lld).
- `make cargo64-test`: "after an edit, incremental compiled hello alone in N s (in full: M s)". If the edited build is ever not faster, look at the `== edited ==` and `== cold ==` parts of `build/cargo64.log.work/log`: a "Compiling itoa" in either, or an "ignoring cache", says what went wrong.
