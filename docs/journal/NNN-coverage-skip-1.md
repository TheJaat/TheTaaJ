# A test that could not run says so, and coverage shows it (coverage-skip-1)

*Journal entry #NNN · TheJat-WSL, 2026-12-13. M0 (`docs/milestones.md`). On `night-b19` (f7fbcf6c3).*

## Why

`make coverage` once printed a bare 14.2% for `ntfs`: its tests had run on a machine without `mkntfs`, each saying so on stderr, and `tools/coverage.py` ran `cargo test -q` with the output captured, so nobody saw why. The skip lines were in ten places, in six wordings, and nothing read them.

## What was done

- **One wording:** `skipped: <tool> is not here (sudo apt install <package>): <what was not tested>`. It is used in `ntfs/tests/common/mod.rs`, `ntfs/tests/volumes.rs`, `ntfs/tests/writes.rs`, `ext4/tests/volumes.rs` (two), `fileserver/src/ext4.rs`, `fileserver/src/long_names.rs` (two), `fileserver/src/ntfs.rs` and `fat/src/name.rs`. The FUSE ones name `fuse3`, and ext4's debugfs one names e2fsprogs 1.46 or later (`jo`/`jw`/`jc`).
- **`tools/coverage.py`:** runs the tests with `-- --nocapture` and gathers the `^skipped: ` lines, with repeats removed. It prints them under the crate's line, and a crate with any is a failure: its number is not its code's.

## Testing note

- `tools/coverage.py ntfs ext4 fat` with the tools here: the same numbers as before (ntfs 92.4%, ext4 90.0%, fat 95.5%), no skip lines, and it passes.
- The same run in a private mount namespace with an empty `/usr/sbin` (`unshare -rm`, a tmpfs over it): ntfs 5.0% and ext4 14.6%, each with its skip lines under it, and `coverage: FAILED`. Before this change, that run would have shown only the two numbers below their floors.
- `make unsafe-check` fails only where `night-b19` itself does, in files this branch does not touch: `libc/src/threads.rs` (E0425, E0381), `user/src/bin/term.rs:1107` (a SAFETY comment; fixed in `night-b8`), and the RISC-V programs `kernel64` includes but that were not built in this tree.
