# users-system-1 (K108, M4): ordinary users see /system, read-only

*Journal entry #1176 · MaK-WSL, 2026-12-22. On `sshd-k7` (aad5d7a2a; TheKernel b8fd331), unmerged. The user's decision of 2026-12-22: "give users /system read-only". A development-only day: builds only; the boot tests are listed below for the test night.*

## Why

M4's manual test has a developer SSH in as an ordinary user and build. A compiler needs the C library: `libc.so` from the `libc` package (shlib-12), and the headers and `libc.a` from `libc-dev` (libc-dev-1). Both are served at `/system` by packagefs, the `packages` name. The users design (`docs/design/users.md`, item 2) refused `packages` to non-administrators as "the machine's own", so a user's session had no `/system`. A user's clang could not find the C library, and a dynamic program of theirs could not be linked.

`packages` is read-only: packagefs serves the signed packages in use, and nothing can be changed through it. Installing and removing stay `pkg`'s, an administrator's. The packages hold nothing private either: they are the same signed files on every machine that uses them.

## What changed

- **`user/src/bin/shell/login.rs`:** `USER_NAMES` gains `packages`. These are the console log-in's user sessions, as the registry's Give makes them.
- **`user/src/bin/logind.rs`:** `REMOTE_NAMES` gains `packages`, for the SSH sessions.
- **`docs/design/users.md`, item 2's table:** `packages` moves from the refused row to a row of its own: given, read-only, with the decision and why.
- **The tests:**
  - A Makefile define `put-probe-package DISK` packs a one-file package, `probe` 1.0.0 with `share/probe`, signed with the build's key (which test disks trust), and puts it in use.
  - `users64-test`: bob, an ordinary user, reads `/system/share/probe`, tries to write it, and reads it again. Both reads must show the text, and his `x` must never be read back.
  - `sshusers64-test`: ann's SSH command also reads `/system/share/probe`. It is placed before the final `echo`, so the command's status 0 still means what it meant.

How a user's compiler gets it: clang has no manifest and is run as `with files clang ...`. libc-dev-1 gave `with files` the `packages` name, and in a user's session the shell passes on only names the session has. So from now on the chain holds: the session has `packages` (here), and `with files` hands it to clang (libc-dev-1).

## Bugs

- **Found in review, before any run:** putting the `/system` read last in ann's SSH command made the test's first check, `code home 0`, depend on it. An unreadable `/system` would have been reported as "ann's command did not run". The read is now before the `echo`, and has its own check and message.

## Tests

- `sh -n` passes on `users-test.sh` and `sshusers-test.sh`, and `make -n users64-test sshusers64-test` expands the define for both.
- **The probe package on the host:** `pkgtool pack` made it, and `pkgtool show --trust build.pub` read a hybrid signature (Ed25519 and ML-DSA-65) and `share/probe`, 29 bytes. `tfstool` put it, with `packages/active`, on a scratch image.
- **Builds:** `logind` and `shell` for x86_64 and AArch64, with no warnings.
- **For the test night:** `users64-test` and `sshusers64-test`.

## Not done

- **No manifest for clang** (or ld.lld): a user runs `with files clang`. A manifest listing `files`, `tmp` and `packages` would let `clang x.c` run by name.
- **`sshkeys64-test`** has no `/system` check; `sshusers64-test`'s covers the SSH path.

## The goals

- **Security:** a user gains read access to signed, public, read-only files and nothing else. No write, install or removal path is opened. `pkg` stays an administrator's.
- **M4:** a user logged in over SSH has the C library a compiler needs.

## Testing note

builds and host checks only (a development-only day):

- `pkgtool pack` / `show` on the probe package: hybrid signature, `share/probe` 29 bytes.
- `sh -n` on both test scripts; `make -n users64-test sshusers64-test`.
- `cargo build --release` of `logind` and `shell`, for x86_64 and AArch64: no warnings.
- Boot tests waiting for the night: `users64-test`, `sshusers64-test`.
