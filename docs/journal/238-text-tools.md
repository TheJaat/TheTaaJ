# sed, awk, tar and xargs

*Journal entry #238 · J91, the `libc` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The item: "The everyday tools: J47 and J48, and `sed`, `awk`, `tar`, `xargs` - ported or our own". J47 was the tools entry; this is the rest but J48. Stacked on J47.*

## Why

Scripts and Makefiles from elsewhere are made of these four as much as of `grep` and `sort`. Without `sed` and `awk`, a configure script or a build's small text edits cannot run on TheTaaJ. Without `tar`, nothing comes to it as one file. Without `xargs`, a list of names cannot become a command.

## What it is

Four C programs in `libc/programs`, our own, in standard C and POSIX only. They are on every disk, in `/bin`, with J47's (`C_TOOLS`).

| Tool | What it does | Lines |
|---|---|---|
| `xargs` | words of standard input as arguments: quotes and backslashes, `-n`, `-L` (a line ending in a blank goes on), `-I` (a command a line), `-s`, `-E`, `-x`, `-t`, and GNU's `-0`, `-r` and `-a FILE`; the statuses 123, 124, 125, 126 and 127 | 380 |
| `sed` | all of POSIX's commands and addresses; GNU's one-line `a`, `i` and `c`, `Q`, `T`, `I`, `\U` `\L` `\u` `\l` `\E`, `FIRST~STEP`, `A,+N`, `A,~N`, `-s`, `-i[SUFFIX]` | 1,260 |
| `tar` | `-c`, `-x`, `-t` (`-v` as GNU's `ls -l`-like lines), `-f`, `-C`, `-O`, names chosen; and the letters together, as `tar xvf` | 790 |
| `awk` | POSIX's language, all of it: patterns and ranges, functions with arrays by reference, fields that can be assigned, `getline` in its six forms, `print` and `printf` to files and pipes, every built-in function and variable | 3,410 |

Where POSIX leaves a choice open, each does what GNU's does, since that is what scripts are written against. Some examples:
- `sed`: a last line without its new line is printed without it, and each buffer keeps that flag (`x` swaps it); `N` on the last line prints.
- `awk`: `length arr`; `split(s, a, "")` into characters; `index(s, "")` is 1; `substr` truncates its numbers; a missing field is an empty string, not a number.

### tar's archive

`tar` writes POSIX's ustar, laid out as GNU's tar lays it out:
- 512-byte blocks, ending with two empty ones, in records of 10240 bytes;
- names in directory order, sorted, so the same tree always makes the same archive;
- a name too long for ustar's 255 bytes gets a pax header.

It reads ustar, pax (`path`, `linkpath`, `size`, `mtime`) and GNU's long names. A name with `..` in it is not taken out. Directories get their times after what goes in them.

TheTaaJ has no links, so on TheTaaJ:
- a hard link in an archive becomes a copy of the file before it;
- a symbolic link is reported and left out.

### Choices made against gawk

gawk is the host's `awk`, and the check holds ours to it. In three places ours does something else, on purpose:
- **Constants:** `010` in a program is ten, as POSIX says; gawk reads it as octal.
- **`RS`:** only its first character is used, as POSIX says; gawk takes a longer one as a regular expression.
- **Errors:** messages are worded otherwise. The exit statuses are gawk's: 1 for a program that cannot be read, 2 for a fatal error or an input file that cannot be opened (the others are still read).

## How they are held to what they should do

**`make tools-check`** (J47's) now builds all ten tools for the host, with the address and undefined-behaviour sanitizers. For each case it runs the same command on the same input through ours and through GNU's, and wants the same bytes out and the same exit status. It now has 644 cases, 445 of them new:

- **`xargs`, 62:**
  - every option on five inputs (words, quotes, blank-ended lines, an empty input, no last new line);
  - `-0`, and `-a` (and its file missing);
  - an unmatched quote;
  - each of the error statuses.
- **`sed`, 180:**
  - 70 scripts, with and without `-n`;
  - seven more on a file with control bytes and no last new line, alone, after another file and with `-s`;
  - `-E`, `-f`, two `-e`s for one `a\`, `r`, `w` (the files compared);
  - `-i` and `-i.bak` (the files and the backup compared);
  - five scripts that must fail.
- **`tar`, 27, each reading what the other writes:**
  - ours makes an archive: GNU's lists the same names and takes out the same tree (names, kinds, modes, sizes, times and bytes compared);
  - GNU's makes one in each of its four forms (ustar, gnu, pax, posix): ours lists it byte for byte as GNU's does, with and without `-v`, and takes out the same tree;
  - then names chosen, standard input, `-O`, a missing archive, a file that is not one, two modes at once, and a name with `..`.
  - The tree has a name over 100 bytes in a path over 255, empty files, and files of exactly 512 and 513 bytes.
- **`awk`, 176 programs**, most on a small table of people and on numbers that are and are not numbers:
  - fields, `NF` and `$0` assigned;
  - every operator and its precedence;
  - comparisons of input that looks like numbers;
  - `printf`'s conversions, flags and `*`;
  - `OFMT` and `CONVFMT`;
  - arrays, `SUBSEP`, `delete`;
  - functions (recursion, arrays by reference, an unknown passed in and made an array);
  - `getline` from the input, a file and a command;
  - output to files, pipes and `close`'s statuses;
  - `RS = ""`;
  - `-F`, `-v`, `-f`, `NAME=VALUE` operands;
  - programs that must fail, and their statuses.

`make tools-check` found these mistakes in the four, all fixed:
- `sed` kept no "new line" flag of its own for the hold space;
- `sed` dropped the blanks of `i\   text`;
- `awk`'s `substr`, `index(s, "")`, `%c` of an empty string, an absent field's type, `getline`'s `NR` from a command, and a printed `-0`;
- `tar` sorted an empty directory with a null array (the sanitizer said so).

**`tools64-test`** (J47's), on both CPUs, now runs nine more commands on TheTaaJ, each line as the host's build prints it:
- `sed` twice and `awk` twice;
- `sort` piped into `awk`;
- `xargs -a t/names head -n 1` (`with programs`: xargs starts programs. Only a pipeline's first program can be given more by `with`, so xargs reads its words from a file there: GNU's `-a`, added for it);
- `tar -cf` (`with files`), `-tf` of part of it and of it all;
- then `tar -xf … -C tout`, whose files `find` must show.

## Checked

- **`make tools-check`:** `tools-check: 644 cases, all the same as GNU's`.
- All four build for TheTaaJ with its C library (`make cprogs64`).
- **`make tools64-test`:** both CPUs.
- The full `make test64` is for the night.

## Not done

- **J48:** the pager needs the terminal's raw mode (J85, after the desktop lane's K44), and help for each command is the shell's (`shell.rs`, the desktop lane's tonight). It waits for them.
- **`tar`:** no compression (TheTaaJ has no gzip yet), no `-r`/`-u`, no links.
- **`awk`:** no gawk extensions past those above (no `gensub`, `asort`, `strftime`, `@include`, `BEGINFILE`); `RS` of more than one character is its first.
- **`sed`:** no `R`, `W`, `e`, `F`, `z`, `-z`, `-u`, or `M` for `s`.

## Testing note

| Do | You should see |
|---|---|
| `make tools-check` | `tools-check: 644 cases, all the same as GNU's` |
| `make tools64-test` | `the everyday tools (x86_64): 18 commands as the host's build says, tar -x, and cp -r, mv, rm -r`, and the same for aarch64 |
| In TheTaaJ's shell: `with readonly awk '{ n += $2 } END { print n }' docs/readme` | the sum of the second words |
| In TheTaaJ's shell: `with files tar -cf all.tar docs`, then `with readonly tar -tf all.tar` | the archive made, then its names |

Automated: `make tools-check` and `tools64-test` (part of `make test64`).
