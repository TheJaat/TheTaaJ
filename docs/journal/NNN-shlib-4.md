# Every library's constructors and destructors run, in the image's order (shlib-4, K216 step 2)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `shlib-3` (on spawn-5, spawn-4, shlib-2): merge after it.*

## What was asked

The coordinator: my pick in sched, K212 or K216, with no overlap; one line to them, then write it. I chose K216 step 2's "init and fini order" (mailbox 90).

## What was found

- **Earlier work** (search first: `git log --all --grep` for INIT_ARRAY and constructors, and `docs` and imaged's sources on every `origin/*` branch): only shlib-2. Its imaged refuses a library with constructors. Its `dynamic_start.c` and `atexit.c` run the program's own arrays from libc.so.
- **A gap, not only a refusal:** imaged did not read a library's DT_FINI or DT_FINI_ARRAY at all. A library with destructors and no constructors was linked, and its destructors never ran. No library had any yet (libc.so has none), so nothing failed. It is fixed here, as bug 1.
- The module comment of `link.rs` still listed TLS descriptors as refused, which shlib-3 had made untrue. That is corrected here too.

## What was done

- **imaged's linker** (`user/src/bin/imaged/link.rs`):
  - It reads every object's DT_INIT, DT_INIT_ARRAY, DT_FINI and DT_FINI_ARRAY. An array must be whole addresses in the object's file, at most 65536 of them.
  - A library's DT_PREINIT_ARRAY is refused: the ELF standard allows one only in a program.
  - **If any library has constructors or destructors,** the image gets one array of each (`ordered_arrays`), in a read-only segment of its own. Each entry is relocated like any address. They are named by two headers of TheTaaJ's own, in the OS-specific range: `PT_TAAJ_INIT_ARRAY` (0x60007a01) and `PT_TAAJ_FINI_ARRAY` (0x60007a02).
  - **The order**, as a dynamic linker's:
    - Every library is constructed before the libraries and program that need it: the libraries in reverse of the order they were found (breadth first from the program), then the program.
    - In each object, DT_INIT comes before its DT_INIT_ARRAY.
    - The fini array is laid out in the same order, with each object's DT_FINI before its DT_FINI_ARRAY. libc runs it from its end, so the program's destructors run first, each object's DT_FINI after its array, and each library after everything that needs it.
    - Entries of 0 or -1 ("none") are left out.
  - With no library constructors, the image is as before. `link::VERSION` is now "imaged-link 4".
- **libc.so** (`libc/c/atexit.c`, its `TAAJ_SHARED` part):
  - Constructors and destructors are found from the program's headers (`getauxval(AT_PHDR)`). The kernel gives the headers already moved with the image, since it moves every header but the stack's (`elf::Image::place`).
  - If the two arrays are there, they are run. They include the program's own arrays. If not, the program's own arrays are run, as before. libc.a (static programs) is unchanged.
- **The kernel** is unchanged: it skips header types it does not know.

## Bugs

**1. A library's destructors were never run** (shlib-2's linker).
- **Evidence:** `Object::read_dynamic` looked only at DT_INIT and DT_INIT_ARRAYSZ, to refuse them. DT_FINI and DT_FINI_ARRAY were read by nobody, and libc.so ran only the program's fini array.
- **Effect:** a library with a destructor and no constructor (a C++ library's static objects have both, but a C library can have either) would have been linked, and its destructor would never have run: no flush, no clean-up at exit. No such library existed yet.
- **Fix:** every object's destructors are in the image's fini array, in order.
- **Proof:** the host test `every_objects_constructors_in_one_array_on_*` finds `b_fini` and `b_dtor` (libb.so's DT_FINI and its array) in the image's fini array, in place. For the night, `imaged-test` checks "libtls: its destructor ran".

**2. In the test, clang ran a constructor at compile time.** The first run of the new host test was missing `b_ctor`. clang's optimiser had evaluated it while compiling (it only stored to a static), so it was never in libb.so's `.init_array`. This is the compiler's right, not a linker bug. The test's static is now `volatile`, so the constructor stays a function.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The order is worked out once, by imaged, and kept with the image. libc reads the headers once per array end at start and at exit. A program whose libraries have no constructors is linked as before |
| Safe | Arrays are checked against their object's file and bounded. "None" entries are skipped. Nothing is run that the objects did not name |
| Microkernel | All in imaged and libc. The kernel gains nothing: two more headers it passes over |
| Portable | The same on both CPUs, host-tested on both |

## Not done

- **DT_PREINIT_ARRAY** is allowed only in the program, where libc's start does not run it yet. No program here has one.
- **RELRO** (the GOT read-only after relocation) is the rest of K216 step 2's list.

## Testing note

Host tests in the day (boot tests run at night):
- `imaged-link-test` (`make libc-test`): 12 passed, 3 of them new:
  - `libraries_construct_before_whoever_needs_them_and_destruct_after`: the order, with DT_INIT and DT_FINI first in each object, and "none" entries left out;
  - `every_objects_constructors_in_one_array_on_x86_64` and `..._on_aarch64`: clang and ld.lld build a program needing liba.so, which needs libb.so (`-init` and `-fini`). The image's init array is `b_init, b_ctor, a_ctor, p_ctor` and its fini array `b_fini, b_dtor, a_dtor, p_dtor`, by name (`llvm-nm`).
- `atexit.c` compiles both ways (static and `TAAJ_SHARED`) for both CPUs.
- **The new libtls.so and dyntls,** built by hand with the Makefile's flags against the libc.so built for shlib-3:
  - dyntls has no copy relocation;
  - imaged's linker links it with libtls.so and libc.so on both CPUs: 737 relocations for the kernel on x86_64, 1029 on AArch64.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`. dyntls now also checks that libtls.so's constructor ran before its own. The test wants "libtls: its destructor ran", written after main returned.
- `boot64-test` and `aarch64-test`: static programs' constructors, through libc.a, unchanged.
