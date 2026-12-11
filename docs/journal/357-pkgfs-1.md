# Packages kept whole and shown read-only at /system: packagefs (pkgfs-1)

*Journal entry #357 · pkgfs-1, written on TheJat-WSL, 2026-12-08, at the user's request: "yes, add them, packagefs first on my lane ... do the development of these" (J99).*

## Why

Until now a package was unpacked: `pkgtool` and the disk builder put each file of a package in its place, and `var/packages` recorded what came from where (J98, J100). An unpacked file can be changed or lost, two packages can write the same file, and an update half done leaves a mix of the old and the new. Packages kept whole, and shown together read-only by a file service, cannot be changed in place, and a set of packages is switched in one step.

## What it is

- **On the disk.** Each signed package stays whole in `packages/`, as `NAME-X.Y.Z.pkg`. `packages/active` names the ones in use, one `NAME X.Y.Z` a line, sorted. Trusted keys are `packages/trusted/*.pub`, 32 bytes each.
- **The `packages` service** (`user/src/bin/packages.rs`), started by init after `proc` and mounted at `/system`, read-only:
  - it reads `active`, checks each package's signature where it lies, and shows the files of all of them together;
  - a package whose signature does not check, whose name or version is not the one its file and the list say, or whose needs are not in use (transitively) is left out, and said once: `[packages] broken 1.0.0: not used: its signature does not check`;
  - two packages with the same path: the second is left out;
  - every change to the set is said: `[packages] in use at /system: base 1.0.0, hello 1.0.0`.
- **`pkg`** on TheTaaJ (`user/src/bin/pkg.rs`): `pkg list`, `pkg add FILE...`, `pkg remove NAME...`.
  - `add` checks every package first, then that its needs are in use or come with it; it copies each to `packages/NAME-X.Y.Z.pkg.part` and renames it into place.
  - Then the new list is written to `packages/active.new` and renamed over `active`. TaajFS's RENAME replaces a file in one commit, so a crash leaves the old set or the new one, never a mix.
  - The file of a replaced or removed version is deleted after the list changed.
- **The crates:**
  - `pkg::stream`: a package checked as it is read, in pieces: the signature signs SHA-256 of the bytes, so only the front (the header, the manifest and the table, at most `FRONT_MAX`, about 1.2 MB) is kept. The table is parsed only after the signature checks.
  - `pkg::active`: the list's format (strict: a bad line is `BadLine(n)`), and which packages' needs are met.
  - `pkg::signature::check_block`: the signature check on a digest, which `verify` now uses too.
  - `fileserver::packages::PackageStore`: the read-only `Store` of a set of layers, each file an offset and size in its package; directories implied by the paths are 0o755.
- **Paths a package may not have:** `packages` and `var/packages`, and anything under them (`valid_path`).
- **`pkgcheck`** (a test program): `pkgcheck base | one | two | gone` reads `/system` through the service and checks what each step should show: files, modes, links, sizes, contents, a write refused.

## Design decisions

- **The name "packages", not "system".** init already gives its own handle the name `system`. The mount point is still `/system`.
- **A file service, like `/proc`,** not a layer inside fs: fs stays as it is, and the package service can crash and restart (`crashes` in its service file) without the disk.
- **Checked where they lie, by streaming.** A package is never read whole into memory: `Check` hashes it piece by piece, as `READ_MAX` reads.
- **The signature covers the files.** Their hashes in the table are not checked again on every read: the signature covers the table, and a package file cannot be written while it is in `packages/` except by `pkg`, which replaces it whole.
- **Lazy, cached checks.** A package is checked again only when its file's size or change stamp changed; one refused is said once per size and stamp. A list read again and found to name the same files, unchanged, keeps the tree in use, so a file's stamp does not change under `make`.
- **One watch, kept.** The loader thread watches `packages/` and reads again on a change (after 0.2 s for the rest of it) or every 30 s. With no `packages` directory it looks for one every 2 s; it does not watch the root, where every change anywhere would wake it.

## How it was written

Bottom up: `pkg::stream` with tests against `pkg::open`, then `pkg::active`, then `PackageStore` with its own tests, then the service, `pkg` and `pkgcheck`, then the boot test.

