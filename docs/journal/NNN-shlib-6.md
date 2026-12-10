# dl_iterate_phdr once per object: an unwinder finds a library's code (shlib-6, K216 step 4)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `shlib-5` (on shlib-4, shlib-3, spawn-5, spawn-4, shlib-2): merge after it.*

## What was asked

My pick after shlib-5 (mailbox 97): the rest of K216 step 4, "`dl_iterate_phdr` for C++ exceptions and Rust's unwinding", for programs imaged links with libraries.

## What was found

- **Earlier work** (search first, every branch): only libc's `dl_iterate_phdr` of entry 100. It reports one object, the program, with the headers the kernel gives (PROGRAM_HEADERS).
- An image imaged links is several objects in one: the program, and libc.so and any other library. Its own headers are imaged's:
  - the loads;
  - TLS;
  - each RELRO;
  - the arrays.

  None of them is any object's PT_GNU_EH_FRAME, and nothing says where one object ends and the next begins.
- An unwinder (LLVM's libunwind, libgcc, Rust's backtrace) finds the frame description of an address by calling `dl_iterate_phdr`. It then takes the object whose PT_LOAD holds the address, and that object's PT_GNU_EH_FRAME. In an image it could find neither: no unwinding through any code of a linked image, not even the program's own.
- **Today this breaks nothing.** No dynamic program carries unwinding tables:
  - TheTaaJ's C programs discard `.eh_frame` (`user/user.ld`);
  - libc.so has an empty one (0x1c bytes);
  - C++ programs, which have them, are static (`user/cxx.ld`, `--eh-frame-hdr`).

  It would have broken the first dynamic C++ program (K216 step 7), and the first library built with unwinding tables.
- `link.h` said `dlpi_addr` is 0 because "programs are not moved". That has not been true since K25. It is 0 because the kernel gives the headers already moved.

## What was done

- **imaged** (`user/src/bin/imaged/link.rs`): every image gets a table of its objects, in a read-only segment of its own, named by a third header of TheTaaJ's own, `PT_TAAJ_OBJECTS` (0x60007a03).
  - It holds each object's name, its base, and its own program headers as in its file. The program comes first, then the libraries in the order they were found.
  - The table needs no relocation. Its first word is the address it was linked at, so libc finds how far the kernel moved the image: the header's p_vaddr minus that word.
  - `link::VERSION` is now "imaged-link 6".
- **libc** (`libc/src/dynamic.rs`): if the program's headers include `PT_TAAJ_OBJECTS`, `dl_iterate_phdr` calls back once per object, as a dynamic linker does.
  - `dlpi_addr` is the object's base, moved.
  - `dlpi_phdr` points at the object's own headers.
  - `dlpi_name` is "" for the program (as glibc gives it) and the library's name otherwise.
  - The image's one thread-local block is reported with the program as module 1, since the libraries' parts are in it (shlib-3).
  - Without the table, one object, as before.
- `link.h`'s comments are corrected.

## Bugs

**1. No unwinding through any code of an image imaged linked** (imaged-1 to shlib-5).
- **Evidence:** the image's headers (`link.rs`, "The headers") never included a PT_GNU_EH_FRAME. libc's `dl_iterate_phdr` reported one object.
- **Cause:** the image was made for the kernel's loader, which needs only the loads. What an unwinder reads was not carried over.
- **Effect:** none yet (see above). It would have been the first dynamic C++ program's exceptions failing (`terminate`).
- **Fix:** the objects' table.
- **Proof:** the host test checks that each object's `.eh_frame_hdr` is found through the table in the loaded image (below). For the night, dyntls asks `dl_iterate_phdr` on TheTaaJ.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The table is made once, with the image, and is a few hundred bytes. libc reads it in place, with no copy and nothing at start |
| Safe | Read-only, written by imaged from the objects' own files, with no relocations to get wrong |
| Microkernel | The kernel is unchanged: one more header it passes over |
| Portable | The same on both CPUs |

## Not done

- **`--eh-frame-hdr` for libc.so and the libraries:** they have no unwinding tables to index (libc.so's `.eh_frame` is empty). It comes with the first library that has tables: K216 step 7, libc++ shared.
- **`dladdr`** (an address's object and symbol) could use the same table; nothing asks for it yet.

## Testing note

Host tests in the day (boot tests run at night):
- `imaged-link-test`: 12 passed. `a_program_and_its_library_become_one_image_on_x86_64` and `..._on_aarch64` now build their library and program with unwinding tables and `--eh-frame-hdr`, link them, load the image as the kernel does, and read the objects' table as libc does. They check:
  - its linked address;
  - two objects;
  - their names and bases;
  - each object's every header;
  - each one's `.eh_frame_hdr` found at `dlpi_addr + p_vaddr`, byte for byte as in its file.
- libc: `cargo check` for x86_64 and AArch64. dyntls compiles for both with `-Wall`.
- **libc.so rebuilt, done** (2026-12-10, 18:53-18:54, in the sweep worktree at this branch's tip 9780cfb31, `make libc-shared64 libc-shared-aarch64` under a sweep lock; log `libc-so-shlib6.log`): libc.so with the new `dl_iterate_phdr` built for both CPUs (1120304 bytes x86_64, 1153568 AArch64), and dyntls linked against it on both (it needs libtls.so and libc.so). No errors, no warnings. Whether dyntls's `dl_iterate_phdr` checks pass is for the night's `imaged64-test`.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: dyntls now also checks `dl_iterate_phdr`. It wants three objects, named "", "libtls.so" and "libc.so", and each object's loaded segments must hold its own code (`main`, `lib_bump`, `printf`), as an unwinder finds a function's object. Otherwise it says WRONG, and the test's "thread-locals right" check fails.
- `boot64-test`, `aarch64-test`: static programs' `dl_iterate_phdr`, one object, unchanged (C++ exceptions in `cxx64-test`).
