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
  - `share/`: `grants` (pkg::packaged::ALLOWED and USES_MAX, read from the source), `reserved` (328 names an app may not have: the shell's built-ins, the image's `/` and `/bin`, every program the tree builds for a disk, the menu's optional programs), `cargo-config.toml` (compiler_builtins' build-script output per CPU, from `user/.cargo/config.toml`: no host `cc` needed), the templates;
  - `image/taaj.iso`, `image/disk.img`; `docs/`, `samples/`, `licenses/` (TheTaaJ, Rust's library, the crypto ports, musl and libm, fp128.c's notice, DejaVu), `VERSION`, `MANIFEST.sha256`.
- **The CLI** (`docs/sdk.md`, "The commands"): Rust builds with the SDK's pin (`RUSTUP_TOOLCHAIN`, installed with `rust-src` and `aarch64-unknown-none` if missing), build-std, the rustflags per CPU and the remaps in rustc's order; C with clang and ld.lld and the Makefile's flags less `-Werror`; `package` checks the project file (name not reserved, grants, summary as pkg's rule) and stages `bin/NAME`, the manifest and the menu entry; `sign` packs with the developer key (made on first use in `~/.config/taaj-sdk/keys`, 0600) and reads the package back under it; `run` copies the image, trusts the key and puts the package in use on the copy, boots QEMU, waits for the keyboard, the app's package in use and the terminal, types `NAME &`, and reports the shell's and the app's lines (`--headless`: a screen dump, then QEMU ends).
- **`new`**: minimal templates, as this step's brief asks; app-template-1's `tools/new-app.py` is copied to `share/new-app.py` when the tree has it, and a TODO in `cmd_new` says `new` will hand over to it.
- **Sizes**: MEASURED_SIZES

## Not done

- Rust's `std` for apps (SDK 1.1: TheTaaJ's patched std from `tools/build-std.sh`).
- The shared `libtaajui.so.1`; an AArch64 image for `run` (AArch64 apps build, package and sign); hosts other than Linux x86_64; static musl host tools.
- `libcompiler_builtins.a` in the sysroot: libc.a carries only the helpers libc reaches (`long double` on AArch64 may not link).
- A promise (and a lock) for the support types' methods (`File`, `Error`, `Surface`, ...): names only in 1.0.
- A publishers' key directory in the OS that signs packages only, never `/bin/signed` (proposed for K106's lane); until then `docs/sdk.md` warns against trusting anyone's key on a real machine.
- A leaner SDK image (the test disk's test files and programs are in it), a signed SDK, a public samples repository.
- `make sdk-test` in the test map: `tools/test-map.txt` (quick-tests-1) is not on this base. The line to add: `sdk-test: sdk/ Makefile docs/sdk.md` (a boot test, two boots, ~TEST_MINUTES minutes with the first Rust build).

## Bugs

BUGS_HERE

## Tests

TESTS_HERE

## Testing note

In the tree: `make sdk` - it prints the tarball's path, size and SHA-256. Then `flock /tmp/taaj-test64.lock flock /tmp/taaj-build.lock make sdk-test`: `sdk-test: passed - a Rust app and a C app made, built (x86_64, AArch64), packaged, signed and run outside the tree`.

By hand, anywhere outside the tree:

```sh
tar -xJf build/sdk/taaj-sdk-1.0-linux-x86_64.tar.xz -C /var/tmp
export PATH=/var/tmp/taaj-sdk-1.0-linux-x86_64/bin:$PATH
cd /var/tmp && taaj-sdk doctor && taaj-sdk new hello && cd hello && taaj-sdk run
```

QEMU's window shows TheTaaJ's desktop; `hello &` is typed into the terminal and a window "hello" opens with "Hello from hello!" and a Count button; Enter or a click says "Pressed 1 times." The terminal's run shows `[shell] hello: /system/bin/hello, signed by its package` and `[hello] window N open`. `taaj-sdk new hi --c` does the same in C. `taaj-sdk new ls` is refused (a shell built-in); `uses = ["mnt"]` in `taaj-app.toml` is refused by `package`.
