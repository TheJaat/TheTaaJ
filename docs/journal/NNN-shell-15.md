# The root watched too, for programs put there (shell-15)

*MaK-WSL/desktop (Track B), 2026-12-11. shell-13's "Not done" ("the root watched too, for programs put there - LLVM's"). Stacked on `term-15` (by merge, never rebased). It changes `lineedit::complete` (the directories and what counts as a change), `shell.rs` and the Makefile's boot keys. Searched first: no earlier root watch (`git log --all -S root_watch`, and the watch commits since 2026-12-09); `fileserver` already watches the root on the host (`nodes.rs`'s `changes_are_noted_while_someone_watches`, a WATCH of "").*

## Why

The commands known (green as typed, K268) are listed from the root and `/bin`. shell-13 watched `/bin` only, so a program put in the root (LLVM's `clang`, `llc`, `ld.lld` are installed there) stayed red until the next prompt.

## What it is

- **One helper for both watches** (the coordinator's condition): `lineedit::complete::COMMAND_DIRECTORIES` (`""` and `bin`) is what the commands are listed from and what is watched.
  - `Shell::watch_commands(on)` makes or drops both watches. A directory that cannot be watched is left out.
  - `commands_changed` drains every watch. There is still one wait source, `Source::Bin`, now for either channel.
  - shell-13's single `bin_watch` is gone.
- **Not every event lists the commands again.** `complete::changes_commands` says yes only for a name that came or went (made, removed or renamed) and is not hidden, or for lost events. It says no for a file's bytes changing.
  - The shell writes `.sh_history` in the root at each line. Without the filter, every Enter would have listed the root again.
  - The /bin watch gets the same filter, which only takes away work: a program rewritten in place keeps its name.
- **The log** names what changed: `[shell] /bin changed (N events): M commands known`, `[shell] the root changed (...)`, or `the root and /bin` together.

## Bugs

None found in this branch. The closed-watch leak of mailbox 83 (the file service's) now concerns two watches.
- **The workaround, kept until mailbox 83 is fixed:** after `unset HIGHLIGHT`, the boot keys make one change in `/bin` and one in the root.
- `hlnew` and `hlroot` are removed each time, so `/bin` and the root are left as they were found.

## How I checked it

- `cargo test` in `lineedit/`: 44 in the library (1 new) and 62 in `with_sh.rs`. The new one is `only_names_coming_or_going_change_the_commands`:
  - made, renamed (also from a hidden name to a shown one) and lost events count;
  - bytes changed, `.sh_history`, hidden to hidden, and the directory itself do not.
- The shell builds for x86_64 and AArch64.
- Boot keys (`SH1_KEYS`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`), after shell-13's:
  - `write hlroot x`; the log must say `[shell] the root changed (N events): M commands known`;
  - `rm hlroot`;
  - after `unset HIGHLIGHT`, the workaround's `write hlroot x; rm hlroot` too.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

## For the coordinator

- Merge after `term-15`.
- When TheJat-WSL fixes mailbox 83, take both extra changes after `unset HIGHLIGHT` out of `SH1_KEYS`.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `lineedit/`: 44 in the library (1 new) and 62 in `with_sh.rs`. The new one is `only_names_coming_or_going_change_the_commands`:
  - made, renamed (also from a hidden name to a shown one) and lost events count;
  - bytes changed, `.sh_history`, hidden to hidden, and the directory itself do not.
- The shell builds for x86_64 and AArch64.
- Boot keys (`SH1_KEYS`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`), after shell-13's:
  - `write hlroot x`; the log must say `[shell] the root changed (N events): M commands known`;
  - `rm hlroot`;
  - after `unset HIGHLIGHT`, the workaround's `write hlroot x; rm hlroot` too.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.
