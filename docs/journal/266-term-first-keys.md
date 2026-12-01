# Keys typed before the shell's greeting

*Journal entry #266 · a fix found by the night test of 2026-12-01 (the 17 branches of the overnight lanes, the user's yes to merge them). Written on MaK-WSL/sched's session, branch `term-first-keys`.*

## Why

`aarch64-gui-test` selects the first 7 cells of the terminal's first row, which should be the shell's greeting, "Welcome to TheTaaJ...", and pastes them. In the night test it failed three times with something typed in front of the greeting:
- `sched-wake-idle` twice, with `[shell] line: "echo cWelcom"`;
- `sched-posix`, with the shell's earlier fix already merged (entry 252), `[shell] line: "echo countWe"`.

Each time `make test64-again` passed. The test's first keys are `counter &`, typed as soon as the log says `[shell] ready`.

## The cause

The line discipline (`input::discipline`) shows a key only while the reader waits for one (abi::display::READ). It shows keys typed meanwhile when the reader next asks, after whatever it printed. But a terminal started *as if asked*. That is right for a terminal that replaces one that crashed (K115): its shell asked the one before and waits already, and will not ask again. It is wrong for a first terminal. There, keys that came before the shell's first message were shown at once, ahead of the greeting.

The greeting and the READ come down the same channel, greeting first. So once a first terminal waits for the READ, the greeting is always drawn first. Entry 252 (`sched-wake-idle`'s bug 2) had moved the shell's `ready` line after its greeting, which made the race rarer but could not end it: the greeting being *sent* first does not make `term` *take* it first. Keys arrive on the window's channel, and under load `term` saw them first.

## What changed

- `Discipline::not_asked()`: a discipline whose reader has not asked yet. Keys are kept until it does.
- `term` starts a first terminal, and an extra one (`terminal`, whose shell is new), with `not_asked`. A terminal that replaces one that crashed starts as before (`new`, as if asked). It knows it is a restart when init's memory for the text is not blank: a terminal ran there before. This is not `adopt`'s answer: a terminal that crashed halfway through a write leaves text `adopt` refuses, and its shell still waits.

## Bugs

1. **The terminal started as if its new shell had asked for keys.** The evidence, cause and fix are above.
   - *Proof:* PROOF

## How I checked it

CHECKS

## Testing note

```
cd input && cargo test
make aarch64-gui-test gui64-test
```

| Look for | You should see |
|---|---|
| `cargo test` | `a_new_reader_sees_keys_typed_before_it_asked_after_its_own_text` passes |
| `build/aarch64/gui.log`, `build/gui64.log` | `[shell] line: "echo Welcome"`, never with letters of `counter` in front |
