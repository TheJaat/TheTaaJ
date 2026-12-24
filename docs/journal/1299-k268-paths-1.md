# k268-paths-1 (M8, K268): a path typed is coloured by what it names, as fish does

*Journal entry · TheJat-WSL, 2026-12-24. On k271-notice-1 (896057080). TheTaaJ: lineedit (`PathKind`, `Editor::paths_wanted`, `Editor::set_paths`, the underline, tests), the shell (`Shell::path_kind`, PATH_PATIENCE, the look-ups after each batch of keys), user/src/files.rs (`Files::impatient`; a request's message and `stat`'s answer on the heap), docs/using-taaj.md, K268's row. No kernel change. This is K268's leftover named in build/m8-audit.md: "a command's own errors (a path that does not exist) as fish shows".*

## Why

With `HIGHLIGHT=1` the shell colours the command green if it is known and red if not (shell-10, entry 542). A command named by a path (`./build`, `/bin/nope`) was always taken to be known: the editor has no file service, so it never looked. A typo in a path showed green and failed only when run. fish shows such a command red, and underlines an argument that names a file or directory that is there, so a mistyped name is seen before Enter.

## What changed

- **lineedit:** `Editor::paths_wanted()` gives the words of the line worth looking up: each command named by a path, and each plain argument that may be a name (not an option, a pattern, `~`, a `$`'s word or a quoted word; no control character; at most PATH_WORD_MAX bytes). Words already answered are not asked again. At most PATHS_ASKED_MAX (8) are asked per batch of keys, so a pasted line asks the rest after the next keys. They are found in the same pass as the styles (`scan`), so the two never disagree on which word is the command.
- **lineedit:** `Editor::set_paths(answers, out)` keeps the shell's answers for the line (PATHS_KEPT_MAX, 64, the oldest forgotten first; all forgotten at `begin`, so a file the last command made or removed is looked at again) and draws the line again. A command whose path is missing or a directory is red. An argument that names a file or directory is underlined (SGR 4). Underline is an attribute, not a colour, so `push_styled` goes through plain between it and a colour, both ways.
- **shell:** after each batch of keys, before what they wrote is shown, the shell asks `paths_wanted`, stats each word (from its directory, on its read-only `files.look` channel) and answers with `set_paths`. A word the file service did not answer, or refused for another reason, keeps its old colour.
- **shell:** each look-up waits PATH_PATIENCE (50 ms) at most, through `Files::impatient`, not the usual 10 s ANSWER_WAIT. One not answered in time turns the look-ups off until the next line, and the log says so (Bugs 2).
- **user/src/files.rs:** a request's message (`send_request`, `exchange_waiting`) and the answers of `stat` and `lstat` are on the heap now, not 16 KiB arrays on the stack (Bugs 3).
- **docs/using-taaj.md:** the HIGHLIGHT paragraph says what a path's colour means. **K268's row:** what is merged, and this branch.

## Bugs

1. **A test assumed a line can be longer than LINE_MAX.** Found by the first test run. Evidence: the first `the_paths_asked_and_kept_are_bounded` typed `echo` and 100 words (394 bytes) and expected all 100 to be asked; only the words in the first 256 bytes were. Cause: the editor takes no key past LINE_MAX (256 bytes, the shell's own limit), so the later words were never in the line. The test was wrong, not the editor. Fix: the test types 50 words (194 bytes). PATHS_KEPT_MAX is tested through `set_paths` directly, with 100 answers. Proof: the test passes, and the "asked max off by one" mutant below fails it.
2. **A look-up could have held the keys up for 10 s.** Found in review, before any boot. Evidence: `Files::stat` waits `patience` ticks for an answer, and the shell's `Files` had the default ANSWER_WAIT (10 s). The look-ups run after every batch of keys, before the keys' echo is written. A file service that is busy (a long copy, a slow disk, a mount whose service hangs) would have frozen the prompt for 10 s per word, up to 8 words per batch. Cause: the look-ups reuse the shell's `Files`, made for commands that must wait. Fix: `Files::impatient(ticks)`, the same mounts and directory with its own patience. The shell waits PATH_PATIENCE (50 ms). The first timeout sets `paths_off` until the next line (`begin_line`), and the log says `[shell] a path's look-up took over 50 ms: paths not coloured until the next line`. So a slow service costs one 50 ms wait per line at most. Proof: by reading. The shell's loop is not host-testable; the boot step below runs the normal case.
3. **Each look-up put 32 KiB on the shell's stack.** Found in review (the check asked for after MaK's bug 13, small stacks). Evidence: `Files::stat` had `let mut reply = [0u8; MESSAGE_MAX]` (16 KiB, abi::MESSAGE_MAX since K63), and under it `send_request` had another 16 KiB for the request's message. Both are now on the path after every batch of keys. Cause: the pattern predates K63, when MESSAGE_MAX was smaller. Fix: `message_buffer()`, MESSAGE_MAX bytes on the heap, used by `send_request` and `exchange_waiting` (every request through `Files`), `stat` and `lstat`. The other calls in files.rs keep their stack answers. They are not on a per-key path, and changing them all is a wider change than this branch. Proof: the shell builds on both machines. `encode` and `receive_until` take the same `&mut [u8; MESSAGE_MAX]`, now a `Box`'s deref, so no caller's behaviour changes.

4. **A mutant ran the machine out of memory, twice.** Found by the mutation runs (2026-12-23 18:39 and 2026-12-24 01:00 UTC). Evidence: the WSL machine's kernel log, `Out of memory: Killed process (lineedit-58b588) anon-rss:19540364kB`, swap 0, and WSL went down with it. After the restart `lib.rs` still held the mutant "answered asked again" (`paths_wanted` without its `path_kind(&word).is_none()` check). Cause: the test, not the editor. `the_paths_asked_and_kept_are_bounded` looped until `paths_wanted` came back empty, collecting every batch. Under that mutant it never does, so the loop grew `asked` without end: 19 GB in a few seconds. The editor's own code has no such loop: `paths_wanted` stops at PATHS_ASKED_MAX and `set_paths` at PATHS_KEPT_MAX. Fix: the loop has a bound (the words over PATHS_ASKED_MAX, rounded up) and fails past it. Every test and mutant run now goes under `systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0` with `timeout`. Proof: rerun under the cap, that mutant fails the test at once with "still asking after every word was answered" (in the list below).

## Tests

- `cd lineedit && cargo test --release`: 72 + 68 pass. New:
  - `a_path_typed_is_coloured_by_what_it_names`: a command path green until answered, then red if missing or a directory; arguments underlined only if there; options, patterns, `~`, `$HOME` and a quoted word never asked; a redirection's file underlined; nothing asked twice; a new line asks again.
  - `the_paths_asked_and_kept_are_bounded`: PATHS_ASKED_MAX per batch, each word once, in the line's order; PATHS_KEPT_MAX kept, the newest kept; no answer kept for a word too long or empty; an answer given again replaces the first; nothing asked without the colours or while searching the history.
  - `an_underline_never_runs_into_a_colour`: SGR 0 between underline and a colour, both ways; colours change as before.
- Mutants, by hand, each under the memory cap with a 60 s timeout: 14 tried, 14 caught. They are: an option asked; PATH_WORD_MAX off by one; a directory taken as a command; no plain between underline and colour; PATHS_ASKED_MAX off by one; an answer kept twice; the newest answer dropped, not the oldest; a quoted word underlined; answers not forgotten at a new line; no redraw after answers; asked while searching the history; an answered word asked again (Bugs 4: now fails at once); a command's path not asked; a missing word underlined. "Asked while searching" survived at first: the test searched on an empty line, so nothing could be asked either way. The test now types `cat new` first, and the mutant fails it.
- user/: `RUSTC_BOOTSTRAP=1 cargo clippy --release --bin shell`: no warning in a changed line (the same doc-list, `format!` and `write!` warnings in shell.rs and files.rs as before). `cargo check --release --target aarch64-unknown-none --bin shell` passes.
- No fuzz: the keys are the user's own, and the file service's answer is a kind only. No parser of outside input changed.
- **Not booted.**

## What is still missing

- A word the file service refuses for another reason (permission, a bad name) is asked again after each batch of keys, as it is not kept. Each such ask is one quick exchange.
- While a word is typed, each prefix is a new word and is looked up (`no`, `not`, `note`...), as fish does. Each is one exchange, at most PATHS_ASKED_MAX per batch.
- Only `stat`: a file that is there but not executable is not shown red as a command.

## The goals

The shell only reads: its read-only `files.look` channel, so a look-up can change nothing. A slow file service never holds the keyboard up for more than 50 ms a line.

## Testing note

Not booted. Boot steps for MaK-WSL:

1. `make run64` (or `make gui64`) and open a terminal.
2. Type `HIGHLIGHT=1` and Enter (the colours are read at each new prompt).

| Type (no Enter) | You should see |
|---|---|
| `/bin/nope` | the command red |
| Ctrl+U, then `/bin/ls` | the command green |
| Ctrl+U, then `/bin` | red: a directory is no command |
| Ctrl+U, then `cat /bin/ls nope -n '/bin/ls'` | `cat` green, `/bin/ls` underlined, `nope` and `-n` plain, the quoted one yellow and not underlined |
| Enter, then `ls /bin` | `/bin` underlined |
| the log | no `a path's look-up took over 50 ms` line |

Automated: `make test64`. Its SH1_KEYS type lines with HIGHLIGHT=1 (`echo 'q q' hl`, `echo a | | x`, `write bin/hlnew x`), so the look-ups run there: `hl`, `a`, `x` and `bin/hlnew` are asked, none is there, and none is underlined. SH1_DRAWN (`33m'q q'`, `41m\|`, the syntax reason) must still be found: the line drawn again after the answers holds the same text. Under test64's load a look-up may pass 50 ms; then the log has the `took over 50 ms` line once for that line, and nothing fails.
