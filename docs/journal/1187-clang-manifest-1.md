# clang-manifest-1 (M4): clang, ld.lld and llvm-ar by name - manifests, /bin, signed

*Journal entry #1187 · MaK-WSL, 2026-12-22. On `shlib-13` (on `libc-dev-1`), unmerged. M4 ("TheTaaJ builds itself, and a developer can SSH in and work on it"). Built on a development-only day: host checks and builds only; the boot test's new steps wait for the next test night. Files: `user/manifests/clang.manifest`, `ld.lld.manifest`, `llvm-ar.manifest`; `user/src/bin/shell.rs`; `tools/put-llvm.sh`; `Makefile` (`llvm-put`, `llvm-put-aarch64`); TheKernel's `kernel64/scripts/clang-test.sh`; `docs/using-taaj.md`.*

## Why

On TheTaaJ a program started by name gets its manifest's names (K105), and only if it is in `/bin` or `/system` and `/bin/signed` lists it (K106). clang and ld.lld had neither: no manifest, and the LLVM disk put them in the root. So `clang hello.c -o hello` started clang with no names at all - no files to read - and every use was `with files clang ...` or, to link (clang starts ld.lld), `with programs clang ...`. libc-dev-1 made clang need no flags; this makes it need no `with`.

## What changed

- **Manifests** (`user/manifests/`), each only what the tool uses (checked in LLVM's sources for TheTaaJ):
  - `clang`: `files` (sources, headers beside them, objects and programs written), `tmp` (the object it compiles before it links, `$TMPDIR` or `/tmp`), `dev` (`/dev/null`), `packages` (`/system/include`, `/system/lib`: the libc and libc-dev packages, where its driver looks), `init` (it starts ld.lld; the shell adds `imaged` with `init`, for a dynamic linker program). ld.lld, started by clang, has these same names.
  - `ld.lld`: `files`, `tmp`, `dev`, `packages`. No `init`: it starts nothing.
  - `llvm-ar`: `files`, `tmp`, `dev`, `packages`.
  - Not `proc`: LLVM's one use on TheTaaJ is a look for `/proc/self/fd` (`hasProcSelfFD`), and without it a file's real name comes from `realpath`; its own file comes from `__taaj_executable`, not `/proc/self/exe`; `/proc/cpuinfo` is read on Linux only.
- **`put-llvm.sh` puts the tools in `/bin`** (`clang`, `ld.lld`, `llc`, `llvm-mc`, `llvm-tblgen`, and now `llvm-ar`), removing a root copy an older disk had (the root is looked in first). clang's headers stay at `/lib/clang/23`: its driver takes the resource directory from its own file's directory's parent, `/bin/..` - the same `/lib/clang/23` as `/` gave. Its linker is looked for first beside it: `/bin/ld.lld`.
- **`make llvm-put` and `llvm-put-aarch64` sign them**: `sign-disk-for` adds `clang`, `ld.lld` and `llvm-ar` (`LLVM_SIGNED_X86`, `LLVM_SIGNED_A64`) to the list run-disk made (`DISK.tosign`) and signs it again with the build's key. `llc`, `llvm-mc`, `llvm-tblgen` have no manifest yet and are left out.
- **The shell checks a program's signature only when its manifest decides** (`Grant::Usual`). A program started `with files`, `with programs` or `with readonly` gets that grant's names whatever its manifest says, but its file was still hashed against `/bin/signed` - nothing for a root program, all of clang's 89 MB once clang is in `/bin`, at every `with files clang` - and the shell then said "started with no names from its manifest" of a program started with names. (Searched: no test expects that line for a `with` start; `signcheck-test` and `devkeys-test` start their programs by name.)
- **`clang-test`** (`clang64-test`, `aarch64-clang-test`): `clang`, `ld.lld` and `llvm-ar` in `/bin`, signed with `sh` (the disk 224 MiB, was 192: llvm-ar's 13 MB). The existing `with` lines are unchanged - only what they show of the place: `[init] started /bin/ld.lld`, `"/bin/ld.lld" exited` (4 links now: chello2, dchello, plain, byname), and the resource directory's comment. New, by name:
  - `clang libc/programs/chello.c -o bin/byname`, run: the same bytes as `bin/plain` (made `with programs`);
  - `ld.lld @ldflags chello.o lib/libc.a -o bin/lldname`: the build's chello, byte for byte;
  - `llvm-ar rcs lib/libwords.a cwords.o`, `llvm-ar t lib/libwords.a`: listed, and read back on the host;
  - no `[shell] clang|ld.lld|llvm-ar is not signed` line.
- **`docs/using-taaj.md`**: `clang hello.c -o hello`, and what the manifests give.

## Bugs

None found in a test: no boot was run today. Found while writing:

1. **The signature check would have hashed clang at every `with files clang`** (above). Fixed in the shell, before it could slow every clang-test line under TCG.
2. **clang-test put clang before `/bin` was made.** The disk's directories were made after the tools were put; with the tools in `/bin` the put would have failed. The tools are put after the directories now.

## Tests

- `make user64`: the shell and the three manifests (built into the shell by `user/build.rs`, which parses each as the shell will: a manifest it cannot read fails the build) - built, no warnings.
- `put-llvm.sh` on a scratch 256 MiB TaajFS image with a root `clang` already on it: the six tools in `/bin` (llvm-ar among them), no `clang` left in the root; then `sign-disk-for` with `LLVM_SIGNED_X86` after a `.tosign` holding `sh`: `/bin/signed` lists `clang` (89142248 bytes), `ld.lld`, `llvm-ar` and `sh` with their SHA-256s, signed by `build/signing.pub`.
- `sh -n` on `clang-test.sh` and `put-llvm.sh`.

## Not done

- **llc, llvm-mc, llvm-tblgen** have no manifest: still `with files`.
- **Hashing clang at each start by name**: the shell checks a signed program's SHA-256 each time it is started (the size first); for clang that is 89 MB read and hashed per `clang` typed. Not measured on TheTaaJ (a boot). A cache of checked files by their sealed object would make it once; K106's design, not changed here.
- **clang in a package** (`/system/bin`, signed by the package, no hash per start) would be the system's way; `/system/bin` is not where the shell looks yet.

## The goals

M4: `clang hello.c -o hello`, `ld.lld`, `llvm-ar` by name, as on any system, each with only the names it uses - files, `/tmp`, `/dev`, `/system`, and for clang the right to start its linker - and none it does not (`/proc`, the network, the screen). Safe: only signed copies in `/bin` get them.

## Testing note

host checks and builds only (a development-only day):

- `make user64` - the shell and the three manifests built, no warnings.
- `put-llvm.sh` and `sign-disk-for` on a scratch image - the tools in `/bin`, none in the root, `/bin/signed` lists clang, ld.lld, llvm-ar and sh.
- `sh -n kernel/kernel64/scripts/clang-test.sh tools/put-llvm.sh` - no errors.
- **For the next test night:** `clang64-test`, `aarch64-clang-test`; and `signcheck64-test`, `boot64-test` (the shell's signature check moved).
