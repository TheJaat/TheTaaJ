# Translating the user interface (K307): the design

*Written on MaK-WSL, 2027-01-01, before any code (branch `i18n-1`). Status: reviewed (the review and what became of each point are at the end).*

## What it is for

The OS audit (`os-audit-1`, section 8) found: "UI translated into other languages: **missing**. No gettext or catalogues, no language setting, no row." This item builds the framework, converts the first programs, and ships one real translation, German.

This is what was there before it:

- **C:** `libintl.h` (webkit-1, on `webkit-libc-2`, for GLib). It has no catalogues: each message is its own translation. It keeps domains and bindings.
- **ICU 79.1** (webkit-1) has every locale's data. It is WebKit's, and too big for every program, so it is **not used here**.
- **Fonts:** DejaVu is built in. Noto CJK and Indic are on TaajFS, loaded on demand (K117). The toolkit's labels draw text beyond ASCII in TrueType. **Buttons and the panel's pixel face do not:** they draw ASCII only, and anything else became `?`.
- **Bidi:** the toolkit's text lines (`gui::glyphs::line`) run Hebrew and Arabic right to left, with brackets mirrored. **The layout is not mirrored:** rows, labels and buttons stay left to right.
- **settingsd** (K150) keeps the machine's settings, such as `desktop.*` and `speech.*`. Only the volume is per user (K237), kept by the log-in under guarded `user.N.` names.
- **The screen reader** speaks what programs give it (`App::say`, `Form::spoken`). Its synthesizer reads English only (`speech`, about 350 English rules).
- **The host** has neither `msgfmt` nor `xgettext` (checked on MaK-WSL). A build must not need them, as it does not need `tic` (terminfo).

## The decisions

### 1. The format: `.po` in the tree, GNU `.mo` on the disk

Translators write **GNU gettext `.po` files**, in `locale/`:
- `locale/taaj.pot` is the template;
- `locale/de.po` is German.

This is the format every translation tool (Poedit, Weblate, Lokalize) and translator knows.

The disk holds **GNU `.mo`**, compiled from them. It is chosen over an own format because:
- it is already a compact binary table (a header, two tables of (length, offset), NUL-terminated strings), so a strict reader is small;
- a package built anywhere with GNU `msgfmt` is readable as it is;
- `msgunfmt` and Poedit can read ours back.

The compiler is our own, `tools/i18n.py compile`, because the host has no msgfmt. It writes the originals sorted by their bytes, as msgfmt does, and no hash table (size 0, which the format allows). Its output is checked by the reader's host tests.

Context (`msgctxt`) is the GNU encoding: `CONTEXT \x04 MSGID`. Plurals are also GNU's:
- the original is `MSGID \0 MSGID_PLURAL`;
- the translation is the forms, separated by `\0`.

### 2. The reader: `intl`, a `no_std` crate, strict

`intl/` is new: `no_std` and `alloc`, with no machine in it. Rust programs use it through the toolkit. C uses the same code through libc (section 6).

A catalogue comes from a package, and a package may be anyone's (pkg checks only that a key the machine trusts signed it). So **a catalogue is untrusted input**. The reader refuses the **whole file** (an error, and then English) for:

- a size over 1 MiB, fewer than 28 bytes, a magic that is not 0x950412de (in either byte order), or a major revision other than 0;
- more than 16384 strings;
- a table, or a string plus its NUL, outside the file; a string without its NUL at `offset + length`;
- originals not sorted strictly by their bytes up to the first NUL. This also refuses duplicates. Binary search depends on the order, so an unsorted file would find wrong answers, not crash; it is refused anyway;
- no header entry (the empty msgid), or a header whose `Content-Type` names a charset other than UTF-8 or ASCII. None named is UTF-8; a `.pot`'s literal `charset=CHARSET` is refused;
- a `Plural-Forms` that is there but does not parse (section 3), or `nplurals` outside 1 to 6. **None at all is gettext's default**, two forms and `n != 1`.

The reader **leaves out a single entry** (it is untranslated: the original is shown) for:

