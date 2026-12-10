# Thread-locals in several objects linked into one block, and TLS descriptors (shlib-3, K216 step 4)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `spawn-5` (on spawn-4, on shlib-2): merge after them.*

## What was asked

The coordinator asked for my pick of the next item in sched, K212 or K216, with no overlap with anyone. I chose K216 step 4: "thread-local storage across libraries". Until now imaged refused a program whose thread-locals were in more than one of its objects (shlib-2). It also refused TLS descriptors, which clang uses by default on AArch64 for position-independent code. So no library with a thread-local could be linked on AArch64 at all.

## What was found

- **Earlier work** (the coordinator's lesson: search first). `git log --all` (`--grep`/`-S` for TLS, thread-local and K216) and `docs/items` on every `origin/*` branch found nothing on this step: only K216's own row, shlib-2's journal (which lists it as not done) and libc's static TLS (`libc/src/threads.rs`, The-Jat's step B, which this builds on).
- **libc.so has no thread-locals** of its own (shlib-2's journal). So today's dynamic programs (dchello, dclib) never met the refusal. It matters for the libraries to come, such as libc++ (`thread_local`) or any library with a `__thread`.
- **libc lays a thread's block out from the image's one PT_TLS** (`area_layout`):
  - x86_64: the block ends at the thread pointer.
  - AArch64: it starts 16 bytes after the thread pointer, plus the template's address within its alignment (desktop-2's fix).
  - A program's own code already holds its thread-locals' offsets from the thread pointer, computed by lld for its block alone. So the program's part must stay exactly where lld assumed it.

## What was done

All in imaged's linker (`user/src/bin/imaged/link.rs`), plus two small functions in libc.

- **One block made of every object's part** (`combined_template`), laid out as a dynamic linker lays out the static TLS:
  - **x86_64:** the libraries' parts come first, each on its own alignment, and the program's part comes last. It ends at the thread pointer, its size rounded up to its alignment below it, which is where lld put it.
  - **AArch64:** the program's part comes first, at the offset its own template's address gave it. The libraries' parts follow, each on its alignment in memory (the block's start plus its offset).
  - The combined template holds each part's initial bytes at its offset, with zeroes between. It goes in a read-only segment of its own, at the address within its alignment that makes libc find the block where the program's part needs it. The image's one PT_TLS names that segment.
  - With a single object's thread-locals, the template stays where it was, as before.
- **Every TLS relocation is resolved against that block** (module 1, its object's offset plus the symbol's):
  - the module (DTPMOD), the offset in the block (DTPOFF), the offset from the thread pointer (TPOFF);
  - and now **TLS descriptors** (R_AARCH64_TLSDESC, R_X86_64_TLSDESC). These are written as two words: libc's `__taaj_tlsdesc_static` (relocated like any address) and the offset from the thread pointer. A static linker would rewrite the code instead; imaged rewrites no code, so the descriptor's function hands back the fixed offset.
- **libc** (`libc/src/dynamic.rs`), for code built position-independent:
  - `__taaj_tlsdesc_static`: on x86_64 `mov rax, [rax + 8]; ret`, on AArch64 `ldr x0, [x0, #8]; ret`. It touches no other register, as the descriptor ABI promises its caller.
  - `__tls_get_addr` (the general-dynamic model, x86_64's default): this thread's block plus the offset. Module 1 is the only one; any other gets null.
  - Both are exported by libc.so, like every libc function (`readelf --dyn-syms` shows its Rust functions, such as `dl_iterate_phdr` and `getauxval`).
- `link::VERSION` is now "imaged-link 3": an image kept by the older linker is never taken.

## Bugs

**1. AArch64: an offset from the thread pointer was wrong for a template off its alignment** (shlib-2's linker).
- **Evidence:** the linker counted the block's start as 16 rounded up to the alignment. libc counts it as 16 plus (template address - 16) modulo the alignment, as lld does since desktop-2 (journal of that night: ground.c's template at 0x440de0, aligned to 64, puts the block 32 after the thread pointer, not 64).
- **Effect:** a library's initial-exec or descriptor thread-local, in an object whose template is not on its alignment, would read 32 bytes off. No program had one yet (libc.so has no thread-locals), so nothing failed.
- **Fix:** `Tls::from_thread` counts as libc does, from the template's real address.
- **Proof:** the host test `aarch64s_block_starts_with_the_programs_part_where_its_address_put_it` uses 0x440de0 on 64 and expects 32.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Nothing added to a start or to libc's thread creation: the block is laid out once, by imaged, and kept with the image. A thread-local reached through a descriptor costs one call that returns a constant |
| Safe | Parts are laid out on their alignment and checked: a size smaller than the bytes, an alignment that is not a power of two, or one beyond 64 KiB is refused. No code is rewritten |
| Microkernel | All in imaged and libc. The kernel is unchanged (one PT_TLS, as for a static program) |
| Portable | Both CPUs, each with its own ABI's layout, host-tested on both |

## Not done

- **Thread-locals in a library loaded later** (`dlopen`, step 5) would need a block per module. That is not needed while every image is linked whole before it starts.
- **Rewriting TLS code** to the faster local-exec sequences, as a static linker does. The descriptor call is a few cycles; the night's numbers would show whether it matters.

## Testing note

Host tests in the day (boot tests run at night):
- `imaged-link-test` (`make libc-test`): 9 passed, 5 of them new:
  - `x86_64s_block_ends_with_the_programs_part_at_the_thread_pointer`: three parts, their offsets, the block's size, the program 16 below the thread pointer as lld said, and each part's bytes in the template;
  - `aarch64s_block_starts_with_the_programs_part_where_its_address_put_it`: bug 1's numbers, and each library on its alignment in memory;
  - `libraries_alone_share_a_block_and_nonsense_is_refused`;
  - `thread_locals_of_several_objects_make_one_block_on_x86_64` and `..._on_aarch64`. clang and ld.lld build a program and two libraries, each with an initialised `__thread`: initial-exec on x86_64 (R_X86_64_TPOFF64), the default descriptors on AArch64 (R_AARCH64_TLSDESC). After linking:
    - there is one PT_TLS;
    - a thread's block is made from it as libc makes it;
    - every GOT word or descriptor imaged wrote leads to its own variable's initial value (7, 0, 9);
    - each descriptor's first word is the resolver, where it was loaded.
- `cargo check` of libc (x86_64 and AArch64): clean.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: the images are linked by "imaged-link 3". These boots also run the new **`dyntls`** (`libc/programs/dyntls.c`), linked with **`libtls.so`** (`libc/programs/libtls.c`) and libc.so.
  - `tools/build-libc-so.sh` builds the test libraries named in `LIBC_SO_LIBRARIES` (the Makefile sets `tls`), and links each program with them `--as-needed`, so dchello and dclib still name only libc.so.
  - libtls.so is built the way a library is: x86_64's general dynamic model (DTPMOD64 and DTPOFF64, calls to `__tls_get_addr`) and AArch64's descriptors. dyntls's own reference into it is initial-exec (TPOFF64).
  - dyntls checks:
    - both thread-locals' initial values, and the library's `.tbss`;
    - the library's address of its thread-local against the program's;
    - its code changing it;
    - a new thread starting from the initial values, and its changes staying its own.
  - The test wants "dyntls: thread-locals right", and "[imaged] linked /dyntls with libtls.so, libc.so".
  - On the host, `make libc-shared64 libc-shared-aarch64` builds with this branch.
    - libc.so exports `__tls_get_addr` and `__taaj_tlsdesc_static` on both CPUs (`readelf --dyn-syms`).
    - dyntls needs libtls.so and libc.so, and chello still only libc.so (`--as-needed`).
    - imaged's linker links dyntls with both (`link_these`): on x86_64, 1.19 MB and 732 relocations for the kernel, 0.15 ms; on AArch64, 1.67 MB and 1024 relocations, 0.19 ms.
    - Linking against a libc.so built before this branch fails, as it should, on the missing `__tls_get_addr`.
- `ground64-test` and `aarch64-ground-test`: thread-locals in static programs, whose layout is libc's and unchanged.
- `thread64-test` and `aarch64-thread-test`.
