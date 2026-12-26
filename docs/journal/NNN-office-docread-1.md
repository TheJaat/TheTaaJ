# office-docread-1 (K236, the office part): docread, our own .odt and .docx reader on expat and minizip

*Journal entry · TheJat-WSL, 2026-12-26. On branch `office-docread-1`, from `office-wg-1` (25c70517d, which merges stack-night-1 caa700246). TheTaaJ only: ports/docread (new: docread.h, docread.c, main.c, docread-fuzz.c, docs.py, test-docread.py, docread-test.sh), ports/expat (new: UPSTREAM, expat_config.h), ports/minizip (new: UPSTREAM), tools/build-docread.sh (new), the Makefile (docread64, docread-aarch64, docread-host, docread-host-test, docread64-test, docread-fuzz, the run disk, TEST64_DOCREAD), user/manifests (docread.manifest, list.rs), docs/items/era-19.md (K236's row), docs/who-does-what.md. No kernel change, no libc change.*

## Before starting (no rework)

- K236's row (docs/items/era-19.md) and office-wg-1's journal (`NNN-office-wg-1`): WordGrinder 0.8 is ported; "left: the ODT/DOCX readers of our own on expat and minizip (no GPL)". The user's choice (office-wg-1): **WordGrinder first, then our own ODT/DOCX readers** on expat (MIT) and minizip (zlib's licence), no GPL anywhere.
- `git grep` over ports/, tools/ and docs/items: no expat, libxml2, libzip or standalone minizip anywhere. Only cmake's UPSTREAM names expat (cmake bundles one, not built for TheTaaJ), and git's config.mak sets NO_EXPAT. Remote branches: nothing named docread, expat, minizip, odt or docx; office-1 and office-wg-1 are the only office branches.
- WordGrinder's tarball bundles minizip "Version 1.01e, February 12th, 2005" (src/c/emu/minizip: ioapi.c, unzip.c, zip.c). It would separate cleanly, but it is twenty years old, has no Zip64, and has none of the fixes since. zlib's own ChangeLog lists for contrib/minizip, among others, "Reject overflows of zip header fields". So the maintained copy is used instead: zlib 1.3.2's contrib/minizip, from the same zlib release ports/zlib already is (ports/minizip/UPSTREAM).
- How C ports are tested here: ports/ffmpeg's `make vplay-fuzz` (the host's clang, libFuzzer with ASan and UBSan, a corpus in build/fuzz/corpus, a crash fails); ports/sc and ports/wordgrinder's boot tests (a disk made with tfstool, keys typed by qemu-boot.sh, the files read back off the disk). docread follows both.
- The host has no LibreOffice and no pandoc. The test documents are built byte for byte by Python's zipfile (ports/docread/docs.py). Real third-party .odt files come from WordGrinder's own exporter (make wordgrinder-host), which the host test uses when it is built.

## What it does

- **`docread [-t | -m] [-l NAME=BYTES]... FILE`** writes the document as Markdown (default) or plain text on standard output. A refused document exits with 1 and gives the reason on standard error (`limit NAME: ...` for a limit); a usage error exits with 2.
- **libdocread.a** (docread.h) has the same for any C program:
  - `docread_memory(data, size, format, limits, &out, &size, why, n)`;
  - `docread_file(path, ...)`, which reads the file whole, at most limits->archive bytes;
  - `docread_default_limits`, and `docread_set_limit` by name.

  It holds docread.o, expat and minizip; link it with zlib.
