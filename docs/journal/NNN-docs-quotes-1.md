# The book's quotes, in step with main again (docs-quotes-1)

*Journal entry #NNN · docs-quotes-1, written on TheJat-WSL, 2026-12-10. From main (entry 358). Only `documentation/` changed.*

## Why

The book (`documentation/`, entry 354) quotes the code it explains, each quote under a `path:A-B` reference, and `~/src/doc-check.py` holds every quote to the lines it names. Since the book was merged, main has moved on under it, and smallfiles-2 counted 51 quotes that no longer matched. A quote that shows code no longer there teaches the old code.

## What was stale, and what was done

`~/src/doc-refix.py`, given the files the quotes name, moved the 30 references whose lines had only moved (same lines, new numbers). The other 21, by chapter:

- **01 Overview.**
  - `init.conf`'s start order: `start packages` (J99) was added; the quote is now lines 1-34.
  - `kbd.rs`'s key loop: `terminal_bytes` now takes `alt_held()` too (Alt + a key as ESC and the key). The one line is changed in the quote.
- **05 Threads and scheduling**, four, and **06 Processes and system calls**, two: boot self-test lines.
  - They are output, filled in at run time (`ababab`, `{median}`), shown in blocks that followed a `path:N` reference. So doc-check read them as quotes of the `kprintln!` lines, which they can never match.
  - The references are now in words ("printed at lines 356, 379 and 435 of `selftest.rs`"), and the line numbers are checked by hand: all still right.
- **08 Services and supervision.** `init.conf`, as in 01.
- **10 Storage and file systems.** Every program's mounts: `/system` (J99, the packages service) was added between `/dev` and `/proc`; the quote is now lines 1337-1343.
- **13 Toolchains and self-hosting**, five spans:
  - `make install` and `make on TheTaaJ ...` meant make running *on TheTaaJ* (`/src/libc/c`'s and zlib's `install` targets, and two test-output lines), not the host's Makefile, which doc-check holds every backticked `make X` to;
  - they now say `with programs make install` (as typed there), "its `install` target", and the test lines as quotations.
- **14 Networking.**
  - One reference named four places (`1103`, `1163`, `832`, `1332`) for four signatures, of which doc-check reads only the first.
  - The signatures had not changed. It is now one range, `832-1332`, the four in the file's order with elisions between.
- **15 Graphics, desktop and input.** `Keyboard::decode` passes `alt_held()` too, as in 01's `kbd.rs`.
- **16 Security.**
  - `signature::verify` changed: it now hashes the bytes and hands the block to a new `check_block`, which makes the checks from a SHA-256 (J99: a package too big to hold is hashed as it goes by).
  - The quote is now both functions (lines 79-104), with a sentence saying so. The text's order of checks still holds.
- **18 Observability and debugging**, three: a reboot diagram, sample `log` output and a `debug` session diagram. Each followed a paragraph whose last reference doc-check took for the diagram's. The references are now in words; their spans still hold.

Since a block shown after any `path:N` within three lines is taken for a quote, output, diagrams and transcripts now cite their code in words.

## Bugs

None in the text: in every quote, the words around it still said what the code does. Four quotes showed code that has since changed (01's and 08's `init.conf`, 01's and 15's `terminal_bytes`, 10's mounts, 16's `verify`); the rest were quotes that had only moved, or blocks doc-check took for quotes.

## How I checked it

- `python3 ~/src/doc-check.py .`: `doc-check: 21 files, 924 snippets checked, 0 problems` (from 51).
- Each changed quote read against main's file; each reference turned into words checked by hand against its lines.
- `tools/lanes-check.py`: OK.
- `tools/touched-parts.py`: only the two it always names (boot64-test, aarch64-test); no code changed, so none was run.

## Testing note

- `python3 ~/src/doc-check.py .`: "0 problems".
