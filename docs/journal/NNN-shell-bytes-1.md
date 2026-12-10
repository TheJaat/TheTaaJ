# The shell at the keyboard writes and captures bytes (shell-bytes-1)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On TheJat-WSL's `sh-fixes-2` (609ee587). Boot tests: for the night.*

## Why

TheJat-WSL's `sh-fixes-1` and `sh-fixes-2` gave the shell language's `System` two new calls:
- `write_bytes`, for output that need not be text (`printf '\303'`);
- `capture_bytes`, for `$(...)` keeping a byte that is not UTF-8.

Both default to the text calls, so a `System` that does not override them turns such a byte into U+FFFD. libc's `System` overrides them; the shell at the keyboard (`user/src/bin/shell.rs`, `Keyboard`) did not. So `printf '\303'; printf '\251\n'` typed at the prompt showed two U+FFFD, not é, and `$(printf '\377')` lost its byte there. The coordinator asked for both overrides on `sh-fixes-2` (mailbox 115's follow-ups).

## What it is

- **`Keyboard::write_bytes`:** standard error goes to the user (`tell`), anything else where the command's output goes (`write`), as `write` did, but with the bytes unchanged. `write` is now `write_bytes` of its text.
- **`Keyboard::capture_bytes`:** the command's kept output as it is. The shell's own `capture` now gives bytes, and `Keyboard::capture` makes text of them (U+FFFD for what is not UTF-8), as before.

## Bugs

### 1. Bytes that were not UTF-8 changed at the keyboard

- **Evidence:** read from the code, with sh-fixes-1/2's defaults.
- **Cause:** the keyboard `System` did not override the two calls.
- **Fix:** it does now.
- **Proof:** `sh-fixes-2`'s host tests of `capture_bytes` and `write_bytes` run against libc's `System`. These overrides only pass bytes the language already has to the same places as before.

## How I checked it

- `shell` built for x86_64 and AArch64, with no warnings.
- Boot tests: for the night.

## Not done

- **No typed boot check yet:** the keyboard's typed steps (`SH1_KEYS`) are on `shell-13`, not under this branch. When both are merged, a step can type `printf '\303'; printf '\251\n'` and expect é.

## For the coordinator

- Merge after `sh-fixes-2`. TheKernel is unchanged.

## Testing note

- `shell` built for x86_64 and AArch64, with no warnings.
- Boot tests: for the night.
