# i18n-1: the user interface in other languages - the framework, Settings, Files, the panel and menu, German (K307)

## Why

The OS audit (`os-audit-1`, section 8) found "UI translated into other languages: **missing**. No gettext or catalogues, no language setting, no row." K307 is that row. This step builds the framework (a strict catalogue reader, the Rust API, a setting, the tooling), converts the programs a user meets first, and ships one complete translation, German, with a pseudo-locale that shows what was missed. English stays the default: a machine without the setting reads no catalogue and logs and draws exactly as before.

The design, its independent review (with a security round) and the code review are `docs/design/translation.md`.

## What changed

- **`intl`**, a `no_std` crate (design sections 2-5):
  - `mo`: GNU `.mo` files read strictly, either byte order. A file is refused whole for anything malformed (sizes, offsets past the end, no NUL, unsorted or repeated keys, a charset other than UTF-8, a bad plural rule, more than 1 MiB or 16384 strings); an entry is left out for a translation that is not UTF-8, has control, bidi-override or tag characters, or is over 4096 bytes - counted as "refused".
  - `plural`: the `Plural-Forms` expression, bounded (256 bytes, 64 nodes, depth 16), numbers to 2^32, division by zero 0.
  - `placeholder`: a translation is used only if its placeholders are the caller's - checked at each lookup, in the syntax of the API (Rust braces `{name}`; C's printf, exactly libc's grammar); `fill` capped at 64 KiB.
  - `language`: the setting's value (`de_DE:de`) to catalogue names in GNU's order (`ll_CC@mod`, `ll@mod`, `ll_CC`, `ll`), English (`en`, `C`, `POSIX`) ending the list, at most 8 entries; names safe in a path.
  - The global: one `AtomicPtr` to leaked `Translations` (the only `unsafe`), the macros `tr!`, `trc!`, `trn!`, `trf!`, `trnf!`, `tr_noop!`, a miss hook. A lookup in the default domain that misses tries the system's domain (`taaj`) next, so the toolkit's words reach a packaged program too.
  - 27 host tests, the `intl` fuzz target (libFuzzer, 20 million runs, no crash), `intl/tests/catalogues.rs` reading the catalogues the build compiles.
- **`taaj::intl`** (user/src/intl.rs): `start(program, domain)` asks settingsd for `language` (`taaj::settings::get`, 1 s), reads `/system/share/locale/LANG/LC_MESSAGES/DOMAIN.mo` and `taaj.mo` through the packages service, installs them, and logs `[intl] PROGRAM: de taaj.mo, N messages, M refused`; the first 32 misses are logged once each (`[intl] PROGRAM: not translated: "..."`). Any failure is English, and a missing setting or settingsd says nothing.
- **The toolkit, 3.3** (`gui::intl`, the `intl` crate re-exported): `Button::draw_text` draws a label beyond ASCII as a label does (DejaVu beyond ASCII; ASCII as before, pixel for pixel), used by `Form` and `Dialog`; the panel's pixel face draws non-ASCII characters from DejaVu in the bitmap's cell; the screen reader's ", button", ", edit", ", N of M" and "list, N items" in the system's domain. The lock (`gui/toolkit.lock`) covers `intl`'s items.
- **Converted:**
  - **Settings, fully**: every page, button, status line and spoken text; numbers and keyboard layout codes stay as they are.
  - **Files**: the info line, the remove question and its buttons, the menu.
  - **The display**: the menu (every entry's name, groups, "Type to search", the search's spoken results), the desk menu, the power question (title, the windows line as a plural, the buttons, what is spoken). It **watches `language` and switches at once**, keeping at most 4 languages read (`LANGUAGES_KEPT`); the menu's search matches both the name shown and the original.
  - Logs stay English (the tests read them), but for Settings' status lines, which are logged as shown.
- **The setting `language`**, machine-wide in settingsd, unguarded (it changes only how things look). The shell exports `LANGUAGE` (the checked names) when it asks for a language other than English, for C.
- **`tools/i18n.py`**, host Python, no gettext needed: `extract` (the literals of the macros, `dtr(SYSTEM, "...")`, the entries' `name` lines, from `locale/SOURCES`; a `trf!` whose named arguments are not its placeholders is refused), `check` (the `.pot` in step with the sources, every `.po` valid with the original's placeholders, `de.po` complete), `compile`, `pseudo` (accents, brackets, +40%), `selftest`.
- **`locale/`**: `SOURCES`, `taaj.pot` (171 messages), `de.po` (complete). The pseudo-locale is made from the `.pot` at build time.
- **The `locale` package** (`make locale-package64`, as the terminfo package), on both run disks; `pkg::catalogue_allowed`: a package carries catalogues only of its own domain, the system's only from `locale`, and no link at, under or above `share/locale`.
- **Tests**: `i18n-host-test` (in kernel64-test), `lang64-test` (in test64).
- `docs/app-guide.md`: "Translating your app", and 3.3 in the history.

## Not done

