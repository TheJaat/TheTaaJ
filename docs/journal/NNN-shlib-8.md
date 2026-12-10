# Loading a library later: dlopen over imaged's Load and the kernel's map (shlib-8, K216 step 5's second half)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `shlib-7`: merge after it. libc's part, then (after TheJat-WSL's yes) the kernel's calls, then init's grant, imaged's Load, and dlopen over them.*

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

**TheJat-WSL said yes (their mailbox 22), with two changes,** both in the kernel's map call:
1. **Provenance.** `PROCESS_MAP_IMAGE` must accept only an image made by imaged, by the same check `PROCESS_SPAWN_IMAGE` uses. If that check is weaker than "made by imaged" (for example, any sealed object), both calls are tightened the same way, with a test that a self-built sealed image is refused by both.
2. **The whole fix-up list is validated before anything is mapped.** Every offset must be aligned and inside a writable segment of that image. Every image index k must be below the process's image count (at most 32). Anything else is refused, with nothing mapped.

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

## The kernel's half (after TheJat-WSL's yes)

- **What `PROCESS_SPAWN_IMAGE` checks today** (looked at first, as change 1 asks):
  - The caller must hold the **launcher**, which only init has.
  - The image must be a memory object the caller can READ: plain memory, not a pager's, at most `PROGRAM_IMAGE_MAX`. It may be sealed (then its pages are shared) or not (then it is read or copied).
  - **Nothing asks who made it.** init runs whatever image object an asker sends: a static program read from a file, a program built on TheTaaJ with tcc or clang, or imaged's prepared image of a dynamic one.
  - So the check is weaker than "made by imaged". But tightening spawn the same way would stop every static program, and every program built on the system, from running, and that is what spawn is for. I asked (mailbox 137).
  - **Decided (TheJat-WSL, their mailbox 25): spawn stays as it is.** The two calls differ on purpose:

    | Call | Who may | Which images |
    |---|---|---|
    | `PROCESS_SPAWN_IMAGE` | the launcher's holder (init) | any readable image: a start is init's decision, and static and self-built programs must run |
    | `PROCESS_MAP_IMAGE` | the process itself | only images imaged marked: the one door for code into a *running* process, open only for what imaged linked from the signed libraries |
- **Change 1, provenance: a mark only imaged can set.**
  - **A new kernel object, the linker** (`Object::Linker`). The kernel offers it to init (a message "linker", as `trace` and `log` are offered). init will give it to imaged alone.
  - **`MEMORY_MARK_LINKED` (84)** takes the linker and a sealed object, and marks the object. The mark is a bit beside SEALED in the object's `writers` word, so it can only be set on a sealed object: what was marked can never change afterwards. A composed object (`MEMORY_COMPOSE`) starts unmarked, even if its pieces were marked, so a process cannot assemble a marked image out of a real one's pages.
  - **`PROCESS_MAP_IMAGE` (83)** maps only a marked image (`may_map_late`: sealed and linked). Anything else is `AccessDenied`, including a sealed copy of a real image that the process made itself.
- **Change 2, the whole fix-up list first: `elf::parse_late`.**
  - The image must be position-independent (`NotMovable` otherwise), and W^X holds as at a start.
  - Each relocation is RELATIVE, or the new `R_TAAJ_IMAGE_BASE` with k in the symbol field and **k below the process's image count**.
  - Each one is **8 aligned bytes inside a writable segment of this image.** This holds for RELATIVE ones too: a start may have RELATIVE relocations in its constants, but a late image may not.
  - The kernel parses the whole table before it takes a place or a frame. One bad entry refuses the image, and nothing is mapped.
  - The relocations of the new kind are kept apart (`Image::foreign`). `place` moves where they are written but not what is written. `resolve(biases)` then makes them ordinary relocations, and refuses again, changing nothing, if a k is past the biases it was given.
- **`PROCESS_IMAGE` (82)** gives a handle (READ and TRANSFER) to the process's own image k, for imaged to link against. Each process now keeps a list of its images (`images`: the load bias, and the sealed file if it had one), at most `abi::image::IMAGES_MAX` = 32. The start image's sealed file is kept there even when none of its pages is shared, so that imaged can read it.
- **`process::map_image`, all or nothing:**
  1. The checks: the count, and `parse_late`.
  2. A place in the mapping area (`Mapping::Image`, which holds the object).
  3. The pages, made with no lock held, because a big library is a lot of copying (the lesson of entry 286). Whole file pages of code and constants are the sealed object's frames. Every other page is a frame of the process's own: charged, zeroed, filled, with the relocations written in, and the instruction cache told for code.
  4. Everything mapped at once, under the mappings, tables and images locks. The image count is checked again there, so two threads mapping at once cannot pass 32.
  On any failure, the frames are given back and uncharged, and the place is freed.
  - Unlike a start, nothing is left for later: no copy-on-write and no .bss filled at the first touch. Those lists are fixed when a process starts.
  - RELRO pages are mapped read-only.
  - `MEMORY_UNMAP` of a late image is `AccessDenied` (dlclose unloads nothing). A fault in one is not ours, as for any mapped page.
