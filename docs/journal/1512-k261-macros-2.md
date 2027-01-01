# k261-macros-2 (K261): build-code - the manifest right that lets rustc load a proc-macro - and a dynamic rustc

*Journal entry · TheJat-WSL, 2026-12-25. On `k261-macros-1` (TheTaaJ 9b4c891b7, TheKernel 1d85a042; unmerged, itself on MaK-WSL's `k216-shared-7`). K261's proc-macros, part 3 of k261-macros-1's plan, with the user's answer to its question: "Manifest right (Recommended)" - option (a), as the JIT handle: only a program whose manifest says it `uses` the right may hand imaged an unsigned library file to load into itself; every other program stays signed-only from /system/lib. No developer key, nothing out of process. Three parts, a commit each: the right; the taaj target allowing dynamic linking; a dynamic rustc with a dylib std and `procmacro64-test`. Files: `idl/imaged.idl` (and what `idl generate` writes from it), `libc/src/imaged.rs`, `libc/src/dynamic.rs`, `user/src/bin/imaged.rs`, `imaged/plan.rs`, `imagedask.rs`, `init.rs`, `shell.rs`, `shell/login.rs`, `user/services/imaged.service`, `shell.service`, `user/manifests/rustc.manifest`, `codeload.manifest` (new), `list.rs`, `servicefile/` (lib.rs, tests.rs, tests/user_files.rs), `libc/programs/libunsigned.c`, `codecheck.c`, `codeload.c` (new), `docs/shared-libraries.md`, the `Makefile`; `ports/rustc/rustc-taaj.patch`; `tools/build-rustc-dynamic.sh` (new); TheKernel's `kernel64/scripts/imaged-test.sh` and `procmacro-test.sh` (new).*

## What was there (searched first)

- **k261-macros-1's plan** (its Part 3): rustc stays one program with std and rustc_driver inside, but dynamic (libc.so, libunwind.so, libc++.so); a proc-macro is linked against the sysroot's `libstd-HASH.so`, a second std in rustc's process (upstream works so); late libraries reach earlier images' thread-locals (its Part 2). Left: the target change, x.py's dylib std, the dynamic rustc, "the door", `procmacro64-test`.
- **The JIT decision** (`jit-1`, unmerged): a right given by manifest only, init's keeper pair, servicefile refusing it under another name. build-code follows it; both add a name to init's array and the Makefile's `EXPECT_NAMES`, so **the two branches conflict there** (keep both lines; the array's count is the sum).
- **imaged and libc's `dynamic.rs`** are also changed by my unmerged `j29-paged-2`. Kept minimal here: imaged's main loop, `load` split into `load`/`load_late`/`load_file`; dynamic.rs's `load_late` gains one argument, `unsigned_library` and two statics are new.
- **How names reach a program**: the shell gives a program its manifest's names only if it is in /bin and signed; a program started by posix_spawn inherits its parent's names; `with programs` gives a fixed list. And the shell could not start a dynamic program by name at all (init: NotExecutable) - only posix_spawn asked imaged.
- **rustc's linking** (read in the tree): `LinkOutputKind::StaticNoPicExe` adds `-static` itself; a proc-macro's `crt_static` is false unless asked; a `dylib` crate is dropped while crt-static is on and `crt_static_allows_dylibs` is false - so x.py needs `crt-static = false` for the taaj target to build std's dylib (programs built by the result stay static by default: the target's default is unchanged).

## Part 1: build-code

**The right is a channel, not a flag.** A flag in a request is whatever the asker's libc writes; a channel is a handle the asker holds or does not.

