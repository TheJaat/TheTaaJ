# cargo on TheTaaJ from a local crate mirror (cargo-mirror-1: K261)

*Journal entry #1119 · cargo-mirror-1, written on TheJat-WSL, 2026-12-19. K261's row: "Crates from a local mirror first (no network needed)". Branch `k261-1`, on `mak-1222`. Repos: TheTaaJ only (no kernel change). Boot tests: the two new ones, x86_64 and AArch64.*

## Why

cargo-1 built a project on TheTaaJ with its one dependency in a `vendor/` directory beside it, and a `.cargo/config.toml` of its own saying so. That is how a project is shipped to a machine with no network, but not how projects are written: a project names its dependencies (`itoa = "1"`) and cargo finds them. K261 asked for crates "from a local mirror first". Now TheTaaJ has one: a local registry on the disk, named once for the whole system in cargo's home there (`/.cargo/config.toml`). A project with nothing but its `Cargo.toml` and sources builds with a plain `cargo build`. cargo resolves versions from the mirror's index (semver, yanked versions, two major versions of one crate in one build), unpacks the `.crate` files, runs a build script, compiles, links, and runs the tests.

## Design

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The mirror's kind | A `local-registry` source: an `index/` as crates.io's, and the `.crate` files beside it | A `directory` source (what `cargo vendor` makes, and cargo-1 used): one unpacked tree per crate, with no index and no yanking. A local registry is crates.io's own form offline: cargo resolves, checks each `.crate`'s sha256, and unpacks into its registry as it does from crates.io |
| Who makes it | `tools/cargo-mirror.py`, from crates' sources: the release's vendored crates as they are, or one's own | `cargo local-registry` (a third-party cargo subcommand): not installed, and would be downloaded. `cargo package` for each crate: needs every dependency resolvable on the host first, and a source per crate |
| Where cargo is told | `/.cargo/config.toml`, cargo's home on TheTaaJ (cargo-1: no `$HOME`), with the linker lines cargo-1's project had: one file for every project | In each project: what cargo-1 did, and what this item is meant to end |
| Where the mirror is | `/lib/crates` in the test | Fixed by cargo: it is any path the config names |
| The `.crate` bytes | Made the same each time: sorted, no times or owners, gzip with no name or time | tar's defaults: a new checksum each run, so a `Cargo.lock` made against one mirror would refuse the next |
| The crates tested | Two of the test's own (`taaj-count` in four versions, one yanked, 2.0.0 with a build script; `taaj-words` on `taaj-count "1.1"` with a feature) and three of the release's (`lock_api` on `scopeguard` with no default features, `itoa`) | Only real crates: none in the release is small and has the cases above (a yanked version, a build script, a needed version between too old and yanked) |
| Checked on the host too | `make cargo-mirror-host-test`: the same mirror and project with rustup's cargo 1.100.0, seconds and no boot | Only the boot: three minutes on x86_64 and six under TCG for a mistake in the index |
| proc-macros | A design note (below) | Building them: they need a shared-library rustc and libc.so (shlib's Not yet), not a small change |

### How the index is written

`tools/cargo-mirror.py OUT [--yank NAME@VERSION]... CRATE_DIR...`, from cargo's own code (the release's `src/tools/cargo`):
- `OUT/NAME-VERSION.crate` (`sources/registry/local.rs` opens that name, and checks its sha256 against the index);
- `OUT/index/PATH`, PATH as `cargo-util`'s `make_dep_path` (`1/a`, `2/ab`, `3/a/abc`, `ab/cd/abcd...`), in lower case;
- a line per version: `name`, `vers`, `deps` (each with `req`, `features`, `optional`, `default_features`, `target`, `kind`, and `package` when renamed), `cksum`, `features` (or `features2` with `"v":2` when a feature says `dep:` or `?/`), `yanked`, `links`, `rust_version`;
- a crate given again replaces its own line, so the mirror can grow.

A dependency with no version (a path or git one) cannot be in a registry, and the tool refuses it.

## What changed