- **Where it is placed:** the first free range from the mapping area's random start (K25). Late images one after another lie side by side. That is the same randomness as memory objects get, not a fresh place for each image. This could be improved later if wanted.

## The user half: init, imaged, libc

- **init gives the linker to imaged.**
  - The kernel offers it to init as the message `linker` (one handle).
  - init keeps it, names it `linker` for service files, and makes the fact `linker` true. Only `imaged.service` asks for it: `grant linker none if linker` (startup handle 2).
  - `servicefile` knows the new fact.
- **imaged's protocol version 2** (`idl/imaged.idl`, generated into `protocols/` and `docs/protocols/imaged.md`):
  - `Load 2 {version, flags (bit 0 GLOBAL), count, name}` with an answer channel and an images channel;
  - `Image 3 {index, global}`, one per image on the images channel, each with a read-only handle to that image (`PROCESS_IMAGE`);
  - the answer is `Prepared`: IMAGE with the sealed, marked image, REFUSED with why, or NOT_NOW.
  - Prepare still accepts version 1, so older libc's spawn keeps working.
- **imaged's Load** (`imaged.rs`, `load`):
  - it reads the asker's images (at most `IMAGES_MAX`, each within the deadline), links with `link_late`, seals, marks with `MEMORY_MARK_LINKED`, and answers with a duplicate that has only the image rights;
  - it says `[imaged] linked NAME for a running process, against its N images, with [...]` or `[imaged] refused loading NAME later: WHY`.
- **`link_late`** (`link.rs`) links a library and what it needs that the process does not have into one late image:
  - it reads the process's images as untrusted (`Held`: every offset checked; a damaged image is refused, never read wrong - a test changes every byte of a real image's headers and table);
  - lookup: the global scope first, then the library's own (glibc's order for dlopen); a library the process already has is used where it is, never linked twice;
  - a reference into another image is `R_TAAJ_IMAGE_BASE` with its image's number, one into this image `RELATIVE`: imaged never learns where anything was put;
  - refused, with why: thread-locals (shlib-9), relocations outside writable segments, constructors that point into other images;
  - the constructor and destructor arrays sit in a writable segment of their own under a `PT_GNU_RELRO`: the kernel writes them, then maps them read-only.