- **What is read.** Format detection: word/document.xml means Word, content.xml means OpenDocument.

  | | OpenDocument (.odt) | Word (.docx) |
  |---|---|---|
  | Headings | text:h's outline-level (1-6) | the paragraph's outlineLvl, or its style's (w:basedOn followed, 16 deep at most) from w:outlineLvl or a name "heading N"/"Title"; with no styles.xml, an id like "Heading1" |
  | Bold, italic | text:span's style: fo:font-weight bold or 600-900, fo:font-style italic/oblique; parents (style:parent-style-name) and styles.xml's named styles; a span inside a span adds to it | w:b, w:i (w:val 0/false/off is off), w:rStyle's character style with its parents |
  | Lists | text:list's style (or the enclosing list's): list-level-style-number or -bullet per level; text:start-value; continue-numbering; consecutive one-item lists of one style kept as one list (WordGrinder writes them so) | w:numPr: w:numId through numbering.xml's w:num to w:abstractNum, w:numFmt per w:ilvl (bullet/none: a bullet; else numbered); the writer's lists follow each paragraph's level |
  | Tables | table:table-row, table:table-cell; a table inside a cell is that cell's text; covered cells are skipped | w:tbl, w:tr, w:tc |
  | Line breaks | text:line-break | w:br (text wrapping), w:cr |
  | Footnotes | text:note: its mark where it stands, its body after the text | w:footnoteReference with footnotes.xml (separators skipped) |
  | Images | draw:image, draw:object: `[image]` | w:drawing, w:pict, w:object: `[image]` |
  | Skipped with all they hold | office:annotation, tracked changes, declarations, svg:*, note-citation | w:del, w:moveFrom, w:instrText, w:delText, mc:Fallback, the property elements |
  | Anything else | read through for its text | read through; only w:t holds text |

  - Markdown: `#`..`######`, `**bold**`, `*italic*`, `***both***`, `- ` and `N. ` with nesting by the parent's mark width, `| a | b |` with the separator under the first row, `\` line breaks, `[^N]` and `[^N]: text`.
  - Emphasis is opened and closed only next to text, never next to the space beside it (`**a** b`, not `**a **b`). A paragraph's leading space is dropped.
  - Text is escaped where Markdown would act on it:
    - everywhere: `` \ ` * _ [ ] < > # | ~ ``, and `&` before a name;
    - at a line's start: `-`, `+`, `=`, and `N.` or `N)`.
  - Plain text has the same structure, without marks.
  - OpenDocument's white space collapses as ODF says (text:s and text:tab are kept). Word's text is kept as it is, except a line end inside w:t becomes a space.
- **The archive** (archive_open, archive_read):
  - minizip reads from memory through docread's own I/O functions: no file of minizip's own is ever opened;
  - every name in the directory is checked before anything is read: not empty, no NUL, at most 1023 bytes, no "/" or "\" at the start, no drive ("C:"), no "." or ".." part, no empty part (either separator);
  - an archive holding a wanted name twice is refused;
  - only the six wanted entries are ever inflated (content.xml, styles.xml; word/document.xml, word/styles.xml, word/numbering.xml, word/footnotes.xml), only stored or deflated, never encrypted (no decryption is built);
  - the bytes are counted as they come out, and the CRC and the size are checked at the end.
- **The XML** (parse_xml): expat with namespaces, so names are matched by their namespace URI, not a prefix (ODF 1.x; transitional and strict WordprocessingML).
  - **Every DOCTYPE is refused** (a StartDoctypeDeclHandler; no .odt or .docx has one), so no entity but XML's five is ever declared (second commit, after the review).
  - Every external entity is refused as well: a handler that fails stops the parse.
  - No parameter entities are parsed.
  - expat's billion-laughs protection stays on, tightened: from 64 KiB, at most 20 times the input; its allocation tracker from 16 MiB, at most 50 times. The four setters' answers are checked: a refusal stops the read.
- **The limits** (struct docread_limits, defaults; each tested crossed):

  | Limit | Default | What it bounds |
  |---|---|---|
  | archive | 64 MiB | the file |
  | total | 64 MiB | uncompressed bytes read, all entries (the directory's sizes first, then what comes out) |
  | entry | 32 MiB | one entry, likewise |
  | ratio | 100 | uncompressed : the compressed bytes minizip has really read, of one entry, once past ratio_grace (1 MiB): a zip bomb. The directory's claimed compressed size must also fit between the entry's data and the archive's end |
  | entries | 4096 | entries in the directory (its count, then the walk) |
  | depth | 256 | XML element nesting |
  | attributes | 128 | attributes of one element |
  | attribute | 64 KiB | one attribute's value |
  | output | 16 MiB | the text made, and every buffer on the way (a paragraph, its runs, a row, a cell, a footnote, the footnotes) |

- **The manifest** (user/manifests/docread.manifest): `uses files from files.look` and nothing more. That is the read-only channel cat and less have: it reads the file it is given and writes standard output. A redirection is the shell's, made with the shell's rights. No tmp, dev, net, init or proc. The boot's log shows `gave docread: files=files.look swap`.
- **Built**: `make docread64` (641,104 bytes, static), `make docread-aarch64` (built and linked, not booted), `make docread-host` (ASan and UBSan, for the tests). tools/build-docread.sh downloads expat 2.11.0 and zlib 1.3.2's release once into host-tools/, checks both by SHA-256 every time, and takes out only the files built. The run disk gets `docread`, signed, when it is built. test64 runs docread64-test where docread is built (`TEST64_DOCREAD=auto`; `=yes` builds it; `=no` leaves it out).

### WordGrinder importing through docread: not in this branch

WordGrinder cannot run docread as a program: it is built without io.popen (office-wg-1), and its manifest has no init, so it could not start one anyway. That is by design.

Linking libdocread.a into WordGrinder is possible, but it is a step of its own. WordGrinder's bundled minizip 1.01e and libdocread's 1.3.2 define the same symbols (unzOpen, unzClose, ...), so the link would need:
- one of the two renamed (a header of `#define unzX docread_unzX` for docread's copy), or WordGrinder moved to 1.3.2's zip.c and unzip.c;
- a C function `wg.docread(path)` registered like zip.c's `wg.readfromzip`;
- an import/docx.lua that feeds the Markdown to WordGrinder's own ImportMarkdownFileFromStream (it only calls `fp:read("*a")`);
- a "docx" entry in cli.lua's import table and the Import menu.

