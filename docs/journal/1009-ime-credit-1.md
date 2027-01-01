# The input method types only answers to the user's keys (ime-credit-1, a hole K248's review found)

*Journal entry #1009 · MaK-WSL/desktop, 2026-12-18. On `main`. TheTaaJ: gui/src/ime_credit.rs (new), gui/src/lib.rs, user/src/bin/display.rs.*

## Why

K248 (the sandbox-escape fuzzer) was reviewed on 2026-12-18: what's built (escape-1, viewescape, netescape, keyescape, settingsescape, race-1) and what isn't. Nothing fuzzes the window server's connection, which every GUI program is handed. Reading `display.rs` for that review found a way out through the input-method role (K234).

## Bugs

1. **A program holding only "windows" could type into a terminal at any time.**
   - *Evidence (display.rs on main, read):*
     - any window becomes the input method with one `Request::InputMethod`, first come (line ~2198);
     - its `Commit` was typed into `ime_target` (the window the user last typed into through it, often the terminal) under the sole condition `self.ime == Some(id)` (line ~2216): on or off, answering a key or not;
     - the text is not checked for control characters.
     - So once the user had turned the input method on once, it could type `...\r` into the terminal at any later moment: command injection from a program the sandbox gave nothing but windows.
   - *Cause:* the server trusted the role's holder to type only what the user typed. ime.rs does, but nothing made an impostor do so.
   - *Why not the obvious fixes:* ime.rs itself relies on both behaviours.
     - It passes keys through as raw Commits (Enter, escape sequences), so refusing control characters would break typing.
     - It gives back keys that reached it after Ctrl+Space turned it off (ime-1's bug 3), so requiring "on" would lose them.
   - *Fix:* a Commit must answer a key the server handed it (`gui::ime_credit::Credit`):
     - each key whose text the server hands the input method earns 2 (ime.rs commits at most twice for one key: what was composed, then the key, `CommitAndPass`);
     - turning it off earns 1 (Hangul and kana commit what is composed);
     - each Commit spends 1;
     - credit lasts 2 s after the last earned and is capped at 32, so it can't be banked for later;
     - a new input method starts with none.
     - A Commit with nothing to spend is refused and logged: `[display] window N, the input method, typed B bytes with no key of the user's to answer: refused`.
     - ime-1's bug 3 still works: those keys were handed to the input method, so they earned credit.
   - *Proof:* host tests (below). By reading, every Commit in ime.rs follows a key event or the switch off, and every gui-test step that commits does so after typed keys.

## What changed

- `gui::ime_credit`: `Credit { held, until }` with `earn(amount, now)`, `spend(now)`, `clear()`; the constants PER_KEY 2, TURNED_OFF 1, MOST 32, LASTS 200 ticks.
- `display.rs`:
  - earns on each key with text routed to the input method while it's on;
  - earns on Ctrl+Space turning it off;
  - clears when a window becomes the input method;
  - refuses a Commit that can't spend (the file chooser's refusal arm stays first).

## Tests

- gui: four new host tests in `ime_credit`:
  - nothing typed, nothing committed;
  - a key answers at most two Commits;
  - credit runs out and isn't banked (at most MOST at once);
  - turning off allows one, and clear forgets.
- `display` and `ime` build (clippy, release); no new warnings on the changed lines.

## What is still missing

- **Who may be the input method at all.** Still first come, among programs holding "windows". The firm fix is the file chooser's: a channel of its own from init (as startup handle 11 is for the chooser), given only to programs whose manifest grants an input-method right. That's init's and the service files' (TheJat-WSL's), to agree.
- **`displayescape`**, K248's next step: children holding only "windows" try every request (claiming the role, Commits unasked, Copied unasked, Drag with no press, undersized OPEN/RESIZED memory, stray handles), and a victim window must never get a Key or Paste it didn't cause. It needs a manifest entry and a test script (the script is TheJat-WSL's to add, or mine with their yes).
- While the user types to it, an input method can still type anything in answer: that's what an input method is. The credit closes the "at any other time".

## The goals

- **Security: least privilege.** A window's role gives it no power over other windows beyond what the user's own keys hand it.

## Testing note

Tonight: `gui64-test` (its input-method steps, pinyin, Devanagari, Hangul and kana, F8, Ctrl+Space off with Hangul composed), `boot64-test`, and the gui crate's host tests (`kernel64-test` runs them). Results are added here before a merge.
