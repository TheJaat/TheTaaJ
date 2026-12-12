# dlsym, dladdr, and dlopen of what the image holds (shlib-7, K216 step 5's first half)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `shlib-6` (on shlib-5, shlib-4, shlib-3, spawn-5, spawn-4, shlib-2): merge after it.*

## What was asked

The coordinator: my highest-priority open item, K212's remaining steps or shlib's next. K212's steps 1-4 are built (spawn-1 to spawn-6). K216's steps 2-4 are built (shlib-2 to shlib-6), so step 5 is next: `dlopen`, `dlsym`, `dlclose`.

Searched first (mailbox 126): no `dlopen` work on any branch. libc's functions were stubs: `dlopen(NULL)` gave a handle, and `dlsym` always failed.

Step 5 is split in two:
- **This half:** what needs no new mechanism, because the image already holds every object.
- **The second half:** loading a library into a running program. It needs imaged to link a library onto a live process, and its design comes first.

## What was done

- **`libc/src/symbols.rs`** (new, pure, host-tested on its own by `make libc-test`). It reads an object's dynamic symbol table in place, as a dynamic linker does:
  - `Object { bias, phdr, phnum }`.
  - `tables()`: the PT_DYNAMIC's DT_SYMTAB, DT_STRTAB, DT_STRSZ, DT_GNU_HASH or DT_HASH, and DT_VERSYM. An unexpected DT_SYMENT is refused.
  - `lookup(name)`: through GNU's hash table (Bloom filter, bucket, chain), or the System V one.
    - A definition is GLOBAL, WEAK or GNU_UNIQUE, not undefined, and not hidden by its version.
    - A thread-local is reported as `Missing::ThreadLocal`, not given an address.
    - An IFUNC is marked, so its resolver can be called.
  - `nearest(address)`: the symbol whose bytes hold the address, else the nearest function or variable below it.
  - `needed()`: the object's DT_NEEDED names.
  - `contains()` and `start()`: an object's loaded segments.
  - `same_object(asked, name)`: dlopen's name matching, either the whole name or its last part.
- **`libc/src/dynamic.rs`**, using it on imaged's `PT_TAAJ_OBJECTS` table (shlib-6):
  - **`dlsym`:**
    - RTLD_DEFAULT and dlopen(NULL)'s handle search every object in the image's order: the program, then its libraries breadth first, which is the order imaged placed them in.
    - A library's handle searches it, then what it needs, breadth first, each once (a dynamic linker's dependency order).
    - An IFUNC's resolver is called and its answer given.
    - It fails, with dlerror saying why, for: a name nobody defines; a thread-local (the image's one block does not say where each library's part is); RTLD_NEXT (it needs the caller's address); a handle dlopen did not give; and a program linked whole.
  - **`dlopen(name)`:** a handle for an object the image holds. A handle is the address of `HANDLES[n]`, a static array of 256 bytes, so it needs no memory and nothing to free. Any other name fails with "not linked into this program's image (loading a library later is not built yet)". RTLD_NOLOAD behaves the same, since nothing is loaded either way.
  - **`dlclose`:** 0 for a handle dlopen gave, since nothing is unloaded; otherwise -1, with dlerror.
  - **`dladdr`:**
    - `dli_fname`: the object holding the address, named as the image names it (the program's path for the program, the library's name otherwise).
    - `dli_fbase`: where that object starts.
    - `dli_sname` and `dli_saddr`: the symbol, or the nearest below it (both null if none).

    It returns 0 if no object holds the address.
  - A program linked whole is unchanged: `dlopen(NULL)` gives a handle, `dlsym` finds nothing, `dladdr` says 0.
- **`dlfcn.h`**'s comment says what is there now.
- **`dyntls`** (the boot test's dynamic program) checks each of these on TheTaaJ:
  - `dlopen("libtls.so")`, and `dlsym` of `lib_bump` through it;
  - `dlsym(RTLD_DEFAULT, "printf")` is `&printf`;
  - a missing name, a thread-local, and a library the image lacks each fail, with dlerror;
  - `dladdr(lib_bump)` gives libtls.so and lib_bump;
  - `dlclose` succeeds.

## Bugs

None found.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Nothing at start: the tables are read only when asked, in place, through the hash table (a lookup costs a hash and a short chain, as in a dynamic linker). Nothing copied, nothing built |
| Safe | Only objects the image lists are read: imaged checked each file before it was linked. A string past its table's DT_STRSZ, a broken System V chain, or a symbol of another size is not followed |
| Microkernel | Nothing in the kernel: libc reads what imaged left in the image |
| Portable | Both CPUs: the same ELF tables (libc checked for x86_64 and AArch64; dyntls compiled for both) |

## Not done

- **Loading a library later** (step 5's second half): `dlopen` of a library the image does not hold. Its design comes first: imaged links the library against the running image's symbols and hands back a sealed memory object; the process maps it at a random place; its constructors run; its thread-locals need a block of their own (`__tls_get_addr` with module numbers past 1).
- **RTLD_NEXT:** it needs the calling code's address. That means a shim that passes the return address (as glibc's `dlsym` does with `RETURN_ADDRESS(0)`). It comes with the second half, where interposing libraries matter.
- **Thread-locals by dlsym:** the offset of each library's part in the image's one block would need to be in `PT_TAAJ_OBJECTS`. That is a small addition to the table for imaged, when something needs it.
- **dlerror with the name in it:** the messages are fixed strings, since a per-thread buffer is not needed yet.
- **The libc.so rebuild and dyntls on TheTaaJ:** for the night (below), with shlib-6's own pending rebuild.

## Testing note

Host tests in the day (boot tests run at night):
- `symbols-test` (`make libc-test` now builds and runs it): 5 tests.
  - `names_are_found_through_either_hash_table`: a built object, with each hash table kind. It checks a function, a variable, a weak definition, a symbol hidden by its version, a thread-local, an undefined symbol, a near-miss name, the empty name, and DT_NEEDED.
  - `an_address_finds_its_symbol_and_object`: inside a symbol, at its start, between two symbols, past every symbol, before the first, and the object's segments.
  - `hashes_are_the_abi_s`: GNU's and System V's hash of "" and "printf", the ABI documents' values.
  - `dlopen_names_an_object_by_its_name_or_its_last_part`.
  - `a_real_library_from_ld_lld`: a library built by this host's clang and ld.lld, its segments laid out at their addresses. Each exported function and variable is found through lld's GNU hash table, a static function is not exported, and each address leads back to its name.
- imaged's `link.rs` test (`imaged-link-test`, 17 passed, with the symbols tests included through `#[path]`): `a_program_and_its_library_become_one_image` on x86_64 and AArch64 now reads the loaded image as dlsym does.
  - `lib_add` is found in libtest.so where the image put it.
  - The program's own exported `from_program` is found, and `lib_add` is not (the program only uses it).
  - An address in `lib_add` is libtest.so's and is named `lib_add`.
  - The program needs libtest.so first.
- `cargo check --release` of libc, x86_64 and AArch64: clean. `cargo check --release --bin imaged`: clean.
- `dyntls.c`: `clang -fsyntax-only -Wall -Wextra` for both CPUs, against libc's headers: clean.

**Boot tests for the night:**
- `make libc-shared64 libc-shared-aarch64`: libc.so with the new functions, and dyntls linked against it.
- `imaged64-test` (and its AArch64 boot): `dyntls: thread-locals right` with the shlib-7 checks in it.
