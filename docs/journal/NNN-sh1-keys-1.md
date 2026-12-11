# SH1_KEYS without mailbox 83's workaround (sh1-keys-1)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `shell-17`, with TheJat-WSL's `watch-sweep-1` (c807af5f) merged in. Boot tests: for the night.*

## Why

The file service used to drop a closed watch only the next time it told of a change (mailbox 83). So `shell-13`/`shell-15`'s typed steps (`SH1_KEYS`) made one more change in /bin and in the root after `unset HIGHLIGHT`:
- `write bin/hlnew x; rm bin/hlnew; write hlroot x; rm hlroot`;
- without it, the next `ps` counted the closed watches' channels as still held.

TheJat-WSL's `watch-sweep-1` drops a closed watch at once. The coordinator asked to take the workaround out.

## What it is

- **`Makefile`:** the extra line of `SH1_KEYS` after `unset HIGHLIGHT` is gone, and the comment says why it is no longer needed. The second `ps` must still count the same channels as the first.
- **TheKernel:** `shell-17`'s 9fe0af0 and `watch-sweep-1`'s 6d7c20a, merged (clean) as `sh1-keys-1`.

## Bugs

None.

## How I checked it

- The merge of `watch-sweep-1` into `shell-17`: clean in TheTaaJ, clean in TheKernel.
- `EXPECT_SH1` looked for nothing that the removed line made.
- Boot tests: for the night (`boot64-test`, `aarch64-test`: the SH1 steps and their `ps` counts).

## Not done

Nothing.

## For the coordinator

- Merge after `shell-17` and `watch-sweep-1` (it contains both).

## Testing note

- The merge of `watch-sweep-1` into `shell-17`: clean in TheTaaJ, clean in TheKernel.
- `EXPECT_SH1` looked for nothing that the removed line made.
- Boot tests: for the night (`boot64-test`, `aarch64-test`: the SH1 steps and their `ps` counts).
