# sdk-1: the SDK - building, packaging, signing and running an app without the OS's source

*Journal entry · MaK-WSL, 2027-01-01 (the user: "yes, start the SDK"). On `look-1` (6b6d3d908), unmerged. The design: `docs/design/sdk.md`, reviewed by an independent reviewer in three rounds (the last clean). TheTaaJ:
- `docs/design/sdk.md` (new): contents, versioning, the host, packaging and signing, licences, size, security, tests, and the review rounds.
- `sdk/` (new): `taaj-sdk` (the CLI: `new`, `build`, `package`, `sign`, `run`, `key`, `flags`, `doctor`, `version`), `make-sdk.py` (puts the SDK together: the facade generated from `gui/toolkit.lock`, the crates, the sysroots, `share/`, licences, the path check, `MANIFEST.sha256`, the reproducible tarball), `sdk-test.sh` (the out-of-tree test), `VERSION` (1.0), `templates/` (Rust, C), `samples/` (greeter in Rust, notes in C).
- `Makefile`: `sdk`, `sdk-test`.
- `docs/sdk.md` (new): the developer's guide, from download to a running app.
- `docs/who-does-what.md`: the Now row.

TheKernel: nothing.*

## Why

An app for TheTaaJ had to live in this repository (`user/src/bin/`, `taajui/c/`), and building it built the whole OS. A developer outside the project could not make one at all. The SDK is a tarball made from a built tree, with which an app is built for x86_64 and AArch64, in Rust or C, packaged, signed and run on TheTaaJ in QEMU - with no source tree.

## What changed

