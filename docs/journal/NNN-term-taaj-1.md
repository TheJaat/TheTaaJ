# term-taaj-1 (M8, K269): TheTaaJ's own terminfo entry, TERM=taaj

*Journal entry · TheJat-WSL, 2026-12-24. On night-r5-1 (e73f90a76). The user's decision, relayed by MaK-WSL: the terminal gets its own terminfo entry. TheTaaJ: terminfo/ (the entry's source and its compiled form), tools/terminfo-check.sh, the Makefile's terminfo package, input (`OWN_TERM`, `session_term`, a test), the user crate's pty `Session`, sshd, the shell, ptytest's comments, the ssh crate's `REMOTE_TERM`, tools/jobs-test.sh, docs/terminal.md, the book's chapters 11 and 14, K269's row. No kernel change: TheKernel at night-r5-1's (12bad40).*

## Why

Programs learn what a terminal understands from its name, TERM, which they look up in the terminfo database. TheTaaJ's shell said `TERM=xterm-256color`. That name both promised too much and said too little:

- **Too much.** xterm-256color lists dim, blink, invisible and crossed-out text, DEC line drawing (`acsc`), `flash` and setting the palette (`initc`). `console::Grid` reads those sequences and draws none of them. A curses program drawing a box with `acsc` gets the letters `lqqk`.
- **Too little.** k269-margins-1 gave the terminal left and right margins (DECLRMM `CSI ? 69 h`, DECSLRM `CSI l ; r s`). tmux uses them to scroll one pane of a split window without redrawing the others, but only if the terminfo entry has `smglr`. xterm-256color's has no `smglr` (k269-decrqm-1's "what is still missing").

So the terminal gets an entry of its own, `taaj`, that says what it really does.

## What changed