- **imaged** gets a second receive end, "build-code" (init's keeper pair `build-code.in`/`build-code.out`; `imaged.service`: `grant build-code.in receive`, `serves build-code build-code.out send`). Its startup handles: 0 requests, 1 registry, 2 build-code requests, 3 linker. The main loop waits on requests, build-code and memory pressure, and remembers which one a message came from.
- **Protocol version 4, `LoadFile` (5)**: Load's fields (version, flags, count, length, name) and three handles - answer, the process's images, the library's image. imaged serves it **only on build-code**; asked on "imaged" (which every program that starts programs has) it answers "refused: only a program given build-code (its manifest says `uses build-code`) may load a library that is not in /system/lib". `Load` (version 3) is unchanged.
- **What imaged checks** (`decide::unsigned_refusal`, shared with libc): the file is copied before it is read (the asker keeps a handle to the object); refused if empty, over 128 MiB (`UNSIGNED_MAX`), if its name is a library in /system/lib (any answer of the file service but "not found" counts as there - `System::in_lib`), or if the process has a library of that name already. What it needs comes from /system/lib only, signed. The log says "linked the unsigned file NAME".
- **servicefile**: build-code is given only as itself - `uses build-code`; `uses x from build-code` and `uses build-code from x` are refused (the manifest rule, `uses_build_code()`). `tests/user_files.rs`'s `who_may_load_unsigned_code_says_so` lists the manifests that use it (codeload, rustc), and checks that no service is granted `build-code.out`, only imaged is granted `.in` or serves it, and only the shell uses it.
- **The shell** `uses build-code`, passes it on by manifest only, and has it among a session's names (`USER_NAMES`) - so a program a user's session starts can be given it, and what such a program starts inherits it.
- **The shell starts dynamic programs by name**: `Shell::prepared` asks imaged as libc's posix_spawn does, through the same decision code (`libc/src/imaged.rs`, included by path). It does not recompose the image for a process that has its own images (libc's `mine()`): a shell start is always a fresh process.
- **libc**: `dlopen` of a path outside /system (it has a `/`) is an unsigned file. With build-code (looked up once, cached), the file's image goes to imaged under the path's last part; without it, dlopen fails with errno EPERM and dlerror says the program needs build-code - nothing is asked. Names and /system/lib paths are as before. Every `load_late` error now goes to dlerror with its reason (before: one generic message).

**The cargo question (for the user).** Names are inherited: cargo started by a user's session, given build-code by its manifest, would pass it to every rustc it starts - and to every build script it runs, which is arbitrary code. Today cargo's manifest does not use build-code, so rustc started by cargo has cargo's names and cannot load a macro. Either cargo's manifest says `uses build-code` too (simple; build scripts inherit the right - they can already run any code as the user, but now could also have unsigned code linked into themselves), or cargo starts rustc through the shell's manifest path so that rustc alone gets it (a carrier: posix_spawn naming the program's manifest). Not decided here.

## Part 2: the taaj target

`ports/rustc/rustc-taaj.patch`, `rustc_target`'s `base/taaj.rs`: `dynamic_linking`, `RelocModel::Pic`, `position_independent_executables` (not for static ones), `RelroLevel::Full`; `crt_static_default` and `crt_static_respected` kept. pre-link args only `-nostdlib --gc-sections`; post-link objects: a dynamic program gets `libc_nonshared.a`, a library `library_note.o` (TheTaaJ's note, which imaged requires). std's `unwind` crate links libunwind statically when crt-static, else `libunwind.so` (one unwinder per process, which sees every library's tables).

Checked with stage 1 on the host, each time `build-rustc-dynamic.sh` runs (it stops otherwise): a program built by default is ET_EXEC needing nothing; `--crate-type proc-macro` gives a library with TheTaaJ's note needing libc.so and libunwind.so; `-C target-feature=-crt-static` gives a program needing libc.so. x.py built `libstd-c188373cce3e8044.so` (1.5 MB) needing libunwind.so and libc.so.

## Part 3: a dynamic rustc and procmacro64-test