- **`make sdk`** builds what it needs (the ISO, libc and libtaajui for both CPUs, the audited crypto C, the host tools), checks `gui/toolkit.lock` against the sources (`toolkit_api`), rebuilds `pkgtool` and `tfstool` with `tools/rustc-remap.sh` as `RUSTC_WRAPPER`, makes the image's disk as the boot tests' are (64 MiB, 141 programs signed by the tree's key), and runs `sdk/make-sdk.py`, which writes `build/sdk/taaj-sdk-1.0-linux-x86_64.tar.xz`.
- **What is in it** (`docs/design/sdk.md`, "Contents"):
  - `sysroot/{x86_64,aarch64}`: the C library's headers (with `taaj/ui.h`), `libc.a`, `libtaajui.a`, `user.ld`;
  - `rust/taaj-sdk`: the facade crate, **generated from the lock**: each top-level item of `gui/toolkit.lock` re-exported from its module (44 items: `app`, `widgets`, `toolkit`, `text`), the 13 types their signatures use (`types`: a table, checked - a type the lock names and the table lacks stops `make sdk`, and a qualified one must resolve to the table's path, `crate::` per module), and the runtime (`rt`, `program!`, `println!`, `eprintln!`);
  - `rust/crates`: the crates behind it, as source, in the tree's layout - user's library without its programs and 45 crates it reaches (24 of user's dependencies, found by what the library's code names); manifests rewritten without examples, tests, benches, profiles and dev-dependencies, and user's without `wifi`'s and `bluetooth`'s `sim` (their simulators include test certificates and a test key); files included from outside a crate found by scanning and copied;
  - `rust/targets`, `rust/native/CPU/libtaaj_audited.a`;
  - `bin/`: `taaj-sdk`, `pkgtool`, `tfstool` (stripped; glibc 2.34 or later, written in `VERSION`);
  - `share/`: `grants` (pkg::packaged::ALLOWED and USES_MAX, read from the source), `reserved` (191 names an app may not have: the shell's built-ins, the image's `/` and `/bin`, every program the tree builds for a disk, the menu's optional programs), `cargo-config.toml` (compiler_builtins' build-script output per CPU, from `user/.cargo/config.toml`: no host `cc` needed), the templates;
  - `image/taaj.iso`, `image/disk.img`; `docs/`, `samples/`, `licenses/` (TheTaaJ, Rust's library, the crypto ports, musl and libm, fp128.c's notice, DejaVu), `VERSION`, `MANIFEST.sha256`.
- **The CLI** (`docs/sdk.md`, "The commands"): Rust builds with the SDK's pin (`RUSTUP_TOOLCHAIN`, installed with `rust-src` and `aarch64-unknown-none` if missing), build-std, the rustflags per CPU and the remaps in rustc's order; C with clang and ld.lld and the Makefile's flags less `-Werror`; `package` checks the project file (name not reserved, grants, summary as pkg's rule) and stages `bin/NAME`, the manifest and the menu entry; `sign` packs with the developer key (made on first use in `~/.config/taaj-sdk/keys`, 0600) and reads the package back under it; `run` copies the image, trusts the key and puts the package in use on the copy, boots QEMU, waits for the keyboard, the app's package in use and the terminal, types `NAME &`, and reports the shell's and the app's lines (`--headless`: a screen dump, then QEMU ends).
- **`new`**: minimal templates, as this step's brief asks; app-template-1's `tools/new-app.py` is copied to `share/new-app.py` when the tree has it, and a TODO in `cmd_new` says `new` will hand over to it.
- **Sizes**: the tarball is 13,540,552 bytes (xz -9; 194 MB, 1,168 files unpacked): the image 7.1 MB of it compressed (the ISO 89 MB and the 64 MiB disk unpacked), the crates' source 4.1 MB, the sysroots 2.3 MB, the host tools 1.0 MB - within the design's 80 MB budget. A new app: the Rust template's program is 503 KB (x86_64) and 479 KB (AArch64), the C one's 765 KB and 736 KB (static libc and libtaajui). The first Rust build of a project compiles core, alloc and the runtime's crates: 24 s a CPU here (KVM host, 4 jobs); later builds 0.02 s.

## Not done

- Rust's `std` for apps (SDK 1.1: TheTaaJ's patched std from `tools/build-std.sh`).
- The shared `libtaajui.so.1`; an AArch64 image for `run` (AArch64 apps build, package and sign); hosts other than Linux x86_64; static musl host tools.
- `libcompiler_builtins.a` in the sysroot: libc.a carries only the helpers libc reaches (`long double` on AArch64 may not link).
- A promise (and a lock) for the support types' methods (`File`, `Error`, `Surface`, ...): names only in 1.0.
- A publishers' key directory in the OS that signs packages only, never `/bin/signed` (proposed for K106's lane); until then `docs/sdk.md` warns against trusting anyone's key on a real machine.
- A leaner SDK image (the test disk's test files and programs are in it), a signed SDK, a public samples repository.
- `make sdk-test` in the test map: `tools/test-map.txt` (quick-tests-1) is not on this base. The line to add: `sdk-test: sdk/ Makefile docs/sdk.md` (a boot test: two boots under KVM, about 6 minutes with the first Rust builds).

## Bugs

Found by the SDK's own test (1, 2) and by an independent review of the code after the first passing run (3-8: its blocking item and its six should-fix items, all taken; of its eight nits, all but the manifest parser's, item 15, which today's manifests do not need).

1. **`user.ld` was not in the SDK.** Evidence: the first `sdk-test` stopped at `error: couldn't read .taaj-sdk/rust/crates/user/src/../user.ld` (user/src/lib.rs's `include_bytes!("../user.ld")`). Cause: `includes_outside` counted any path under `user/` as inside the crate, but only `user/src` is copied of it. Fix: for `user`, "inside" is `user/src/` (and a `#[path]` is checked against the same). Proof: the second run built both apps for both CPUs.
2. **Cargo warned about 45 crates' profiles.** Evidence: `warning: profiles for the non root package will be ignored` for each crate in the second run's log. Cause: their manifests' `[profile.*]` were copied; cargo reads profiles only at the workspace's root (the app's). Fix: `library_manifest` drops them. Proof: the third run's log has no `warning:` line.
3. **The reserved names missed the image's own files** (review, blocking). Evidence: `share/reserved` held `1030360`, `105656`, `dir`, ..., and not `welcome`, `long`, `broken`, `tools`; `taaj-sdk new welcome` was accepted, and the shell would have run `/welcome`, not the app. Cause: both `make-sdk.py` and `run`'s second check took the last word of `tfstool ls`'s lines (the size, or `dir`), not the first. Fix: a line is matched as `  NAME[/]  SIZE|dir`, the count line left out. Proof: `share/reserved` has the four names and no number; `sdk-test` now asks `new welcome` and expects the refusal.
4. **`package` and `sign` could ship an old program or manifest** (review). Cause: `stage` built only when `target/taaj/CPU/NAME` was missing (so an edit, or a `--debug` build, was packaged as it was), and `sign` staged only when nothing was staged (so a changed `uses`, summary or menu was packed with the old manifest). Fix: `stage` always builds (cargo and the C build do nothing when nothing changed) and `sign` always stages, except where `run` has just done both.
5. **`run` could wait its whole timeout for a QEMU that had ended** (review). Causes and fixes: the QMP loop never asked whether QEMU was alive - now it does, and QEMU's own errors (in `target/taaj/run/qemu.log`) are shown with the failure; the socket lived in the project, and a Unix socket's path is at most 107 bytes - now in a short directory of its own, removed after; a path with a comma would have cut or added a QEMU option - refused, with why. After a failure with `--headless`, the screen dump is taken only of a QEMU still running, so the reason shown is the real one.
6. **Test data, and data under licences the SDK did not list, were shipped** (review). Evidence: `rust/crates/aml/testdata` (QEMU's generated tables), `devices/testdata`, `image/testdata`, `crypto/tools/*.py`, `tls/roots/mozilla.pem` (MPL-2.0), `imedict/data` (the dictionary, under the ipadic and Unicode licences). All are used only by tests, examples or tools. Cause: `testdata` was not among the directories left out, and the licence scan read only source files. Fix: `testdata` left out, and the three directories by name (`SKIP_PATHS`); a licence file left in a copied crate now stops `make sdk`, and `SPDX-License-Identifier` lines are checked too. Proof: the stage has none of them; `make sdk` passes its scan.
7. **Nothing checked that the image's build key is not in the SDK** (review). Fix: the Makefile passes `--signing-seed`, and its bytes (and its Ed25519 seed alone) are searched for in every file shipped, with the tree's path and `$HOME`.
8. **`sdk-test.sh` could delete a directory it did not make, and could believe the tree hidden when it was not** (review). Fix: SCRATCH is emptied only if empty or holding the test's marker `.taaj-sdk-test`, and never `/`, `$HOME`, `/tmp` or `/var/tmp`; the test stops when the tree is not under the directory it hides.
9. **The C sample did not build.** Evidence: the fourth run's `samples/notes/src/notes.c:42:10: fatal error: 'notes_name.h' file not found`. Cause: `samples()` copied `taajui/c/notes.c` alone; it includes its own `notes_name.h` (k275-chooser-1). Fix: both copied. Proof: the fifth run built the sample. (Found because `sdk-test` now builds the samples as shipped.) In the same run, `package` of a project asking for `mnt` built the program before refusing; the project file is now checked first.

Smaller ones from the review, fixed: `run`'s wait for the package in use could match `x-foo 0.1.0` for `foo 0.1.0`; `taaj-app.toml` values of the wrong type (`sdk = 1.10`, a number) gave a traceback or a wrong version - now each is said; `--key`'s seed is checked 0600 as the default is; a missing `dev.pub` beside `dev.seed` is said; `new --dir FILE` is refused; `new`'s hint is a relative path; `make-sdk.py` takes the C and crypto directories from the Makefile and prints the tarball's full path; QMP's socket option in its current form (`server=on,wait=off`); `include!` is scanned as `include_bytes!` is. The review's second round (of ee02df9fa) was clean; its four nits were taken after the last `sdk-test` run, checked by a dry run of the crate scan and the licence scan on the tree: QMP's temporary directory removed when QEMU cannot start; `run --headless` fails when QEMU ended before the screen was taken; an include into a left-out directory from code outside `#[cfg(test)]` stops `make sdk`; an SPDX expression with parentheses must have every term known; `[menu] icon` type-checked; the leak message names the key too. The design (`docs/design/sdk.md`) now says what the code does where they differed: `run` has no `--cpu`; `#[link]` is not scanned (the one there is, `crypto`'s, is met by the rustflags).

## Tests

- `make sdk` (MaK-WSL, KVM, under the build lock): passes its own checks - `toolkit_api` (the lock against the source), every toolkit item's support types resolved, every copyright holder and SPDX licence covered, no licence file left in a crate, no path of the tree or `$HOME` and not the build key's seed in any file shipped. Tarball sha256 `707b316e0087b74998a31e7244d7767062b4e395173ee2ca63a57a4ee9b03f9a` (made from a tree with uncommitted changes: `VERSION` says `-dirty`).
- Reproducible: the same stage written to a tarball twice gave the same bytes (sha256 equal); the tarball's entries are sorted, owned by 0, dated the commit's time. Two `make sdk`s from the same commit give the same tarball only with `TAAJ_REPRODUCIBLE=1` and the same `build/signing.seed`, since the image's programs and their signatures come from the tree's build.
- `sdk-test` (sdk/sdk-test.sh, under the test and build locks), the sixth run passed: the tarball unpacked in `/var/tmp`, `MANIFEST.sha256` checked, no path of this machine in it; then in a user and mount namespace with a tmpfs over `~/projects` (the tree unreadable): `new ls` and `new welcome` refused, `uses = ["mnt"]` refused by `package`, the samples `greeter` (Rust) and `notes` (C) built, `new rapp`, `new capp --c`, `build`/`package`/`sign --cpu all` (ELF 64-bit for x86_64 and AArch64, a package each), and `run --headless` of each: `[packages] in use at /system: rapp 0.1.0`, `[shell] rapp: /system/bin/rapp, signed by its package`, `[rapp] window 2 open`; `[shell] capp: /system/bin/capp, signed by its package`, `[capp] window open`. The screen dumps show each window on the desktop over the terminal ("Hello from rapp!" and "Hello from capp!", the Count button). No built program holds `$HOME` or the scratch directory's path; the developer key's private bytes are in no file of the SDK or the runs.
- Earlier runs, and what they found: bugs 1, 2 and 9 above.
- `tools/journal-check.py`, `tools/marker-check.py`: pass.
- Not run: `make test64` (the brief: never here); the AArch64 programs were built and packaged, not booted (the image is x86_64's).

## Testing note

In the tree: `make sdk` - it prints the tarball's path, size and SHA-256. Then `flock /tmp/taaj-test64.lock flock /tmp/taaj-build.lock make sdk-test`: `sdk-test: passed - a Rust app and a C app made, built (x86_64, AArch64), packaged, signed and run outside the tree`.

By hand, anywhere outside the tree:

```sh
tar -xJf build/sdk/taaj-sdk-1.0-linux-x86_64.tar.xz -C /var/tmp
export PATH=/var/tmp/taaj-sdk-1.0-linux-x86_64/bin:$PATH
cd /var/tmp && taaj-sdk doctor && taaj-sdk new hello && cd hello && taaj-sdk run
```

QEMU's window shows TheTaaJ's desktop; `hello &` is typed into the terminal and a window "hello" opens with "Hello from hello!" and a Count button; Enter or a click says "Pressed 1 times." The terminal's run shows `[shell] hello: /system/bin/hello, signed by its package` and `[hello] window N open`. `taaj-sdk new hi --c` does the same in C. `taaj-sdk new ls` is refused (a shell built-in); `uses = ["mnt"]` in `taaj-app.toml` is refused by `package`.
