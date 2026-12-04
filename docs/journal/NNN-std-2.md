# Panics that unwind, in Rust and C++ alike

*Journal entry #NNN · J16 (Era 9's R3b), in a branch (`std-2`) stacked on `std-1`. Written on TheJat-WSL/ci, the night of 2026-12-04, the user asleep: TheJat-VM's lane, taken on at the user's word ("plan and do all the TheJat-VM workitems now").*

## Why

std-1 (J15) built std with `panic = "abort"`: a panic anywhere ended the program. Rust programs expect more. `catch_unwind` keeps a server alive past one bad request. A thread's panic is reported to the thread that joins it. rustc itself catches its own panics to report an internal compiler error (J21). And std's backtraces walk the stack. All of that is unwinding: R3b, J16.

## What it is

- **Panics unwind**: `panic-strategy: unwind` in both targets (`ports/rust/*-unknown-taaj.json`), std built with `-Zbuild-std=std,panic_unwind`, rusthello with `panic = "unwind"`. std's `unwind` crate already takes libunwind for every Unix; it is the C++ port's (std-1), and Rust's personality routine is std's own. So no patch to std was needed.
- **libunwind made safe for threads** (`tools/build-cxx.sh`): it was built `_LIBUNWIND_HAS_NO_THREADS`, from before programs had threads. That makes its lock around the cache of unwind tables it has found a lock that does nothing, so two threads unwinding at once could each change the cache under the other. That was true of C++ programs too, since entry 100 gave them threads. It is built with threads now: the cache is under a `pthread_rwlock` from TheTaaJ's libc.
- **The targets in std's build stamp** (`tools/build-std.sh`): std is built for the target files. A changed one (this very change of panic strategy) must not find std's build directory from the old one; `-Zbuild-std` would not notice (std-1's journal: it did not notice std's sources either).
- **rusthello, 5 more checks** (28 in all):
  - a panic caught by `catch_unwind`, with its message;
  - two values on the way, in two frames, dropped as the panic passed;
  - a thread's panic is its `join`'s error, and the program goes on;
  - 1,000 panics caught on four threads at once;
  - a backtrace captured with its frames.

  The panic hook is silenced for the panics on purpose, so nothing is printed.
- **cxxlib, 1 more check** (67 in all): four threads throw and catch 2,000 exceptions each, at once.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The unwinder | The C++ port's libunwind, with threads, for both languages | Rust's own vendored copy (`-Zbuild-std` with `system-llvm-libunwind` off): a second unwinder in the same program, the clash std-1 avoided |
| libunwind's lock | Its own `RWMutex`, over TheTaaJ's `pthread_rwlock` | A libunwind with no cache: every throw a linear search of the tables, and the cache's race would still be only hidden |
| Panic strategy | Unwind, as on every other Unix | Abort, with catch_unwind unsupported: rustc and much else rely on catching |
| Backtrace's check | That it is captured and walks frames | Function names: programs are stripped (`-s`), so std prints `<unknown>`; names wait for a program built with its symbols (J21's rustc will be) |

## Bugs

- **libunwind's cache was not locked** (above): a race in every C++ program that throws on two threads, from entry 100 on. Not seen to fail, and that is the trouble with a race: cxxlib's new check throws 8,000 times across four threads to give it the chance.
- **std's stamp missed the targets** (above): found by reading, before the first build, which would otherwise have linked the abort-built std into an unwinding program.

## How I checked it

- **On the host**: rusthello, compiled with the host's rustc and std, passed its 28 checks (with the binary's name rusthello, which its own-file check wants).
- **Boot**: the C++ runtimes and std rebuilt, then:
  - `std64-test` and `aarch64-std-test`: `[rusthello] 28 checks, all passed` on both CPUs;
  - `cxx64-test` and `aarch64-cxx-test`: `c++: 67 checks, all passed` on both CPUs;
  - then `make test64`.

## Not done

- **Function names in backtraces**: with a program's symbols kept, std's symbolizer (gimli, reading the program's own file) should name them; to be checked with rustc (J21).
- **std's own tests on TheTaaJ** (R3's "a chosen subset"): the panicking ones can run now; with J21's x.py.
- **`.eh_frame_hdr`** (the item's words): libunwind finds the tables between symbols `user/cxx.ld` defines (`_LIBUNWIND_IS_BAREMETAL`), a binary search through `.eh_frame_hdr` and the cache. A program with several modules (`dl_iterate_phdr` over more than one) waits for shared libraries (J90).

## What I learned

The quiet cost of a "no threads" build flag is that it does not go away when threads arrive. libunwind was right for the world it was built in and wrong in the world after entry 100, and nothing failed to say so. Every library built with that kind of flag should be revisited when the system grows the thing the flag says it lacks.

## Testing note

Start: `make run64`, after `make std64-test` (rusthello on its test disk; for the run disk: `make rusthello64`, then `tfstool put build/run64.disk bin/rusthello build/rust-taaj/rusthello-x86_64`)

| Type | You should see |
|---|---|
| `with programs rusthello` | `[rusthello] 28 checks, all passed` |
| `cxxlib` | `c++: 67 checks, all passed` |

Automated: `make std64-test aarch64-std-test cxx64-test aarch64-cxx-test`.