**Built and booted.** `tools/build-rustc-dynamic.sh` (new; `make rustc-dynamic64`) builds, beside build-rustc.sh's static rustc and without touching it, in `host-tools/rustc-1.100.0/build-dyn` with a configuration of its own (`bootstrap-dynamic.toml`, generated from the tree's): the host's stage 1 compiler and std for x86_64-unknown-taaj as rlibs and `libstd-HASH.so` (`crt-static = false` for the target, so the dylib is not dropped), checked as in Part 2; LLVM's libraries for TheTaaJ again, `-fPIC` (build-rustc.sh's are `-fno-pic`; `tools/build-llvm.py` into build-dyn/taaj-llvm); `taaj-lib-dyn` (libc.so, libc_nonshared.a, library_note.o, libc++.so, libunwind.so, empty libm.a and the rest the libc crate names); then the stage 2 compiler for TheTaaJ. The host's LLVM may be another tree's, read-only (here another tree's, `RUSTC_HOST_LLVM`) - Bugs 3 is what that took.

- **The result**: `build-dyn/x86_64-unknown-taaj/stage2/bin/rustc`, 168 570 920 bytes, ET_DYN, needing libc++.so, libunwind.so and libc.so; rustc_driver, std and LLVM inside it, as upstream's; 167 863 RELATIVE relocations of 168 605 (under the kernel's `RELOCATIONS_MAX`, 1 << 20); its TLS 13 KiB.
- **A proc-macro has std inside it.** rustc links a macro's std statically unless `-C prefer-dynamic` (stage 1's proc-macro needs only libc.so and libunwind.so; `llvm-readelf -d`), so the planned rustc-std package (libstd-HASH.so in /system/lib) is not needed for macros, and not built: `libstd-HASH.so` stays in the sysroot for `-C prefer-dynamic`. The macro's std is a second std in rustc's process, as upstream (k261-macros-1's journal says why that is sound).
- **`procmacro64-test`** (TheKernel's `procmacro-test.sh`, the Makefile's target; a 576 MiB disk: rustc 161 MiB, std's rlibs and metadata 114 - x.py's stamp lists them, the sysroot's directory holds the compiler's crates too - and lld 51 from `make llvm64`, or `PROCMACRO_LLD`). rustc signed in /bin, its sysroot in /lib/rustlib, the libunwind and libc++ packages in /system. Typed in the shell, rustc by name (its manifest's names, build-code among them):
  1. `rustc -vV` - "rustc 1.100.0"; imaged links /bin/rustc with libc++.so, libunwind.so, libc.so ahead of time: 135 522 008 bytes, 174 833 relocations for the kernel, 1.7-2.5 s the first time, 0.3-0.6 s after; 847 of 33 087 pages the libraries' own.
  2. `rustc --crate-type proc-macro ... -o /target/libhello_derive.so src/derive.rs` - a derive of its own (no syn or quote: proc_macro's token trees), linked by rust-lld on TheTaaJ.
  3. `rustc ... --extern hello_derive=/target/libhello_derive.so -o /target/hello src/main.rs`, then `target/hello` - "[imaged] linked the unsigned file libhello_derive.so for a running process, against its 1 images, with []: 420480 bytes, 792 relocations (57 into its other images), in 9578-15618 us"; the program prints "hello: derived by a proc-macro on TheTaaJ: Point".
  4. `with files rustc ...` (files only, no build-code) - "error: /target/libhello_derive.so: dlopen failed: dlopen: only libraries in /system/lib are loaded, by name - a library file elsewhere only by a program given build-code (its manifest says `uses build-code`)", rustc exits 1, nothing linked.
- **`cargo build` is not in the test**: cargo's manifest does not use build-code, and whether it should is the user's question above. With the answer, cargo-test's crate can use a derive as this test's rustc does.

## Bugs

1. **dlopen of an unsigned file closed the library's image before sending it.**
   - *Evidence:* codecheck's first boot: dlopen failed with libc's generic message; after load_late's errors went to dlerror, "imaged could not be asked"; a debug print showed `send` failing with InvalidHandle.
   - *Cause:* `load_late`'s cleanup closure closes the images it was given, the library's image among them (so an early return leaks nothing). The normal path's `close(&[images_in])` went through the same closure, which also closed the library's image - before LoadFile was sent.
   - *Fix:* the normal path closes `images_in` with `taaj::close` directly; the library's image is marked handed over (`library_held.set(None)`) once sent. *Proof:* imaged64-test, "linked the unsigned file libunsigned.so".
2. **The shell could not start a dynamic program by name.**
   - *Evidence:* `codeload` (then dynamic) typed in the shell: init answered NotExecutable.
   - *Cause:* only libc's posix_spawn asked imaged for a dynamic program's image; the shell handed init the file.
   - *Fix:* `Shell::prepared` (Part 1). codeload became a static launcher of a dynamic codecheck (modelling cargo starting rustc), and codecheck is also started by name. *Proof:* imaged64-test, "[init] started codecheck for the shell", "codecheck: 4 checks, all passed".
3. **rustc's LLVM came from another tree, not position-independent.**
   - *Evidence:* linking `librustc_driver.so`: "relocation R_X86_64_32S cannot be used against symbol 'vtable for llvm::X86FrameLowering'; recompile with -fPIC", in X86FrameLowering.o of `librustc_llvm-*.rlib`; the same member in build-dyn's own `LLVMX86CodeGen.a` was PIC (different md5).
   - *Cause:* rustc_llvm's build script, cross-compiling, takes the *host* llvm-config's `-L` and replaces the host's triple with the target's in it ("pray that those -L directories are the same"). The host LLVM was named from another tree (read-only, to save 15 GB), so the path became that tree's `x86_64-unknown-taaj/llvm/lib` - J21's static, `-fno-pic` LLVM.
   - *Fix:* `build-rustc-dynamic.sh` copies the host llvm-config into `build-dyn/x86_64-unknown-linux-gnu/llvm/bin` (lib and include linked to the host's): llvm-config answers from where it is, so the replaced path is build-dyn's own `x86_64-unknown-taaj/llvm`, the PIC libraries. The script checks the answer. *Proof:* `librustc_driver` linked, rustc built (Part 3).
4. **std's dylib could not find libunwind or library_note.o.**
   - *Evidence:* x.py, linking `libstd-*.so`: "unable to find library -lunwind", "cannot open library_note.o".
   - *Cause:* the target's rustflags passed the library directory as a link argument (`-Clink-arg=-L`), which rustc does not search for post-link objects, and std's unwind crate asked for a static libunwind (J21's static rustc).
   - *Fix:* `-Lnative=` for the directory; the unwind crate's static link only when crt-static, `libunwind.so` otherwise (Part 2). *Proof:* `libstd-c188373cce3e8044.so` built, needing libunwind.so and libc.so.

## What it touches of others' work

- **jit-1** (unmerged): init's named array and `EXPECT_NAMES` both grow; keep both.
- **j29-paged-2** (mine, unmerged): imaged.rs and dynamic.rs, as above.
- **MaK-WSL's claims** are not touched: not termios.c, not the line discipline, not J115's fileserver paths, not K216 step 7's ld.so search list or libc++'s shared build (used, not changed).
- **The shell**: `prepared` before `offered` in `start`; nothing else of its starts changed.

## Tests

**Host:**

- `rustc --edition 2021 --test libc/src/imaged.rs`: 20 passed (new: `unsigned_names_are_the_paths_last_part`, `unsigned_refusals_say_why`, `load_file_is_load_with_its_own_op`).
- `rustc --edition 2021 --test user/src/bin/imaged/plan.rs`: 25 passed.
- `cd servicefile && cargo test --release`: 54 + 6 + 0 passed (`who_may_load_unsigned_code_says_so`, the manifest rule's assertions).
- `make idl-check`: passed (imaged 4 in `abi.lock`).
- libc64, libc-shared64, user64, cprogs64: no warnings.

**Hand mutants** (each alone under `systemd-run ... MemoryMax=3G`, then put back):

| # | mutant | caught by |
|---|---|---|
| M1 | /system's prefix misspelled in `unsigned_name` | libc test |
| M2 | the `/` check removed (a name taken for a file) | libc test |
| M3 | hidden names (`.x`) allowed | libc test |
| M4 | the /system/lib name check removed | libc test |
| M5 | the process-has check removed | libc test |
| M6 | an empty file allowed | libc test |
| M7 | 128 MiB itself refused (boundary) | libc test |
| M8 | LoadFile's op not written | libc test |
| M9 | the two name refusals' order swapped | libc test |
| M10 | the manifest rule: build-code allowed as the other end of an alias | servicefile tests |
| M11 | `uses_build_code` matching any alias of build-code | **survived**: equivalent - `manifest()` refuses every aliased form before it is asked |
| M12 | rustc.manifest without `uses build-code` | user_files test |
| G1 | imaged serving LoadFile on "imaged" too (`&& on_code` removed) | imaged64-test: "imaged did not refuse LoadFile asked on \"imaged\"" (a boot) |

**Boots** (TheJat-WSL, x86_64 with KVM, one at a time in this worktree):

- `make imaged64-test`: passed - "[imaged] linked the unsigned file libunsigned.so for a running process, against its 1 images, with [liblatedep.so]: 45312 bytes, 8 relocations (2 into its other images), in 662 us"; the library of /system/lib's name refused; "codecheck: 10 checks, all passed"; without build-code (`with programs codeload deny`, and `codecheck deny` by name) "4 checks, all passed" twice; LoadFile on "imaged" refused.
- `make boot64-test`: failed once on check-boot's leak rule (fs held 8 handles at the first `ps`, 31 at the last; settingsd and power one more each) - passed on the rerun with nothing changed; fs is not touched here.
- `make std64-test`, `make quickboot64-test`: passed.
- `make procmacro64-test`: failed first - the script not executable; then the `with files` step said only "can't find crate for `hello_derive`" (rustc looks a crate named by `use` alone up quietly): main.rs now says `extern crate hello_derive;`, and rustc gives dlopen's reason. Passed, with steps 1-4 above. The shell had passed imaged "/bin/rustc" where posix_spawn passes the file service's name, "bin/rustc" (imaged's log said "//bin/rustc"): fixed.
- `make imaged64-test` again after the shell's fix: passed.

**Disk** (C:, the lanes' floor 25 GB): 26 GB free at the start (the x.py build then not allowed); 75-77 GB after the user freed space. build-dyn: 5.4 GB (the host's LLVM reused from another tree, read-only); the tree 4.5 GB. Lowest seen while building: 70 GB free.

## The goals

A Rust program on TheTaaJ that uses a derive builds there as elsewhere, the macro loaded by the same imaged as every library, by the one program whose manifest says it may - and nothing else on the system can have unsigned code linked into it.

## Testing note

tested on TheJat-WSL, 2026-12-25 (x86_64 with KVM), one boot at a time in this worktree:

- Host: `rustc --edition 2021 --test libc/src/imaged.rs` - 20 passed; `rustc --edition 2021 --test user/src/bin/imaged/plan.rs` - 25 passed; `cd servicefile && cargo test --release` - passed; `make idl-check` - passed. 13 hand mutants (12 host, G1 a boot): 12 caught, M11 survived and explained.
- `make imaged64-test` - passed.
- `make boot64-test` - failed once (check-boot's leak rule, fs's handles), passed on the rerun.
- `make std64-test`, `make quickboot64-test` - passed.
- `tools/build-rustc-dynamic.sh` - built (after Bugs 3 and 4): rustc for TheTaaJ, dynamic; its target checks with stage 1 passed.
- `make procmacro64-test PROCMACRO_LLD=...` - failed twice (the script's mode; a quiet lookup), passed.
- `make imaged64-test` after the shell's fix - passed.