## Bugs

### 1. init would not start the service: "packages.in is no handle init has"

- **Evidence.** The first boot with `start packages` in `init.conf`.
- **Cause.** A new service needs init's channel pair, both ends in its named array, and its `serves` end in `DELEGABLE_HANDLES`. The service file alone is not enough.
- **Fix.** `keeper.pair("packages.in")`, the two names in the array (107 to 109), and `packages.out` delegable. `servicefile`'s test of the delegable list changed with it.

### 2. A refused package was said every time the list was read

- **Evidence.** `[packages] broken 1.0.0: not used: ...` once every 30 s in the log.
- **Fix.** The refused packages are kept by file, with their size and stamp; one is said again only when its file changed.

### 3. boot64-test: one channel more at the last `ps`

- **Evidence.** `FAIL: running programs left processes, threads or channels behind`: 101 channels at the first `ps`, 102 at the last; keeper 186 to 187, the restarted fs 13 to 14.
- **Cause.** The loader made a new watch every round, and on a disk with no `packages` directory it watched the root. Each change made by the boot test woke it, and each round left fs an old watch to close.
- **Fix.** One watch, kept, made again only when the directory is made, removed or moved, or when the file service restarted (`next` came back before its time with nothing). With no directory it looks every 2 s instead of watching the root.
- **Proof.** `boot64-test` passed with the fix, and `packages64-test`, `aarch64-test` and `handles64-test` after it.

## How I checked it

- `cargo test --features audited` in `pkg/`: 23 tests, among them `stream` against `open` (the same index for good packages, the same refusal for a bad signature, a short file and a large one) and `active` (parse, text, needs met and not, transitively).
- `cargo test` in `fileserver/`: `PackageStore`'s 7 tests (implied directories, links, a clash, a short package).
- `cargo test` in `servicefile/`: 11.
- **`make packages64-test`** (new, in test64 after `watch64-test`): x86_64 and AArch64 boot a disk with `packages/active` naming `base` and `broken` (one byte changed), then type:

| Typed | Says |
|---|---|
| (the boot) | `[packages] in use at /system: base 1.0.0`, exactly; broken's refusal said once |
| `pkgcheck base` | `pkgcheck: 8 checks passed` |
| `pkg add /needy.pkg` | `pkg: needy needs absent, which is not in use` |
| `pkg add /forged.pkg` | `pkg: /forged.pkg: signed by a key not trusted` |
| `pkg add /hello1.pkg` | `pkg: hello 1.0.0 in use` |
| `pkgcheck one` | `pkgcheck: 11 checks passed` |
| `pkg add /hello2.pkg` | `pkg: hello 2.0.0 in use, in place of 1.0.0` |
| `pkgcheck two` | `pkgcheck: 8 checks passed` |
| `pkg remove hello` | `pkg: hello 2.0.0 no longer in use` |
| `pkgcheck gone` | `pkgcheck: 9 checks passed` |
| `pkg list` | `base 1.0.0  the base package` |

  After the boots the disk is listed: no `hello-` file left in `packages/`, `base-1.0.0.pkg` still there, and no `share/` unpacked anywhere.
- `make boot64-test`, `aarch64-test`, `handles64-test`: passed.

## Not done

- The shell does not yet look for programs in `/system/bin`, and a program installed as a package has no manifest the shell reads. `shell.rs` is MaK's: to be asked.
- The service reads a package through `File::read_at` on fs; a window mapped with MAP would be faster.
- `pkg` is not on the run disks (`DISK_PROGRAMS`), and the disk builder still unpacks packages (J100): moving the disk to packagefs is J102's.
- `Files::rename` and `Store::rename` say a rename over a file is refused; TaajFS replaces it, and `pkg` relies on that. The comments are to be fixed.

## What I learned

- A service that watches should keep its watch: one made each round costs the file service a channel to close every time, and the boot test's leak check sees it.

## Testing note

- `make packages64-test`: "packages64-test passed". Its logs are `build/packages64.log.x86_64` and `.aarch64`.
- On TheTaaJ: `pkg add FILE.pkg`, `pkg list`, `pkg remove NAME`; `ls /system`.