- text that is not UTF-8, in its original or its translation;
- a translation that is empty, or over 4096 bytes;
- a translation with a control character. The exceptions are `\n` and `\t`, and only where the original has the same number of each. C1 controls, DEL, the bidi embeddings, overrides and isolates (U+202A-202E, U+2066-2069), the line and paragraph separators (U+2028, U+2029), the byte order mark (U+FEFF) and the tag characters (U+E0000-E007F) are also refused. An ESC in a translation printed by a console program would reach the terminal, and an override could make a name shown near it read backwards. The marks U+200E and U+200F stay allowed, for right-to-left text;
- a plural entry whose form count is not `nplurals`, or a singular entry with more than one form.

**Placeholders are checked at each lookup, not at load** (section 4): against the **caller's** strings, in the **caller's** syntax. A plural entry is used only when its plural original is the caller's, byte for byte.

What was left out is counted. The program's log says `[intl] PROGRAM: LANG DOMAIN.mo, N messages, M refused`.

The hash table is ignored, whatever it says. No offset in it is ever followed, so it cannot be used to point anywhere.

Lookups are a binary search over an index built once, as the file is read. Each answer is a `&str` into the file's bytes. The empty msgid is never looked up: it gives itself, never the header.

**Nothing in the reader panics**, on any input. Every bound is checked with `checked_add` or `get` before a slice is taken, so it holds on 32-bit machines (K175) too. The file is read into one buffer, at most 1 MiB and one byte more (that byte means "too big"), and parsed from it. It is never read again, so what is checked is what is used. Minor revision 1's system-dependent strings (`<PRIu64>`) are not read: those messages stay English.

### 3. Plural forms: a small, bounded evaluator

gettext's `plural=` is a C expression in `n`: `?:`, `||`, `&&`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `+`, `-`, `*`, `/`, `%`, `!`, parentheses and decimal numbers. `intl::plural` parses it once, at load, into a small tree. The limits:
- at most 256 bytes;
- at most 64 nodes;
- nesting at most 16 deep;
- numbers at most 2^32 (that number included).

The precedence, from the loosest: `?:` (right-associative), `||`, `&&`, `==` and `!=`, `<` `<=` `>` `>=`, `+` and `-`, `*` `/` `%`, then unary `!`. The depth limit counts each `(`, `?` and `!` **as it is parsed**, and the node budget is checked as each node is made, so a run of `((((` or `!!!!` stops before the parser recurses far. The line is `nplurals=N; plural=EXPR;`, with spaces anywhere between the parts and the last `;` optional; any other part refuses it.

Evaluation uses `u64` with wrapping arithmetic. **Division or remainder by zero gives 0.** GNU gettext raises SIGFPE there, which ends the program.

The result picks the form. An index outside `nplurals` falls back to the English rule: the original when `n == 1`, the plural original otherwise. Nothing the expression says can crash the program or read outside the forms.

A table of known rules per language was considered. It is rejected: every real `.po` carries the expression, so third-party catalogues would have needed mapping anyway. Host tests check the evaluator against the rules of English, German, French, Polish, Russian, Czech, Arabic (six forms), Irish and Japanese, each for n = 0 to 200.

### 4. Placeholders: a translation may not change what is formatted

This is the check that keeps a hostile catalogue from crashing or leaking through a format string.

It runs **at each lookup**, against the **caller's own strings**, and in the **syntax of the API that looked**. A `.mo` does not say which syntax a message is in. Its plural original is the catalogue's to say, so it is never trusted: a `.mo` could hold `"%d file\0%s files"` with a form `"%s Dateien"`, and `ngettext("%d file", "%d files", n)` would then give printf a `%s` for an int. So:

- a plural entry is used only if its plural original equals the caller's;
- its form is checked against the caller's plural.

The check is two short scans, cheap beside drawing the text.

**C's printf**, for gettext in libc. A directive is parsed exactly as TheTaaJ's printf parses it (`libc/c/format.c`):
- flags `- 0 + space #`;
- a width or `*`, a precision or `.*`;
- a length `hh h l ll z j t L`;
- a conversion `d i u x X o c s p f F e E g G a A`.

Each directive is reduced to what it takes from the arguments: its `*`s, its length, and its conversion's class. The translation's list must **equal** the original's, in order.

In a translation, **every `%` must be `%%` or a whole directive of that grammar**. Everything else is refused:
- an unknown conversion, or the `'` flag;
- `%n`: TheTaaJ's printf has none, and it writes;
- a position `n$`: TheTaaJ's printf has none;
- a `%` at the end.

