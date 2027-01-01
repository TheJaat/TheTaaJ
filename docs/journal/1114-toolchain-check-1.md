# One Rust for the tree: ready-check compares every rust-toolchain.toml (toolchain-check-1)

*Journal entry #1114 · TheJat-WSL, 2026-12-19. On mak-1222 (7017f0010); TheKernel unchanged. MaK-WSL's proposal in mailbox 433, after toolchain-pin-1; tools/ is TheJat-WSL's.*

## Why

There are four pinned toolchains besides fuzz/'s: the top's (toolchain-pin-1, for about 60 host crates), user/'s, libc/'s and the kernel's (kernel64/). Each says Rust is raised "only on purpose, in all at once": Era 9 compares, byte for byte, what this compiler makes with what the same rustc makes on TheTaaJ. One file left behind when the others are raised builds its part with another compiler, and nothing says so until something differs at night.

## What changed

- **`tools/ready-check.py` has a new step, `toolchains()`:**
  - it reads every tracked `rust-toolchain.toml` (`git ls-files --recurse-submodules`, so the kernel's is included) except fuzz/'s;
  - it fails if they name more than one `channel`, saying which channel each file names, e.g. `1.100.0 in libc/rust-toolchain.toml, rust-toolchain.toml, user/rust-toolchain.toml; 1.101.0 in kernel/kernel64/rust-toolchain.toml`;
  - a file with no `[toolchain] channel`, or one that is not TOML, is a problem of its own.
- **fuzz/ is apart:** cargo-fuzz wants a nightly of its own choosing.
- **Tests on made-up files** (`channels_self_test`) run with `--self-test`, and also on every run before the step itself, so a change to the step that breaks it is caught at once.

## Bugs

None found. The step was written for a slip that has not happened yet: the files agree today (1.100.0).

## Testing note

- `python3 -I tools/ready-check.py --self-test` passes. The made-up cases:
  - all the same;
  - fuzz/ different (allowed);
  - libc/ raised alone (named);
  - no channel;
  - a channel outside `[toolchain]`;
  - a file that is not TOML.
- In a tree with the kernel checked out:
  - ready-check passes as the tree is;
  - with the kernel's file changed to 1.101.0 by hand, it fails and names that file and the others' channel;
  - the file was then put back.
- No build or boot: the step reads files only.
