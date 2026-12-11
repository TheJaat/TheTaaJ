# Exec that keeps the pid, step 6: init can read an exec's request (j57-6)

*MaK-WSL/sched (Track B), 2026-12-11. One fix on `j57-5`. TheKernel: `j57-6`.*

## Why

The test night's trial merge (`docs/merge-plans/terminal-shell.md`) put Track A's `sched-20` on this lane's branches. That brought in a third Run flag, and the three decoders had to be read side by side: Track A's `GROUP` (0x08), Track D's `STOPPED` (0x08) and this lane's `EXEC` (0x04).

Each of the other two branches takes its own flag off in `Run::decode`. `j57-5` took `EXEC` off only in `Run::what()`, not in `decode`.

## What it is

- `abi::init::Run::decode` takes `EXEC` off the kind before checking that what is left is `BUILT_IN` or `IMAGE`, as `what()` already did.
- A host test, `an_exec_request_decodes_as_what_it_is`:
  - each kind, with `EXEC` and with no other flags, `REPLY`, `DESCRIPTORS`, and `REPLY | DESCRIPTORS | LOG`, decodes as what it is;
  - `is_exec()` stays true;
  - a kind that is neither, with `EXEC`, is still refused.

## Bugs

- **Every exec's request was refused by init (j57-5).**
  - Evidence: `Run::decode` on j57-5 ends with `matches!(kind & !(REPLY | ENVIRONMENT | DESCRIPTORS | LOG), BUILT_IN | IMAGE)`. libc's spawn sends `kind | abi::init::EXEC` for an exec (`libc/src/spawn.rs`, `ask_init`). So `IMAGE | EXEC` is 6, not 2, and decode answers `None`. Init then treats the message as no request at all, and every libc `exec*` fails. The new test fails without the fix: `tests::an_exec_request_decodes_as_what_it_is` panicked, 64 passed and 1 failed.
  - Cause: the flag was added to `what()` and `is_exec()` but not to the decoder's check. The tests made Run requests with every other flag, but none with `EXEC`.
  - Fix: `EXEC` is in the decoder's mask too.
  - Proof: `cargo test` in `kernel/abi` passes 65 tests, the new one among them, and fails without the one-word fix.
  - The boot test would have shown it: `cexec` in the C programs' test, on the night. It is caught a night earlier.

## How I checked it

- `cargo test --lib` in `kernel/abi` (host): 65 pass. With the fix taken out again, the new test fails (above).

## Not done

- **Track A's `GROUP` and Track D's `STOPPED` are both 0x08.** That is not this lane's to change, but every bit of `kind` is now taken: the kinds use 0x01 and 0x02, and the flags are 0x04 to 0x80. It is written in the merge plan for Tracks A and D.

## For the coordinator

- Merge `j57-6` in place of `j57-5`: it is `j57-5` with one commit on top, in TheKernel and in TheTaaJ.

## Testing note

- `cargo test` in `kernel/abi`: 65 pass, among them `an_exec_request_decodes_as_what_it_is`, which fails without the fix.
- Boot tests are for the night, as for `j57-5`: `boot64-test` (the C programs, `cexec` among them), `spawn64-test`, `services64-test`, the signals tests and `debug-test`.
