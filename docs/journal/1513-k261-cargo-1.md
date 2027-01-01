# k261-cargo-1 (K261): cargo carries build-code, and hands it to rustc alone

*Journal entry · TheJat-WSL, 2026-12-25. On `k261-macros-2` (TheTaaJ 9d3274a7d, TheKernel 2ab8afad; unmerged). K261's proc-macros, step 4: `cargo build` of a crate with a derive, on TheTaaJ. The user's answer to k261-macros-2's question, "Carry, hand to rustc only (Recommended)": cargo holds the `build-code` right without using it, and hands it only to the rustc processes it starts; build scripts, test programs and anything else cargo runs never get it. Files: `registry/src/protocol.rs`, `table.rs`, `lib.rs`, `user/src/bin/registry.rs`; `servicefile/src/lib.rs`, `tests.rs`, `tests/user_files.rs`; `user/manifests/cargo.manifest` (new), `codecarry.manifest` (new), `list.rs`; `libc/src/imaged.rs`, `libc/src/spawn.rs`, `libc/programs/codecarry.c` (new); `ports/cargo/cargo-taaj.patch`; `docs/shared-libraries.md`; the `Makefile`; TheKernel's `kernel64/scripts/imaged-test.sh` and `procmacro-test.sh`.*

## What was there (searched first)

- **K261's row** (docs/items/era-25.md) ends at cargo-curl-1; k261-macros-1 and k261-macros-2 (unmerged, the row not yet told) made rustc dynamic and gave it `build-code`. No branch had started this step: `git branch -r | grep -i k261` lists k261-1, k261-arm-1, k261-macros-1, k261-macros-2 and k261-tls-1 (cargo's TLS, another matter).
- **k261-macros-2's journal**: build-code is a channel, imaged's second; a program gets it only by its manifest's `uses build-code` (rustc, codeload); the shell has it among a session's names; names are inherited by everything a program starts (libc's posix_spawn hands down a copy of its own registry channel). cargo had no manifest at all: every cargo boot started it `with programs`.
- **How names are passed on**: the shell narrows its own namespace for each program (`Services::narrow`, (new name, old name) pairs - `uses files from files.look`); libc's posix_spawn narrows only for a program in a tree of its own (`sandbox_registry`), else duplicates. No manifest word for "hold to pass on" existed; the narrowing is the passing-on, so the carried name is one more narrowed name, not a new mechanism.
- **cargo's port** (ports/cargo): std's `Command` is libc's posix_spawn. cargo's patch had one place that mattered here (Bugs 2).
- **The crate mirror** (cargo-mirror-1): `tools/cargo-mirror.py` over the release's vendored crates, which include serde 1.0.228, serde_derive, syn 2, quote and proc-macro2.

## The design

**A carried name.** A manifest may say `carries build-code`. The shell then gives the program the name `carried.build-code`, meaning build-code - the same narrowing as `uses x from y`, nothing new in the shell.

- **The registry never answers a lookup of a carried name** (`protocol::CARRIED_PREFIX`, `Miss::Carried`): its holder has no handle, so it cannot use it - libc's dlopen asks for "build-code", which it does not have (EPERM), and asking for "carried.build-code" itself is NOT_FOUND. A NARROW may hand a carried name on as itself or as the name it carries (`build-code`), under no other name, and a name is made carried only under its own: `carried.build-code` always means build-code.
- **servicefile**: `carries build-code` is the only carry line (only build-code is carried); a `uses` line may not name a carried name on either side; a manifest uses or carries build-code, once. `who_may_load_unsigned_code_says_so` now lists the carriers too - cargo, and codecarry (imaged64-test's) - and that no manifest has a carried name any other way.
- **libc's posix_spawn decides who gets it** (`imaged::handed_on`, `CARRIED_TO`, host-tested): in a program that holds a carried name (asked of the registry once, `carrier()`), each program it starts gets a namespace of its own - every name but the carried ones, and a carried one, as what it carries, only to its program: build-code to `/bin/rustc`, as posix_spawn resolved the path, and only if that file's image is signed (`taaj::signed`, the bytes that will run, against /bin/signed - as the shell checks a program it runs by name; checked before imaged is handed the image). A program in a tree of its own gets no carried name either.
- **So**: rustc started by cargo has build-code and loads the proc-macros cargo just built; a build script, a test binary, a project's own "rustc" (RUSTC, `build.rustc`, a wrapper), an unsigned /bin/rustc - none gets the right, nor the carried name, so none can pass it on: a build script that starts the signed rustc itself hands it only what it has.

**What "not usable by the carrier" means.** cargo's own process cannot use it: no handle, dlopen refused, imaged refuses LoadFile on "imaged". It is not a defence against cargo itself turned hostile: a program that may hand a right to a child can always choose that child (cargo could even NARROW a namespace for itself with `build-code` in it and look it up there) - and a hostile cargo could run the signed rustc with a macro of its own anyway; imaged cannot tell a carrier's request from rustc's, so the line is drawn where the handle is given. The guarantee is about everything else cargo runs, which is where arbitrary code is (build scripts, tests).

**Where the rule lives.** In libc, not in cargo's patch: cargo starts rustc through std, which is posix_spawn; the rule then holds for any carrier without a line in cargo, and cargo cannot hand build-code to anything else by mistake. Only a carrier pays: a program that carries nothing duplicates its registry as before (one registry LIST per process, kept).

## Bugs

1. **A static build script could not be linked by cargo without the system's linker script.**
   - *Evidence:* cargo-procmacro64-test's second run (projects' flags only `-L`): app's build script: "rust-lld: error: undefined symbol: __eh_frame_start" (and _end, __eh_frame_hdr_start, _end). The first run (cross mode, `--target`) had failed earlier: "unable to find library -lc" for every build script and the proc-macro.
   - *Cause:* TheTaaJ's libunwind finds a static program's unwind tables by symbols the system's linker script (cxx.ld) defines; a proc-macro is a library, which that script would leave without a dynamic section; and cargo gives one set of flags to everything in a build without `--target`, and none at all (no `-L` to libc) to build scripts and proc-macros with it (only an unstable `[host]` table would).
   - *Fix:* the test's projects link programs and build scripts with libc.so as the proc-macros are (`-C target-feature=-crt-static`, `-L native=/lib` - rustc looks for its post-link objects there too). Written in the test's config, with why. *Proof:* cargo-procmacro64-test (Tests).
2. **cargo took every proc-macro crate as unsupported on TheTaaJ.**
   - *Evidence:* third run: "error: cannot produce proc-macro for `hello_derive v0.1.0 (/app/hello_derive)` as the target `x86_64-unknown-taaj` does not support these crate types", and the same for serde_derive.
   - *Cause:* cargo's port (`parse_crate_type`) took dylib, cdylib and proc-macro as dropped whenever rustc's standard error came back empty - for the static rustc of before K261, whose warnings an older libc could not hand back. The dynamic rustc with `-crt-static` drops none and says nothing.
   - *Fix:* dropped only if, with nothing on standard error, rustc also named no shared library's file (`lib___.so`) for the type - which it does for each type it builds; the old rustc's next line is another type's (`lib___.a`) or the sysroot. *Proof:* cargo-procmacro64-test; cargo64-test (the static rustc, which drops them) still passes.
3. **The test's build script looked for the derive where cargo 1.100 does not put it.**
   - *Evidence:* fourth run: the build script panicked, "target/debug/deps: ... NotFound".
   - *Cause:* cargo 1.100 keeps a crate's files in `target/debug/build/NAME/HASH/out` (the proc-macro's link line said `.../build/hello_derive/HASH/out/libhello_derive-HASH.so`), not `deps/`.
   - *Fix:* the build script looks for `libhello_derive-*.so` anywhere under target/debug. *Proof:* the fifth run.
