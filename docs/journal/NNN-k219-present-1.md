# k219-present-1 (M7, K219 for K240): btd's headset card answers PRESENT

*Journal entry · TheJat-WSL, 2026-12-25. On k219-reconnect-1 (7fe7dcd1d); TheKernel k219-present-1 on k219-reconnect-1's (5f0a0c3). TheTaaJ: btd (common/btd_audio.rs), bt. TheKernel: abi (one constant), kernel64/scripts/bt-sim-test.sh. No service file or manifest change.*

## Step 0: what was there (no rework)

- **MaK-WSL's K240** (`k240-switch-1`, c547bdd70, TheKernel 1ae9e4a; mail 558): the audio service asks a removable card `abi::audio::PRESENT` (13) about once a second, and takes BAD_REQUEST as "there". btd's "bluetooth.audio" answered BAD_REQUEST, so a headset that was not connected looked present to the service.
- **abi:** PRESENT, CARDS and CHOOSE are k240-switch-1's (abi/src/lib.rs, after `LATENCY`). This branch's abi had none of them. Only `PRESENT` is added here: the same doc comment, name, value and place as k240-switch-1 has it, so that the later merge is clean. CARDS and CHOOSE stay K240's.
- No other branch had started on it.

## What changed

- **btd** (`user/src/bin/common/btd_audio.rs`): the card answers `[OK, 1]` to PRESENT while a headset is ready to stream (`playing_at()`: connected, its A2DP stream agreed and opened, so a START would play on it), and `[OK, 0]` otherwise. With no radio driven (`idle`) the answer is `[OK, 0]`.
- **`bt present`** (`user/src/bin/bt.rs`): asks PRESENT of "bluetooth.audio" itself, as the audio service does, and says `bt: present: a headset is ready` or `bt: present: no headset`. Any other answer is an error.
- **bt-sim-test.sh:** `bt present` before `bt pair` of the headset and again once it is ready. The test checks that there are exactly two answers, `no headset` and then `a headset is ready`, in that order.

## Bugs

None found.

## Tests

- **Host:** none new. The new logic is one answer in btd's card loop, in a no_std program with no host tests. The boot checks both answers.
- **Builds:** `make iso64 cprogs64 tfstool-rs`, no warnings.
- **Hand mutants** (each alone, rebuilt and booted with `make bt-sim64-test`, then restored): the ready answer always 1, always 0, inverted (`at.is_none()`), and the PRESENT arm made unreachable (BAD_REQUEST, as before). All 4 were caught by the new check, "PRESENT was not 0 before the headset and 1 once it was ready".
- **Boots:** `make bt-sim64-test` passed (`bt: present: no headset` at line 669 of the log, `bt: present: a headset is ready` at line 701), run twice: before and after the mutants. `make quickboot64-test` passed (the shell in 3.936 s).

## Testing note

Boot steps for MaK (x86_64): `make bt-sim64-test`. In its log, look for:
- `bt: present: no headset` after `bt scan 3` and before the headset's pairing;
- `bt: present: a headset is ready` after `the headset 00:54:61:61:4A:05 is ready (A2DP, ...)`.

Also `make quickboot64-test`.