- **C's catalogues** (design section 8): `webkit-libc-2` (which has `libintl.h`) is unmerged - 46 files and two kernel ABI bits - so it was not merged into this branch; C's `gettext` is its identity function until then. The shell's `LANGUAGE` is ready for it.
- **The installer's window**: it is on `installer-gui-1`, unmerged, and not merged here; converting it is its follow-up.
- The rest of the programs (the shell's messages, the terminal, the other applications), live switching in ordinary windows (the display switches; a program at its next start), a per-user language, right-to-left layout, number and date formats, speech in other languages, CJK and Indic text in buttons and the panel, translations other than German.
- lang64-test checks German and the pseudo-locale by the log (the catalogues read whole, the menu's search, Settings' status line, no miss); a pixel check of translated text on the screen is not in it (its screendumps are kept for a look).
- Window titles are the programs' names (`settings`, `terminal`), untranslated: tests read them in the log.
- The display's other spoken sentences (the window list, notifications, drags, the keyboard layout) are English; speech in other languages is not done anyway. Settings' status line is one label: a long translation is cut at the window's edge, not wrapped.
- `aarch64-lang-test`: not made; the code is the same for both CPUs.

## Bugs

1. **A hostile catalogue could panic the reader** (the code review's finding 1).
   - Evidence: `charset()` in intl/src/mo.rs sliced the header line as `line[..13]`; a line `Content-Typ\u{e9}: x` has a two-byte character across byte 13. The new test panicked at `src/mo.rs:135:67` ("not a char boundary") with the old line.
   - Cause: a byte slice of a `&str` where the header is any UTF-8.
   - Fix: `line.get(..13)`.
   - Proof: the test passes with the fix, fails without it (both run).
2. **The packages' domain rule could be got round** (finding 2).
   - Evidence: `catalogue_allowed` looked only at a file's path; a link `share/locale/fr` to the package's own directory with `LC_MESSAGES/taaj.mo` in it, or a package named `taaj`, passed it.
   - Cause: links were not considered, and `domain == package` came first.
   - Fix: no link at, under or above `share/locale`; `taaj` only from `locale`.
   - Proof: pkg's test `catalogues_only_of_the_packages_own_domain` (both cases), 139 passed.
3. **The display would have retried a language waiting for /system on every frame**, logging each time (finding 4). Fixed before any boot: its own retry time, said once.
4. **Display log lines in the language** (finding 3): the power question's and the desk menu's lines logged the translated words. Fixed: the English (`title_english`, `DeskItem::name`).
5. **tools/i18n.py crashed on some input** (finding 10): a lone backslash in a `.po` (IndexError), `\x41` or a line continuation in Rust (KeyError), and lost a fuzzy flag with no blank line before it. Fixed; `selftest` checks each.
6. **The desktop's icons stayed English** (found by lang64-test's first run, in its picture of the pseudo-locale: "Settings", "Pictures" under the icons while the menu said `[Séttíñgs ~~]`).
   - Cause: `draw_desk_icon` was given the entry's own name; the log check could not see it (the icons log nothing when drawn), and no lookup missed, so no `not translated` line either.
   - Fix: the icons drawn, found by a typed letter and spoken by `Entry::shown`; the log keeps the English.
   - Proof: the second run's pictures (below).
7. **German's "no volume" line was cut at the window's edge** (the same run: the pseudo-locale's `[Ñó vólúmé tó sét: there is no sound car` - the reason is English and long, and German's "Keine Lautstärke einstellbar:" 11 characters longer still). Fix: "Keine Lautstärke: {why}", as long as the English. The pseudo-locale's own line stays cut: it is 40% longer on purpose, and the status line is one label of the window's width; wrapping it is left (Not done).
8. **German too long for Settings' buttons and labels** (the second run's picture of Settings in German: "Zeigergeschwind", "Weitere Belegun", "Einrastende, langsame Tas", "Lautstärke und" cut at their edges - the pixel font is 12 pixels a character). Fixed in de.po with shorter words of the same meaning: Zeigertempo, Mehr Layouts, Tastenhilfen, Lautstärke, Maustempo. The layout itself is not changed.
9. **A slow /system would have left the display English for good** (the second code review's finding 1): with the menu's patience (0.2 s) a read could time out under load, and nothing read it again. Fixed: `load_checked` says a read failed, and the display tries again (2 s, five times, then every 30 s). The second round's other points (the desktop's icons sorted and found by their shown names, an icon's start spoken translated, line continuations extracted) are in the design's review section.
10. **Buttons and the panel drew only ASCII**: a translated button showed `?` for ä. Found by reading the drawing code before converting. Fixed by `Button::draw_text` and the pixel face's DejaVu (design section 10).

## Tests

- Host: intl 27 (+2 catalogue tests), gui 525 with `--features c` (the toolkit lock among them), pkg 139, `i18n.py selftest` and `check`; fuzzing as above.
- Boots: see the testing note.

## Testing note

- `make i18n-host-test` (in kernel64-test): the tool's tests, the catalogues compiled and read by intl, intl's tests.
- `make lang64-test`: German after `setting set language de` (the display and Settings read the catalogue whole; the menu finds Files as "Dateien" by either name; Settings' Sound page in German; a new shell exports `LANGUAGE=de`), the pseudo-locale (no `[intl] ... not translated` line), English again.
- lang64-test passed four times (2027-01-01), the last on the final commit: `[intl] display: de taaj.mo, 172 messages, 0 refused`, the menu's "datei" and "files" both found "Dateien", `[settings] sound: Keine Lautstärke: there is no sound card`, `[shell] LANGUAGE=de, from the language setting`, the pseudo-locale's `[settings] sound: [Ñó vólúmé tó sét: ...]` and no `not translated` line. Its pictures (Settings and the menu in German, Settings in the pseudo-locale) were looked at: they found bugs 6 and 8; the last shows German Settings with nothing cut.
- English boots unchanged, all passed on this branch: gui64-test (twice, the second on the final commit), edit64-test (it opens Settings and Files), boot64-test, users64-test, aarch64-gui-test (on the AArch64 build before the second review's display fixes, which touch only what a language changes and the desktop icons' letter search; gui64-test covers those on x86).
- Not run: test64 (the shared machine's rule), aarch64 lang test (none made).
