# k275-menu-1 (K275): the panel menu's entries from /system - an app installed later is in the menu with no rebuild

*Journal entry · MaK-WSL, 2026-12-24. On night-r5-1 (88487cfc7); TheKernel unchanged. TheTaaJ: `gui::apps` (new), `gui/apps/*.entry` (new), `gui::wm` (`Report::MenuEntries`), `gui::launcher` (`Search::results`/`program` take any names), `user/src/bin/display.rs`, `user/services/display.service`, `docs/app-guide.md`, K275's row.*

## Why

The user's decision of 2026-12-24 on K275: the desktop's app menu takes its entries from /system - each installed package puts its menu entry there, so apps installed later appear without rebuilding the shell. Until now the menu was `LAUNCHERS`, five names compiled into the display (K119), and the app guide said "a list you can ask to have yours added to".

## What was there

- The menu: `LAUNCHERS` in `display.rs`; the window manager told its count once, in `Report::Reset` (which also throws away every window it knows - the display sends `Existing` for each after one). A row chosen becomes `Event::Launch(name)` to the first terminal, which passes the panel's LAUNCH mark to its shell; the shell checks the name (`abi::stream::launched`: letters, digits, '-', at most 32) and runs `name &` as a typed line - its manifest's grants, its signature checked against `/bin/signed`.
- Packages (J98, J99): signed files in `/packages`, the ones in use shown read-only at `/system` by the packages service, never unpacked. One owner per path (pkgtool). No package is on every disk: the built-in programs are installed into `/bin` at build time (`pkgtool programs`/`install`, J100), and a CD boot has no disk at all.
- The display had no files at all: no `files`, no `packages` in its service file.

## Design

