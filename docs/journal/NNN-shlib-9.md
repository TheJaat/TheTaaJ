# Thread-locals in a library loaded later: a static reserve in every thread (shlib-9, K216)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `shlib-10`: merge after it. Designed in mailbox 148; `threads.rs`'s part is a thread part, in sched's lane (`docs/lanes.md`, mailbox 151); the coordinator's go.*

## Measured first

Real libraries' thread-local parts (PT_TLS's memsz, the host's files):

| Library | Bytes |
|---|---|
| libstdc++ | 32 |
| glibc | 128 |
| libpython 3.14 | 25 |
| libLLVM 21 | 48 |
| libgomp | 136 |
| libssl, libz, sqlite | none |
| TheTaaJ's libc.so | none |
| libtls.so (shlib-3's test library) | 16 |

glibc keeps a "static TLS surplus" of 1664 bytes for libraries loaded later. **Chosen: 1 KiB.** That fits several of the biggest above, and costs 1 KiB more zeroed memory per thread, and only in a program imaged linked. A program linked whole can load nothing, and keeps no reserve.

## What was done

- **libc, `threads.rs`** (the thread-local area):
  - `read_template` notes `PT_TAAJ_OBJECTS`: such a program keeps a reserve (`RESERVE` = 1024 bytes).
  - `area_layout` puts the reserve below the block on x86_64 (more negative offsets from the thread pointer) and after it on AArch64, and keeps the thread pointer on `RESERVE_ALIGN` (64 bytes). The program's own variables stay where its linker put them.
  - `reserve_free` gives the free range, from the thread pointer.
  - `add_late_parts` records a late image's parts (at most `LATE_PARTS_MAX`, 64), shrinks the free range, and copies each template into the main thread's reserve and every thread's in `THREADS`, holding `THREADS`.
  - `pthread_create` copies the recorded parts into a new thread's area with `THREADS` held, just before the thread is listed. So a thread is either listed when a part is added (and gets the copy), or made after (and copies it itself). No thread is missed.
  - `thread_pointer()` reads the thread pointer.
- **libc, `dynamic.rs`:**
  - dlopen sends `Reserve(low, high)` after the images (Load version 3);
  - it reads the image's `PT_TAAJ_LATE_TLS` headers before the map, and refuses before mapping if more parts would come than can be recorded;
  - after the map, before the constructors, it calls `add_late_parts` with each template's moved address;
  - `__tls_get_addr` takes module 2 (`TLS_MODULE_FROM_THREAD`) as "this offset from the thread pointer".
- **imaged, protocol 3** (`idl/imaged.idl`): a new message `Reserve 4 {low: i64, high: i64}`, sent on the images channel after the Images. A Load of version 3 is followed by one; a version 2 Load has none, and a library with thread-locals is refused for it, as before.
- **`link_late`** (`link.rs`) gains `reserve: Option<(i64, i64)>`:
  - **placing:** each new library's part is placed in the free range: x86_64 from the top down, AArch64 from the bottom up, each on its own alignment. The thread pointer is on 64 bytes, so a part aligned to more is refused, and so is a part that doesn't fit ("N bytes on A, and M left in the reserve").
  - **the relocations, written as constants into the image, none for the kernel:** the module is 2; DTPOFF and TPOFF are the part's offset from the thread pointer plus the symbol plus the addend; a TLS descriptor's first word is libc.so's resolver (a reference into image 0) and its second the offset, as at a start.
  - **one `PT_TAAJ_LATE_TLS` header per part:** the template at p_vaddr (moved by the kernel), p_filesz and p_memsz, its alignment, and its place from the thread pointer in p_paddr.
  - **refused:** a thread-local of a library loaded earlier, used by a new one ("not yet").
- **The test library** `liblatetls.c` now has the general-dynamic `late_tls`, a 32-byte-aligned `late_big`, and an initial-exec `late_ie`. Each CPU's build covers every kind: x86_64 DTPMOD64, DTPOFF64 and TPOFF64; AArch64 TLSDESC and TLS_TPREL64 (checked with `llvm-readelf`).
- **`dlopentest`:**
  - a thread is started *before* the load and checks after it;
  - the main thread checks the initial values;
  - a thread made after the load checks them, and that its writes are its own (and its address aligned);
  - the main thread's value is unchanged by theirs;
  - **the library's constructor sees its thread-locals already in place** (`late_tls_constructor_saw`: 5 + 11). This was TheJat-WSL's point (mailbox 26): the templates are copied into every live thread, under THREADS, before the library's constructors run and before dlopen returns. `dlopen` did so already (`add_late_parts`, then `__cxa_atexit`, then the constructors); this check holds it to that.
  - It says "dlopentest: liblatetls.so's thread-locals right in 3 threads".

**Why the offsets can be constants:** every thread's area is laid out the same way, with the reserve at the same place from its thread pointer. A part placed once is at the same offset in every thread, present and future, as a start image's are (shlib-3).

## Bugs

- **Two test mistakes of my own, found by the host tests:**
  - the first host test assumed `big` came first in the template; lld put `t` first. It now finds each by its symbol's value;
  - `dlopentest.c` cast an `int` to `void *`, which clang's `-Werror` refused. It now casts through `long`.
- **No bugs in the code found.**

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A late library's thread-locals cost what a start image's do: a constant offset (or one call returning it). 1 KiB more zeroed per thread, in programs imaged linked only. Thread starts to be measured at night (`thread64-test`, `schedbench64-test`) |
| Safe | imaged places parts only in the range libc gave, and libc records them before any code runs; a library that does not fit is refused with nothing mapped. No kernel change: the kernel still checks only RELATIVE and image-base relocations |
| Microkernel | Nothing in the kernel: libc owns the reserve, imaged the layout |
| Portable | Both CPUs, each with its own direction, models and relocations, host-tested on both |

## Not done

- **Dynamic TLS** (a part allocated per thread on first use, for libraries that do not fit): refused instead. Measure first: the biggest real part above is 136 bytes.
- **A library's thread-local used by a library loaded later:** refused ("not yet"). It needs the earlier image's layout; imaged could read it from that image's `PT_TAAJ_LATE_TLS` headers.
- **libc.so's `memcpy` family** (shlib-8's Bugs): still open, mailbox 145.

## Testing note

Host, in the day:
- `link.rs` (`rustc --test`): 23 passed, 2 ignored. New: `a_late_librarys_thread_locals_go_in_the_reserve_on_x86_64` and `_on_aarch64` (place, direction, alignment, the template's values, every initial-exec relocation's value; refused with no reserve, too small a reserve, a 128-byte alignment). `the_boot_tests_late_library_links_against_its_program` now also links the real `liblatetls.so` with a reserve, for both CPUs (`TAAJ_C_DIR=build/c`, `build/c-aarch64`).
- `make libc-test`: exit 0 (with `imaged`'s message test of Reserve).
- `cargo check --release` of libc and the user programs, both CPUs: clean. `make idl-check`: clean.
- `make libc-shared64 libc-shared-aarch64`: built.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: imaged speaks version 3; "[imaged] linked liblatetls.so for a running process"; "dlopentest: liblatetls.so's thread-locals right in 3 threads"; and the rest of dlopentest as before;
- every test that starts threads in a program imaged linked (the area's layout changed): `dyntls` (in imaged-test), `thread64-test` and `aarch64-thread-test` (static programs: no reserve, layout unchanged - a check that nothing moved), `schedbench64-test` (thread start times before and after).
