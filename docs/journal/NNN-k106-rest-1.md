# K106's rest: every test's own programs through the one signing step; a design for the release key and for programs a user builds (k106-rest-1)

*Journal entry #NNN · TheJat-WSL, 2026-12-19. On k106-dev-1 with mak-1222 merged in; TheKernel unchanged. TheTaaJ: the Makefile (the test disks' signing) and this entry. The two designs below are written down only: nothing of them is built.*

## Why

Since k106-2 the shell grants a program its manifest's names only if the disk's `/bin/signed` lists it, signed by a key in `/packages/trusted`. The test disks made by `make-test-disk-from` get that list when they are made. But eleven tests put a program of their own in `/bin` after that, from the Makefile or from their script, and it was in no list. Today's logs (TheTaaJ-fix10's build/) said so for each:

`[shell] cquota is not signed (not in the signed list): started with no names from its manifest`

and the same for `rustc`, `cargo`, `rusthello` and `debugee`. None of these programs has a manifest, so none lost a name. But the check refused them every time, the lines hid real refusals, and a test of a program that later gets a manifest would have run it with no names and said nothing.

## Design

- **One signing step.** `sign-run-disk DISK` (k106-3's, for the run disks) signs whatever `DISK.tosign` lists, each name's last file, and puts the list and the tree's key on the disk. `make-test-disk-from` now writes its programs into `DISK.tosign` and calls it, rather than running `pkgtool sign-bin` itself. So a test disk and a run disk are signed by the same lines.
- **`sign-disk-for DISK NAME=FILE...`** (new): adds a test's own programs to `DISK.tosign` and signs again.
  - NAME is the name the program has in `/bin`. sign-bin takes a file's own name, and two of the files are not named as on the disk (`rusthello-x86_64`, and cargo64's rustc may be `rustc-main`). So NAME is a link to FILE in `DISK.as/`.
  - **A script that puts the program itself** (fstools, std, rustc, cargo) is not changed. The list names a program by its size and SHA-256, so signing the file before the script puts the same bytes at `bin/NAME` is enough. The scripts are MaK-WSL's files; this needs no line of them.
  - A program make puts with `put-program` (suspend, debugserver, lldb) is signed right after it is put.

## The tests that needed it

| Test | Program | Put by |
|---|---|---|
| suspend64-test | threadcheck | Makefile |
| debugserver64-test | debugee | Makefile |
| lldb64-test, aarch64-lldb-test | debugee | Makefile |
| fstools64-test | cquota | fstools-test.sh |
| std64-test, aarch64-std-test | rusthello | std-test.sh |
| rustc64-test, aarch64-rustc-test | rustc | rustc-test.sh |
| cargo64-test, aarch64-cargo-test | cargo, rustc | cargo-test.sh |

**Not changed, on purpose:** test64's `welcome`, `broken`, `./given` and `tools/given`, which the test means to refuse; cargo64's `target/debug/hello` and `append` run from a project directory, which are programs a user built, and so for `devsign` (below).

**Not changed, and left for MaK-WSL's scripts:** about forty scripts make a disk of their own with `tfstool mkfs` (attrs, basics, conformance, cwindow, handles, live, longnames, query, times, trimdisk, watch, ...). Those disks have no `/packages/trusted`, so the shell checks nothing on them (`Trust::NoKeys`, as before K106). Signing them means each script asks make for the key and a list. The proposal: a script given `SIGN_KEY=build/signing.seed` and `PKGTOOL` runs the same three lines `sign-run-disk` does (put the key, `pkgtool sign-bin`, put the list), as imaged-test.sh, packages-test.sh, repo-test.sh and update-test.sh already do. That is one helper in a shared script, then a line per script.

## Design only: the release key

Today every tree signs with its own `build/signing.seed`, made on first build (docs/signatures.md). It signs packages, `/bin/signed` and the run disks, and K107's `build/keys/kernel.key` signs the kernel. That is right for development and wrong for a release: whoever has a tree can sign for every machine that trusts that tree's key.

- **Where it lives:** off any machine that builds. A hybrid key (Ed25519 and ML-DSA-65), its seed on an offline machine or a hardware token, in two copies kept apart. It never goes into a work tree or CI.
- **What it signs, and only that:**
  - an intermediate key per release line;
  - the list of keys a release trusts.
  The intermediate, kept on the release machine, signs the release's packages, its `/bin/signed`, and its kernel. A stolen intermediate is replaced without touching the root that machines trust.
