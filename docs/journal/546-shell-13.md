# Installed packages, subcommands' notes, and /bin watched (shell-13)

*MaK-WSL/desktop (Track B), 2026-12-10. K267's and K268's polish, from shell-9's and shell-5's "Not done". Stacked on `shell-12` (by merge, never rebased). It changes `lineedit`, `shell.rs`, the Makefile's boot keys and `docs/using-taaj.md`. It reads `pkg`'s list with `pkg`'s own parser (`pkg::active`) and uses the file service's watch (J69). Neither is changed.*

## Why

shell-9 and shell-5 left three things undone:
- `pkg remove` offered nothing: no kind of argument named the packages installed.
- Notes showed only for options; a subcommand's word said nothing of what it does.
- The commands known (green or red) were listed once a prompt. A program put in `/bin` while a line was typed stayed red until Enter.

## What it is

- **`Kind::Packages`** (`packages` in a description), and `Sources::packages`. That method has a default that offers nothing, so other sources need no change.
  - The shell reads `pkg`'s own list (`pkg::active::LIST`, `/packages/active`) with `pkg`'s own parser, read-only and at most 16 KiB.
  - `pkg`'s built-in description now has `remove * packages`.
- **A word's note**: a line `WORD :: what it does` (an empty note says nothing; a later line wins). When Tab lists words, their notes show beside them as options' do: a subcommand's first, then the program's.
  - `pkg`'s three subcommands have notes.
- **`/bin` watched** while the colours are on, as the coordinator asked, by a cheap signal and never a listing of `/bin` a key:
  - From the first prompt with `HIGHLIGHT` on, the shell keeps a watch on `bin` (`Files::watch`, J69). It is dropped when the colours are turned off.
  - **The prompt's wait (`attend`, `Until::Key`) waits on the watch's channel** along with the keys. So nothing at all is asked at a key: the shell wakes only when `/bin` changed.
  - Then it drains what the watch heard (up to 64 events, one listing for many changes) and lists the commands again (`completions`). `Editor::set_commands` replaces the list and redraws the line only if a colour changed; the same list writes nothing.
  - It logs `[shell] /bin changed (N events): M commands known`.
  - A program put in the root (the LLVM tools) is not watched. The root changes often, and it is still listed at each prompt.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a change in `/bin` is noticed | The file service's watch, waited on with the keys | A stat of `/bin` at each key: a directory's stamp is 0 (`Files::stat_stamped`), so a stat says nothing. A non-blocking look at the watch at each key: a system call a key, and nothing until the next key |
| A closed watch | Left to the file service, which drops it at the next change it tells of (`common/serve.rs`'s `tell_watchers`) or when its list is full | An unwatch request: none in the protocol, and the file service is TheJat-WSL's |

## Bugs

1. **A closed watch is kept by the file service** (not this branch's, and not fixed here: the file service is TheJat-WSL's).
   - Evidence: `user/src/bin/common/serve.rs` drops a `Watcher` only in `tell_watchers`, when a change it would hear of finds its channel closed, or at a WATCH request when the list is at `WATCHES_MAX`.
   - Effect: a watch on a quiet directory, closed, keeps its channel (and init's held copy) until that directory changes. The boot test's second `ps` would count one channel more.
   - Told to TheJat-WSL: mailbox 83, with a suggested fix (drop a watch when its channel's peer closes).
   - **The workaround here is kept only until that fix**: the boot keys' extra change in `/bin` after `unset HIGHLIGHT`. Take it out of `SH1_KEYS` then.

## How I checked it

- `lineedit`'s host tests: 42 in the library (2 new) and 61 in `tests/with_sh.rs`:
  - `packages_and_words_notes`:
    - `pkg remove` offers the installed packages, as many as are typed;
    - `pkg ` lists the three subcommands with their notes, and only the words offered get notes;
    - a source that cannot know the packages offers nothing;
    - `WORD ::` with no text says nothing, and a later line wins.
  - `a_program_put_in_bin_while_typing_turns_its_name_green`:
    - with 2000 commands, a list without the typed name leaves it red, and one with it turns it green, the line otherwise as it was;
    - the same list again writes nothing;
    - **measured: 285 µs (debug) and 145 µs (release) to take 2001 commands and redraw.** That cost is paid only when `/bin` changed, never at a key.
- The shell builds for x86_64.
- Boot keys (`SH1_KEYS`, with `HIGHLIGHT=1`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`):
  - `write bin/hlnew x`, then a wait until the log says `[shell] /bin changed (N events): M commands known` (an EXPECT pattern too);
  - `rm bin/hlnew`, then `unset HIGHLIGHT`, which closes the watch;
  - one more `write`/`rm` in `/bin`, so that the file service drops the closed watch (the workaround, until mailbox 83's fix). The second `ps` must count the same channels as the first.
  - `bin/hlnew` is removed both times: the test leaves `/bin` as it found it.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

## Not done

- **The root watched too**, for programs put there (LLVM's).
- **A closed watch dropped at once** by the file service (noticing the closed peer): TheJat-WSL's, asked in mailbox 83. The boot keys' extra change in `/bin` is to be taken out when it is done.

## For the coordinator

- Merge after `shell-12`.
- **If tonight's boot test finds the second `ps` one channel up**, the extra `/bin` change did not reach the file service's reaping. The fix is then to leave the watch out of the boot keys' session, not to change the file service.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 42 in the library (2 new) and 61 in `tests/with_sh.rs`:
  - `packages_and_words_notes`:
    - `pkg remove` offers the installed packages, as many as are typed;
    - `pkg ` lists the three subcommands with their notes, and only the words offered get notes;
    - a source that cannot know the packages offers nothing;
    - `WORD ::` with no text says nothing, and a later line wins.
  - `a_program_put_in_bin_while_typing_turns_its_name_green`:
    - with 2000 commands, a list without the typed name leaves it red, and one with it turns it green, the line otherwise as it was;
    - the same list again writes nothing;
    - measured: 285 µs (debug) and 145 µs (release) to take 2001 commands and redraw, paid only when `/bin` changed.
- The shell builds for x86_64.
- Boot keys (`SH1_KEYS`, with `HIGHLIGHT=1`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`):
  - `write bin/hlnew x`, then a wait until the log says `[shell] /bin changed (N events): M commands known` (an EXPECT pattern too);
  - `rm bin/hlnew`, then `unset HIGHLIGHT`, which closes the watch;
  - one more `write`/`rm` in `/bin`, so that the file service drops the closed watch (the workaround, until mailbox 83's fix). The second `ps` must count the same channels as the first.
  - `bin/hlnew` is removed both times: the test leaves `/bin` as it found it.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.
