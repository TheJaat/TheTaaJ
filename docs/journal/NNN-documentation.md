# TheTaaJ, explained: a book of everything built so far

*Journal entry #NNN · documentation, written on TheJat-WSL, 2026-12-07, at the user's request: "generate the documentation of everything we built till now... what, how and why, tradeoff etc."*

## Why

The journal tells TheTaaJ's story in the order it happened: 353 entries, each about one change. That is the right record of the work, but a poor way to learn how the system works today. Memory, for example, is spread over more than twenty entries written months apart, and several of them were later changed by others. The user wanted one place, organised by subject, that teaches each part from first principles with the real code beside it.

## What it is

`documentation/`, a book in 19 chapters plus an index and a glossary, about 43,000 lines:

| Chapter | Lines | Code quotes |
|---|---|---|
| 01 Overview | 1118 | 19 |
| 02 Booting | 2444 | 43 |
| 03 The x86_64 CPU | 2392 | 63 |
| 04 Memory | 3072 | 84 |
| 05 Threads and scheduling | 1911 | 30 |
| 06 Processes and system calls | 1485 | 20 |
| 07 IPC and capabilities | 2348 | 55 |
| 08 Services and supervision | 1697 | 45 |
| 09 Drivers and devices | 2872 | 58 |
| 10 Storage and file systems | 2638 | 44 |
| 11 The shell, the terminal and the tools | 2096 | 44 |
| 12 The C library | 3121 | 66 |
| 13 Toolchains and self-hosting | 2013 | 44 |
| 14 Networking | 2496 | 80 |
| 15 Graphics, desktop and input | 2682 | 58 |
| 16 Security | 2292 | 37 |
| 17 AArch64 and portability | 2216 | 60 |
| 18 Observability and debugging | 1492 | 25 |
| 19 Testing and workflow | 1495 | 28 |

Every topic in a chapter has the same six parts:
- **The idea**: the general concept.
- **An analogy**, and where it stops being true.
- **How TheTaaJ does it**: with code quoted exactly, each quote headed by its file and lines.
- **Why this way**: a table of decisions, taken from the journal.
- **See it work**: only `make` targets, shell commands and host tests that exist, with what they print.
- **Read more**: the journal entries.

Every chapter ends with a summary and a glossary. `documentation/README.md` is the index, a reading order and a quick start. `documentation/GLOSSARY.md` gathers the chapters' 616 terms in one list.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Organised by | Subject (memory, files, networking...) | By era or entry: that is the journal's job already |
| Code | Quoted exactly, with file and lines, `// ...` where lines are left out | Simplified or rewritten code: easier to read, but it teaches something that is not in the system |
| Where the journal and today's code differ | The code as it is, and a sentence of history | The journal's description: several entries were changed later, by the same lane or another |
| A reason the journal does not give | Marked "inferred" | Presented as the journal's: it would read as a decision someone made |
| Examples | Only commands and tests that exist, their output quoted from the test scripts' checks or the journal | Invented sessions: they would not work when tried |
| Exercises | None | The user's rule: the work is done for them, and teaching is through explanation |
| Where | `documentation/` at the root, beside `docs/` | Inside `docs/`: that folder is the project's working papers (rules, lanes, items, journal) |

## How it was written

The chapters were written by eleven agents in parallel, each with one or two chapters, their journal entries and the same brief (the six parts, quotes exact, no exercises, no merge placeholder in the text). I gave each chapter the same checks when it came back. A script (`doc-check`, kept outside the repository) compares every quote with the file and the lines it names, every link with the file it points to, and every `make` target with the Makefile.

## Bugs

- **Invented code in a quote.** A chapter quoted a scheduler test as a `for` loop pushing into a vector. The real test (`kernel/kernel64/src/sched.rs:1774-1783`) collects a `map` over a range. The check found that the quote's lines were not in the file. It is now the real test, and so are two other quotes found the same way: one had a constant from 1000 lines earlier pasted above its function, and three had comment lines cut short with "...".
- **Quotes from a stale bootloader.** The documentation tree's `bootloader/` was at an older TheBootloader commit than the one main records, because only `kernel/` had been updated there. One quote's lines had moved by one, and another file did not exist at all. The tree was moved to main's commit, and every bootloader quote was checked again.
- **Lines that drifted.** About thirty quotes across the chapters named line ranges a line or a few lines off, mostly from counting by hand. Each one was corrected against the current file.
- **What the check reports and is right not to fix.** It reports 15 things on the finished book, and each was looked at. Ten are output samples and diagrams placed after a `file:line` reference: the reference is the format string that prints them. Five are `make install` and "make on TheTaaJ", which name TheTaaJ's own makefiles (`libc/c/Makefile.taaj`), not the repository's.

## How I checked it

- The check: 932 quotes compared with their files, every link, every `make` target, no merge placeholder; 15 reports, all of the kinds above.
- Host tests the chapters quote, run during the writing at `nice -n 19`:
  - `net` 122 passed; `ring` 9;
  - `heap` 23; `acpi` 10;
  - `console` 16; `input` 77; `lineedit` 17; `gfx` 15;
  - `registry` 23; `servicefile` 11;
  - `syslog` 13; `kernel/abi` 5 (trace);
  - `tools/mkiso` 12.
- No source file was changed (`git status`: only `documentation/` and this entry).
- Names and paths: no home directories or personal names in the text.

## Not done

- **Outputs from boots** are quoted from the test scripts and journals, not from new runs. The chapters say which.
- **Out-of-date comments and docs** that the writing found are named in the chapters but not fixed here:
  - `docs/c-programs.md` still says there is no `scanf` and no threads;
  - `docs/port-contract.md`'s page-table row still says 4 KiB pages and four levels;
  - a comment in `pkg/src/signature.rs` names `docs/formats/signatures.md`, which is `docs/signatures.md`;
  - the top of `kernel/kernel64/src/devices.rs` still says DMA is not confined (the IOMMU exists);
  - `user/src/bin/fs.rs`'s header still says writes are not held back.
- **Keeping it current**: nothing checks the book automatically. A quote whose code changes keeps its old lines until someone updates it. The file and function names still find the code.

## What I learned

A reviewer that reads the prose would have passed the invented loop: it compiled in the mind, it made the point, and it looked like Rust from this repository. Only comparing it line by line with the file showed that it was not there. For documentation that quotes code, "exact" has to be checked by a program, not by reading.

## Testing note

Documentation only: no code changed. Read `documentation/README.md` and follow a chapter's "See it work" commands. The night test runs the usual `make test64`.