- **libc's dlopen** (`libc/src/dynamic.rs`):
  - a library the process holds gives its handle (by name or by its last part); RTLD_GLOBAL promotes one loaded local;
  - otherwise only `/system/lib` names are asked for (`imaged::library_name`). It hands imaged every image (`PROCESS_IMAGE`), asks `Load`, waits at most `LOAD_PATIENCE_TICKS`, and reads the image's headers *before* `PROCESS_MAP_IMAGE`: after the map nothing can fail;
  - the record is reserved before, written after (`loaded::load`); then the destructors are registered with `__cxa_atexit` (so exit runs them before the program's, the latest image first), then the constructors run, once, under the dlopen lock;
  - imaged's reason becomes dlerror's text;
  - handles name (image, object); dlsym's scopes, dladdr and `dl_iterate_phdr` cover the late images (an unwinder finds frames in them).
- **The boot test** (`imaged-test.sh`, both CPUs):
  - `dlopentest` (a C program linked with libc.so only) loads `liblate.so`, which needs `liblatedep.so`: references into the program (`dlopentest_value`, exported by `--export-dynamic-symbol='dlopentest_*'`), into libc.so (`strcmp`), into its dependency and into itself; constructors once and in order; local, then promoted; dlsym, dladdr, dl_iterate_phdr; its destructor at exit. A library nobody has, a path outside `/system/lib`, and `liblatetls.so` (thread-locals) are refused;
  - `maplate` (Rust) tries `PROCESS_MAP_IMAGE` on its own start image, a sealed copy it made itself, and an unsealed one, and marking without the linker handle: every one must be refused. This is the check TheJat-WSL's change 1 asked for;
  - `tools/build-libc-so.sh` builds the test libraries from `LIBC_SO_LIBRARIES`; a library's ` * needs: NAME` line links it with others; those in `LIBC_SO_LATE` are never linked with a program.

## Bugs

- **libc.so exports none of the memory and string helpers.** Found by the host check of the boot test's files: `liblate.so` first took `strlen` from libc.so, and `link_late` refused it ("needs the symbol strlen, which neither the program nor its libraries have").
  - Evidence: `llvm-readelf --dyn-syms build/c/libc.so` has no `memcpy`, `memset`, `memmove`, `memcmp`, `bcmp` or `strlen`. They come from compiler_builtins, whose symbols are hidden in libc's Rust archive; `tools/build-libc-so.sh` puts them in `libc_nonshared.a`, so each program has its own copy and none is exported.
  - Cause: from shlib-2 on. Programs were never hurt (each links its own copy), but **a shared library that calls `memcpy` - which compilers emit by themselves - cannot be linked**, ahead of time or later, unless it carries its own.
  - Not fixed here (it changes libc.so for every program). The test library uses `strcmp`. A new item for the next shlib step: export them from libc.so (an exported wrapper per helper, or compiler_builtins' objects linked without hidden visibility), with a test that links a library calling `memcpy`.
- **Two test mistakes of my own, found by the host tests before any boot:** the test library's constructors were folded away by the optimizer (GlobalOpt evaluated them at compile time, leaving no `.init_array`), so their bodies now read a `volatile`; and `Held::read` first moved each object's addresses to the image's, which broke every lookup through its dynamic section - it now moves only where the bytes are.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The lock is one uncontended compare-and-swap for dlopen, dlsym and dladdr. A program linked whole never takes it |
| Safe | Failure leaves the process unchanged: the record is reserved before any map and given back on failure (host-tested, including no map when no record can be had). Unknown flags are refused. In the kernel, only imaged-marked sealed images are mapped, and every relocation is checked before anything is mapped (host-tested: every bad place, every bad k, either kind) |
| Microkernel | The kernel gains three small calls, and no knowledge of symbols: it adds "base of image k" at offsets imaged chose and the kernel checked. Linking stays in imaged, in user space |
| Portable | Both CPUs: libc and the user programs built for x86_64 and AArch64; `link_late` tested on both, including the boot test's own files |

## Not done

- Spawn's check is not tightened, by decision (see "The kernel's half": TheJat-WSL's mailbox 25).
- Thread-locals in a late library: refused until shlib-9's static reserve.
- `RTLD_NEXT`: shlib-10.
- libc.so exporting the memory helpers (Bugs above).
- No separate `dlopen64-test`: the checks are in `imaged64-test` and `aarch64-imaged-test`, which already build libc.so and its programs.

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

The kernel's half:
- `cargo test --lib` (kernel64, the host's triple): 344 passed, 1 ignored. There are 3 new tests in `elf`:
  - `a_late_image_points_into_the_images_before_it`: RELATIVE plus base of 0 and base of 1, placed and resolved.
  - `a_late_images_relocations_are_all_checked_before_anything`: k at or past the count, k with no images, k = u32::MAX; for both kinds, in the constants, in code, across a line, past the end, and at u64::MAX - 3; a start still allowed RELATIVE in its constants; the new kind refused at a start; a fixed late image; no entry needed; W^X.
  - `resolving_with_fewer_images_changes_nothing`.
- `abi`: 62 passed.
- `cargo check --release`, x86_64 and AArch64: clean.

The user half:
- `make libc-test`: exit 0, all passed (with `loaded-test`, `symbols-test`, and `imaged-test`'s 9: Load's message, Image's, and `library_name`).
- `link.rs` (`rustc --test`): 21 passed, 2 ignored. New: `a_library_loaded_later_points_into_the_images_before_it_on_x86_64` and `_on_aarch64`, `a_damaged_image_is_refused_not_read_wrong`, and `the_boot_tests_late_library_links_against_its_program` - run with `TAAJ_C_DIR=build/c` and `build/c-aarch64` on the real `dlopentest`, `libc.so`, `liblate.so`, `liblatedep.so` and `liblatetls.so`: passed for both CPUs (this test found the Bug above).
- `make libc-shared64 user64 libc-shared-aarch64 user-aarch64`: built.
- `sh -n imaged-test.sh`: clean.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: dyntls with the shlib-7 and shlib-8 checks; `dlopentest` ("dlopentest: loaded later right", liblate's destructor at exit); `maplate` ("every try refused"); imaged's version is now 2;
- every boot test that starts programs, since spawn now keeps each program's sealed file in its image list and init grants imaged the linker: `boot64-test`, `spawn64-test`, `services64-test`.
