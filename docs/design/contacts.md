# Contacts: an address book (contacts-1, K309)

*Design note · MaK-WSL, 2027-01-01. The OS audit (os-audit-1, "Contacts: missing") and its gap "thin apps". Reviewed before any code by an independent reviewer (the parser's security, data safety); what each round found and what changed is in the journal entry, `docs/journal/NNN-contacts-1.md`.*

## What it is

`contacts`, a windowed program on the toolkit (3.3): a split pane with a searchable list of contacts on the left (name, company) and one contact's details on the right; a toolbar (New, Delete, Import, Export); a status bar with the count. Its contacts are **vCard 4.0 (RFC 6350) files, one per contact, in `~/Contacts/`**, so any other address book reads them, and a user's contacts move with their home. Import and export are `.vcf` files picked in the file chooser: several contacts in one file, vCard 4.0, 3.0 (RFC 2426, what most phones export) and 2.1 (what Android's export still writes, with QUOTED-PRINTABLE).

## The parts

| Part | Where | What |
|---|---|---|
| The `vcard` crate | `vcard/` (new; `no_std` + `alloc`, no dependency) | The model (`Contact`), the reader (`parse`), the writer (`write`), search and sorting (`order`), the caps. Host-tested (`cd vcard && cargo test`, in `kernel64-test`'s list) and fuzzed (`fuzz/src/bin/vcard.rs`, libFuzzer) |
| The program | `user/src/bin/contacts.rs` | The window, the folder, the chooser. Keeps nothing the crate can test |
| Its manifest | `user/manifests/contacts.manifest` | `uses windows`, `uses files` |
| Its menu entry | `gui/apps/optional/contacts.entry` | "Contacts", category `office`, shown when installed |
| `mail` | `user/src/bin/mail.rs` | `mail send NAME` takes an address from `~/Contacts` (below) |
| The boot test | `tools/app-tests/contacts-test.sh` (app-template-1's place), `make contacts64-test` | Driven by keys; the files checked on the host |

## The model

```rust
pub struct Contact {
    pub uid: String,                 // UID; made (urn:uuid:, random) when a card has none
    pub name: String,                // FN (the first)
    pub n: Option<Vec<Vec<String>>>, // N's five components, each a list, as read
    pub n_name: String,              // the name N came with: a changed name gets an N made from it
    pub org: Vec<String>,            // ORG's components; the window edits the first ("company")
    pub phones: Vec<Typed>,          // TEL, most preferred first
    pub emails: Vec<Typed>,          // EMAIL, most preferred first
    pub address: Option<Address>,    // the first ADR (seven components)
    pub address_extra: Extra,        // its group and parameters beyond TYPE and PREF (LABEL, GEO, ...)
    pub birthday: Option<Birthday>,  // BDAY: year or none (--MMDD), month, day
    pub note: String,                // NOTE (the first)
    pub kept: Vec<Property>,         // every other property, in its wire form
}
pub struct Typed { pub kind: Kind, pub value: String, pub extra: Extra }
pub struct Extra { pub group: Option<String>, pub types: Vec<String>, pub params: Vec<Param> }
```

`Kind` is Mobile, Home, Work, Fax, Other for a phone; an email is only Home, Work or Other.

**What an edit keeps.** What the window does not show is kept and written back: properties it does not know (URL, TITLE, NICKNAME, X-..., REV excepted), a second FN, ORG, ADR or NOTE and a BDAY it cannot read (all in `kept`); the group and the other parameters of a phone, an email and the address (Apple's `item1.EMAIL` stays with its `item1.X-ABLabel`; TEL's `voice`, `text`; ADR's `LABEL`, `GEO`; `ALTID`, `LANGUAGE`, `PID`); phones and emails past the rows shown; ORG's units; N while the name is unchanged. **What is not kept:** REV (stale once the card changes; dropped on every write); a second N, BDAY, UID, KIND, GENDER or ANNIVERSARY (4.0 allows one; dropped, counted); on 2.1 and 3.0 cards, what 4.0 does not have (below, "Made 4.0"); inline binary and over-long properties (step 9); the parameters of FN, N, ORG, NOTE and BDAY (SORT-AS, LANGUAGE, ALTID - Not done). **A folder file that lost anything in reading is never written** (below, "Read only").

## Reading (the parser)

**An imported file is untrusted**: made by anyone, it can be any bytes. The reader says "no" to anything, never panics, loops, or takes memory or time beyond the caps; the fuzzer holds it to that. Time is linear in the input; memory is a small multiple of it.

1. **Size.** At most `IMPORT_MAX` (4 MiB) for an import, `FILE_MAX` (1 MiB) for a file of `~/Contacts`; past it, refused whole before parsing. A UTF-8 byte-order mark is passed over; a UTF-16 one (some Windows exports) refuses the file, saying so.
2. **Bytes, not text, until a value is read.** Lines are split and gathered as bytes; each name, parameter and value is turned into text once, after QUOTED-PRINTABLE decoding: as UTF-8, and each byte that is not part of valid UTF-8 as Windows-1252 (Latin-1 with 0x80-0x9F as Windows has them; its five undefined bytes are U+FFFD). A value with `CHARSET=ISO-8859-1`, `LATIN1` or `WINDOWS-1252` is read as Windows-1252 throughout. So nothing is decoded twice, and a file is never refused for its encoding.
3. **Lines.** Physical lines end at CRLF, LF or CR. A logical line starts at a physical line not starting with a space or tab; its head (up to the first `:` outside quotes) is looked at once, on that first physical line, for `ENCODING=QUOTED-PRINTABLE` (any case). While it is such a line and ends in a soft break `=`, the `=` is removed and the next physical line appended whole (QP, RFC 2045) - unless that line is `BEGIN:VCARD` or `END:VCARD`, which always starts a line of its own. Otherwise a following line starting with a space or tab continues it (RFC 6350 3.2: the break and that one character removed). A logical line past `LINE_MAX` (128 KiB) is not gathered further, and its card is refused. Empty lines are passed over.
4. **Cards.** `BEGIN:VCARD` ... `END:VCARD`, names in any case. Outside a card, lines are passed over. A `BEGIN:VCARD` inside a card (2.1's AGENT holds one) starts a nested card: it and the property that opened it are dropped (counted), the outer card read on; the depth is counted, never recursed, and past 8 the outer card is refused. A card never ended is refused. At most `CARDS_MAX` (10000) cards a file and `PROPERTIES_MAX` (500) properties a card; past them refused.
5. **A content line** (RFC 6350 3.3): `[group "."] name *(";" param) ":" value`. Group and name: letters, digits, `-` (1 to 64). A parameter is `name "=" value *("," value)`, a value quoted (`"..."`, no `"` or control characters inside) or plain (no `"`, `;`, `:`, `,`, control characters). 2.1's bare parameters (`TEL;CELL;PREF:`) are `TYPE=` values. In 4.0, parameter values are decoded as RFC 6868 says (`^n`, `^^`, `^'`). At most `PARAMS_MAX` (32) parameters a property and values a parameter. A line that does not parse **refuses its card**: the import says how many were refused and the first reason and line number - a fixed phrase, never the line's bytes. The rest of the file is read on.
6. **VERSION** must be `2.1`, `3.0` or `4.0`; another, or none, refuses the card.
7. **Values.** `ENCODING=QUOTED-PRINTABLE` decoded (`=XX`; a `=` not followed by two hex digits kept as it is); `ENCODING=b` or `BASE64` drops the property (counted) - in the folder too, so an inline 3.0 photo never reaches a 4.0 file. Then text escapes: in 3.0 and 4.0 `\\`, `\,`, `\;`, `\n`/`\N`, any other `\x` is `x`; in 2.1 only `\;` is an escape (`C:\new` stays). Structured values (N, ADR, ORG) split on unescaped `;`; N's and ADR's components on unescaped `,` in 3.0 and 4.0 only (2.1's commas are text: "1, Main St").
8. **Clean text.** Every value shown is cleaned: C0 controls but the line break and tab (NOTE, the street), DEL and C1 removed; so are the bidirectional marks, overrides and isolates (U+061C, U+200E-200F, U+202A-202E, U+2066-2069), the invisible ones (U+200B, U+2060-2064, U+180E, U+FEFF, the tag characters U+E0000-E007F) and U+2028/2029 - but not the zero-width joiner and non-joiner (U+200C-200D), which Persian and Indic names and emoji need - (line and paragraph separators) - text that shows reversed, a name that spoofs another, a field that breaks. One-line values have line breaks and tabs as spaces, and are trimmed. Each is cut at a character's boundary to `FIELD_MAX` (1 KiB; a name, company, phone, email, address part, UID) or `NOTE_MAX` (32 KiB); a cut counts as dropped. Phones and emails: at most `LIST_MAX` (100) each, past it dropped (counted).
9. **Kept properties, in their wire form.** A kept property's value is stored as it would be written: after QP decoding, a line break (CRLF, LF or CR) becomes `\n` and every other control character is removed - so a decoded `=0D=0AEND:VCARD` can never become a line of its own. Longer than `KEPT_MAX` (64 KiB): dropped (counted; a 4.0 `data:` photo of a few KiB is kept, a large one not). `CHARSET` and `ENCODING` parameters are removed (the value is decoded). A 2.1 value, which has only `\;` as an escape, is unescaped as 2.1 and escaped again as 4.0 (`C:\new` is written `C:\\new`).
10. **Known properties.** FN, N, ORG, TEL, EMAIL, ADR, BDAY, NOTE (the first of each; the rest kept), UID (the first, cleaned, capped), VERSION and PRODID (made anew), REV (dropped). TEL's and EMAIL's kind from their TYPE values (any case, lists or several parameters): `cell` Mobile, `fax` Fax, `work` Work, `home` Home, else Other; the other TYPE words are kept in `Extra::types`. Preference: 4.0's `PREF=1..100`, 3.0/2.1's `TYPE=pref`: most preferred first, else file order. A 4.0 TEL with `VALUE=uri` has `tel:` taken off. BDAY: `YYYYMMDD`, `YYYY-MM-DD`, `--MMDD`, `--MM-DD`, a time after `T` dropped, a real day (February 29th only in a leap year or with no year), year 1 to 9999; anything else (`VALUE=text`, "circa 1800") is kept, not shown.
11. **Made 4.0** (2.1 and 3.0 cards): `TYPE=pref` becomes `PREF=1`; TYPE `internet`, `x400`, `pref`, `dom`, `intl`, `postal`, `parcel` are dropped from kept properties; the 3.0-only properties LABEL, MAILER, NAME, CLASS, SORT-STRING, PROFILE and AGENT, and GEO and TZ (their 3.0 values are not 4.0's), are dropped (counted).
12. **A card with no name**: FN empty is made from N (given, then family), else ORG, else the first email, else the first phone; if none, the card is refused ("nothing to show").

## Writing

- Always 4.0: `BEGIN:VCARD`, `VERSION:4.0`, `PRODID:-//TheTaaJ//Contacts 1//EN`, `UID`, `FN`, `N` (as read while the name is unchanged, else made from the name: the last word family, the rest given), `ORG`, `TEL` (`TYPE=cell`..., the kept types, `PREF=1` on the first of several, the kept group and parameters), `EMAIL` (`TYPE=home|work`, as TEL), `ADR`, `BDAY` (`YYYYMMDD` or `--MMDD`; setting a birthday removes a kept unreadable BDAY), `NOTE`, the kept properties (REV never), `END:VCARD`.
- **Escaping:** UID and the kept properties are written as stored (their wire form), never escaped again; text values escape `\`, `,`, `;` and the line break, always (RFC 6350 3.4: a comma even in a single-valued property). Parameter values always RFC 6868-encoded (`^^`, `^n`, `^'`), and quoted when they hold `,`, `;` or `:`. **Nothing the writer sends holds a control character but the CRLF it ends lines with, and the tab** (RFC 6350's value grammar allows it; a note's tabs are kept): anything else in any value or parameter is removed. The fuzzer checks: every written line is one content line, and the written text parses back to the same contacts.
- Lines end in CRLF and are folded at 75 octets (RFC 6350 3.2), never inside a UTF-8 character.

## The folder and its files

- **Where.** `$HOME/Contacts`, `HOME` from the program's environment (a log-in's shell exports it, K185); without it (the console's session, which has no home), `/Contacts` - as `cd` alone goes to `/` there. Made at the first save.
- **A new contact's file** is `ID.vcf`, ID 32 hexadecimal digits from the kernel's random numbers - never a name from the card (an imported `UID` of `../../etc/x` names nothing). Its UID, when it has none, is `urn:uuid:` with a version 4 UUID from the same random bytes. A file already in the folder keeps its name (`Bob.vcf` stays `Bob.vcf`).
- **Written atomically and durably**: the card to `NAME.new`, synced, renamed over `NAME`, then the folder synced. A crash leaves the old file or the new, never half of one. A stale `NAME.new` (`ID.vcf.new`) is never read (only `*.vcf` is) and is written over by the next save of that contact.
- **Changed elsewhere.** At start each file's length and a hash (FNV-1a, 64 bits) of its bytes are kept. Before a save or delete the file is read again: if it changed or is gone (another copy of the program, another address book), nothing is written, and the status bar says "changed elsewhere - close and open again". After its own save the program keeps the new length and hash. Saves are never last-writer-wins.
- **Read at start**: every `*.vcf` in the folder, each at most `FILE_MAX`, at most 64 MiB and `CARDS_MAX` contacts in all. A file that does not parse is left alone and counted ("1 file not read"), never rewritten or removed. Everything read is shown - two files with one UID are two contacts: hiding one would bring it back when the other is deleted.
- **Read only.** A folder file is written or removed only when it is exactly one card, read with nothing refused, dropped or cut (`Parsed` says so). Anything else - several cards (put there by hand, or by another program), a card with an inline photo, a second N, a note past 32 KiB - is shown, and its contacts are **read only**: an edit is refused and the status bar says why ("in a file of several contacts: read only"). Such a file is never split, rewritten or removed, so nothing in it can be lost. (Split and rewrite on request: Not done.)
- **Deleting** asks first (a dialog; "Keep" has the focus), then removes the file - only a file that is not read only.
- **Caps on import**: a card whose written form is past `FILE_MAX` is refused (counted), and an import stops (said) at the folder's caps, 64 MiB and `CARDS_MAX` - so the next start reads everything saved. An export past `IMPORT_MAX` is written but said ("too large to import again here").
- **Duplicates on import**: a card whose UID is a contact's already, or an earlier card's of the same file, is not imported ("1 already here"), checked against a sorted set of UIDs (whole, before any cap: a UID past `FIELD_MAX` refuses its card). Importing an export again changes nothing (an export always has UIDs); cards without a UID get new ones, so a file without UIDs imported twice gives two of each. A card of the folder without a UID gets one made from its file's name and its place in it (`urn:taaj-contacts:NAME:N`), the same at every start, so its export imports again as "already here" too.
- **When is it saved**: only when it changed (each field compared with what was shown - a field not edited keeps its value as read - and browsing never rewrites a file), at Ctrl+S and whenever the contact shown is left: another chosen, New, Delete, Import, Export, close (Escape, Ctrl+Q, the close box). The edit is bound to the contact (its place in the program's list of contacts, which never moves while it is edited), never to a row of the list, which sorting and the search change. **A save that fails keeps the window where it is**: the contact stays shown and changed, the status bar says why, and the step asked for (another contact, close...) is not taken; closing again at once closes without saving (said).
- **Export** goes through the chooser, which writes beside the chosen file and renames it in one step when told it was written (`App::saved`), and asks before replacing a file (K279).

## The window

720 x 480: the toolbar (New, Delete, Import, Export) along the top, the status bar along the foot ("3 contacts", "2 of 3 shown", and what was last done), between them a split pane (side by side; Left/Right move it):

- **Left:** "Search" and its field, then the list: "Name - Company" a row, sorted (below). Typing in the search shows only the contacts that match; Enter there chooses the first and goes to its Name.
- **Right:** tabs - **Details** (Name, Company, three phones and two emails, each a type drop-down and a field), **Address** (Street, City, Region, Postcode, Country), **Birthday** (a check box "Has a birthday" and the date picker), **Notes** (a text area).
- **Keys:** Tab and Shift+Tab walk it all; Ctrl+N New, Ctrl+D (or Delete in the list) Delete, Ctrl+O Import, Ctrl+E Export, Ctrl+F the search, Ctrl+S save, Ctrl+Tab the tabs, Ctrl+Q or Escape close (after a save).
- **Edits that have nowhere to go** (code review round 1): details typed with no contact shown (an empty book, an empty search) become a new contact when left, as if New had been pressed; an edit to a read-only contact is undone when it is left, and the status bar says why - never a window that cannot leave it. The chooser's answer is taken whatever is open (a delete question open is put away, as Keep), and an import first saves what was typed while the chooser was open - or imports nothing.
- **Spoken:** each field has its label before it in the form ("Phone 1, mobile, combo box, 1 of 5"); the status bar is said when it changes; the dialog says itself.
- **Colours:** the theme's roles only; drawn again on `AppEvent::Theme`.
- **Strings:** plain English literals, for i18n-1's `tr!` later (not depended on: it is unmerged).
- **Privacy in the log.** The log is the system's: it says counts and what was done ("saved a contact: 1 phone, 0 emails; 3 in all"), never a name, number, address or a refused line's bytes.

## Search and sorting

- **Sorting**: by the folded name, then the name, then the UID (a total order). Folding: Unicode's simple lowercase (`char::to_lowercase`), the accents taken off Latin letters (Latin-1 and Latin Extended-A by a table; "Émile" beside "Emma", "Łukasz" with "L"; ß "ss", æ "ae", œ "oe"), combining marks (U+0300-036F) dropped; other scripts sort by code point after Latin.
- **Search**: each contact's folded text (name, company, emails, the note's first 256 bytes) and its phones' digits are made once, when it is read or saved - not at each key. The query, folded, is matched as a part of the text; a query with no letters and three or more digits is matched against the phones' digits ("7946" finds "+44 20 7946 0001").

## Least privilege

The manifest asks `uses windows` and `uses files`: the session's view of the files (a user's session holds only what its user may reach, k279-chooser-1), where `~/Contacts` is. Nothing else: no network, no devices. Import and export go through the chooser, which gives only the one file the user picked. There is no grant narrower than `files` (one folder of the home) yet: Not done.

## Integration

- **Mail** (small, done): `mail send` takes a word without `@` as a name in `~/Contacts`: one contact whose folded name is the word, or (when none is) one with a word of its name starting with it, among those with an email - its first email, used only if it is a bare address (`mail::valid_address`: no comma, space, `<>` or quotes, so a contact cannot add recipients or headers). None or several is an error giving the count, never a guess.
- **Calendar's birthdays** (Not done): `calendar` has only `uses windows`; reading `~/Contacts` would give it the files. Later, through a narrower grant or a contacts service.

## Not done (with this design)

A photo; groups (KIND:group, CATEGORIES shown); more than three phones and two emails shown (the rest kept); sync (CardDAV); a grant narrower than `files`; calendar's birthdays; translations (i18n-1); a contacts icon of its own; one copy of the program at a time (two are safe - "changed elsewhere" - not merged).
