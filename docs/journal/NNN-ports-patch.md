# patch: a diff applied, on TheTaaJ

*Journal entry #NNN · J50, in a branch (`ports-patch`) on main at entry 328. Written on TheJat-WSL/ci, the night of 2026-12-04, the user asleep: TheJat-VM's lane, taken on at the user's word ("plan and do all the TheJat-VM workitems now").*

## Why

TheTaaJ has had `diff` since the everyday tools (J47, entry 234), but nothing to apply what it says. J50 asks for "a `git`-like tool, or at least `patch`". A change made on the host, or mailed, or brought with a port (`ports/rust/std-taaj.patch`), could not be applied on TheTaaJ, and R6 has TheTaaJ building itself from its own sources there.

## What it is

- **`patch`** (`libc/programs/patch.c`), POSIX's, in C beside `diff`, `sed` and the rest, on every disk (`C_TOOLS`):
  - **all three forms of diff**: unified (`diff -u`, git's), context (`diff -c`, either side left out when it is all kept lines), and POSIX's default (`3c3`). Each is read into one list of kept, removed and added lines, so the rest does not care which it was;
  - **offsets**: a hunk is looked for where it says, then a line further on, a line back, and so on, never before where the last one ended;
  - **fuzz**: then with one, then two, of its outermost kept lines not compared (GNU's default; `-F N`);
  - **rejects**: a hunk found nowhere goes, as a unified hunk, to `FILE.rej` (or `-r`), and the rest are still applied; exit status 1;
  - **which file**: the operand, or the first existing of the header's names, after `-p N`'s directories (without `-p`: the base name). From `/dev/null`, a new file and its directories; to `/dev/null` and left empty, the file removed;
  - **"\ No newline at end of file"**, both ways, in all three forms;
  - `-R` (backwards), `-N` (one already applied is skipped), `-o`, `-b` (`.orig`), `-l` (blanks loosely), `-E`, `-d`, `-i`, `-s`;
  - it says what it does as GNU patch does ("patching file x", "Hunk #2 succeeded at 14 with fuzz 1 (offset 3 lines).", "1 out of 2 hunks FAILED -- saving rejects to file x.rej").
- **`tools-check`** (host, ASan and UBSan): 43 cases against GNU patch 2.8, each in two directories made the same way:
  - exact, offsets both ways, fuzz 1 and 2 and `-F0`, a failed hunk and one after an offset;
  - `-R`, `-N`, context and normal diffs, `-s`, `-o`, `-r`;
  - `-p1` on a git diff, the base name, a new file in new directories, a file removed, two files in one patch;
  - no new line at the end, three ways in each of the three forms, and additions only, removals only, from and to an empty file, also in each form;
  - `-l`, and without it; garbage.

  Each compares the output, the exit status and every file: the patched ones, the rejects, the new and the removed. Two more are ours alone (below). And every diff `diff`'s own cases make is now applied by our `patch` too, as well as GNU's.
- **`tools64-test`**, both CPUs: `patch -i t/ab.diff -o t/a.out t/a.c`, the result, then `patch -R` on it in place, and the result again, each as the host's build prints it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Held to | GNU patch: the same output, status and files | POSIX alone: it leaves the messages and the fuzz open, and every script and person knows GNU's |
| A patch cut off inside a hunk | Refused, "malformed patch at line N", exit 2, nothing changed | GNU's: it fills the hunk with blank lines, then fails it. A patch that is not whole is trouble, not a hunk that did not fit |
| Already applied, without -N | Rejected: FAILED, the rejects written (POSIX: "by default, already-applied patches shall be rejected") | GNU's: it asks at the terminal whether to reverse it. There is no one to ask in a script |
| FILE.orig | Only with -b | GNU's, whenever a hunk fails: files the caller did not ask for |
| One form inside | Every form read into kept/removed/added lines | Three appliers: three sets of bugs |
| A `git`-like tool | Not now | Nothing on TheTaaJ needs one yet; `diff` and `patch` carry changes both ways. It waits for a reason |

## Bugs

All mine, found by the comparison with GNU before anything was committed:

- **POSIX's default form lost "\ No newline at end of file"**: the marker was looked for before the line it follows had been passed, so it was never seen, and a last line without one got one.
- **A failed hunk's line**: I printed where it was looked for (its start plus the offset so far). GNU prints the hunk's start in the new file, and the comparison caught it after an offset.
- **`-o`**: GNU says "patching file OUT (read from FILE)".
- **The harness's own**: each run's diff had its own times in its headers, so every case "differed". The setups now take the dates out, as the tests do.

## How I checked it

- `make tools-check`: 690 cases, all the same as GNU's, patch's 43 and its 2 own among them (built with `-Wall -Wextra -Werror` and ASan/UBSan).
- The new steps of `tools-test.sh`, by hand on the host with the host build: the lines it expects.
- Boot: `make tools64-test`, then `make test64`.

## Not done

- **ed scripts (`-e`) and `#ifdef` output (`-D`)**: POSIX has both, and nobody makes either now.
- **git's extensions**: renames, modes, binary patches, quoted names.
- **With `-o`, a patch of several files** writes each over the last (GNU appends them).

## What I learned

Comparing with GNU on every case is what made this right the first evening. The three bugs were each a single line, and each would have passed a test that only checked that `patch` undoes `diff`. That is why the comparison checks the output and every file, not just the patched one.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `write a.txt one` | (nothing) |
| `write b.txt two` | (nothing) |
| `with readonly diff -u a.txt b.txt > ab.diff` | `diff exited with code 1` (the files differ; the diff is in ab.diff) |
| `with files patch -i ab.diff a.txt` | `patching file a.txt` |
| `cat a.txt` | `two` |

Automated: `make tools-check` (with GNU patch on the host), `make tools64-test`.