Until then:
- `docread file.docx > file.md` and WordGrinder's "Import Markdown file..." (Esc, F, I, M) do it in two steps;
- WordGrinder already imports .odt itself.

## Bugs

1. **The host build compiled expat against the host's own expat_config.h.**
   - Found by: the first TheTaaJ build, `expat/xmlparse.c: fatal error: 'expat_config.h' file not found`. The host build had compiled.
   - Cause: xmlparse.c includes "expat_config.h". The script gave ours only by `-include`, so the `#include` itself was resolved by the host's /usr/include/x86_64-linux-gnu/expat_config.h (Ubuntu's libexpat-dev), a configuration that was not ours.
   - Fix: `-I ports/expat`, so ours is the one found on every build.
   - Proof: x86_64, aarch64 and host build from it. /usr/include has no say now: the build directory was made again and the tests passed.
2. **zconf.h: `Z_HAVE_UNISTD_H` redefined, so docread.c did not compile** (-Werror).
   - Cause: expat_config.h had HAVE_UNISTD_H (and HAVE_STDINT_H, ...), copied from configure's template. zconf.h turns HAVE_UNISTD_H into Z_HAVE_UNISTD_H, which the command line had already given.
   - Fix: those lines removed. expat's lib/ uses none of them (grep).
3. **Two lists in a row ran together** (the first host run).
   - Cause: the bulleted list and the numbered list after it were written with no blank line between, as one list's items are. A Markdown reader would make them one list (a bulleted one, for two bulleted lists).
   - Fix: a new outermost list starts after a blank line.
   - Proof: the sample, both formats.
4. **A footnote's text began with two spaces** (Word).
   - Cause: Word's footnote is `<w:footnoteRef/>` then `<w:t> The footnote text.</w:t>`. That leading space was carried into `[^1]:  The...`.
   - Fix: white space before a paragraph's first text is dropped in render_runs.
   - Proof: the sample. Mutant "ws leading", below.
5. **A table in a table gave double spaces.**
   - Cause: the inner cell's end added a space, and the next paragraph added its own.
   - Fix: the inner cells are the outer cell's paragraphs, one space between.
   - Proof: "nested table".
