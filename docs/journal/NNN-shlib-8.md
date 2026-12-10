# Loading a library later, libc's part first: the dlopen lock, its flags, the record before the map (shlib-8, K216 step 5's second half)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `shlib-7`: merge after it. A step in progress: libc's part only, until TheJat-WSL answers the design (mailbox 130).*

## The design, and the conditions it was approved with

The design for loading a library a program was not linked with is in mailbox 130:
- imaged links the library against the process's own images into a sealed late image;
- the kernel maps it with the start's loader code: W^X, the relocations, RELRO, a random place, all or nothing;
- libc only asks, records, and runs constructors under one lock.

The coordinator approved it, with three conditions. They are part of the design from now on:
1. **Only imaged's images can be mapped.** The call that maps a sealed image takes only an image handle imaged sealed, one carrying a right only imaged's handles carry, as with startup images. A process can never hand the kernel an image it built itself.
2. **The kernel re-checks every "plus image k's base" relocation.** k must name an image the caller has mapped, and the place written must lie inside a writable segment of the new image. Otherwise the whole map fails.
3. **The thread-local reserve (shlib-9) costs every thread.** Measure it then; don't assume 1 KiB is free.

**The loader and imaged's protocol wait for TheJat-WSL's reply on mailbox 130**, since both were agreed with them for startup. Until then, this branch holds only what is libc's alone.

## What was done

- **`libc/src/loaded.rs`** (new, pure, host-tested on its own by `make libc-test`):
  - **`Recursive<R: Raw>`, the dlopen lock:** one per process, over a plain lock (libc's mutex on TheTaaJ).
    - Its holder may take it again: a library's constructor may call dlopen, as glibc allows.
    - Another thread waits, so it never sees a library half loaded.
    - The holder's id is read without the lock only to ask "is it me?", which is exact for the one asking, since only the holder writes its own id.
  - **`mode(flags)`, dlopen's flags:**
    - Exactly one of RTLD_LAZY and RTLD_NOW is required, as POSIX says; both together are taken as NOW, as glibc does. LAZY means NOW here, since imaged binds every reference.
    - RTLD_GLOBAL joins the global scope; RTLD_NOLOAD returns a handle only if the library is already there.
    - RTLD_NODELETE is accepted, since nothing is ever unloaded anyway.
    - A flag this libc does not know (RTLD_DEEPBIND, ...) is refused, not quietly ignored.
  - **`Records<N>`, the late images in load order:**
    - Each slot is Free, then Reserved (before the map), then Mapped (base, table, global).
    - There is one open reservation at a time. A constructor's dlopen comes after its own library is recorded.
    - `promote` puts a local library into the global scope in its load order (glibc's promotion). `global()` lists the global scope's late images.
  - **`load(records, global, map)`, the order of point 6:**
    1. Reserve the record. If that fails (full, or busy), no map is attempted.
    2. Map.
    3. Write the record, which cannot fail. If the map failed instead, the record is given back and nothing has changed.
- **`dynamic.rs`:**
  - dlopen checks its flags first, then takes the lock (`DL_LOCK`, over a static `PthreadMutex`).
  - A library the start image holds gets its handle, and RTLD_GLOBAL changes nothing for it.
  - RTLD_NOLOAD of anything else fails.
  - Anything else goes through `loaded::load` with the map that is not built yet: the record is reserved and then given back, as a failed map will do.
  - dlsym and dladdr take the lock too, since they will read the records. The path for a program linked whole returns before it, as before.
- `threads.rs`: `PthreadMutex::new()`, a normal mutex for libc's own statics.
- **`dyntls`** checks on TheTaaJ:
  - flags with neither LAZY nor NOW are refused;
  - RTLD_NOLOAD of libtls.so gives the same handle as before;
  - RTLD_NOLOAD of a library that is not there fails.

## Bugs

None found.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The lock is one uncontended compare-and-swap for dlopen, dlsym and dladdr. A program linked whole never takes it |
| Safe | Failure leaves the process unchanged: the record is reserved before any map and given back on failure (host-tested, including no map when no record can be had). Unknown flags are refused |
| Microkernel | Nothing in the kernel in this part |
| Portable | Both CPUs (libc checked for x86_64 and AArch64; dyntls compiled for both) |

## Not done (waiting for TheJat-WSL's answer on mailbox 130)

- imaged's LOAD (protocol version 2), and `PROCESS_IMAGE` and `PROCESS_MAP_IMAGE` in the kernel, with conditions 1 and 2.
- Running the late image's constructors, and its destructors at exit.
- `dlsym`'s scope over the late images (the records are kept for it).
- `dlopen64-test`.

## Testing note

Host tests in the day (boot tests run at night):
- `loaded-test` (`make libc-test` now builds and runs it): 4 tests.
  - `the_lock_excludes_other_threads_and_lets_its_holder_in_again`: 8 threads, each taking the lock twice (a constructor's dlopen inside a dlopen) 5,000 times and counting under it. No update is lost; the holder still holds it after the inner leave; leaving a lock not held changes nothing.
  - `flags_as_posix_and_glibc_take_them`: NOW, LAZY, both, GLOBAL, NOLOAD with NODELETE, none, GLOBAL alone, DEEPBIND, and -1.
  - `a_failed_map_leaves_the_records_as_they_were`: a failed map records nothing and frees its slot; promotion keeps load order; when the records are full, the map is never attempted.
  - `the_record_is_reserved_before_the_map`: during the map, a second load is refused (busy). After the record is written, a constructor's dlopen may load another.
- `symbols-test`: 5 passed, unchanged.
- `cargo check --release` of libc, x86_64 and AArch64: clean.
- `dyntls.c`: `clang -fsyntax-only -Wall -Wextra` for both CPUs: clean.

**Boot tests for the night:** the libc.so rebuild and `imaged64-test` (dyntls with the shlib-7 and shlib-8 checks).