- **`tools/cargo-mirror.py`** (new): the mirror, as above.
- **`tools/cargo-mirror-test.sh`** (new), `host` or `x86_64`/`aarch64` with the same arguments as `cargo-test.sh`:
  - writes the test's crates and makes the mirror from them and from `host-tools/rustc-1.100.0/vendor/{lock_api-0.4.14,scopeguard-1.2.0,itoa-1.0.18}`;
  - the project `app`: `taaj-words = { version = "0.3", features = ["shout"] }`, `taaj-count = "2"`, `lock_api = "0.4"`, `itoa = "1"`, and no `.cargo/` or `vendor/`;
  - on TheTaaJ's disk: cargo, rustc, lld and std as cargo-test.sh puts them, the mirror in `/lib/crates`, `/.cargo/config.toml`;
  - typed at TheTaaJ's prompt in `/app`: `cargo -V`, `with programs cargo build` and `target/debug/app`, `cargo build` again, `cargo tree --charset ascii -e normal`, `cargo test`.
- **The Makefile:** `cargo-mirror-host-test`, `cargo64-mirror-test`, `aarch64-cargo-mirror-test` (beside cargo64-test, with the same prerequisites and variables).
- **`docs/using-taaj.md`:** Rust and cargo in "Writing a program on TheTaaJ", with the config lines.

What the test checks, wherever it ran:
- the six crates compiled (`taaj-count` 1.2.0 and 2.0.0, `taaj-words`, `lock_api`, `scopeguard`, `itoa`), and not `taaj-count` 1.0.0 (too old for "1.1") or 1.3.0 (yanked);
- what app says: `words: 6 WORDS, COUNTED BY TAAJ-COUNT 1.2.0` (the feature on, and 1.2.0 for taaj-words), `count: 6 by taaj-count 2.0.0`, `built: for x86_64-unknown-taaj on x86_64-unknown-taaj` (the build script ran on TheTaaJ: its `HOST`), `lock: 55`, `itoa: 18446744073709551615`;
- a second build compiles nothing; `cargo tree` shows taaj-words on taaj-count 1.2.0 and lock_api on scopeguard; `cargo test`: 1 passed;
- `Cargo.lock`: the mirror's sha256 for each crate, the source crates.io (what the mirror stands for), and no 1.0.0 or 1.3.0;
- on TheTaaJ also: cargo unpacked taaj-words into `/.cargo/registry/src/-HASH/`, the same file as the crate's; nothing went for the network ("Updating crates.io index", or cargo asking for `net`); no panic, no kill, no stopped service.

## proc-macros: a design note

