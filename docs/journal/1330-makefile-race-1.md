# makefile-race-1: `user-files-check` on a fresh tree - the build directory first, and its second run in the right directory

*Journal entry · TheJat-WSL, 2026-12-25. On main (83104675). Asked for by MaK-WSL (mail 540).*

## Why

A fresh checkout built with `make -j8 mesa64-test` stopped at once:

    /bin/sh: 1: cannot create .../build/user-files-check.log: Directory nonexistent
    cat: .../build/user-files-check.log: No such file or directory
    /bin/sh: 2: cd: can't cd to servicefile
    make: *** [Makefile:1531: user-files-check] Error 1

## Bugs

1. **The race, since buildrs-1 (91504ee83, 2026-12-22).** `user-files-check` writes its log into `$(BUILD_DIR)` but did not depend on it. Without `-j`, an earlier target made the directory first; with `-j` on a fresh tree, nothing had made it yet. The recipe now depends on `$(BUILD_DIR)`, order-only (`| $(BUILD_DIR)`), so the check still runs every time and doesn't rebuild because of the directory's time.
2. **The second run never ran.** When the test fails, the recipe prints the log, then runs the test again to show its errors. That second run said `cd servicefile` again, from a shell already in `servicefile/`, so it failed with "can't cd to servicefile" in place of the test's errors. It now runs where it already is.

## Tests

- Reproduced first, in a fresh worktree of main with no `build/`: `make user-files-check` gave the three lines above.
- With the change, the same tree without its kernel submodule: `build/` was made and the log written, and the second run ran and printed cargo's own error (kernel/abi missing). That shows both fixes.
- With the kernel submodule, `build/` removed: `make -j8 user-files-check` made `build/` and passed.

## Testing note

    rm -rf build && make -j8 user-files-check

It passes on a fresh tree. Before, it failed with "Directory nonexistent".