**The format** (`gui::apps`, tested on the host): a file `NAME.entry`, `key value` lines and `#` comments as manifests and service files are. `program` (needed; what LAUNCH carries, the same rule as `abi::stream::launched`) and `name` (shown and searched; printable ASCII, at most 32; the program's if left out). Strict on what it knows - a known key twice, a key with no value, a bad name or program, no program, more than 1 KiB, a control character anywhere: refused. Lenient on what it does not know: another key (`icon`, `category`) is passed over, so an entry written for a later display still shows in this one rather than vanishing.

**Where entries are:**

- The system's own: `gui/apps/{terminal,counter,calc,fileman,settings}.entry`, built into the display (`gui::apps::BUILTIN`, `include_str!`) and parsed by the same parser as a package's - one format, one path through the list. Not a package: the display runs on a CD boot with no disk and no /system, and its menu must still start a terminal; and no package is on every disk (the built-in programs are not in one either). A host test holds the list and the directory together, as `user/manifests/list.rs`'s does.
- Each package's: `apps/NAME.entry` among its files, seen as `/system/apps/NAME.entry`. Nothing new in pkg or pkgtool: an entry is a file like any other (`--dir apps --file apps/NAME.entry=...`), signed with the package; pkgtool's one-owner rule keeps two packages off one path.

**The list** (`gui::apps::menu`): the system's entries first, in the order the menu always had - people and `gui-test` know them by row and digit - then the packages', sorted by name with case ignored (then name, then file, so the directory's listing order never moves anything). An entry whose name (case ignored) or program is already listed is a duplicate, left out: a package cannot put a second "terminal" in the menu or take the system's row. At most 64 entries; the menu shows 9 rows (the digits), its search (K233) reaches the rest. Each entry left out gives the log a line saying which and why - once, when what is left out changes, not at every opening.

**When they are read:** as the menu opens (`Decision::Menu { open: true }`, `read_menu`): `pkg add`, then the next opening shows it; `pkg remove`, and it is gone. A watch on `/system/apps` was not added: the packages service changes its set only by `pkg`, an opening is the only time the list is looked at, and reading a few files of a few lines is well under a millisecond on the packages service. The read is bounded so the display never stalls:

- `uses packages` in `display.service`: the display's names now have "packages" - read-only, as every program that `uses packages` sees it. Nothing else of /system is read.
  A `uses` also orders init's other work (checked in `init.rs`): at shutdown the display is stopped before the packages service (`uses_names_of`), which is harmless; after a resume a service is restarted if one it uses is (`restart_after_resume`) - the packages service is not (it drives no device and uses no name), so the display is not restarted by this line. A later `uses` in `packages.service` of a name a device driver serves would change that, and restart the display after every resume.
- Each request waits at most `MENU_PATIENCE` (a fifth of a second). No packages service, a refused look-up, a list or a read not answered: the menu stays as it was, and /system is not asked again for `MENU_RETRY` (30 s), so a menu opened often never waits each time. `/system/apps` missing: no package has an entry - the system's alone.
- A file listed bigger than 1 KiB is not read (refused as too big); one grown since it was listed is kept to 1 KiB and one byte, enough to refuse it.
- At most 64 files are read, whatever a package carries.

**The window manager** knows the rows a click or a digit chooses. A count that changed is told with a new report, `Report::MenuEntries { count }` (`gui::wm`, message 11): the windows stay as they are, which a `Reset` would throw away. None left with the menu open closes it (with `Decision::Menu { open: false }`, as the server's copy then is). The window-manager channel is `gui::wm`'s own message set, not an IDL protocol: both ends are built together.

**Security.** An entry is read-only data from a signed package (the packages service shows only packages signed by a key the machine trusts, and checks each again before it shows it). It can name a program and a label, nothing more: no arguments, no path, no command line, nothing for the shell's language to read - the program is checked here, by the terminal's mark (`LAUNCH`), and by the shell's `launched` again, and then started as a typed name is, with its own manifest's grants and its own signature check. A package cannot take another program's name in the menu, nor push the system's rows down. The name shown is printable ASCII, so no escape reaches the log or the screen reader.

**What the menu says:** `[display] menu: N entries, M from /system/apps` when the list changed, the screen reader's "Menu. 1, NAME. ..." with the rows shown, and `menu: start PROGRAM` as before (the program, which for the system's entries is the name).

## Tests

Host (`cd gui && cargo test --lib`, 320 passed; 14 new):

- `apps`: an entry read (blanks, tabs, no last newline, no name, unknown keys); refused ones (no program, no value, twice, not UTF-8, an escape, too big - and exactly 1 KiB taken); a program is only what LAUNCH carries (`greet; rm -r /`, `greet &`, `$(x)`, paths, arguments, `_`, `.`, non-ASCII refused; 32 taken, 33 not); the program rule byte by byte against `launched`'s; names; entry file names; the system's entries are the menu it always had, all parsing, in order; `BUILTIN` is `gui/apps/`; packages after, sorted by name, whatever the listing order; duplicates by program and by name (case ignored) left out with a line; a bad entry left out with its line and the rest kept; at most 64; the search finds an entry by its name and gives its place.
- `wm`: every report comes back as it went (`MenuEntries` 0, 9, 255); `the_menu_s_entries_change_without_a_reset` - a third row by digit and by pointer after the count went from 2 to 3, the windows unchanged, more than 9 shows 9, none closes an open menu.

Mutations made by hand, each caught by the tests above, then put back:

1. Duplicates by program not checked (`e.program == entry.program ||` taken out): `duplicates_are_skipped_and_said` failed.
2. Name compared with case (`eq_ignore_ascii_case` to `==`): the same test failed (calc2).
3. The packages' sort taken out: `packages_come_after_sorted_by_name` failed.
4. `_ => continue` for unknown keys made a refusal: `an_entry_is_read` failed.
5. `'-'` dropped from the program rule: `program_is_what_launch_carries` and `a_program_is_only_a_name_the_shell_starts` failed.
6. The ENTRIES_MAX check taken out: `the_menu_holds_at_most_entries_max` failed.
7. `MENU_ENTRIES` not decoded: `every_report_comes_back_as_it_went` failed.
8. `MenuEntries` not setting the count in the manager: `the_menu_s_entries_change_without_a_reset` failed.

Built: `make user64` and `make user-aarch64`, with no new warnings (capped: a full test was running on this machine). Not booted (the same reason).

**Boot tests to run:** `gui64-test` and `aarch64-gui-test` (`gui-test.sh`: the menu opened by click and by Ctrl+Escape, its second row starts counter, the search's lines `menu search "": terminal, counter, calc, fileman, settings - chosen counter` and Enter starting calc - unchanged, since the system's entries keep their order and the menu with no package entries is the same five). `edit64-test` (greet, the app guide's example) does not use the menu. No boot test puts a package entry on a disk yet: a test that packs `apps/greet.entry` into a package (as `put-probe-package` does for `share/probe`), puts it in use, opens the menu and starts greet from its sixth row would prove the whole path - left for a step with a boot.

## Bugs

None found in this branch: the host tests passed, and the eight mutations above were made on purpose and put back. It was not booted here (above). Found later, by the first boot of a branch carrying it: gui64-test's menu-search steps waited for the empty search's whole tail, written when the menu could only hold the system's five entries, and missed it once a package's entry (Notes) was listed sixth - recorded, with its evidence, cause, fix and proof, as k275-capi-1's bug 2.

## Not done

- **A package's own program by name.** The shell starts a name found in `/` or `/bin` (`program_path`); a program a package carries at `/system/bin` is neither found there nor in `/bin/signed`. That is J99's open part (the shell's view of /system, entries 357, 966), not the menu's: until it is done, a package's entry is for a program the shell can start.
- An entry's icon and category shown (the format passes them over).
- The boot test with a package entry (above).

## Testing note

Automated: `cd gui && cargo test --lib` (320 passed, 14 new: `apps`, `wm`); built `make user64` and `make user-aarch64` with no new warnings. Not booted on this branch (a full test was running on the machine). The boots that cover it ran on k275-capi-1 and k275-capi-2, which carry this branch: `make gui64-test` and `make aarch64-gui-test` passed there, with a package's entry (Notes) read from /system/apps into the menu. No boot test yet starts a package's entry from its menu row.

By hand (`make run64`): open the panel menu (click, or Ctrl+Escape): terminal, counter, calc, fileman, settings, in that order; the second row starts counter. With a package that carries `apps/NAME.entry` in use, the next opening lists it after the system's five; `pkg remove` it, and the next opening no longer does.