libc's printf would still take a `*`'s argument for an unknown conversion, and what it does with the rest is not this check's to guess. So a translation can never make printf read an argument that was not passed, or read one as another type. That is the crash or leak a swapped `%s` and `%d` would cause.

**Rust's braces**, for `tr!` and the others:
- `{name}` and `{}` are placeholders; `{{` and `}}` are plain braces.
- Any other brace, such as `{x:>3}` or a lone `{`, is text, and the translation must have as many of each kind.
- The translation must use the same **set** of names, in any order.
- Each name may appear **at most as often as in the original**. A 4096-byte `{x}{x}{x}...` filled with a long path would ask for megabytes.
- `intl::fill` substitutes by name, reads nothing but the arguments given, and stops at 64 KiB. A name without an argument is left as written.

A Rust message is never parsed as printf. So `"70% done"` and its German `"70 % erledigt"` are fine, though `% d` and `% e` would be printf directives.

**Plural forms** may leave things out:
- braces: names;
- printf: trailing arguments only (the translation's list is a leading part of the original's).

C ignores arguments past a format's last one, so `"eine Datei"` for `"%d files"` is safe. `"eine Datei in %s"` for `"%d file in %s"` is refused: leaving out the first argument would shift the rest.

### 5. The language: one setting, English by default

- **The setting:** `language` in settingsd. Its value is a list of preferences separated by `:`, as gettext's `LANGUAGE` is: `de_DE:de`, `en@pseudo`.
- **An entry:** `ll`, `ll_CC` or `ll_NNN`, then an optional `@modifier`. `ll` is 2 to 3 lowercase letters, and the modifier 1 to 16 lowercase letters or digits. A `.UTF-8` or `.utf8` suffix is dropped. **Any other entry is ignored**, and nothing in it ever becomes part of a path. That rules out `..` and `/`.
- **The list:** at most 8 entries.
- **Fallback:** each entry tries `ll_CC@mod`, then `ll@mod`, then `ll_CC`, then `ll`, which is GNU's order (`_nl_make_l10nflist`): the modifier ranks above the country, so `sr_RS@latin` falls to Latin `sr@latin`, not Cyrillic `sr_RS`. English ends the list. English's own catalogues (`en_GB`, `en@pseudo`) are still tried, then bare `en`, the source, ends it, as `C` and `POSIX` do. So `en_GB:de` is British English, then the original, never German.
- **Per message:** a message is looked up in each language found, in order, and otherwise in English. With `de_AT:fr`, a message German lacks is shown in French.
- **The default:** no setting, an empty one, or a list of nothing valid is **English**. Then no catalogue is read, and nothing on the screen or in the log changes.

  A converted program still asks settingsd for the value at its start (the review's finding 1). That is one Get on the handle it already holds:
  - Settings holds settings.change;
  - Files is given the read-only `settings`;
  - the display already watches.

  Its patience is 1 s. No handle, or no answer, is English at once. Existing boots see one more request, and no file request they did not make before.
- **Per machine, not per user:** every other look-and-feel setting is kept for the whole machine (`desktop.theme`, the layout, the font). Only the volume is per user, with its own log-in machinery (K237). A per-user language, done the same way, is **Not done** (section 12).
- **Who may change it:** a session on `settings.change`, as the theme and the layout. It is not guarded, because it changes only how things look. A hostile value is ignored (above).
- **When it is read:**
  - **A program reads it at its start** (`taaj::intl::start`). A running window changes at its next start.
  - **The display watches it** (the panel, the menu, the desk's menu, the power question) and changes at once. It already watches settings without ever waiting on them (`taaj::settings::Watched`). A change reads the catalogues with the menu's patience, as the display already reads `/system/apps` in its loop.

  What it read is kept per value of the setting as `intl` takes it (`wanted`, joined: `de` and `de:` are one), and a switch back reuses it. At most 4 values are kept; past that, a new one is English until the display restarts. So neither a session toggling the setting in a loop nor a package adding languages grows the display's memory without bound (finding 8).
  - Live switching in ordinary windows is **Not done**. A translated `&'static str` cannot be taken back (section 7), and a form would have to be built again.
- **C programs:** gettext in C reads `LANGUAGE`, then `LC_ALL`, `LC_MESSAGES` and `LANG`, as glibc does.
  - Unlike glibc, it honours `LANGUAGE` in the "C" locale, as every TheTaaJ program is in it.
  - The shell exports **only `LANGUAGE`** from `language`, and only when the setting is there and not English. So the environment of every English session is as before.
  - The shell does not export `LANG` or `LC_*`. `setlocale(LC_ALL, "")` in TheTaaJ's libc takes only C, POSIX or a `.UTF-8` name; with `LANG=de` it would return NULL, and programs would warn (the review's finding 2).
  - Programs the display starts go through the terminal's shell (`Event::Launch`), so they get the same.

### 6. Where catalogues are

A catalogue is at `/system/share/locale/LANG/LC_MESSAGES/DOMAIN.mo`, GNU's layout. It comes in the **`locale` package**, built like the terminfo package (`make locale-package64`) and put in use on the run disk and on the test disks that want it. `/system` is read only, through the packages service, as the display reads `/system/apps`.

Domains:
- **`taaj`** is the system's own: the toolkit's words, the display, Settings, Files.
- **An app** uses its own name as its domain. Its package carries `share/locale/LANG/LC_MESSAGES/APP.mo`, and pkgtool's one-owner rule keeps two packages from carrying one path.

A domain is looked up by name, and a domain name is checked like a program's name (letters, digits, `-`, `_`; 1 to 32 characters) before it goes into a path.

**A package may carry a catalogue only of its own domain**, its name. The system's domain, `taaj`, may come only from the `locale` package (`pkg::catalogue_allowed`, checked where a package's table is read). The one-owner rule alone would let any signed package add `share/locale/fr/LC_MESSAGES/taaj.mo` for a language the system does not ship, and so put its words on the display's buttons and the power question (finding 15).

