# contacts-1: Contacts, an address book - vCard 4.0 files in ~/Contacts, import and export of .vcf, mail's recipients by name

*Journal entry · MaK-WSL, 2027-01-01 (the OS audit's "Contacts: missing", its gap "thin apps"; item K309). On `widgets-1` (04572272c), for its toolkit 3.3 elements (split pane, tabs, drop-downs, date picker, toolbar, status bar). TheTaaJ only: `vcard/` (new), `user/src/bin/contacts.rs` (new), `user/src/bin/mail.rs`, `user/manifests/contacts.manifest`, `user/manifests/list.rs`, `gui/apps/optional/contacts.entry`, `gui/src/apps.rs`, `fuzz/src/bin/vcard.rs`, `tools/fuzz.sh`, `tools/app-tests/contacts-test.sh`, the Makefile, `docs/design/contacts.md`. TheKernel is unchanged.*

## Why

TheTaaJ had mail, a calendar and notes, but nowhere to keep the people they are for. Every desktop has an address book, and every address book reads and writes vCards: a user's contacts come from another system as a .vcf file and must go back out the same way. Those files are made by anyone, so they are untrusted input, and the reader needs the same care as the image decoders (K104): caps, no panics, fuzzed.

## What changed

- **`vcard/`, a new crate** (`no_std` + `alloc`, no dependencies), which holds everything that can be tested on the host:
  - `parse` reads vCard 4.0, 3.0 and 2.1 from untrusted bytes:
    - text: UTF-8, else Windows-1252, decided value by value; a UTF-8 BOM is passed over, and a UTF-16 one refuses the file;
    - lines: folding, and 2.1's QUOTED-PRINTABLE soft breaks (which never swallow a `BEGIN` or `END`);
    - nested cards (2.1's AGENT) dropped;
    - caps on the file, the line, each field, the note, lists, parameters, properties and cards;
    - bidirectional and invisible characters removed (ZWJ and ZWNJ kept);
    - what it does not model kept in 4.0's wire form, so a decoded `=0D=0A` can never become a line of its own;
    - 3.0 and 2.1 made 4.0 (`TYPE=pref` becomes `PREF=1`; 3.0-only properties and inline base64 dropped);
    - each refusal counted, with the first one's line and reason.
  - `write` gives vCard 4.0 (RFC 6350): text escaped, parameters in RFC 6868's carets, lines folded at 75 octets at character boundaries, no control characters but CRLF and the tab.
  - `order` holds the search (folded name, company, emails, the note's start, phone digits) and the list's order (case and accents folded).
  - `find_by_name` is for mail.
- **`contacts`, the window** (720x480):
  - Layout: the toolbar (New, Delete, Import, Export) on top and the status bar (the count, what was last done) at the foot. Between them, a split pane: on the left, Search and the list ("Name - Company"); on the right, tabs - Details (name, company, three phones and two emails, each with a kind drop-down), Address, Birthday (a check box and the date picker) and Notes (a text area).
  - Keys: Ctrl+N, Ctrl+D (or Delete in the list), Ctrl+O, Ctrl+E, Ctrl+F, Ctrl+S, Ctrl+Tab, and Ctrl+Q or Escape; Tab walks everything. Each field is named for the screen reader by its label; only the theme's colours are used.
- **The folder:**
  - `$HOME/Contacts`, or `/Contacts` in the console's session, which has no home. One vCard 4.0 file per contact, named from 32 random hex digits, never from the card.
  - A save writes `NAME.new`, syncs it, renames it over `NAME`, then syncs the folder. It happens only when the contact changed, compared field by field against what was shown.
  - A file changed since it was read is not written over ("changed elsewhere"). A file that is not exactly one card read whole is read only: never split, rewritten or removed.
  - Caps: 64 MiB and 10,000 contacts, the same when reading and when saving.
- **Import and export** go through the file chooser (`choose_open_of` and `choose_save_of`, kind `vcf`):
  - Import: duplicates are found by UID, and the status bar says how many were imported, refused or already here, and the first refusal's line.
  - Export: every saved contact, in order, as one 4.0 file.
- **mail:** `mail send NAME` (a word without `@`, in TO or CC) takes the first email of the one contact with that name, if it is a bare address (`mail::valid_address`). Several matches or none is an error, never a guess. mail already has `uses files`.
- **Least privilege:** the manifest is `uses windows` and `uses files`. There is no network, and the chooser needs nothing.
- **The menu entry:** "Contacts" in Office (`gui/apps/optional/contacts.entry`), shown when contacts is installed.
- **Tests:**
  - `cd vcard && cargo test` is in kernel64-test's host list.
  - The libFuzzer target `vcard` (seeds of all three versions in `tools/fuzz.sh`).
  - `make contacts64-test` (in test64's list), with its script at `tools/app-tests/contacts-test.sh`, where app-template-1 puts an application's own test, so that `make app64-test APP=contacts` runs it too once that is merged.

### The design, and its reviews

`docs/design/contacts.md` was written before any code and reviewed by an independent reviewer until clean.

**Round 1** found 2 blockers and 11 should-fix:
1. (Blocker) A kept property's QP-decoded value could carry CR/LF and forge lines or whole cards. Kept values are now stored in wire form, the writer removes every control character but the tab, and the fuzzer checks every written line.
2. (Blocker) Deleting from a multi-card file would delete its neighbours. This became the read-only rule (round 2).
3. The charset was decoded twice. Values are now bytes until one decode.
4. The order of QP and unfolding was undefined. The head is read first, and a soft break never swallows BEGIN or END.
5. Parameters, groups and second properties were lost in an edit. They are now kept, in `Extra` and `kept`.
6. Cardinality: a second BDAY, a stale REV. A birthday now replaces a kept BDAY, and REV is never written.
7. Kept 3.0 properties were invalid in 4.0. The "Made 4.0" table now converts them.
8. Commas were not always escaped. They now are, always.
9. Duplicate UIDs. Contacts are keyed by file, and UIDs are checked on import.
10. Saving the wrong contact. The edit is bound to its entry, a save happens only when something changed, a failed save keeps the window where it is, and "changed elsewhere" is checked.
11. The durability order was not stated. It is now `.new`, sync, rename, folder sync.
12. No total cap. There is now 64 MiB, and a sorted set for UIDs.
13. Spoofing characters. The bidi, zero-width and line-separator characters are removed.

**Round 2** found 1 blocker: splitting a multi-card file could lose its refused or unread cards. Splitting was dropped. A file that is not exactly one card read whole is read only.
- Should-fix: a split could damage a file's siblings (gone with the split); the `*1` cardinality of KIND, GENDER and ANNIVERSARY (the second is dropped); 2.1's values (only `\;` is an escape there, converted by `from_21`); saved cards over FILE_MAX (refused at import); ZWJ and ZWNJ (kept, since Indic scripts and emoji need them).

## Not done

- **Calendar's birthdays.** The calendar has no `uses files` grant, and giving it the user's files for this is more than "small". Next is a read-only birthdays view through a narrow grant, or contacts exporting the birthdays to the calendar.
- **Photos** (PHOTO is dropped when base64, kept when a small 4.0 `data:` URI, never shown), groups (CATEGORIES is kept, not shown), CardDAV sync, merging duplicates.
- **i18n-1:** the strings are plain English literals, each in one place, ready for `tr!`. The crate does not depend on i18n-1, which is unmerged.
- **A folder grant.** `uses files` gives the whole of the user's files, and no grant names one folder yet. Contacts asks for nothing more.
- mail's recipient lookup has no host test of its own: `find_by_name` is tested in the crate, and the rest is file reading.

## Bugs

1. **A tab in a note was removed on writing, so the round trip changed the note.**
   - Evidence: the crate's mutation fuzz (`fuzzed_cards`) failed on `NOTE:a\tb`.
   - Cause: `escape`, `line` and `wire` removed every control character.
   - Fix: the tab is kept (RFC 6350's value grammar allows it), and written as it is.
   - Proof: `fuzzed_cards` passes for 1,000,000 inputs on three seeds.
2. **An N component of only spaces read as `[""]`, and written and read again as `[]`.**
   - Cause: `list()` kept empty values.
   - Fix: empty values are filtered.
   - Proof: the same run.
3. **A BDAY with a tab or control character in it was kept as unreadable, then read back as a valid date.**
   - Cause: the kept value was cleaned for the wire, the birthday parsed from the raw text.
   - Fix: the birthday is parsed from `clean_line(text)`.
   - Proof: the same run.
4. **A C1 control (U+0080) in a parameter value was removed on writing but not on reading.**
   - Fix: `params()` removes control characters other than the line break.
   - Proof: the same run.
5. **The QUOTED-PRINTABLE decoder's bounds test was wrong.**
   - Evidence: `at + 2 < bytes.len() + 0`, a typo found while reading the code after a fuzz failure.
   - Fix: `at + 2 < bytes.len()`.
   - Proof: `a_2_1_card_with_quoted_printable_is_read`.
6. **libFuzzer (22 crash files in 2 minutes, all "the round trip changed the contact"): a modelled property that cleaned to nothing hid the next one.**
   - Evidence: `NOTE:` followed by control characters only, then a second `NOTE`. The first became the (empty) note, the second was kept as a NOTE property, and on reading back that kept NOTE was the note.
   - Fix: an FN, ORG, NOTE, UID or ADR that cleans to nothing counts as not there.
   - Proof: `fuzz_findings_hold` part 1, and the crash files pass.
7. **libFuzzer: QUOTED-PRINTABLE was found in the wrong places.**
   - Evidence: `FN;CHARSET=UENCODING=QUOTED-PRINTABLE:` joined soft breaks but was not decoded as QP, so the kept value, written back, read differently.
   - Cause: the line-gathering test looked for the words anywhere in the head; `params` decodes only `ENCODING=...QUOTED-PRINTABLE` or 2.1's bare word.
   - Fix: `says_quoted` now applies the same test as `params`.
   - Proof: `fuzz_findings_hold` part 2.
8. **libFuzzer: a name made from a long N was not cut, while FN is.**
   - Fix: it is cleaned and cut as FN is.
   - Proof: `fuzz_findings_hold` part 3.
9. **libFuzzer: an ADR component's list, joined, was not cut as one line.**
   - Evidence: 400 comma-separated items in the locality.
   - Fix: the join is cleaned and cut as one line.
   - Proof: `fuzz_findings_hold` part 4.
10. **libFuzzer (6-minute run, 2 crashes): a street cut just after ", " kept a trailing space, which reads back trimmed.**
    - Fix: the street is trimmed after the cut.
    - Proof: `fuzz_findings_hold` part 5. A 10-minute run after that (5.6 million inputs, 2,078 corpus entries) found nothing.
11. **Code review round 1, blocker: a second save after the first deleted phones or emails.**
    - Evidence (by reading): a contact with phones [P0, P1], row 1 emptied and saved, then saved again. `current` still held the old rows, so row 2 looked unchanged, took `original.get(1)` (now none), and P1 was written away.
    - Fix: after a save the details are shown again from the saved contact.
    - Proof: not by a test. The window's code has no host test, and the boot test never empties an earlier row. The fix was checked by reading, and by review round 2. The boot test's edit, then leaving the contact, logs one "saved" line, not two.
12. **Code review round 1, blocker: a new email row was Home, and the boot test expected Other.**
    - Fix: an empty row's drop-down is Mobile for a phone and Other for an email (`blank()`). The test expects `EMAIL:grace@example.org`, since Other writes no TYPE.
    - Proof: contacts64-test's host check.
13. **Code review round 1, should-fix:**
    - An import replaced the details without saving what was typed while the chooser was open, and could leave a new, unsaved entry behind. It now saves first, or imports nothing.
    - The chooser's answer was dropped while the delete question was open, which left `asked` set for good. It is now handled first, and the question is put away.
    - Text typed with no contact shown was lost, and Ctrl+S said "Saved". It now becomes a new contact, and "Saved" is said only when something was written.
    - An edit to a read-only contact trapped the window. It is now undone when left, and the status bar says why.
    - The 64 MiB folder cap was not kept when saving. It now is, and the import's status says "stopped at the most" and the first refusal.
    - "Files not read" was overwritten at once. It is now said after the list is made.
    - A UID past FIELD_MAX was cut where the design says refused. It now refuses its card (`a_uid_too_long_refuses_its_card`).
    - A failed folder sync was silent. It is now said: "not yet on the disk".
    - Nits fixed: a birthday with no year keeps none when its day changes; only the address parts edited are cleaned; folder cards without a UID get a stable one (`urn:taaj-contacts:NAME:N`); Enter in the search does not move on when the save fails; only keys and clicks undo "close again"; the window going away saves first; an import syncs the folder once; mail caps the folder at 64 MiB and refuses `..` in HOME.
14. **Code review round 2** found no blocker, and checked every round-1 fix. Should-fix and nits, all fixed:
    - A new file saved into a folder read only in part (past 64 MiB or 10,000 contacts) could sort past where reading stops, and be missing at the next start. New files are now refused while the folder is capped; edits in place are fine.
    - Delete in the list acted on the contact shown when a search had lit another row. The lit row is now shown (saved first) before the question.
    - "The change was not kept" was overwritten at once by the count. It is now said again after the list is made (round 3 narrowed this to `chose()`).
    - When the contact shown could not be saved, an import or export now says "not imported" or "not exported" and why. An export now saves what was typed first, and always answers `saved`.
    - A failure of the random numbers stops an import, rather than saving a card with an empty UID.
    - mail truncates at CARDS_MAX exactly.
    - Ctrl+S refills the fields only if the saved contact shows differently, so that the caret stays where it is.
    - Round 3 checked these changes, and found no blocker. It found two should-fix, both fixed:
      - The "change was not kept" note was left waiting and said later, out of place. It is now kept only for `chose()`, which says it after the list, and cleared by every other leave.
      - A new contact while the folder is capped could never be saved, so the window could not leave it. New is now refused while capped, and details typed then are undone and said.
    - Round 3's one nit, a comment on `refresh`, is fixed.
15. **The first boot's picture: the phone kind showed "Mobil".**
    - Evidence: `build/contacts64.log.window.ppm`, with a 96-pixel drop-down.
    - Fix: 112 pixels.
    - Proof: the next boot's picture.
16. **The boot test's own host check read `tfstool ls`'s lines wrongly** ("0 files in /Contacts, not 4", where the disk had 4).
    - Cause: it looked for a line ending in `.vcf`, but tfstool puts the size after the name.
    - Fix: the first word of each line.
    - Proof: the next boot.

## Tests

- `cd vcard && cargo test`: 25 tests pass. They cover 4.0, 3.0 and 2.1, Latin-1 and Windows-1252, QP, the soft break against END, several cards, refusals (and their lines), nested cards, the caps, `*1` properties, cleaning, nameless cards, carets, birthdays, writing (folding, escaping), a changed name's N, the company, file names and UUIDs, folding and order, search, `find_by_name`, `fuzzed_cards` (100,000 mutated inputs a run, and 1,000,000 on three seeds by hand), `fuzz_findings_hold`, and `a_uid_too_long_refuses_its_card`.
- libFuzzer `vcard` (built with the fuzz RUSTFLAGS of `tools/fuzz.sh`; `tools/fuzz.sh run` itself stops on another target's compile error, `bt_classic.rs:223`, which is not this branch's): 2 + 6 + 10 minutes. The last run: 5.6 million inputs, no crash.
- `make user64` with no warnings.
- `make contacts64-test` (MaK-WSL, KVM, 2027-01-01) failed twice before it passed:
  - The first boot: every step and log check passed, and the export checked strict 4.0, but the test's own read of the folder listing was wrong (bug 16).
  - The second was stopped before it booted, to take in review round 2.
  - The third, on the final code, **passed**: "the export is strict vCard 4.0 (17 lines), vobject is not here; 4 files in /Contacts". In the picture the window shows four contacts, Katherine Johnson's imported phone and the drop-downs (Mobile, Other).
- `make gui64-test` **passed**; `make boot64-test` **passed**.

## Testing note

By hand, after `make run64`: open the panel menu (Ctrl+Escape), type `contacts` and press Enter (or type `contacts &` in the terminal).

1. The window opens empty ("0 contacts"). Press Ctrl+N, type a name, Tab, a company, Tab Tab, a phone number; Ctrl+S: the status bar says "Saved" and the list shows "Name - Company". Make two more the same way. Tab on from the phone past its drop-down to reach the emails.
2. Ctrl+F and type part of a name: the list narrows and the status bar says "1 of 3 shown". Enter chooses the first and goes to its name.
3. Ctrl+D asks "Delete NAME?" with Keep focused: Escape keeps it; Ctrl+D, Shift+Tab, space deletes it.
4. Ctrl+E: the chooser offers `contacts.vcf`; Enter saves. Ctrl+O: choose a .vcf from another address book (3.0 works too). The status bar says how many were imported, refused or already here.
5. Ctrl+Q, then open it again: everything is there, read from `/Contacts` (or `~/Contacts` in a log-in session), one `.vcf` file a contact.
6. In a shell, `mail send NAME` uses that contact's first email when exactly one contact has that name.

Automated: `make contacts64-test` does steps 1 to 5 by keys and checks the export on the host as strict vCard 4.0 (and with Python's `vobject`, if installed).