- **Who signs:** the release machine, from a tree built at a tagged commit. Two people check the build is reproducible (two builds give the same bytes) before it is signed. Nobody signs from a work tree.
- **What a machine trusts:** the installer puts the root's public key in `/packages/trusted/release.pub` and the kernel's key in the loader. A machine checks an intermediate's chain to the root. The disk's policy stays hybrid-only.
- **Rotation:**
  - a new intermediate per release line, signed by the root;
  - a revoked intermediate goes into a list the root signs, which updates carry (the repository's signed index, J112, is where it is read);
  - a new root, if ever, is signed by the old one and installed by an update before the old one is dropped.
- **A dev build is different, and says so:** its key is the tree's own `build/signing`, as today. Its `/packages/trusted` holds `build.pub`, never `release.pub`, so a release machine does not trust a dev build's programs and a dev machine does not need the release key. The boot banner (or `version`) should say "development key" when the kernel's key is not the release's, so a dev image is never mistaken for a release.
- **Not decided:** the hardware token, the two-person check's tooling, and whether K107's kernel key becomes the same intermediate or one of its own (MaK-WSL's, with boot-4).

## Design only: programs a user builds

k106-dev-1 built the first half: `devsign` signs `~/bin/signed` with a developer key in the user's own ring, and an administrator trusts it for that user alone (`/packages/developers/USER.pub`). What is left:

- **The key lives in the user's ring** (K184's per-user ring, sealed with their own key). keyd signs and the private key never leaves it, as devsign does now. A user who has no developer key makes one with `keyring make sign-hybrid developer`.
- **What the loader trusts, in order:**
  1. `/bin` and `/system`: only `/packages/trusted` (the release key, or a dev build's own), never a developer key.
  2. `~USER/bin`: only `/packages/developers/USER.pub`, only in USER's own session, and only names from the set that administers nothing (k106-dev-1).
  3. Anything else: no names.
- **Per-developer name sets** (still left): an administrator could widen what one developer's programs may ask for, in `/packages/developers/USER.names`, as a subset of the session's own names. Never a name that administers.
- **Programs built on TheTaaJ by tcc, clang or rustc:** the toolchain need not sign. The user runs `devsign` after building, as a developer signs with `codesign` elsewhere. A `make` rule or cargo's `runner` can call it.
- **Without an administrator's trust,** a user's program still runs with no names, as now. This is the default and the safe one.

## Bugs

- None found in the change itself. Found in writing it: sign-bin names a program by its file's own name, so signing `rusthello-x86_64` as given would have listed a program no disk has, and the check would still have refused rusthello. Hence NAME=FILE and the links in `DISK.as/`.

## Not done

- The script-made disks above (MaK-WSL's scripts): proposed, not changed.
- The release key and the rest of programs a user builds: designs above, nothing built.
- rustc64-test, cargo64-test and their AArch64 twins, suspend64-test, were not run. rustc64-test starts with `build-rustc.sh check-libs`, which refuses a rustc linked with another tree's libraries, so it cannot reuse another tree's rustc. That needs this tree's own rustc and cxx builds.
- cargo64's rust-lld is put at `lib/rustlib/TARGET/bin/rust-lld`, outside /bin, and is not signed: if the shell checks programs started from outside /bin, its "not signed" line still shows there.
- A test's disk now leaves `DISK.tosign` and `DISK.as/` beside it (clutter only; fstools-test.sh deletes its disk but not these).

## Review

An independent read-only review (`make -n` of the 11 targets and of boot64, gui64, sysrq64 and aarch64-net, whose signed lists came out identical to k106-dev-1's) found no bug. One point taken: a program missing at sign-disk-for failed with a bare "No such file" from pkgtool, with no `FAIL:` prefix, so test64.sh's `^FAIL` grep would not have kept that test's logs; sign-disk-for now checks each file first and says `FAIL: no FILE to sign for DISK`.

## Testing note

- `make -n` of fstools64-test and std64-test: the expansion signs the disk once at its making and again with the test's program, NAME as on the disk.
- `tools/ready-check.py` and `tools/lanes-check.py` pass.
- **Boots, all passed, one run each, at 10fde6b7e** (each under the test lock):
  - fstools64-test, debugserver64-test, lldb64-test, std64-test (PC);
  - aarch64-std-test, aarch64-lldb-test (AArch64);
  - boot64-test.
- **In every one of the six tests that sign a program of their own:** the disk's list grew from 122 programs to 123, and the boot's log has no `is not signed` line for that program (cquota, debugee, rusthello). In fstools64, std64 and aarch64-std the registry's line shows the shell granted the program its names (`shell gave cquota: files tmp dev proc`, `shell gave rusthello: ...`). std64 and aarch64-std show that a program the disk names otherwise than its file (`rusthello-x86_64`, `rusthello-aarch64`) is signed under its /bin name.
- **boot64-test:** its "not signed" lines are only the refusals test64 means to make (`welcome`, `broken`, `./given`, `tools/given`).
- **rusthello came from another tree:** std64-test and aarch64-std-test used rusthello built in another tree (`RUST_STD_DIR=` that tree's build/rust-taaj, read only, with `-o rusthello64 -o rusthello-aarch64`), not one built here.
- No new logic in a tool, so no host test or mutation.
