# office-1 (K236, the office part): sc, the spreadsheet calculator, over the first curses on TheTaaJ

*Journal entry · MaK-WSL, 2026-12-25 (claimed in mailbox 555). On branch `office-1`, from `main` (831046758). TheTaaJ only: ports/sc (new), ports/pdcurses (new), tools/build-sc.sh (new), the Makefile (sc64, sc-aarch64, sc-host, sc64-test, the run disk, TEST64_SC), user/manifests (sc.manifest, list.rs), docs/items/era-19.md (K236's row), docs/who-does-what.md. No libc change, no kernel change.*

## Why

K236 asks for "an office suite (a port)". TheTaaJ has no office program of any kind: no spreadsheet, no word processor, nothing that reads ODF or OOXML. A whole suite (LibreOffice, Calligra, AbiWord, Gnumeric) needs a GUI toolkit (GTK, Qt, VCL) and dozens of libraries TheTaaJ does not have; this step chooses the smallest real office program that fits TheTaaJ as it is today, ports it the way ports are done here (a pinned, checksummed download and patches, as ports/mesa and ports/netsurf), and proves it in a boot.

## The choice, with the measured dependencies

What TheTaaJ has for a port: static C programs over its libc (POSIX-ish: termios with ICANON/ECHO/ISIG, TIOCGWINSZ, select and poll, regex, locale, popen); a framebuffer desktop with a Rust toolkit (no C toolkit); terminals (`term`, an xterm-like set of control sequences, docs/terminal.md); zlib; NetSurf. No curses of any kind, no terminfo database, no XML library, no zip library beside zlib's inflate.

| Candidate | What it needs | What TheTaaJ lacks | Licence | Verdict |
|---|---|---|---|---|
| **sc 7.16_1.2.0** (n-t-roff's maintained sc) | a curses (X/Open: initscr, attributes, keypad, colours), libm, regcomp, POSIX signals; yacc at build time | a curses | Unlicense (public domain) | **chosen** |
| sc-im (sc's descendant) | ncursesw (required: `src/Makefile`, "NOTE: ncursesw (required)"), -pthread, -ldl; xlsx/ods import only with libxml2 + libzip, xls with libxls, export with libxlsxwriter, scripting with Lua | ncursesw, libxml2, libzip, libxls, Lua; dlopen'd plugins | GitHub says NOASSERTION: a licence of its own, not checked further | later: needs ncurses' wide build, and its office formats need two libraries not ported |
| ncurses itself (for either) | a configure run that compiles and runs test programs, a terminfo database (or fallbacks compiled by the host's tic), wide characters for sc-im | a way to configure on TheTaaJ's target from the host, terminfo | MIT/X11 | possible, larger: a configure to cross, a database to ship. PDCursesMod's VT port needs neither |
| **PDCursesMod 4.5.4, VT port** (for sc) | termios, TIOCGWINSZ, select, sigaction, clock_gettime | `_POSIX_VDISABLE` (a one-line macro) | public domain | **chosen**: 48 C files (16,000 lines), no configure, no terminfo (it writes xterm's sequences, which TheTaaJ's terminal reads) |
| A word processor or formatter (AbiWord; groff; a markdown converter) | AbiWord: GTK and the many libraries under it; groff: C++, a typesetter rather than an editor; a markdown-to-HTML converter is not an office program | a GUI toolkit for C | various (not checked) | not now |
| An ODF/OOXML reader (odt2txt and the like) | zip (zlib's inflate is there, the zip directory is not), an XML parser (none ported), iconv | an XML library, zip | not checked | later: worth doing once expat (MIT) is ported - it would also let sc-im read .xlsx/.ods |
| A spreadsheet of TheTaaJ's own on the toolkit | nothing missing | - | ours | not a port (K236 says "a port"); a later step can put a window round sc's engine |

What was measured, and how: sc and PDCursesMod were downloaded, built on the host, then for TheTaaJ (x86_64 and AArch64), and linked against TheTaaJ's libc.a: **every symbol was found** - the only missing thing was the `_POSIX_VDISABLE` macro at compile time (patch 02 below, and written down for libc). sc-im's needs are from its own `src/Makefile` (downloaded, read); the other rows are from the packages' published dependency lists, not built.

Why sc is sound here: it is a complete spreadsheet (formulas with @sum, @avg, @lookup, dates and finance functions; ranges, sorting, formats; plain-text, tbl and LaTeX output; a file format of plain commands), about 18,500 lines of C and yacc with no library beyond curses, maintained (its last release April 2026, "bug list cleared"), and in the public domain - nothing in its licence or PDCursesMod's stands in the way of publishing patches and a pinned download in this repository.

## What it does

- **`tools/build-sc.sh ARCH OUT [CFLAGS LDFLAGS LIBC_A]`** (x86_64, aarch64, or host):
  - downloads `sc-7.16_1.2.0.tar.gz` and `PDCursesMod-4.5.4.tar.gz` once into host-tools/, and checks each against its SHA-256 every time (ports/sc/UPSTREAM, ports/pdcurses/UPSTREAM: URLs, tags, commits);
  - unpacks both into OUT, applies ports/pdcurses/patches (and ports/sc/patches, none yet), copies ports/sc/compat.h, runs bison on sc's grammar;
  - compiles PDCursesMod's core and VT port into OUT/libpdcurses.a, sc's 20 files into OUT/sc, and psc (CSV and other tables into sc's file) - with the definitions sc's own configure and Makefile.in would choose, written out with why;
  - is its own build because neither project's fits: sc's `./configure` compiles and runs test programs (it cannot for TheTaaJ from the host), PDCursesMod's VT Makefile is GNU make for the host's own compiler;
  - compiles everything again when a patch, compat.h, the script, the flags or libc's headers change (a few seconds); else nothing, and links again only when libc.a is newer.
- **`make sc64`, `make sc-aarch64`, `make sc-host`**. sc is 860 KB static (x86_64), psc 347 KB.
- **The run disk** (`make run64`) gets `sc`, `psc` and `/share/sc/tutorial.sc` when sc is built, as NetSurf is.
- **`user/manifests/sc.manifest`**: `files`, `tmp`, `dev` - a spreadsheet's files and its own beside them. Not `init`: sc's `|` commands (a range piped to sort or a printer) start a shell, not given yet.
- **`make sc64-test`** (ports/sc/sc-test.sh, beside the port as mesa's test is): in a boot, sc opens `budget.sc` in the terminal; `g B5`, `=` `@sum(B1:B4)` (1065.00 shown); Up, Up to B3 (the arrow keys' escape sequences through PDCurses), `=` 125 (1115.00 shown); `P` saves; `q`; `sc -W% budget.sc` opens it again, outside curses, and prints the sheet; `psc -d, < items.csv > items.sc` and `sc -W% items.sc` import a CSV. On the host, budget.sc is read back off the disk: the formula and the new cost are in it, and the host's own sc (`make sc-host`, same sources and patches) shows the same total line as TheTaaJ's did.
- **test64** runs sc64-test only where sc is built already (`TEST64_SC=auto`, as TEST64_MESA on the mesa branches), and says so where not; `TEST64_SC=yes` builds and runs it (seconds to build). Where it runs, sc64 and sc-host are built in test64's shared step (`TEST64_SHARED`). Checked with `make -n test64`: with sc built, the shared step lists `sc64 sc-host` and the parts `sc64-test`; with `TEST64_SC=no`, neither, and the skip is said.

## Bugs

1. **sc's cell cursor drawn without its highlight** (found on the host prototype, before any TheTaaJ build).
   - Evidence: clang, building sc against PDCursesMod's default build: `screen.c:526: implicit conversion from 'chtype' (aka 'unsigned long') to 'int' changes value from 137438953472 to 0`, six times, each at a `repaint(..., A_STANDOUT)`.
   - Cause: PDCursesMod's default chtype is 64 bits, and A_STANDOUT is bit 37; sc passes attributes as `int` (repaint's parameters), so standout became 0 - the current cell and the row and column headings would not be highlighted.
   - Fix: PDCursesMod built with `CHTYPE_32` (its own option): every attribute fits in 32 bits (tools/build-sc.sh, PDC_DEFS, with why).
   - Proof: screen.c compiled for TheTaaJ (x86_64) with -Wall: 6 of these warnings without CHTYPE_32, none with it; the x86_64 build's `warnings.log` is empty.
2. **initscr spun for ever on a terminal with no size** (host prototype).
   - Evidence: sc under a Python pty never drew; gdb's backtrace: `PDC_scr_open () <- newterm () <- initscr () <- startdisp () <- main ()`, in `while( PDC_get_rows( ) < 1 && PDC_get_columns( ) < 1) ;`.
   - Cause: PDCursesMod's VT port takes the size only from TIOCGWINSZ, once, and then waits for it in a busy loop; a pty never sized gives 0 x 0, and nothing would change it - one CPU held, the program never started.
   - Fix: ports/pdcurses/patches/01-no-size.patch - no size: LINES and COLUMNS, else 24 x 80.
   - Proof: with the pty given a size (TIOCSWINSZ 24 x 80) sc drew and was driven; the patch's own path was not exercised on TheTaaJ (its terminal always says its size: ctty's check in boot64-test).
3. **`_POSIX_VDISABLE` missing** (TheTaaJ build).
   - Evidence: `vt/pdcscrn.c:127:24: error: use of undeclared identifier '_POSIX_VDISABLE'` (three times: VSUSP, VSTOP, VSTART turned off).
   - Cause: POSIX puts it in unistd.h; TheTaaJ's libc has none (its terminal ignores c_cc anyway).
   - Fix: ports/pdcurses/patches/02-posix-vdisable.patch defines it as 0 (Linux's) when unistd.h has none. Not fixed in libc - libc is TheJat-WSL's (below, "For libc").
   - Proof: sc64 and sc-aarch64 build and link.
4. **getch.c wanted sys/timeb.h** (TheTaaJ build).
   - Evidence: `pdcurses/getch.c:453:10: fatal error: 'sys/timeb.h' file not found`.
   - Cause: getch.c times its waits with clock_gettime only when `_POSIX_C_SOURCE >= 199309L` is defined, and falls back to `ftime` (removed from POSIX in 2008) otherwise; glibc defines the macro by default, TheTaaJ's headers do not (they ask for no feature macros).
   - Fix: PDCursesMod compiled with `-D_POSIX_C_SOURCE=200809L` (tools/build-sc.sh, with why); no patch.
   - Proof: it compiles and links against libc's clock_gettime.

5. **The test's own check of the changed total would never have matched** (found on the host, before the boot).
   - Evidence: the test's steps driven on the host's sc through a pty, its output searched for each word the boot test waits for: "1065.00" once, "1115.00" not at all.
   - Cause: curses sends only the characters that changed; from "1065.00" to "1115.00" that is "11" - the log never holds the new total as one word.
   - Fix: sc-test.sh types Ctrl+L (sc draws the whole screen again) before waiting for 1115.00, with a comment saying why.
   - Proof: on the host "1115.00" is then in the output once; the boot test found it (Tests).
   - The same run showed psc right-justifies a CSV's words ("  pens  3"): the test's patterns match that, not "pens 3" at a line's start.

Not a bug, checked: TheTaaJ's terminal sends Enter as `\n` in every mode, where a Unix terminal in curses' raw mode (sc calls nonl()) sends `\r`. A patch turning `\n` into `\r` in PDCurses' key reader was written first, then dropped: on the host, sc driven through a pty sending `\n` for every Enter (goto, the formula, put) saved the same file with and without it - sc's main loop takes ctl('j') as ctl('m'). Noted in ports/pdcurses/UPSTREAM for a later curses program that waits for `\r` alone.

## For libc (TheJat-WSL's; not changed here)

- `_POSIX_VDISABLE` in unistd.h (POSIX): 0 would do, as Linux.
- `strlcpy`, `strlcat` (POSIX 2024; glibc 2.38): sc brings its own (compat.c), so not needed for it.
- `sys/timeb.h`/`ftime`: not needed (removed from POSIX); nothing to do.

## Tests

- `make sc-host` and `make sc64`, `make sc-aarch64`: built (x86_64 860,776 bytes, AArch64 839,248, both linked against TheTaaJ's libc.a with nothing missing); no warning in either build's `warnings.log`.
- On the host (`build/sc/host/sc`): `sc -q budget.sc` with `let`/`put` commands on standard input saved the formula; `sc -W%` printed the sheet; driven through a pty (24 x 80) with the boot test's keys, every Enter sent as `\n` as TheTaaJ's terminal sends it - `g B5`, `=`, `@sum(B1:B4)`, Up Up (as `ESC [ A`), `= 125`, Ctrl+L, `P`, `q` - it saved `let B5 = @sum(B1:B4)` and `let B3 = 125`.
- `make user-files-check` (sc.manifest in the list, in order) and `python3 tools/lanes-check.py`: pass.
- **`make sc64-test`** (KVM, under the test lock): **passed** (1 run). The log has sc's curses screen (PDCurses' sequences) after `[shell] line: "sc budget.sc"`, then `total        1115.00` from `sc -W% budget.sc`, `  pens  3`, ` paper 12`, `   ink  7` from the imported CSV, every program exiting 0; budget.sc read off the disk holds `let B3 = 125` and `let B5 = @sum(B1:B4)`, and the host's sc shows `total 1115.00` from it, as TheTaaJ's did.
- Not run: test64 (sc64-test only joins it where sc is built), any AArch64 boot of sc.

## What is left (the office part of K236)

- A word processor and the office formats: port expat (MIT) and a zip reader, then an ODF/OOXML reader; sc-im's .xlsx/.ods import comes with the same two libraries and ncursesw.
- sc's `|` commands: a shell in its manifest (`init`), once that is judged safe for a spreadsheet.
- A spreadsheet in a window: sc's engine behind the toolkit, or sc in `term` as it is now.
- sc's AArch64 boot (built, not booted here: an AArch64 boot test types into the serial port, a curses screen there is untested).

## Testing note

`make sc64` (seconds; downloads two releases the first time), then `make run64`: in a terminal, `sc /share/sc/tutorial.sc` is sc's own tutorial; `?` is the help, `q` quits. `make sc64-test` is the boot test; `make sc-host` builds the same for Linux (`build/sc/host/sc`). sc's warnings are in `build/sc/x86_64/warnings.log`.
