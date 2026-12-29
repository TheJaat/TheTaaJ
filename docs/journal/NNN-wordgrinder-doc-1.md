# wordgrinder-doc-1: WordGrinder imports Word files through docread - one minizip for both

*Journal entry · TheJat-WSL, 2026-12-29 (K236's office part, a known gap). On main 662eef33e; TheKernel unchanged (96ce7222). TheTaaJ: `ports/wordgrinder/patches/03-docread.patch` (new), `tools/build-wordgrinder.sh`, `tools/build-docread.sh` (zip.c and skipset.h taken out too; `host-lib`), `ports/wordgrinder/wg-test.sh`, `ports/wordgrinder/UPSTREAM`, `ports/minizip/UPSTREAM`, `docs/items/era-19.md` (K236's row).*

## Why

office-docread-1 left one step open: WordGrinder could not import a Word file through docread. `docread x.docx > x.md` worked on the command line, but linking libdocread.a into WordGrinder clashed. WordGrinder 0.8 bundles minizip 1.01e (2005), and libdocread.a holds zlib 1.3.2's minizip. Both define unzOpen, unzClose and the rest. The gap was to be closed so that a .docx and an .odt open as documents.

## What was done

- **One minizip for both programs.** WordGrinder's bundled ioapi.c, zip.c and unzip.c are no longer built. tools/build-wordgrinder.sh builds libdocread.a with tools/build-docread.sh into its own OUT/docread (the same arch and flags; a new `host-lib` arch for the host build, without the sanitizers) and links it. That brings docread, expat, and 1.3.2's unzip.c and ioapi.c. It also compiles 1.3.2's zip.c beside them, with the same NOCRYPT and IOAPI_NO_64, for WordGrinder's .odt export; build-docread.sh now takes zip.c, zip.h and skipset.h out of the same pinned zlib tarball.
  - The API WordGrinder's src/c/zip.c uses (unzOpen, unzLocateFile, unzGetCurrentFileInfo, unzOpenCurrentFile, unzReadCurrentFile, zipOpen, zipOpenNewFileInZip, zipWriteInFileInZip, zipCloseFileInZip, zipClose) keeps its signatures in 1.3.2. None of these structs or typedefs depends on the IOAPI_NO_64, NOCRYPT or NOUNCRYPT flags (review, round 1).
  - Nothing is vendored: every file comes from the two pinned tarballs.
  - Renaming one copy's symbols was the other choice. It would have kept a twenty-year-old zip reader with no Zip64 and none of zlib's fixes since.
- **Patch 03** (WordGrinder's side):
  - `wg.docread(bytes)` in src/c/zip.c: the file's Markdown, or nil and docread's reason.
  - src/lua/import/docx.lua: `Cmd.ImportDOCXFile`, which feeds that Markdown to WordGrinder's own Markdown importer.
  - "docx" in cli.lua's imports (`wordgrinder -c x.docx x.wg`), and "Import Word (DOCX) file..." (W) in the Import menu.
  - File > Load, and `wordgrinder x.docx` or `wordgrinder x.odt`, import the file as a new document of the set (fileio.lua). The .odt goes through WordGrinder's own importer, as before. They used to fail, since a set was expected.
  - Three fixes in upstream code these paths now reach (review, round 1):
    - main.lua no longer names the set after a .docx whose import failed; a save would have written a set over the Word file.
    - import.lua's name loop never counted on, so it looped for ever at a third document of one name.
    - A missing file now says so instead of failing silently, and an importer that explained a refusal is not followed by "probably because the file could not be found".
  - tests/load-docx-through-docread.lua in WordGrinder's suite. It writes a .docx with WordGrinder's own zip writer and checks:
    - File > Load imports it as a document, its text and bold word kept;
    - an .odt loads the same way;
    - a broken .docx is refused and adds nothing;
    - a third load of one name becomes name-2.

A .docx's tables come in as rows of text: WordGrinder has no tables.

## Bugs

1. **The suite never saw the new importer at first**: import/docx was listed after cli.lua in the script table, so cli's import table and the menu took `Cmd.ImportDOCXFile` as nil. It now comes right after import/markdown.
2. **zip.c needs skipset.h** in 1.3.2: taken out of the tarball too.
3. **Review, round 1** (all fixed):
   - the three upstream paths above;
   - WordGrinder's stamp now covers build-docread.sh and docread.h, so a changed prototype recompiles;
   - mz-zip.o compiled with WordGrinder's size and section flags;
   - the test's temporary files removed;
   - stale "never called" comments about IOAPI_NO_64 corrected;
   - wg-test.sh checks the .docx line.

## Tests

- `make wordgrinder-host-test`: WordGrinder's own tests 66 of 66 (65 before, and the new one), and the pty check.
- `make docread-host-test`: 66 of 66.
- `make wordgrinder64-test` (boot): as before, and now docs.py's sample.docx and sample.odt are imported on TheTaaJ with `wordgrinder -c`. The Markdown is the host WordGrinder's to the byte, with the heading and the bold word. Passed.
- `make docread64-test` (boot): passed.
- `make wordgrinder-aarch64` and `docread64` build.
- By hand on the host: a broken .docx says "docread: not a zip archive (or a damaged one)" once; a missing one says it could not be opened.
- An independent review: round 1 found the items in Bugs 3; round 2 clean. The final code passed wordgrinder-host-test and wordgrinder64-test again.

## Testing note

On TheTaaJ with WordGrinder installed: put a .docx on the disk and run `wordgrinder report.docx`, or File > Load (Esc, F, O) and pick it, or Esc, F, I, W. It opens as a document named after the file. `wordgrinder -c report.docx report.md` converts it without a screen.
