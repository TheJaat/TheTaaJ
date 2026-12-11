# ime-5: several input methods in one ime, switched by F8 (K234)

*Journal entry #NNN · MaK-WSL/desktop (Track F), 2026-12-11. Stacked on `chooser-media-1` (the lane's newest top). Development only: its boot step is written for the night.*

## What was missing

- **One `ime` was one method.** ime-2's Limits said it: "One input method at a time: the display keeps the first that asks (ime-1's design), so a second needs the first ended. Switching methods within one program is for later."
  - To write Korean and then Japanese, the user had to end `ime hangul` (`kill N`) and start `ime kana`.
- **Searched first:**
  - every branch's history (`git log --all --grep`), for a switch of input methods;
  - `input/src/ime.rs` and `user/src/bin/ime.rs` on the lane's newest top.

  Nothing was found: no branch has it.

## What changed

- **`input::ime`:**
  - **`Methods`:** the methods one `ime` holds, in the order they were named, and the one in use.
    - `from_names`: no name gives pinyin, as `ime` alone always did; a method named twice is held once; a name that is no method is refused.
    - Also `current`, `all`, `several` and `next` (after the last, the first again).
  - **`Ime::switch(to)`:**
    - Letters being composed are committed first, as a key that is no text commits them: pinyin its letters as they are, Devanagari, Hangul and kana their text. So nothing typed is lost.
    - The new method then starts with nothing composed: no letters, no preview, page 0.
    - Returns `Commit` when something was committed, else `Shown`. With nothing composed, nothing is committed, not even what an earlier key committed.
  - **`NEXT_METHOD`:** F8.
    - No window of TheTaaJ's uses F8. Alt+F8, the window manager's resize, is another key, and F7 is kana's katakana.
- **`ime` (`user/src/bin/ime.rs`):**
  - **Starting it:** `ime hangul kana &` holds both, with Korean in use. It logs `[ime] hangul in window N: Ctrl+Space to turn it on, F8 for kana`. With one method, the line is as before.
  - **F8, while on and holding several methods:** it turns to the next method and is never passed to the window. It logs `committed "가" before turning to kana` when something was composed, then `kana now`.
  - **F8 in the other cases** (off, or one method) reaches the window as before.
  - **The window:** with nothing composed and several methods held, its second line says "F8: next of hangul kana".
- **The boot step (`gui-test.sh`, `gui64-test`):**
  - After the Devanagari step, devanagari's `ime` is ended with `kill 1`, and `ime hangul kana &` becomes the input method.
  - **Job 1 is known, not guessed** (bug 1 below):
    - the shell numbers a job one more than the highest in use;
    - pinyin's job 1 is reported stopped at the prompt after its `kill 1`, before `ime devanagari &` runs, so devanagari's job is 1 too;
    - the three imes are the boot's only background jobs (`&` is typed three times).
    - The check proves it from the shell's own lines in the log: `[1] ime devanagari`, `[1] stopped  ime devanagari`, no `kill: no job`, and `[1] ime hangul kana`.
    - `kill` waits until the program has ended, so the next line starts only after it.
  - It types "echo ", turns the method on and types "rk" (가). F8 commits 가 and turns to kana. "ka" and space commit か.
  - Then Ctrl+Space turns it off, and Enter runs `echo 가か`.
  - Checked:
    - the start line;
    - a third "is the input method" in the log;
    - 가 committed before turning;
    - `kana now`;
    - か committed;
    - the shell's line `echo 가か`.
  - Each wait is on a line that appears once in the log, since `qemu-boot.sh`'s `see:` matches anywhere.
- **Chapter 15:** a paragraph after the kana method, and a decision row, "Switching input methods (ime-5)".

## Bugs

1. **The boot step guessed the job's number** (the coordinator's review, 2026-12-11).
   - **Evidence:** the first push (61f221700, TheKernel 457c9b7) typed `kill 1` then `kill 2`, "whichever its job is". A guess like that could end the wrong job, and nothing checked which job had been ended.
   - **Cause:** the step was written without reading how the shell numbers jobs.
   - **Fix:** only `kill 1`, with the reason it is devanagari's (above), and checks on the shell's job lines in the log.
   - **Proof:**
     - the numbering rule is `shell.rs`'s (`max + 1`; ended jobs removed by `report_jobs` at each prompt);
     - a past night log of this boot has `[1] ime pinyin`, `[1] stopped  ime pinyin`, `[1] ime devanagari` in that order;
     - the new checks fail the test if the number is ever other than 1;
     - `bash -n` passes.

Two near-misses while writing it:
- **A second `typed` helper.** The tests' first version defined its own `typed`, and `input`'s tests had one already (ime-4's). It was a compile error (E0428), so the tests use the existing helper.
- **An older commit sent again.** `switch` with nothing composed now empties `committed`. Otherwise a program reading `committed()` after a `Shown` switch would find the last commit, still there. The program reads it only after `Commit`, but the test "nothing composed: nothing committed, not even an older commit" holds the rule.

## Limits

- **F8 is the only way to switch.** There is no menu, and no key of the display's (Super+Space, as other desktops use), because the display does not know the methods.
- **Methods are fixed at the start.** Adding one means starting `ime` again with the list.
- **The method in use is not kept** across an `ime` restart or a display restart: it starts on the first method named.
- **Kanji and hanja dictionaries** are still to come (ime-3's and ime-4's Limits).
- **The display still keeps one input method program.** This branch makes that program hold several methods; it does not change which program the display uses.

## Testing note

- **Host:** `cd input && cargo test --target x86_64-unknown-linux-gnu`: 118 tests pass. Four are new:
  - `methods_are_named_in_order_once_and_pinyin_with_none`;
  - `f8_turns_through_the_methods_and_back_to_the_first` (with F8's bytes as `terminal_bytes` sends them);
  - `a_switch_commits_what_is_composed_and_starts_the_next_method_empty`: every method to every method, plus nothing composed;
  - `after_a_switch_the_new_method_types_as_it_does_alone`: 가, F8, か, and back to Hangul's 한; pinyin's candidates after Devanagari.
- **`user`:** `cargo check --release --bin ime`, for x86-64 and AArch64: clean.
- **`gui-test.sh`:** `bash -n` passes.
- **For the night:** `make gui64-test`. Its ime part ends with `echo 가か` from the two methods, one after the other.
