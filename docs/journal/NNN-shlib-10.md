# dlsym(RTLD_NEXT): the next definition after the caller's object (shlib-10, K216)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `shlib-8`: merge after it. Designed in mailbox 130 ("a `dlsym` shim that passes its return address, searching the objects after the caller's in the global scope"), approved with shlib-8's design.*

## What was done

- **dlsym has a C front** (`libc/c/dlfcn.c`): `dlsym(handle, name)` calls `__taaj_dlsym(handle, name, __builtin_return_address(0))`. Only the compiler knows a function's return address, so this part is C; everything else stays in `libc/src/dynamic.rs`.
  - `dlfcn` is added to the Makefile's `LIBC_C`, so it is in libc.a, libc.so (which exports `dlsym`, 15 bytes) and the tcc build. For tcc it is also in `libc/build.taaj` and `libc/c/Makefile.taaj`, which `libmake64-test` compares byte for byte.
  - tcc has `__builtin_return_address` for both CPUs: its AArch64 `dlsym` reads x30 from `[x29, #8]` (checked with `llvm-objdump`).
- **`__taaj_dlsym`** (`dynamic.rs`) is the old dlsym, split into three:
  - `holding(address)` finds the object, in any image, that holds an address;
  - `next(name, caller)` handles RTLD_NEXT. If the caller's object is in the global scope, the search covers the objects after it there. If it is not (a library loaded RTLD_LOCAL), the search covers what follows it in its own scope - glibc's answer for a wrapper in a local library;
  - `search(images, order, name)` is the old loop. It does the lookup, with IFUNC resolvers and the thread-local refusal, and sets dlerror's text.
- **Refused, with dlerror saying why:**
  - RTLD_NEXT in a program linked whole (it holds one object);
  - RTLD_NEXT from an address no object holds (code from a JIT, say);
  - a name nothing after the caller defines.
- `dlfcn.h`'s comment now says what is built.

## The test

`dlopentest` (`imaged-test.sh`, both CPUs) gains three checks:
- from the program, `dlsym(RTLD_NEXT, "printf")` is libc.so's `printf`, the same address the program calls;
- from the program, `dlsym(RTLD_NEXT, "dlopentest_value")` is null: only the program defines it;
- from `liblate.so`, loaded local (`late_next`), `dlsym(RTLD_NEXT, "dep_add")` is `liblatedep.so`'s, the next object in liblate's own scope.

`liblate.so` calls libc.so's `dlsym` without being linked with libc.so: imaged finds it in image 0 (the global scope), as it finds `strcmp`.

## Bugs

None found in this step. One count moved: the link test of the boot test's own files said liblate.so had 2 references into image 0. With `dlsym` it has 3, and the assertion was corrected to 3.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | dlsym gains one call. RTLD_NEXT walks the objects once to find the caller's (each object's segments, compared against an address) |
| Safe | The caller's address only selects where the search starts; an address no object holds is refused, not guessed |
| Microkernel | Nothing in the kernel |
| Portable | Both CPUs, with clang and with tcc (checked for both) |

## Not done

- glibc's `dlvsym` (versioned symbols): TheTaaJ's libraries carry no symbol versions.

## Testing note

Host, in the day:
- `make libc-test`: exit 0.
- `cargo check --release` of libc for x86_64 and AArch64: clean.
- `make libc-shared64 libc-shared-aarch64`: built. libc.so exports `dlsym` (the C front) and `__taaj_dlsym`.
- `link.rs` (`rustc --test`): 21 passed, 2 ignored. Its check on the real files (`TAAJ_C_DIR=build/c` and `build/c-aarch64`) passed for both CPUs.
- `dlfcn.c` compiled with clang and with the cross tcc for both CPUs.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: "dlopentest: loaded later right", now with the RTLD_NEXT checks;
- `libmake64-test` and `aarch64-libmake-test`: libc.a built by make on TheTaaJ with `dlfcn.o`, compared with the host's tcc;
- `tcc64-test`: the self-hosted libc.a has `dlsym` again (it was in the Rust half before).