4. **With nothing carried, rustc said only "can't find crate".**
   - *Evidence:* fourth run's last step: "error[E0463]: can't find crate for `hello_derive`", no reason - the check would have passed on the registry's line alone.
   - *Cause:* `#[derive(hello_derive::Hello)]` with no `extern crate` makes rustc look the crate up quietly (k261-macros-2's journal saw the same with `use`).
   - *Fix:* the build script and main.rs say `extern crate hello_derive;`, and the step's check wants "dlopen failed: ...build-code". *Proof:* the fifth run: "dlopen failed: dlopen: only libraries in /system/lib are loaded ... given build-code".

## The boot test

**`cargo-procmacro64-test`** (the Makefile's target, TheKernel's `procmacro-test.sh` with CARGO and MIRROR_FROM; procmacro64-test's disk, 768 MiB, and steps first, then cargo, signed in /bin and typed by name):

1. In /app, `cargo build --offline`: hello_derive (a path dependency, k261-macros-2's derive) and app, whose build script uses the derive itself. The registry's log: "shell gave cargo: files tmp dev proc packages init carried.build-code=build-code swap imaged"; each rustc "cargo gave rustc: ... build-code=carried.build-code ..."; the build script "cargo gave build-script-build: files tmp dev proc packages init swap imaged" - neither the right nor the carried name. imaged linked libhello_derive-HASH.so into rustc twice (the build script's crate, then app's). The build script starts rustc on a crate using the macro: that rustc has the build script's names and says "dlopen failed: ... only by a program given build-code". Finished in 20.3 s; `target/debug/app` says "hello: derived by a proc-macro on TheTaaJ: Point", "build script: derived by a proc-macro on TheTaaJ: BuildScript" and "build script's rustc: refused: ...build-code...".
2. In /serde_app, `cargo build --offline`: serde 1.0.228 with `features = ["derive"]` from the mirror - proc-macro2, quote, unicode-ident, serde_core, serde, syn 2.0.118, serde_derive and serde_app compiled, their build scripts run (none given build-code), serde_derive loaded into rustc; 1 min 4 s. `target/debug/serde_app` deserializes a Point with the derived Deserialize from serde's own MapDeserializer: "serde: Point { x: 1, y: 2 }".
3. `with programs cargo build --offline --target-dir t2`: cargo given nothing to carry; its rustc says the macro needs build-code; nothing linked, nothing finished.

In all, 23 rustc runs were handed build-code, 5 build scripts were not.

**imaged64-test's codecarry** (in /bin, signed, linked with libc.so; manifest `carries build-code`), with codecheck again as /bin/rustc, signed: its own dlopen refused (EPERM, "...only by a program given build-code..."); /codecheck, which it starts, given "files init swap imaged" and refused; /bin/rustc given "build-code=carried.build-code" and loading libunsigned.so; then, after `echo changed >> /bin/rustc` (no longer as /bin/signed says), /bin/rustc given nothing carried.

## Tests

**Host:**

- `cd registry && cargo test --release`: 38 passed (new: `a_carried_name_is_handed_on_never_found`).
- `cd servicefile && cargo test --release`: 54 + 6 + 0 passed (the manifest test's carry assertions; `who_may_load_unsigned_code_says_so` with the carriers).
- `rustc --edition 2021 --test libc/src/imaged.rs`: 21 passed (new: `a_carried_name_goes_to_the_signed_rustc_alone`).
- libc64, libc-shared64, user64, cprogs64: no new warnings.

**Hand mutants** (each alone, under `systemd-run ... MemoryMax=3G`, then put back):

| # | mutant | caught by |
|---|---|---|
| M1 | the registry answers a lookup of a carried name | registry test |
| M2 | NARROW's carried-name rule removed (any name for it) | registry test |
| M3 | a carried name made from any name (`carried(new).is_some()`) | registry test |
| M4 | `carries build-code` gives build-code itself (the carrier able to use it) | servicefile test |
| M5 | `uses carried.x` allowed | servicefile test |
| M6 | uses and carries both allowed | servicefile test |
| M7 | the signature ignored (`handed_on` without `signed`) | libc test |
| M8 | any program whose path ends in "rustc" accepted (a crate's own rustc) | libc test |
| M9 | a carried name passed as it is to an unsigned program (to a build script: it would carry on) | libc test |
| M12 | cargo.manifest `uses build-code` (cargo, so its build scripts, holding it) | user_files test |
| B1 | posix_spawn always duplicating the registry (cargo passing everything down as it is) | imaged64-test: "build-code was not handed to the signed /bin/rustc alone" (a boot) |
| B2 | the signature check skipped | imaged64-test: "an unsigned /bin/rustc was given build-code" (a boot) |

12 of 12 caught.

**Boots** (TheJat-WSL, x86_64 with KVM, one at a time in this worktree):

- `make imaged64-test`: passed, with codecarry's two runs.
- `make cargo-procmacro64-test`: failed four times (Bugs 1-4; the second also cut short at its end by an edit of the script it was reading), then passed.
- `make imaged64-test` (again, after the mutants), `make procmacro64-test`, `make cargo64-test` (the static rustc of before K261's dynamic one, cargo `with programs`: Bugs 2's other side), `make quickboot64-test`: passed.

**Disk** (C:, the lanes' floor 25 GB): 69-74 GB free throughout; cargo's tree 0.7 GB, the test disks under 1 GB, deleted after.

## The goals

`cargo build` on TheTaaJ builds a crate that uses a derive - its own or serde's from a mirror - with rustc loading the macros cargo built; and the code cargo runs that is not rustc cannot have unsigned code linked into it.

## Testing note

tested on TheJat-WSL, 2026-12-25 (x86_64 with KVM), one boot at a time in this worktree:

- Host: `cd registry && cargo test --release` - 38 passed; `cd servicefile && cargo test --release` - passed; `rustc --edition 2021 --test libc/src/imaged.rs` - 21 passed. 12 hand mutants (10 host, 2 boots): all caught.
- `make imaged64-test` - passed (codecarry: carried, not used; handed to the signed /bin/rustc alone; an unsigned /bin/rustc given nothing).
- `make cargo-procmacro64-test` (needs `make rustc-dynamic64` and `make cargo64`) - failed four times (Bugs 1-4), then passed: a derive crate and serde with serde_derive from a mirror built by `cargo build` and run; the build script's rustc refused the macro; cargo with nothing to carry refused.
- `make procmacro64-test`, `make cargo64-test`, `make quickboot64-test` - passed.
