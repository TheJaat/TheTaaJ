# Tab describes the system's own tools: top, log, trace, profile, ping, record, debug (k267-tools-1, K267)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-18. On `main`. TheTaaJ: lineedit/src/complete.rs, docs/using-taaj.md.*

## Why

K267 (completion of more than names) is built in its machinery:
- shell-6 (entry 528): options, arguments, services, variables, from descriptions, with notes and subcommand rules (documented in using-taaj.md);
- k267-users-1 (entry 861): users;
- the ported tools' `/etc/complete` files (tcc, clang, ld.lld, llc, llvm-mc).

What was thin is coverage. `BUILT_IN` described the shell's commands and some file tools, but not the system's everyday tools. After `log -` Tab offered nothing, and after `ping ` it offered files where an address goes.

## What changed

- `BUILT_IN` gains seven descriptions. Each option is worded as its program's own header says, and checked against the options its parser takes (`grep '"-x"'` in each):
  - `top`: `-n`, `-d`;
  - `log`: `-n`, `-a`, `-l` (with the levels), `-s`, `-b`;
  - `trace`: `-s`, `-e`, `-c`;
  - `profile`: `-s`, `-n`;
  - `ping`: no files;
  - `record`: a file, then nothing;
  - `debug`: a command, then files.
- `docs/using-taaj.md`'s Tab paragraph says so.

## Bugs

None found.

## Tests

- New host test `the_systems_tools_are_described` (notes present for each option, kinds per position). The existing `a_description_is_read_forgivingly` parses every `BUILT_IN` entry, so these are covered too.
- lineedit: 129 host tests pass. `shell` builds (clippy, release).

## What is still missing

- **An option's own argument** (the levels after `log -l`, a writer after `log -s`): the format counts positions only. A rule such as `-l 1 info warn error crit` would be a format change, a later step.
- **Descriptions read from each program's `help`,** rather than kept in the table: K267's row names it as a way. A program would need a common `--complete` answer.
- The rest of the system's programs (net tools, audio's `play`, which takes files as the default already).

## The goals

- **Easy to use:** Tab tells what a tool takes, without opening its help.

## Testing note

Tonight: `shell64-test` and `boot64-test` (the shell is rebuilt with the table; the existing completion steps unchanged), and lineedit's host tests (`kernel64-test`). Results are added here before a merge.
