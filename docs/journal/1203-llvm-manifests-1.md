# llvm-manifests-1: llc, llvm-mc and llvm-tblgen run by name

*Journal entry · TheJat-WSL, 2026-12-22. On cxx-paths-1 (be3bf47e3). TheKernel: llvm-test.sh (d93b1f7, on 16ed355).*

## Why

clang, ld.lld and llvm-ar have manifests and are signed into /bin/signed, so `clang x.c -o x` runs by name with the names its manifest gives. LLVM's other three programs on TheTaaJ (llc, llvm-mc, llvm-tblgen) had no manifest. The shell would not run them unsigned, so every use, llvm-test's included, said `with files ...` by hand. M4 asks for the toolchain to work as a user runs it, with no workarounds.

## Design

Each program gets a manifest giving only what it opens: `files` (its input and output), `tmp` (files kept in /tmp), `dev` (`-o /dev/null`). None reads headers or libraries (no `packages`), starts a program (no `init`), or needs `proc` (as clang). They are signed with clang's: LLVM_SIGNED_X86 and LLVM_SIGNED_A64 list them, so the run disk's DISK.tosign signs them with the build's key.

llvm-test.sh signs them the same way on its own disk. It is given SIGNING (the build's key) and PKGTOOL, puts the build's public key at packages/trusted/build.pub, signs the three with `pkgtool sign-bin`, and puts them in bin/signed. Every `with files` / `with readonly` is gone from its steps. A check fails the test if the shell says any of them "is not signed".

## What changed

- user/manifests/llc.manifest, llvm-mc.manifest, llvm-tblgen.manifest (new).
- Makefile: the three in LLVM_SIGNED_X86/A64; llvm64-test and aarch64-llvm-test pass SIGNING and PKGTOOL.
- docs/using-taaj.md: the sentence on which LLVM programs need `with files`.
- TheKernel kernel64/scripts/llvm-test.sh: signing on the test disk, the steps by name, the "is not signed" check.

## Bugs

- None found.

## Not done

- Nothing for LLVM: the six tools built for TheTaaJ (LLVM_TOOLS: llvm-tblgen, llvm-mc, llvm-ar, llc, clang, lld) now all have manifests. llvm-objdump, llvm-nm and the rest are not built for TheTaaJ yet.

## Testing note

- servicefile's host tests (the three manifests read with the rest): 35 passed.
- Under the lock, fix10, llvm-manifests-1 at f6bcdd3ae (TheKernel d93b1f7), run llm1: `llvm64-test` passed (14:14-14:46) and `aarch64-llvm-test` passed (14:46-15:16). On each CPU, the three ran by name from /bin/signed, with no `with files`, and no "is not signed" line:

      llvm-tblgen on TheTaaJ (x86_64) read 28 .td files and wrote, byte for byte as the host's: vt.inc (46754 bytes) enums.inc (50675 bytes) impl.inc (4087806 bytes)
      llc and llvm-mc on TheTaaJ (x86_64) wrote, byte for byte as the host's: x86_64.s (15982 bytes) aarch64.o (6656 bytes) x86_64.o (5840 bytes) mc-aarch64.o (6656 bytes)

  and the same lines for aarch64.
- For the merge (MaK-WSL 499): buildrs-1 lists user/manifests in `user/manifests/list.rs`. When this branch meets it, the three manifests each need a line there, or servicefile's `user_files` fails.