A proc-macro crate (serde's derive, thiserror) is compiled for the machine rustc runs on as a dynamic library, and rustc loads it while it compiles: `dlopen`, then `dlsym` of `__rustc_proc_macro_decls_HASH__`. On TheTaaJ that needs:
1. **rustc's target to allow it:** `dynamic_linking: false` in `compiler/rustc_target/src/spec/base/taaj.rs` (rustc-1). With true, plus `dll_suffix` `.so` and PIC, rustc can make a `proc-macro` crate type for `ARCH-unknown-taaj`. cargo's `target_info.rs` fallback (cargo-1, Bugs 4) then has to go, as it says.
2. **A rustc that can load a library:** shlib-8 built `dlopen` of a new library into a running program (imaged links it, the kernel maps it). But only a program imaged linked against `libc.so` can, and rustc for TheTaaJ is linked whole (static, 178 MB). rustc would be linked against `libc.so` and started through imaged.
3. **What the library needs:** a proc-macro links std statically into itself. Its thread-locals go into the 1 KiB late-TLS reserve (shlib-9); std's must fit, and a crate's own may not. `libc.so` does not export `memcpy` and the other compiler helpers yet (shlib's "Not yet"), and every Rust library calls them.

So proc-macros wait for 2 and 3 (K216's lane). After that, 1 is a few lines, and the test is this one with a derive crate in the mirror. The other way, running proc-macros in a process of their own (as rust-analyzer does), is not how rustc loads them.

## Bugs

1. **The registry directory was read wrong** (my test): the first x86_64 boot passed every step but failed "cargo did not unpack taaj-words into /.cargo/registry/src/dir". cargo names the directory `HOST-HASH`, and a local registry has no host: it is `-2c8c85318c7f7437`. The test took the last word of `tfstool ls` (`dir`, the kind). Fix: the first word of a line ending in `/`.

## How I checked it

- **Disk and toolchain:** C: had 35 GB free, too little for a rustc tree of my own (15 to 20 GB, cargo-2 and rustc-aarch64-1). The runs used, read-only, the rustc, std, cargo, lld and vendored crates already built in another tree of this machine (as make variables: `CARGO_DIR`, `RUSTC_TAAJ`, `CARGO_STD`, `CARGO_LLD`, `CARGO_A64_DIR`, `RUSTC_TAAJ_A64`, `CARGO_A64_LLD`, `CARGO_MIRROR_VENDOR`, with `make -o cargo64`/`-o cargo-aarch64` so that tree's cargo was not built again). The kernels, programs and disks were this branch's.
- **`make cargo-mirror-host-test`** (rustup's cargo 1.100.0): passed. The host's build of app took 0.67 s.
- **`cargo64-mirror-test`** (KVM): passed twice with the final script (and once before Bugs 1's fix, which failed only at that check).

  | Run | First build (6 crates, build script, app) | Nothing to do | cargo test |
  |---|---|---|---|
  | 1 | 9.75 s | 1.28 s | 2.84 s |
  | 2 | 9.95 s | 1.20 s | 2.12 s |
- **`aarch64-cargo-mirror-test`** (TCG): passed twice, the second with the final script, `built: for aarch64-unknown-taaj on aarch64-unknown-taaj` each time.

  | Run | First build | Nothing to do | cargo test |
  |---|---|---|---|
  | 1 | 56.98 s | 8.44 s | 13.72 s |
  | 2 | 48.23 s | 7.06 s | 12.46 s |
- **Mutations** (each made, the test run, then restored):
  - `cargo-mirror.py`, through the host test:
    - the checksum of the wrong bytes: "failed to download `itoa v1.0.18`", fails;
    - `yanked` never set: cargo took taaj-count 1.3.0, fails "did not compile taaj-count v1.2.0";
    - no `features` written: "shout" unknown, cargo wrote no Cargo.lock, fails;
    - the index path's second part from the wrong letters (`name[1:3]`): no crate found, fails.
  - `cargo-mirror-test.sh` on TheTaaJ (x86_64): the config without `replace-with`: fails "cargo went for crates.io, not the mirror". Before that check existed, the same mutation failed on a panic (Not done).

## Not done

- **cargo with no mirror panics on TheTaaJ** (found by the mutation above): with crates.io not replaced, cargo goes for its index, the registry refuses it `net` ("cargo asked for "net": it is not in its namespace"), curl says "Unsupported protocol" (no TLS), and a thread panics at `curl-0.4.50/src/multi.rs:132` (`assertion failed: !ptr.is_null()`: `curl_multi_init` gave NULL, I think because its wake-up socket pair needs the network). cargo still ends with a clear error ("download of config.json failed"). A system `/.cargo/config.toml` naming a mirror avoids it; `[net] offline = true` there would too. Not fixed here: it is cargo's port (`ports/cargo`), and a cargo build.
- **The mirror on a disk people use:** only the tests put it on a disk. `make run64`'s disk has no cargo or rustc (they are hundreds of MB); a disk of its own as `llvm-put` makes for clang would be the way.
- **proc-macros** (design note above), crates.io and TLS (cargo-1).
- The tests are not in the night test, as cargo64-test is not: they need rustc and cargo built (an hour, 15 GB).

## Testing note

- `make cargo-mirror-host-test` needs only rustup's 1.100.0 and the release's `vendor/` (`make rustc64`, or `CARGO_MIRROR_VENDOR=` another tree's `host-tools/rustc-1.100.0/vendor`). Seconds.
- `make cargo64-mirror-test` and `make aarch64-cargo-mirror-test` need what cargo64-test and aarch64-cargo-test need (`make rustc64 rustc-aarch64`, then `cargo64 cargo-aarch64`, `llvm64 llvm-aarch64`). About three minutes on x86_64 under KVM, six under TCG.
- If it fails, `build/cargo64-mirror.log.work/` (or `build/aarch64/cargo-mirror.log.work/`) has the mirror, the project, the config and the log (`log`); the `== build ==` part says what cargo unpacked and compiled.
