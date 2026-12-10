# Loading a library later, libc's part first: the dlopen lock, its flags, the record before the map (shlib-8, K216 step 5's second half)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `shlib-7`: merge after it. A step in progress: libc's part, then (after TheJat-WSL's yes) the kernel's calls; imaged's LOAD and the test next.*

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
  - So the check is weaker than "made by imaged". But tightening spawn the same way would stop every static program, and every program built on the system, from running, and that is what spawn is for. **Not done: asked** (mailbox 134). The difference is that spawn starts a *new* process, whose start init decides, while the map adds code to a *running* one. That is the door change 1 is about, and it is shut below.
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

## Bugs

None found.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The lock is one uncontended compare-and-swap for dlopen, dlsym and dladdr. A program linked whole never takes it |
| Safe | Failure leaves the process unchanged: the record is reserved before any map and given back on failure (host-tested, including no map when no record can be had). Unknown flags are refused. In the kernel, only imaged-marked sealed images are mapped, and every relocation is checked before anything is mapped (host-tested: every bad place, every bad k, either kind) |
| Microkernel | The kernel gains three small calls, and no knowledge of symbols: it adds "base of image k" at offsets imaged chose and the kernel checked. Linking stays in imaged, in user space |
| Portable | Both CPUs (libc checked for x86_64 and AArch64; dyntls compiled for both) |

## Not done

- **Spawn's check is not tightened** (see "The kernel's half"). This is asked in mailbox 134.
- init giving the linker to imaged, and imaged marking what it links. Until then, no image is marked and every map is refused.
- imaged's LOAD (protocol version 2).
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

The kernel's half:
- `cargo test --lib` (kernel64, the host's triple): 344 passed, 1 ignored. There are 3 new tests in `elf`:
  - `a_late_image_points_into_the_images_before_it`: RELATIVE plus base of 0 and base of 1, placed and resolved.
  - `a_late_images_relocations_are_all_checked_before_anything`: k at or past the count, k with no images, k = u32::MAX; for both kinds, in the constants, in code, across a line, past the end, and at u64::MAX - 3; a start still allowed RELATIVE in its constants; the new kind refused at a start; a fixed late image; no entry needed; W^X.
  - `resolving_with_fewer_images_changes_nothing`.
- `abi`: 62 passed.
- `cargo check --release`, x86_64 and AArch64: clean.

**Boot tests for the night:**
- the libc.so rebuild and `imaged64-test` (dyntls with the shlib-7 and shlib-8 checks);
- every boot test that starts programs, since spawn now keeps each program's sealed file in its image list: `boot64-test`, `spawn64-test`;
- `dlopen64-test`, when it exists: a self-built sealed image refused by `PROCESS_MAP_IMAGE`, and a marked one mapped.