6. **WordGrinder's .odt lists** (found with a real WordGrinder export, wordgrinder-host).
   - Evidence: WordGrinder writes each item as a `text:list` of its own, of one style ("LB", "LN"), numbered on by `text:start-value`. docread gave `- first`, a blank line, `- second`, and `1. one`, `1. two`.
   - Fix:
     - text:start-value sets the item's number;
     - a list right after a list of the same style, with nothing written between, goes on without a blank line;
     - text:continue-numbering="true" goes on counting.
   - Proof: "lists of one item" and "wordgrinder's styled .odt".
7. **WordGrinder writes its second-level heading with outline-level 1** (`<text:h text:style-name="H2" text:outline-level="1">`). That is in what WordGrinder 0.8 writes (seen in its export), not docread's doing: docread follows outline-level, as ODF says. The host test's WordGrinder document has one heading, so it does not depend on this.

## Tests

- **`make docread-host-test`**: the first commit had 56 of 56 with WordGrinder's host build, 52 without it (the four WordGrinder checks); the first commit's message said 56. After the review: **66 of 66** with it, **62 of 62** without. All run on the build with ASan and UBSan (leak checking on, every run):
  - The sample (docs.py) as .odt and as .docx, each as Markdown and as text, equals docs.py's EXPECTED_MD / EXPECTED_TEXT byte for byte. It has:
    - two heading levels;
    - bold, italic, and both (through a named parent style);
    - a nested bulleted list and a numbered list;
    - a 3x2 table;
    - a line break, a footnote, an inline image;
    - Markdown specials in the text;
    - a comment, deleted text, a field code and an mc:Fallback, all skipped;
    - an unknown namespace's elements, read for their text.
  - Smaller cases:
    - a .docx without styles, numbering and footnotes;
    - an .odt without styles.xml;
    - Markdown's line-start escapes;
    - emphasis next to spaces;
    - two footnotes, one of two paragraphs;
    - text:s and text:tab;
    - a table in a table, a list in a cell;
    - 40 nested lists (deeper than the 32 drawn);
    - WordGrinder-style one-item lists and continue-numbering;
    - Word's line ends in w:t and a break in a footnote.
  - Refused, each with its reason:
    - not a zip; an empty file; a zip with neither document;
    - XML not well-formed;
    - a zip cut short by 40 bytes, and cut in half;
    - **a bad CRC** (a stored entry with one byte changed);
    - **a lying directory** (the size patched to 100: what comes out stops there, and the CRC does not check);
    - an encrypted flag; compression method 12;
    - **unsafe names**, each beside a good content.xml: `../evil.xml`, `/etc/passwd`, `a/../../b`, `C:evil`, `..\evil`, `a\..\b`, `./x`, `a//b`, and a name with a NUL in it;
    - content.xml twice.
  - Not read, so no harm: a 64 MiB zip bomb as Pictures/bomb.png beside the document, and an entry with a bad CRC beside it. Both documents convert as the sample: the entries are never inflated.
  - **Every limit crossed**:
    - ratio: a content.xml of 8 MiB of spaces, about 1000 times, refused once past 1 MiB;
    - entry; total (styles.xml and content.xml together); entries (4,100);
    - archive;
    - depth (300 nested spans; 200 still read);
    - attributes (200);
    - attribute (100 KB);
    - output in four places: a paragraph, Word's text, footnotes, table cells.
  - **Entities**:
    - a billion laughs (10 levels of 10) in an .odt and in a .docx: refused for its DOCTYPE since the second commit (with that check taken out, expat's amplification limit still refuses it: the mutant below);
    - an internal entity: refused for its DOCTYPE (it was expanded in the first commit); a DOCTYPE in styles.xml likewise;
    - XML's own entities and character references (`&amp;`, `&lt;`, `&#233;`) read;
    - **an external entity** (SYSTEM file://.../secret.txt), refused (now by its DOCTYPE);
    - an external parameter entity, never read (the secret is not in the output).
  - Real files from another program (with make wordgrinder-host):
    - ports/wordgrinder/letter.txt written as .odt by WordGrinder, read as text: every paragraph;
    - an HTML page (heading, bold, italic, two lists) imported by WordGrinder and written as .odt: exactly `# Title here`, `Some **bold** and *italic* text.`, `- first`, `- second`, `1. one`, `2. two`, `End.`.
- **`make docread-fuzz`** (60 s, libFuzzer, ASan, UBSan, leaks):
  - first, the whole input as the archive: 442,870 runs, no crash;
  - then the target got a first byte that chooses an XML part (O content.xml, S styles.xml, D document.xml, N numbering.xml, F footnotes.xml), put into a stored zip it makes with a right CRC, so mutations reach the handlers instead of stopping at the zip's checks; seeded with docs.py's parts: 317,282 runs, no crash;
  - the final run, on the committed tree, from an empty corpus: 212,236 runs, no crash; the corpus grew to 1,436 inputs (most of them XML the handlers took apart).
- **Hand mutants** (18, each applied alone to docread.c, rebuilt, every host test run, restored; ports/docread's mutant script is not committed, its list is here):
  - **Killed** (17):
    - the ".." check;
    - the ratio limit ×1000;
    - the depth limit ×2 (killed by ASan, a heap overflow of the frame stack: the limit is also what sizes it);
    - attributes +1000; attribute size ×4;
    - the CRC check;
    - the entries limit (both of its checks);
    - the external-entity handler returning OK;
    - the output limit;
    - the twice check; the encryption check;
    - `*` not escaped;
    - list items not counted;
    - the entry limit (both checks); the total limit (both checks);
    - the footnote's paragraph not restored;
    - leading white space kept.
  - **Survived** (1): the absolute-path check (`/` or `\` first). Such a name's first part is empty, which the empty-part rule refuses anyway (`a//b`). Kept as a second guard; no test can tell the two apart.
  - Not mutated, and why:
    - the streaming checks of entry and total alone: minizip never gives more than the directory's size, which is checked first, so they are second guards;
    - the size-after-CRC check, likewise.
- **`make docread64-test`** (KVM, under the boot slot): **passed**.
  - On TheTaaJ: `docread sample.odt > odt.md`, `-t ... > odt.txt`, the same for the .docx, and `docread unsafe.odt` (a "../escape.xml" beside the document).
  - The log: four `"docread" exited with code 0`, one with code 1 and `docread: unsafe.odt: the zip has an unsafe name`, and `gave docread: files=files.look swap` (no dev, tmp, net, init, proc or windows).
  - The four files off the disk equal docs.py's Markdown and text byte for byte.
- `cd servicefile && cargo test --release`: 56 + 6 passed (the manifests' list among them).
- `make docread-aarch64`: built and linked (603,592 bytes). The AArch64 boot was not run.
- `make quickboot64-test`: **passed** (2.053 s), after docread64-test passed again on the committed code, in one boot slot, one after another.
- Reviewed (the whole diff, before the commit):
  - every buffer's bound (buf_room's overflow test, the runs array, the hash table's growth, the frame stack sized by the depth limit + 1);
  - minizip's sizes: the declared ones checked before inflating, the bytes counted as they come;
  - the memory I/O's seek bounds;
  - the footnote save and restore on every path, including a parse stopped inside a footnote;
  - the parse state reset between entries;
  - no ambient authority: the manifest's one read-only name;
  - every download checked by SHA-256;
  - no host paths in the committed files.

  Found and fixed during it:
  - the runs' bound could overflow with a huge output limit (now `limit / size + 1024`);
  - a break inside a footnote wrote Markdown's `\` and a new line into the one-line footnote (now a space, as in a cell);
  - Word text with a raw line end could break a heading's line (now a space).

### After the security review (second commit)

The review of the first commit found no memory-safety bug, but these. Each is fixed and tested:

8. **The ratio limit could be bypassed.**
   - Cause: the ratio was taken from the compressed size the central directory claims, and minizip never checks that claim against the data. The reviewer's proof: 10 MiB deflated to 10 KB, with both headers claiming 10 MiB, was accepted.
   - Fix:
     - the ratio is now taken from the compressed bytes minizip has really read (`unzGetCurrentFileZStreamPos64`, less where the entry's data starts);
     - a claimed compressed size that does not fit between the entry's data and the archive's end is refused.
   - Proof, new tests:
     - "claimed size past the end", refused for that;
     - "claimed size inside (ratio)": a stored 11 MiB entry after the bomb makes room for the claim, and it is refused by the ratio;
     - the same two with a data descriptor (bit 3: no sizes in the local header, only in the directory), from a zip Python wrote to an unseekable file;
     - a plain data-descriptor zip still reads.
   - Mutants: the ratio from the claim again, killed by both "inside" tests; the end check removed, killed by both "past the end" tests.
9. **Quadratic CPU in escape_line_starts.**
   - Cause: a memmove for each escaped line start. The reviewer measured 250,000 `-<text:line-break/>` at 9.5 s.
   - Fix: one pass into a new buffer.
   - Proof: "many line starts" takes 0.20-0.29 s on the sanitizer build and must finish under 3 s. Mutant: the old code back takes 14.36 s there, and the test fails.
10. **Hash flooding of the name table.**
    - Fix: a random salt per table (arc4random, chosen before the first key), mixed into FNV-1a's start and then into the low bits the index uses.
    - Mutant: a salt of 0 **survives**. No test here can find colliding names for an unknown table size by timing; the fix rests on reading the code.
11. **Hardening.**
    - The frame is set to plain before the depth and attribute checks can stop the parse.
    - The billion-laughs setters' return values are checked.
    - **Any DOCTYPE is refused.** Mutant: the handler not set, killed by five tests (both billion laughs, the internal entity, the DOCTYPE in styles.xml, the external entity). In that mutant expat's own limit still stopped both billion laughs, so the protection works under it.
    - The test count above is corrected (56 with WordGrinder, 52 without, in the first commit).
12. **The local header's name is compared with the directory's** (the review's optional point).
    - A reader going by local headers would otherwise see other files.
    - Also refused at that point: a zip with bytes before it, or with a Zip64 local header offset. No office document at docread's sizes is either.
    - Proof: "local name differs". Mutant: the check skipped, killed.

Second commit's runs:
- `make docread-host-test`: 66 of 66 (62 of 62 without WordGrinder).
- `make docread-fuzz`: 204,223 runs in 60 s, no crash.
- `make docread64` and `docread-aarch64` rebuilt (605,032 bytes for AArch64).
- In one boot slot, one after another: `make docread64-test` **passed**, then `make quickboot64-test` **passed**. The boot took 11.888 s this time, against 2.053 s before; the machine was busy with other lanes' work, and nothing in the boot path changed.
- Reviewed (the second diff):
  - escape_line_starts' copy bounds;
  - local_name_differs' reads, each bounded by the archive's size (46 bytes of the directory's record, 30 + the name's length of the local header);
  - the ratio's denominator never 0 (0 is refused once past the grace);
  - the claim check's subtraction guarded;
  - the parse loop when the setters are refused.

## What is left (the office part of K236)

- WordGrinder importing .docx through libdocread (the steps are above).
- ODT/DOCX features not read:
  - .docx: list numbering given by a paragraph style ("List Bullet"), w:lvlOverride, endnotes, headers and footers, text boxes (inside w:drawing, skipped with it);
  - .odt: a list given by a paragraph's style (style:list-style-name), headers and footers in styles.xml;
  - both: hyperlinks' targets (their text is kept), underline and strikethrough, images' descriptions.
- A spelling dictionary for WordGrinder, and the AArch64 boots of WordGrinder and docread.
- From office-1, still open: sc's `|` commands, and a spreadsheet in a window.

## Testing note

- `make docread64` takes seconds, and downloads expat and zlib's release the first time. Then `make run64`, and in a terminal:
  - `docread report.docx` shows the document as Markdown;
  - `docread -t report.odt` shows it as plain text;
  - `docread report.docx > report.md` saves it.
  - A refused file says why: `docread: x.docx: limit ratio: word/document.xml inflates over 100 times ...: a zip bomb?`.
- `make docread64-test` is the boot test. `make docread-host-test` runs the host tests (with `make wordgrinder-host` first, WordGrinder's .odt files too). `make docread-fuzz` fuzzes for DOCREAD_FUZZ_SECONDS (60).
