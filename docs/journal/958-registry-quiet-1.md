# registry-quiet-1: the registry no longer logs every program's probes of the mounts

*Journal entry #958 · TheJat-WSL, 2026-12-17. On `full-1217-fix-1`. TheTaaJ and TheKernel (check-boot.sh). (b) of MaK-WSL's mail 341.*

## Why

Every program asks the registry at its start for the services `taaj::with_mounts` mounts: tmp, mnt, dev, packages and proc, and the read-only names of tmp and mnt. A program that wasn't given one is told "not found", which is how it finds out, and the registry logged each of those misses:

    [registry] watchcheck asked for "mnt": it is not in its namespace
    [registry] watchcheck asked for "packages": it is not in its namespace

The boot test's log had 205 of these lines, and they buried the misses worth seeing. MaK-WSL measured (a) in 341, having `with_mounts` ask the registry's LIST first, and dropped it: LIST costs about 0.8 ms, and the misses cost nothing now. (b) is only about the log.

## What changed

- **registry/src/table.rs:** `Miss::is_said(name, probed)`. A miss is logged unless it is "not in its namespace" for one of the probed names.

  Still logged:
  - any other name a program wasn't given (the shell's "disk" in the boot test);
  - a probed name that is in the namespace but that nothing answers to: a service that didn't start.
- **user/src/bin/registry.rs:** the probed names come from `taaj::MOUNTS` (both kinds, `probed_names`), so a mount added there is quiet with no second list. A copy that fails ("it could not be copied") is always logged.
- **TheKernel kernel64/scripts/check-boot.sh:** in the registry part, a probed-mount miss in the log fails the test. EXPECT's line for the shell's "disk" still has to be there.

## Bugs

None found.

## Testing note

- `cd registry && cargo test`: 37 passed, including `a_probed_name_not_given_is_not_said_but_every_other_miss_is`. With `is_said` made always true, that test fails.
- The check-boot.sh check, run by hand on the old build's boot64 log: it finds 205 lines there, so it can catch them.
- boot64-test and aarch64-test: both passed, check-boot.sh's new check included. In boot64's log the misses went from 205 to 3, all three worth saying: clib's "net", and the shell's "disk" and "nosuch" (the last two are in EXPECT). AArch64's logs have none. No new warnings.