Reading costs a program nothing when the language is English. Otherwise it costs one settings Get and one file read per domain and language. The file is read whole, at most 1 MiB, with a patience of 1 s; a failure is English.

### 7. The Rust API

In `intl`, re-exported by the toolkit (`gui::intl`) and by `taaj::intl`:

```rust
tr!("Settings")                          // &'static str
trc!("menu", "Open")                     // with a context
trn!("{n} file", "{n} files", count)     // &'static str: the form, not filled
trf!("Remove {name}?", name = name)      // String: the translation, filled in
trnf!("{n} file", "{n} files", count, n = count) // String: the form, filled in
tr_noop!("Pointer speed")                // the literal itself, marked for extraction
intl::tr(text)                           // a lookup of a string known only at run time
```

- `tr!` returns `&'static str`: the catalogue's bytes are kept for the program's life and never freed. That is why `Button::new(rect, tr!("Back").as_bytes())` works as before. The display switches languages live, so it keeps every catalogue it has loaded, one per language at most, and a switch back reuses it. The memory is bounded by the languages installed, not by the switches.
- `trf!` takes **named arguments only**. A translation may reorder words, but positional `{}` cannot be moved. Extraction refuses a `trf!` whose names differ from its string's.
- `taaj::intl::start(DOMAIN)` asks settingsd for `language`, reads the catalogues, and makes `DOMAIN` the default domain. `taaj` is also always loaded, for the toolkit's own words. Without `start`, or in English, every macro gives the original.
- **The toolkit's own words** use the `taaj` domain through `intl::dtr`, so an app from a package gets them translated too. These are the reader's ", button" and ", edit", and "{index} of {count}" as one template, never pieces.
- A table of strings (`const ROWS`, `look::FACE_BUTTONS`) marks each with `tr_noop!` and translates it where it is shown with `intl::tr`, so extraction finds them.
- A label or button cuts what does not fit its rectangle, as before. The pseudo-locale shows where that happens.
- The menu's search matches the name shown and the original, so "Einst" and "Sett" both find Settings.
- **Missed lookups are logged.** With a catalogue loaded, the first 32 different lookups it does not hold are logged, once each: `[intl] PROGRAM: not translated: "..."`. This helps translators. The pseudo-locale test reads it. Dynamic lookups that are not meant to be in a catalogue (a package's menu entry name) use `intl::tr_quiet`.

`intl` keeps the loaded catalogues in one global, set by `start`. Reads are lock-free (an atomic pointer to a list that is never freed). Writes, which happen only at the start or in the display's switch, replace the pointer. A program's threads all see the same language.

### 8. The C API: libintl, with catalogues behind it

`webkit-libc-2`'s `libintl.h` stays the header, with the same functions and the same `format_arg` attributes, and is **not forked**. **Not built in i18n-1** (section 12): `webkit-libc-2` is unmerged (46 files, two kernel ABI bits), and merging it would tie this branch to it. Its follow-up merges `origin/webkit-libc-2` (kernel first), and `libc/c/intl.c` gets catalogues:

- `bindtextdomain`'s directory is used as given. Without one, the directory is `/system/share/locale`.
- A domain given to `textdomain` or `dgettext` is checked as in section 6 before it reaches a path. One that fails is English.
- A domain's catalogues are read once, under the library's lock. `dcgettext` with a category other than `LC_MESSAGES` is English.
- The language is the environment's, as above, and is read at the first lookup.
- A domain's catalogues are read once, with the C library's own `open`/`read`, and parsed by `intl`'s Rust code in libc (`__taaj_intl_*`, in `libc/src/intl.rs`).
- `gettext` and `ngettext` return the translation, or `msgid` when there is none, as GNU does.
- The placeholder check (section 4) is what makes `printf(gettext("%d files"), n)` safe with a hostile catalogue.

### 9. Extraction and keeping catalogues in step

`tools/i18n.py` is host Python, with no module from outside:

- **`extract`** reads the converted programs' sources. These are listed in `locale/SOURCES`, one path or glob a line. It collects:
  - each `tr!`, `trc!`, `trn!`, `trf!`, `tr_noop!`, `dtr(...)` string literal in Rust;
  - each `gettext`, `ngettext`, `N_` literal in C;
  - the `name` line of each `gui/apps/*.entry`.

  It writes `locale/taaj.pot`, sorted, with each message's source places as `#:` comments. It refuses a `trf!` whose named arguments differ from its string's placeholders.
- **`check`** (part of `make locale-check`, and so of the locale package's build; **its host test** is `make i18n-host-test`):
  - the committed `.pot` must be exactly what `extract` writes. A new `tr!` string without a `.pot` entry fails the build;
  - every `.po` must parse;
  - its placeholders must pass section 4's check;
  - it may have no entry that the `.pot` lacks, unless it is marked obsolete (`#~`);
  - it says how many messages are untranslated or fuzzy. `de.po` must have none.
- **`compile`** writes a `.po` as `.mo` (section 1).
- **`pseudo`** writes `en@pseudo` from the `.pot`. Each letter becomes an accented one (a to á, e to é, ...), a tail brings the length to 140% of the original, and the text is bracketed: `[Ṕóíñţéŕ šṕééð ~~~~~]`. Placeholders and `%` directives are kept as they are. This catches text cut short by a fixed width, and strings that were never converted: the logged misses, or an unbracketed word on the screen.

### 10. Text beyond ASCII where it was not drawn

German needs ä, ö, ü, ß and É. The pseudo-locale needs many accented letters. Before this branch, two places drew only ASCII:

- **A toolkit button** (`gui::toolkit::Button`) drew its label in the bitmap font. It now draws a label with anything beyond ASCII as a label does (`widgets::text_line`: the bitmap for ASCII, DejaVu for the rest, one cell each). A label in ASCII is drawn as before, pixel for pixel. This is additive: `Button::draw_text`, used by `Form` and `Dialog`. The toolkit becomes 3.3.
- **The panel's pixel face** (`look::Chrome`) drew `?` for anything beyond ASCII. It now draws such a character with the built-in DejaVu Sans glyph, fitted to the bitmap's cell. ASCII is unchanged.

Scripts that need K117's fonts on the disk (CJK, Indic) are drawn in labels as today. In buttons and the panel they are drawn only as far as the built-in DejaVu goes. That is **Not done** (section 12), and no such catalogue ships.

### 11. Right to left, numbers, dates, speech

- **Right to left:** the text of a line is ordered right to left (gui's bidi), but the **layout is not mirrored**. Labels stay on the left and rows run left to right. **Not done**, and nothing here claims it. No right-to-left catalogue ships.
- **Numbers, dates, lists** stay ISO and neutral in this first step: `2027-01-01`, `14:05`, `1234.5`, `70%`. Formatting by locale is **Not done**. ICU is WebKit's, and a small `no_std` table of decimal and date orders would be its own item.
- **Speech:** the screen reader is given the translated text, because it reads what the program shows. The synthesizer reads it with English rules (`speech` is English only). German spoken properly is **Not done**.

### 12. Not done in this first step (each said again in the journal)

- A per-user language, kept by the log-in as the volume is (K237).
- Live switching in ordinary windows (the display switches).
- C: `LC_CTYPE`/`LC_NUMERIC` locale data. `setlocale` stays as it is; only messages are translated.
- Right-to-left layout; locale formatting of numbers and dates; speech in other languages.
- CJK and Indic text in buttons and the panel.
- Converting the rest: the shell's messages, the other apps, and the installer's window. The installer is on `installer-gui-1`, unmerged, and is **not merged here**. Converting it is its follow-up, once it is on main.
- Translations other than German.
- **C's catalogues (section 8)**: `gettext` stays webkit-libc-2's identity function until that branch is merged; the shell already exports `LANGUAGE` for it.

## Security, in one place

- A catalogue is untrusted. Every bound, offset and length is checked before use. There is no `unsafe` in the reader; the one `unsafe` in `intl` reads the program's installed translations, a pointer that is only ever a leaked, never-freed `Box`. It is fuzzed (`fuzz/src/bin/intl.rs`: the reader, then every lookup and `fill` on what it accepted).
- A translation can never:
  - change what printf reads, or read an argument that was not given;
  - carry `%n`, a control character or a bidi override;
  - make plural evaluation divide by zero, recurse without bound, or index outside the forms;
  - put `..` or `/` into a path, through the language or the domain.
- The worst a hostile catalogue can do is **say something false in the UI**: a button that reads "Keep" where the original says "Remove". That is what a translation is. An app's own package vouches for its words, and only the `locale` package for the system's (above). Swapped labels on the power question would cost unsaved work, which is why the system's domain is only the locale package's. Settings has no user or admin page yet. A security prompt converted later should keep the original verb beside the translation.
- A catalogue that is big or slow costs the program at most 1 MiB and 1 s at its start, then English.

## Tests

- **Host:** `cd intl && cargo test`:
  - the reader against good and hostile files (each refusal above);
  - plural rules and their limits;
  - the placeholder check (each rule, both syntaxes);
  - the language list and fallback;
  - `fill`.

  `tools/i18n.py`'s own tests (`make i18n-host-test`): extraction, the `.pot` in step, compile then read back with the reader (through a host example), and pseudo.
- **Fuzzing:** `tools/fuzz.sh run 60 intl`.
- **Boot:** `lang64-test` (`kernel/kernel64/scripts/lang-test.sh`), on a test disk with the locale package:
  1. `setting set language de`. The display says it switched (`[intl] display: de`). The menu's search finds "Einstellungen". The screen shows the German menu.
  2. Settings is started: `[intl] settings: de`. Its screen shows German labels, found pixel for pixel as the toolkit draws them on the host (`gui/examples/rows.rs label`). Its pages are walked, with no miss logged.
  3. `setting set language en@pseudo`. Settings and its pages again, and the menu: **no** `not translated` line.
  4. `setting set language en`. Settings shows "Pointer speed" again and the display is English.
- **Unchanged in English:** `gui64-test`, `users64-test`, `boot64-test`, `aarch64-gui-test`, and the settings boots. None of them sets a language.

## The review (2027-01-01) and what became of each point

An independent reviewer read this note before any code, in two rounds: design, then security against hostile catalogues. There were 3 blockers, 10 should-fix and 8 nits. Every point below was taken into this note and the code, unless it says otherwise.

- **Blockers.**
  - (9) Checking both syntaxes on every message refused ordinary translations, such as `"70% done"` (`% d`) translated `"70 % erledigt"` (`% e`). Each API now checks its own syntax (section 4).
  - (10) A catalogue's own plural original was trusted. Now the caller's is compared, byte for byte (section 4).
  - (11) The printf grammar must be libc's exactly: an unknown or partial directive in a translation is now refused, not compared as text (section 4).
- **Should-fix.**
  - (1) English still costs a Get: said, with its patience (section 5).
  - (2) Export `LANGUAGE` only, never `LANG=de` (section 5).
  - (3) GNU's fallback order (section 5).
  - (5) A missing `Plural-Forms` is the default, and ASCII is accepted (section 2).
  - (8) The display's memory is bounded by a cache of 4 values (section 5). The reviewer also suggested loading off the display's loop. It loads in the loop with the menu's patience, as `/system/apps` is already read, and that is **noted as open**. The reviewer suggested naming the setting `desktop.language`. It **stays `language`**: it is the C programs' and the shell's too, not the desktop's alone.
  - (12) printf's leading-part rule for plural forms (section 4).
  - (13) Panic-free, 32-bit-safe bounds (section 2).
  - (14) Repetition of a name is capped, and `fill` is capped (section 4).
  - (15) Only the locale package carries `taaj` (section 6).
- **Nits.**
  - (4) The `en` rule is spelled out.
  - (6) The precedence, and depth counted while parsing.
  - (7) The empty msgid, and revision 1's system-dependent strings.
  - (16) Domains in C are checked. Reverse-DNS domains with `.` are refused, which is noted.
  - (17) More refused characters.
  - (18) One buffer, size+1.
  - (19) The power question's labels, and the locale package.
  - (20) `trnf!`, the "of" template, `tr_noop!` tables, cutting, and search.
  - (21) C's lock and categories.

## The code review (2027-01-01) and what became of each point

An independent review of the code (i18n-1's commits and the test) found twelve points. Each, and what was done:

1. **A header line with a character across byte 13 panicked the reader** (`line[..13]`). Fixed (`line.get(..13)`), with a test that panicked before the fix. A catalogue is untrusted (section 2): a signed package could have crashed the display.
2. **Section 6's rule could be got round by a link**: a package's link `share/locale/fr` to its own directory holding `LC_MESSAGES/taaj.mo`, or a package named `taaj`. Fixed in `pkg::catalogue_allowed`: no link at, under or above `share/locale`, and the system's domain only from the `locale` package, whatever the other's name. Tests for both.
3. **Some display log lines followed the language** (the power question's title, the desk menu's choice). Fixed: they log the English (`Confirm::title_english`, `DeskItem::name`). **Kept, on purpose:** Settings' status lines (`[settings] sound: ...`, a write that failed) are logged as they are shown, in the language; its decisions (`asked: ...`) stay English. The menu search's log names the programs as shown. English boots log exactly as before; lang64-test reads the translated ones.
4. **A language waiting for `/system` was tried again on every frame**, and said so each time. Fixed: its own retry time, in the loop's deadline, said once.
5. **The display read with 1 s patience, and keyed its cache by the raw value.** Fixed: the menu's patience, and the key is the value as `intl` takes it.
6. **The raw value was logged.** Fixed: only the checked names are (a value with a newline could have forged a log line).
7. **Files says "1 entry" in English where it said "1 entries".** Kept: a label, not a log line; it is the plural form working.
8. **The panel's pixel face now draws non-ASCII characters** (a window title "café") with DejaVu, where it drew `?`, in any language. Kept: it is what section 10 asks; ASCII is pixel for pixel as before.
9. **Three spoken sentences of the desk menu were not translated, and gui's helpers looked up the default domain**, which is a packaged program's own. Fixed: the sentences through `trf!`, and a lookup in the default domain that misses tries the system's domain next (`intl::domains`), so the toolkit's words reach every program.
10. **tools/i18n.py's parsing**: a lone backslash, `\x41` and line continuations, a control character in a message, a flag line with no blank line before it. Fixed, with tests in `selftest`.
11. **lang64-test was not in test64, and the fuzzer's seeds were looked for in the wrong place.** Both fixed.
12. **C programs stay English**: section 8 is not built in this branch (its journal's Not done). The shell's `LANGUAGE` is ready for it.


A **second round** of the code review, on those fixes, found:

1. **A /system too slow for the menu's patience left the display English for good** (nothing pending, nothing kept). Fixed: `taaj::intl::load_checked` tells "no catalogue" from "a read failed"; on a failed read the display keeps the value pending and reads again in 2 s, five times, then every 30 s. A catalogue refused stays refused: reading it again cannot help.
2. **A Rust string with a line continuation was not extracted.** Fixed (the literal's pattern), with a case in `selftest`.
3. **Opening a desktop icon spoke English.** Fixed (`{item}, starting`).
4. **The desktop's icons sorted by the English names, and a typed letter found none in the pseudo-locale** (each starts with `[`). Fixed: sorted by the names shown, again when the language changes, and a letter compared with a label's first letter or digit.
5. A nit (the "no /system yet" line said twice for two values asking the same): fixed.