- **The entry, `terminfo/taaj.ti`.** Every capability was checked against what the code does: the grid's parser (`escape_byte`, `csi`, `private_mode`, `select_graphic_rendition`, `osc_done`, `dcs_done`) for output, and `input::terminal_bytes`, term.rs's DECCKM and keypad tables for the keys. xterm-256color is the model where TheTaaJ does the same thing. The file's own comment lists what is left out and why. In short:
  - **as xterm-256color:** `am`, `xenl`, `bce`, `msgr`, `mir`; 256 colours (`setaf`, `setab`, `op`, `AX`); bold, italic, underline, reverse and `sgr` for those four; cursor moves; `csr`; `il`/`dl`/`ich`/`dch`/`ech`/`rep`; `smir`/`rmir`; `indn`/`rin`; `hts`/`tbc`/`cbt`; the alternate screen; `E3`; DECSTR in `rs2`; `smkx`/`rmkx`; `u6`-`u9`, `RV`; bracketed paste (`BE`, `BD`, `PS`, `PE`); SGR mouse reports (`XM`, `xm`, `kmous=\E[<`); focus reports (`fe`, `fd`, `kxIN`, `kxOUT`, `XF`); the cursor's shape (`Ss`); `XT`.
  - **added:** `smglr`, `smglp`, `smgrp` and `mgc` (DECLRMM and DECSLRM, as xterm's own `xterm+sl` has them); `Tc`, `setrgbf`, `setrgbb` (24-bit colour, which the grid keeps in its slots, term-7); the title (`hs`, `tsl=\E]2;`, `fsl=^G`, `dsl`), which term shows in the pane's tab; `U8#1`, so that ncurses draws lines as UTF-8, not with `acsc`.
  - **different from xterm-256color:** `kbs=^H` (Backspace sends 0x08); `kf1`-`kf4` are `\E[11~`-`\E[14~` (input's `FUNCTION_KEYS`); `cud1=\E[B` and `ind=\ED`, not `\n`, because a line feed here also returns the carriage (`control`); `Se=\E[0 q` (shape 0 is the terminal's own, `CursorShape::Default`); `smcup`/`rmcup` without xterm's title stack (`CSI 22 t`, ignored); `cnorm=\E[?25h` without `?12` (no blink mode); only the modified keys term sends (Ctrl and Alt with the arrows, Home, End and Delete, so `kLFT5`, `kDC3` and so on, no Shift ones); the keypad's application keys term's `KEYPAD_APPLICATION` has, Enter (`kent=\EOM`) and `/` (`kpDIV`) included.
  - **left out:** `dim`, `blink`, `invis`, `smxx` (not drawn); `acsc`, `smacs`, `rmacs` (`ESC ( 0` is swallowed); `flash`, `cvvis`, `bel` (BEL does nothing); `initc`, `ccc`, `oc` (OSC 4 and 104 never set colours: they are the user's, term-22); `Cs`, `Cr`; `Smulx` (SGR `4:3` is read as `4;3`, underline and italic); `km`, `smm`, `rmm` (Alt sends ESC first); the printer; `Ms` (OSC 52 sets the clipboard only with `terminal.clipboard-write=allow`, off by default); `XR`, `xr`, `rv`; `Sync`. DECIC, DECDC, DECBI and DECFI have no terminfo capability at all.
- **The compiled entry, `terminfo/t/taaj`,** made by ncurses 6.6's `tic -x` and kept in the tree, so a disk does not depend on whether the host has tic or which version. It uses ncurses' 32-bit number format (`pairs#0x10000`), as Debian's own xterm-256color does. **`tools/terminfo-check.sh`** runs `tic -c -x` on the source (no warnings allowed), compiles it again in a directory of its own, and compares: byte for byte, or with `infocmp -x -d` when another tic writes other bytes. It also looks for `smglr`, 256 colours, `Tc`, `kbs=^H` and `cud1=\E[B`. Without tic or infocmp it says so and passes over.
- **The `terminfo` package** (Makefile: `terminfo-package64`, `terminfo-package-aarch64`, `put-terminfo-package`). `terminfo-check.sh` runs first, then pkgtool packs `share/terminfo/t/taaj` and the source as `share/terminfo/taaj.ti`, signed with the build's key. It is one package for both CPUs (no program in it). `run-disk` and `run-aarch64-disk` put it in the package store, in use, as they do libc, so it shows at **`/system/share/terminfo/t/taaj`**. That is ncurses' directory layout: a directory named by the first letter, as in Debian's `/usr/share/terminfo`, not macOS's hexadecimal `74/`. The tests' disks do not get it: nothing in a test reads it, and their free room is counted (`TEST_DISK_MIN_FREE`).
- **What reads it on TheTaaJ: nothing yet.** There is no port of ncurses, `tput`, `infocmp`, vim or tmux (ports/ has none; lldb's curses GUI would need ncurses), and libc has no terminfo or termcap lookup (`setupterm`, `tgetent`: none). So there is no lookup to point at the entry, and no `TERMINFO` or `TERMINFO_DIRS` is set. The first curses port is to be configured with `--with-terminfo-dirs=/system/share/terminfo`. docs/terminal.md says so.
- **TERM=taaj in the shell.** `input::pty::OWN_TERM` is `"taaj"`. The shell's default, used when its environment gives no TERM, is now `TERM=taaj` instead of `TERM=xterm-256color`, still the shell's own variable and not exported (shell-env-1's rule, unchanged). `term` does not start shells: the shell starts `term` and a shell beside it (`open_terminal`, `open_pane`), and init starts the first one. Every one of those shells writes to a `term`, so the shell's default is where "term's shells" get their TERM. term itself is unchanged, and so is its scrollback code (K270's).
- **sshd's sessions.** `input::pty::session_term(term)` gives the client's own name if pty-req sent one `term_name` takes, else `taaj`. The client's terminal draws the session's output, so its own name is the right one and is kept. The user crate's `pty::Session` keeps that name (`term()`, and `environment()`, now always `TERM=NAME`). sshd-2's own shell gets it in place of any TERM in sshd's environment. The machine's sshd sends it to logind (`wire::Shell`'s `term`), which already passes a non-empty name on. A client that sent no name, or one `term_name` refuses, used to leave the shell on its unexported default. Now its shell has `TERM=taaj`, exported, as any session's TERM is.
- **Going out: `ssh::REMOTE_TERM = "xterm-256color"`.** Another machine's terminfo will not have `taaj`, and TheTaaJ's terminal does xterm's sequences except a few it draws plainly. TheTaaJ's `ssh` sends no pty-req yet (it runs commands; the crate's header says terminals are not done), so the constant records the decision for the change that adds one. docs/terminal.md and the book's chapter 14 say this, and say what to do: `NCURSES_NO_UTF8_ACS=1` on the far end draws boxes as UTF-8, or the far end can compile `/system/share/terminfo/taaj.ti` with its own tic.
- **Documentation.** docs/terminal.md: the TERM paragraph, and "The terminfo entry: taaj" in place of the old draft (Bugs 1-2). The book: chapter 11's terminal section (TERM, the entry, a row in "Why this way", two "See it work" lines) and chapter 14's SSH section (which name goes in which direction). K269's row.

## Bugs

1. **The draft entry in docs/terminal.md would have moved the cursor to column 1 on every `cud1` and `ind`.** Found while checking each capability against the code. Evidence: the draft said `cud1=\n, ind=\n`, as xterm-256color does. Here `\n` is `carriage_return` and then `linefeed` (`control`, "the shell's \n means both"). curses moves down a line with `cud1`, and would then have been one or more columns off: a cursor at column 40 after `cud1` was at column 1. Fix: `cud1=\E[B` (CUD, which keeps the column) and `ind=\ED` (IND, which scrolls at the region's bottom, `escape_byte`'s `D`). Proof: terminfo-check.sh requires `cud1=\E[B`. Not booted: no curses runs on TheTaaJ.
2. **The draft was out of date in three more places.** It said "There is no insert mode (`smir`)", but term-25 added IRM. It had `kmous=\E[M` (X10's encoding) and no `XM`, where the SGR form (1006) is what ncurses 6 asks for. It had no keypad, margins, paste or focus capabilities. docs/terminal.md's keypad row also still said the keypad's Enter and `/` "stay `\r` and `/`", which term-12 changed to `ESC O M` and `ESC O o`. Fix: the draft is replaced by the real entry, and the keypad row now says what term-12 does.
3. **An SSH client that named no terminal left its shell's TERM unexported** (an inconsistency, not a crash). Evidence: `Session::environment()` returned None for an empty or refused pty-req name. The shell then fell back to its own unexported default, so `TERM` reached no program of that session, while a session whose client named a terminal exported it. Fix: `session_term` makes it `taaj`, given like any client's name. Proof: `a_session_keeps_the_clients_terminal_or_says_taaj`.

## Tests

- `cd input && cargo test --release`: 226 pass. New: `a_session_keeps_the_clients_terminal_or_says_taaj` (the client's names kept, including `taaj` itself; empty, a space, an escape and an over-long name give `taaj`; `taaj` is a name `term_name` takes). `cargo clippy --release --all-targets`: no warning in pty.rs (the crate's other warnings were there before).
- `cd ssh && cargo test --release --lib`: 57 pass.
- `tools/terminfo-check.sh`: "terminfo/t/taaj is terminfo/taaj.ti compiled (the same bytes; 169 capabilities)". `tic -c -x` gives no warnings. Checked that it catches a change: with `kf12` edited in the source it fails with `kf12: '\E[24~', '\E[25~'`. With a byte added to the compiled file, it reports the capabilities as the same, which is the fallback working as meant.
- `infocmp -x -A terminfo -B <fresh tic output> -d taaj taaj`: no differences.
- The package: `pkgtool pack` as the Makefile does, then `pkgtool show` (hybrid-signed; `share/terminfo/t/taaj` 2555 bytes, `share/terminfo/taaj.ti`, the three directories), and `pkgtool install` into a scratch TaajFS image, where `tfstool get share/terminfo/t/taaj` is the same bytes as the tree's.
- `make user64` and `make user-aarch64`: build, no warnings.
- No .service or .manifest changed, so no servicefile test and no change to EXPECT_NAMES.
- **Boot test step, written, not run:** tools/jobs-test.sh (jobs64-test, aarch64-jobs-test) types `echo the shell TERM is $TERM` at the keyboard's shell after the script is done, and checks the log for `the shell TERM is taaj` (unanchored, after the boot, so no timing).
- **Not booted.** Another process runs the boot tests on this machine.

## What is still missing

- **Something that reads terminfo on TheTaaJ:** an ncurses port (`--with-terminfo-dirs=/system/share/terminfo`), and with it `tput`, `infocmp`, `clear`, `reset`. Until then the entry is for that port, and for other machines (compile `taaj.ti` there).
- **TERM exported by the console's and terminals' shells.** It stays the shell's own variable (shell-env-1's choice: programs that change their output when they know the terminal, with the tests reading that output looked at first). Programs started from the keyboard's shell do not see TERM yet.
- **pty-req in TheTaaJ's `ssh`,** which is to send `REMOTE_TERM`.
- **`Sync`** (synchronized output, mode 2026) once the grid does it, and `Smulx` once SGR `4:N` is parsed as a sub-parameter.
- **The jobs boot step has not run yet,** and nothing boots `ls /system/share/terminfo` (the tests' disks have no terminfo package).

## The goals

The terminal says what it does and nothing more, so a program that trusts its TERM draws correctly. The compiled entry is a checked copy of a readable source: the disk never depends on the host's tic, and the check catches the two drifting apart. A name only TheTaaJ knows is never sent to another machine.

## Testing note

Not booted. Boot steps for MaK-WSL:

1. `make run64` (the run disk now has the `terminfo` package; `make run-aarch64` the same) and open a terminal.

| Type | You should see |
|---|---|
| `echo $TERM` | `taaj` (before: `xterm-256color`) |
| `ls /system/share/terminfo/t` | `taaj` |
| `cat /system/share/terminfo/taaj.ti` | the entry's source, starting `# taaj - TheTaaJ's terminal` |

`tput smglr` and `infocmp taaj` cannot be tried on TheTaaJ: neither exists there (no ncurses port).

2. On the Linux host, with TheTaaJ's sshd running (`make run64`, port 22 forwarded as in M4's manual test):

| Do | You should see |
|---|---|
| `ssh -t USER@HOST`, then `echo $TERM` | the host's own TERM (say `xterm-256color`): the client's name is kept |
| `TERM=vt220 ssh -t USER@HOST`, then `echo $TERM` | `vt220` |
| `env -u TERM ssh -t USER@HOST`, then `echo $TERM` | `taaj`: the client named no terminal |

3. On the host: `tools/terminfo-check.sh` says "the same bytes", and `infocmp -x -A terminfo taaj | grep smglr` shows `smglr=\E[?69h\E[%i%p1%d;%p2%ds`.

Automated: `make jobs64-test` and `make aarch64-jobs-test` now check `echo $TERM` (`the shell TERM is taaj`).
