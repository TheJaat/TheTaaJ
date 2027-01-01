# Using TheTaaJ

What you can do once TheTaaJ is running: the shell, files, programs, windows, writing and compiling programs on TheTaaJ itself, and the network. How to build it and start it the first time is in the [README](../README.md); how each part works, and why, is in the [journal](journal/README.md).

## Starting it

```
make run64
```

builds everything and boots TheTaaJ in QEMU from BIOS, on four CPUs with 512 MiB. Two things open:

- **QEMU's window**: the screen. The terminal, where the shell runs, is a window on a desktop; programs with windows of their own open beside it. Type here.
- **The terminal you ran `make` in**: the kernel's log, the serial port. Every service and program says what it is doing there. Ctrl+C *there* ends QEMU.

| Instead | What it does |
|---|---|
| `make run64-uefi` | Boots from UEFI firmware instead of BIOS |
| `make run-aarch64` | TheTaaJ on a 64-bit ARM machine (emulated: slower) |
| `make run64 RUN_DISK_BUS=nvme` (or `sata`, `usb`) | The disk on an NVMe drive, a SATA controller or a USB stick, each with its own driver |
| `make run64 RUN_NIC=e1000` | An Intel network card instead of the virtio one |
| `make run64 RUN_USB=yes` | A USB keyboard and mouse too (click in QEMU's window to give it the mouse) |
| `make run64 RUN_SCREEN=2560x1600` | A screen of another size: TheTaaJ takes the screen's own size, and draws everything twice as big on one of 2560x1440 or more |

To stop it from inside: `poweroff` (or `reboot`), or on the desktop the menu's **Shut down** (or **Restart**) at its foot. The services are stopped first, so the disk is left in order.

## The shell

`help` lists everything. The shape of a command line is the one you know:

| Line | What it does |
|---|---|
| `ls`, `cat notes`, `wc notes` | Run a program from the disk, with its arguments |
| `cat notes > copy`, `>> log`, `< input` | Output into a file, added to one; input from one |
| `cat long \| wc` | What the first prints is what the second reads |
| `primes &` | Run in the background; `jobs` lists those (`+` the current job, `-` the previous), `fg` brings the current one back to the foreground (`fg %2`, `fg %primes`), `kill 1` or `kill %1` ends job 1, `wait` waits for them all. A job is named `N`, `%N`, `%%`, `%-`, `%NAME` (its line starts so) or `%?TEXT`. **Ctrl+Z stops the foreground job**: the shell says `[2]+ stopped  primes` and gives the prompt back; `jobs` shows it `stopped`, `fg` continues it in the foreground, `bg` in the background, and `kill %2` (or Ctrl+C after `fg`) ends it. A pipeline counts as stopped once every program of it still running has stopped. `wait` does not wait for a stopped job, and `exit` in an extra terminal with stopped jobs warns once - `exit` again ends them |
| `history` | The lines typed, numbered, oldest first; `history 20` the last 20, `history cd` those holding `cd`, `history -c` forgets them and removes the history file at once |
| `time cat long` | Run it, and say how long it took |
| `cd docs`, `cd ..`, `cd`, `pwd` | Move around the directories; `cd` alone goes to the root |
| `source script` | Run a file's lines as commands; stop at the first that fails |
| `echo "two words"` | Quotes keep spaces in one argument (`'two words'` and `two\ words` too) |

**Ctrl+C** in QEMU's window stops the program running in the foreground. **Ctrl+D** ends what you type to a program that reads its input from the keyboard.

While typing a line: **Backspace** takes the last character away, **Ctrl+U** the whole line. **Ctrl+Left** and **Ctrl+Right** (or Alt+B, Alt+F) move by words, and **Ctrl+Backspace** and **Ctrl+Delete** (or Alt+D) delete one - the same words as the editor's: letters, digits and `_`, with a run of punctuation a word of its own, so `/usr/bin/file.txt` stops at each part. **Ctrl+W** takes back to the blank before the word, as bash's does. In a program reading whole lines (`cat`), Ctrl+W and Ctrl+Backspace both take back to the blank. A line typed while a program runs is kept, and shows up after the program ends, at the next prompt. `stty raw 5` shows the bytes the next five keys send, as a program asking for every key gets them.

**Tab** completes more than names (K267): after `service` its subcommands (`list status stop start restart`) and then the services, after `ls -` its options, after `cd` only directories, after `$` the shell's variables. A program of your own is described in `/etc/complete/NAME`, one rule a line - `-v` an option, `1 red green` the first argument's words, `2 dirs` (or `files`, `commands`, `services`, `variables`, `none`) the second's kind, `* files` any other. The text after an option is what it does, shown beside it when Tab lists options (`wc -` and Tab twice: `-c  bytes`, `-l  lines`, `-w  words`). A word gets a note of its own by a line `WORD :: what it does`, and `packages` is the kind for the packages installed: `pkg ` and Tab twice lists `add`, `list` and `remove` with what each does, and `pkg remove ` offers what is installed. With `HIGHLIGHT=1`, a program put in `/bin` while a line is typed turns its name green at once. A subcommand has rules of its own, counted from it: `add * files` and `add -f  force` say what follows `pkg add`, and `-f` is offered there only. Tab reads quotes as the shell does - `cat 'my fi` and Tab gives `cat 'my file' ` - and a name it puts in is always taken literally: in '...' or "..." as those quotes need, and outside them in '...' if it holds a blank, a quote, `$`, a backquote, an operator or a glob character. A name with a control character (a newline, an escape) is never completed; the shell's log says how many were left out. The disks with TCC and LLVM carry descriptions for `tcc`, `clang`, `ld.lld`, `llc` and `llvm-mc`. The system's own tools are described too: `top -`, `log -`, `trace -` and `profile -` and Tab twice list their options with what each does, `debug ` offers commands, and `ping ` offers no files (it takes an address). The shell's language is sh-1's at the keyboard too: `command -v`, `type`, `set -o pipefail`, `trap CMD EXIT` (run when a terminal's shell ends), `trap CMD INT` (after Ctrl+C) and on the other signals - `TERM`, `HUP`, `USR1`, `CHLD` (a program the shell started ended) - sent with `kill -TERM %1` to a job or `kill -s HUP $$` to the shell itself, `ulimit`, `times`. Init stops a service, the shell included, with `SIGTERM` first and `SIGKILL` only 3 s later if it is still running (its service file's `stop after SECONDS` says otherwise: 0 to 30) (at most 10 s for all of them when switching off), so `trap 'write notes saved; exit' TERM` saves a file before `poweroff` ends the shell. The shell passes it on: when its session ends on `SIGTERM` (no trap, or a trap that exits), every program it started - its jobs, and the terminals, tabs and panes it opened with their shells - gets `SIGTERM` and has 2 s to end before `SIGKILL`, so a program of yours can save its work too when the machine is switched off. Closing a terminal's window, tab or pane is a hang-up: the program running in it gets `SIGHUP`, then its shell runs `trap CMD HUP` and sends `SIGHUP` to its other jobs before it ends.

**The prompt** is PS1's (K266): set it in `/.shrc`, the file the shell runs when it starts, with bash's escapes - `\w` the directory, `\W` its last name, `\u` the user, `\h` the machine, `\t` the time, `\?` the last command's status, `\$`, and `\e[...m` for colours - and, as bash's, `$VARIABLES`, `${...}`, `$(...)` and `$((...))`, expanded at each prompt, once: a directory or a variable's value holding `$(...)` is shown, never run (shell-8). A command not finished on its line (an `if` without its `fi`, an open quote, a `|` at the end) goes on at PS2's prompt, `> `. Colours as you type (K268), if `/.shrc` asks: `HIGHLIGHT=1` shows the command green if it exists and red if not (a quoted name as the shell reads it: `'ls'` is `ls`; a name made by `$` is left plain; a command named by a path, such as `./build` or `/bin/nope`, red if there is no such file or it is a directory), an argument that names a file or directory that is there underlined (`cat notes.txt`; not options, patterns, `~` or quoted words), quoted strings yellow, a quote not yet closed magenta, and the word where the line's syntax goes wrong on red (`echo a | | x`: the second `|`), with the shell's reason greyed after the line while the cursor is at its end - an unfinished line (an open `if`, a quote) is not an error, `SUGGEST=1` shows in grey the newest line from the history that starts with what you typed - **Right** takes it. `ls --color` shows directories in blue and links in cyan; `ls --color=auto` only on the screen - never into a file or a pipe (`ls | grep x` gets plain names), and not when `NO_COLOR` is set or `TERM` is `dumb` (colour-auto-1); `--color=never` overrules an earlier one. The alias below makes `ls` itself colour on the screen (an alias is never expanded inside its own text, so `ls` there is the program). All of it:

```
PS1='\e[1;32m\u@\h\e[0m:\e[1;34m\w\e[0m (\?)\$ '
HIGHLIGHT=1
SUGGEST=1
alias ls='ls --color=auto'
```

Things about the machine: `uptime`, `mem` (memory), `ps` (processes), `services` (what the shell may ask for).

## Files

The disk `make run64` attaches, `build/taaj-disk.img`, is kept from one run to the next: what you write in TheTaaJ is still there next time. It is TaajFS, TheTaaJ's own file system, which survives the power going off in the middle of a write.

| Command | What it does |
|---|---|
| `ls [DIR...]` | List a directory (this one) |
| `cat FILE...`, `wc FILE...` | Show files; count lines, words and bytes |
| `write FILE TEXT`, `append FILE TEXT` | Set a file to TEXT, or add TEXT to it |
| `mkdir DIR...` | Make directories |
| `mv FROM TO`, `cp FROM TO` | Move or rename; copy a file |
| `rm NAME...` | Remove files and empty directories |
| `rm --wipe FILE...` | Remove a file of key material and wipe its bytes, older copies too (the root's shell only) |

A name is a path from where you are (`notes`, `../plan`) or from the root (`/docs/readme`).

**What a power cut can lose.** A write is kept in the file service's memory and put on the disk together with the writes around it, at most 50 ms later (as Linux keeps writes in its page cache, for up to 5 to 30 seconds). Every program sees a write at once; only a power cut, a reset, or the file service crashing in those 50 ms loses it. What is lost is always the last writes whole, never part of one, and the disk is never left damaged: after the cut each file is as it was at one moment, so a file replaced by writing a new one and renaming it over the old is the old one or the new one, never empty. To be sure a write is on the disk, a program calls `fsync` (or `fdatasync`) on the file, `syncfs`, or `sync`, or opens the file with `O_SYNC`; each returns once it is there. A rename, a removal, a new directory or any other change to names puts everything written before it on the disk with it. Switching off with `poweroff`, `reboot`, a suspend or a hibernation puts everything on the disk first. A disk that cannot take a write is told at the next `fsync` of that file. With a file `/etc/fs-no-defer` on the disk when TheTaaJ starts, every write is on the disk when it returns, as before (slower: about 300 µs a write).

**From your own machine**, with QEMU closed:

```
T=tools/tfstool-rs/target/release/tfstool
$T ls  build/taaj-disk.img              # the root directory
$T put build/taaj-disk.img notes my.txt # copy my.txt in, as "notes"
$T get build/taaj-disk.img notes        # print a file
```

## What a program may touch

A program you start by name can open **no files at all**: it gets its arguments, the keyboard and the screen, and nothing else. You decide what more it gets:

| Line | The program may |
|---|---|
| `mine notes` | open no files (`fopen` fails: "this program was not given the files") |
| `with readonly mine notes` | read every file, change none |
| `with files mine notes` | read and change files |
| `with programs mine` | that, and start programs of its own (`make`, a compiler driver) |

All three also see `/system`, the system's packages, which nothing can change: a compiler finds the C library there.

`mine < notes > out` needs none of them: the shell opened those two files and handed them over. This is TheTaaJ's way all through - a program reaches only what it was given (journal entries on *capabilities*).

## Programs on the disk

| Program | What it does |
|---|---|
| `ls`, `cat`, `wc`, `write`, `append`, `mkdir`, `mv`, `cp`, `rm` | Files (above) |
| `yes [TEXT]` | Prints TEXT (`y`) for ever - try `yes \| wc`, then Ctrl+C |
| `primes` | Counts primes; it uses the heap |
| `edit [FILE]` | A text editor in a window (below); with no FILE, files only through the file chooser |
| `counter` | A window with a count and two buttons |
| `ping`, `netinfo`, `httpd`, `udpecho`, `udpsend`, `tcpecho`, `tcpsend` | The network (below) |
| `chello`, `cwords`, `cprimes`, `cask`, `cfloat`, ... | C programs (`libc/programs/`) |
| `forever [spin\|yield\|sleep\|wait]` | Never ends, in the way you choose: for trying Ctrl+C and `kill` |
| `log [-n LINES \| -a] [-l LEVEL] [-s WRITER] [-b]` | The system log (below) |
| `top [-n TIMES] [-d SECONDS]` | The processes, refreshed: each one's CPU (the busiest first), memory, threads and handles; Ctrl+C ends it |
| `trace [-s SECONDS] [-e EVENTS]` | What the kernel does for a while - system calls, messages, switches, page faults, interrupts - counted by kind, CPU and process, and the last events |
| `profile [-s SECONDS] [-n PLACES] [-p PROGRAM] [-r]` | Where the CPUs spend their time, for a while (5 s): by program, the kernel's time by the program it served, and the busiest places - the kernel's functions by name, programs' addresses; `-p fs` only one program's places, `-r` every sample's address too, for `tools/profile-names.py` on the host to name with a linker map. Only timer samples are recorded, so what it measures runs at its usual speed |
| `debug PROGRAM [ARGUMENTS]` | A small debugger: starts the program, then `stop`, `wait`, `cont`, `regs`, `x ADDR [N]` (its memory), `w ADDR BYTE...`, `break ADDR` or `break pc`, `kill`, `quit` |

## Windows

`counter &` opens a window beside the terminal, with the keyboard's focus. Click `+1`, or type `+` while it has the focus; click the terminal to give the focus back to it. Drag a window by its title bar; close it with the box at its right end, or put it away with the box beside that. The band at the top has a button for every window: click one to bring its window to the front, or back if it was put away; click the front window's button to put it away. Drag a window's bottom-right corner to make it bigger or smaller: it takes its new size when you let go (a terminal then has more or fewer rows and columns; `stty size` says how many). Every window is an ordinary program that draws into memory it shares with the display. A mouse moved fast goes further than one moved slowly: `display accel 0` (one pixel a count) to `3` (the fastest).

Text is UTF-8 everywhere, in every language (K117): the terminal, the editor and the applications show accented letters, Greek, Cyrillic, Armenian, Georgian, Hebrew and Arabic (right to left, Arabic's letters joined), box drawing and many symbols from the DejaVu fonts TheTaaJ carries; and Chinese, Japanese, Korean, Thai and nine Indian scripts (Devanagari, Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam - their syllables shaped, as a printed book has them) from the Noto fonts in `/fonts` on the disk, read the first time a character needs one. A Chinese character takes two of the terminal's cells; an accent or a vowel sign goes with the letter before it. In the editor the arrows move over a whole letter with its signs; Backspace takes off one character (the last sign first), Delete a whole letter. A character no font has shows as an empty box - as does Chinese or an Indian script in a notification, which the display draws without the disk's fonts.

**The terminal** speaks the part of xterm's control codes a full-screen program needs (K269): it moves the cursor, clears, scrolls a region, keeps an alternate screen, and shows bold, italic, underlined and inverse text in the 16, 256 or 24-bit colours a program asks for - `printf "\033[1;31mred\033[0m\n"` at the prompt. The list is [docs/terminal.md](terminal.md). What scrolled off the top is kept, the last 1000 lines (K270): **Shift+Page Up** and **Shift+Page Down** read it a page at a time, the **wheel** three lines a click; typing goes back to the bottom. It is kept even if the terminal crashes.

**Zoom and search** (K272, K274): **Ctrl+=** and **Ctrl+-** draw the terminal in DejaVu Sans Mono at a bigger or smaller size, **Ctrl+0** goes back to the bitmap font. The zoom is kept (the setting `terminal.zoom`), so the terminal starts as it was left; so are its tabs and panes (Ctrl+Shift+T, D, E; the setting `terminal.layout`), each opened again with a new shell. **Ctrl+Shift+F** finds text in the screen and the history (Enter for the next one back, Escape to close). **Ctrl+click** a path to open it - a directory in the file manager, a picture in the viewer, anything else in the editor - or an address to copy it (there is no browser yet).

**The panel**, the band at the top: the **start button** (TheTaaJ's name, at the left) opens the menu of programs - a search line (type to find a program by its name or its command), then each program with its icon, grouped (the system's own, then tools, pictures, sound and video, the internet, then the packages' entries); the pointer lights the entry under it. Programs that are optional - Editor, Pictures, Paint, the players, the web browser, the word processor (WordGrinder), Documents (`docread`), the spreadsheet (`sc`), Mail, the 3D demo - are in it only when they are installed (the first shell looks for them as it starts, where it would find them when typed, and tells the desktop; a package in use under `/system/bin` counts at once). The console ones - WordGrinder, Documents, the spreadsheet, Mail - open in a new terminal of their own, as `terminal --run NAME` typed would; when the program ends, that terminal's shell stays for more (`exit` closes it). Beside the start button, the task bar: a button for every window, with its program's icon, the one with the keys lit and underlined. The clock (UTC) at the right end: point at it, or click it, for the date. On a machine with a battery, the battery left of the clock: drawn filled to its charge, with a bolt through it while it charges, then the charge (`80%`) and `AC` while on the mains; at 10% or less on the battery it turns red with `LOW`, and a notification says "Battery low" once (the screen reader says it) - again only after it was charged above 10% or plugged in and out, or when the desktop starts again (after a sleep, for one). A machine without a battery shows nothing there. No window covers the panel. The box between a window's minimise and close boxes **maximises** it - again puts it back.

**The desktop's icons**, down its left side: Terminal, Files, Editor, Calculator, Settings, the web browser, the word processor and Pictures - those installed. Double-click one to start it. With the keys: **Super+D** chooses the first; the arrows (or Home and End) move between them, Enter or Space starts the chosen one, a letter goes to the next whose name starts with it, Escape lets go. The terminal opens beside them, 80 by 24 characters at most, not over the whole desk; its close box puts it away (to the task bar) rather than ending the system's shell.

**Switching off, restarting, sleeping, locking** (desktop-basics-1): the foot of the panel's menu is the power group - **Lock** (as Ctrl+Alt+L), **Sleep** (only on a machine that can suspend), **Restart** and **Shut down**. Restart and Shut down ask first, saying how many windows are open and that what is not saved in them is lost: **Enter** (or the focused button) goes ahead, **Escape**, **Cancel** or a click beside the question keeps working; Tab and the arrows move between the two buttons, and the screen reader says the question. They are the shell's own `reboot`, `poweroff` and `suspend`, asked of the terminal's shell - the desktop has no power of its own. There is no logging off: the run disk has one user.

**The desk's own menu** (desktop-basics-1): the **right button** on the bare desk (not on a window or an icon) - or the **Menu key**, or **Shift+F10**, when no window has the keys or the icons are chosen - opens **Change wallpaper...** (the Settings window), **Settings**, **Open terminal** and **Arrange icons by name** (then **as installed**: back to the menu's order; kept in `desktop.icon-order`). The arrows and Enter choose, a letter goes to its row, **Escape** or a click outside closes it.

**A picture as the wallpaper** (desktop-basics-1): **Settings**, the row **Desktop**, **Wallpaper**: **Drawn** (the gradient, the default) or one of the samples, and how it is laid - **Fill** (as big as the desk needs, the middle shown: the default), **Fit** (all of it, the drawn wallpaper round it) or **Centre** (its own size). Any PNG or JPEG: `wallpaper /Samples/Pictures/dusk.png` in the terminal (`wallpaper PATH fit`, `wallpaper drawn`; `wallpaper` alone shows the kept one again). It is kept in `desktop.wallpaper` and `desktop.wallpaper-fit`, so it is the wallpaper at the next start too. The picture is read by the `wallpaper` program, never by the desktop: one it cannot read - not there, too big (16 MB, 8192 pixels a side, 16 million pixels), not a picture, more than 30 seconds' work - leaves the drawn one, and says why in its log. The kept picture is shown only from the public places - `/Samples/Pictures` and `/system/share/wallpapers` - or from the wallpaper's store, `/var/wallpaper`: a picture of your own (`wallpaper ~/sea.jpg`) is copied there by the shell, with your rights, once it decodes, and the setting names the copy (the `wallpaper` program, which decodes, may change no file). `wallpaper PATH` waits while the copy is checked - up to 30 seconds for a big picture. /var and /var/wallpaper must stay writable by their owner only. A setting naming any other file (`setting set desktop.wallpaper=...`) is refused, and the drawn wallpaper shown - whoever may change settings cannot have the desktop show a file they may not read. `view`'s `w` still sets a picture for this session only.

**Samples** (desktop-basics-1): the run disk has pictures, music and a short film in `/Samples` - `Pictures` (hills.png, dusk.png, taaj.png, mosaic.jpg), `Music` (chimes.wav, steps.wav) and `Videos` (bounce.avi), made by `tools/make-samples.py`, about 1.7 MB. The desktop's **Samples** icon (and the menu's entry) opens the folder in Files; a file opened there (Enter, or a click on the chosen row) is shown by its program - a picture in `view`, a sound in `player`, a film in `video`.

**The windows' and the panel's lettering** is chosen in **Settings**, the row **Font**: **pixel** (the default, the system's own 5x8 letters, doubled) or **TrueType** (the built-in DejaVu Sans Mono, smooth); the row says which is kept. It is the setting `desktop.chrome-font` (`bitmap` or `truetype`), which the shell can set too - `setting set desktop.chrome-font truetype`, seen at once. The terminal's own text is not changed by it (Ctrl+= above).

| Keys | What they do |
|---|---|
| Alt+Tab | The next window, on top, with the keys (brought back if put away) |
| Alt+F4, Alt+F9, Alt+F10 | Close, put away, maximise the window with the keys |
| Alt+F7, Alt+F8 | Move, or resize, the window with the keys by the arrows (16 pixels a press); Enter leaves it there, Escape puts it back |
| Ctrl+Escape, then 1 to 9 | The menu, and a program from it; Escape closes it |
| Super+D | The desktop's icons: the arrows choose, Enter starts, Escape leaves them |
| **Ctrl+Alt+Delete** | The system's own screen - always the system, whatever has the keys: L locks the screen (the first time, choose a passphrase, twice); only the passphrase opens it again |
| Ctrl+Alt+L | Lock now |
| Menu key, Shift+F10 | The desk's own menu (no window has the keys, or the icons are chosen) |

**Before the machine sleeps** - `suspend` typed, Sleep chosen, the lid closed or the power button pressed, as `lid` and `setting set power.button` choose - the screen locks first, and is drawn locked before the machine goes to sleep, so that waking it shows the lock, never the windows: the passphrase (or, in a user's session, the user's password) opens it. The machine waits for the desktop's lock at most `power.suspend-wait` (2 s unless set), then sleeps anyway. The lock needs something to open it: with no passphrase chosen (Ctrl+Alt+Delete, then L) and nobody logged in - a fresh run disk - the screen is not locked and the machine sleeps as it is (the log says so). Hibernating does not lock the screen: its image opens only at the log-in.

**Applications** (also in the panel's menu): `calc`, a calculator - type a sum and Enter, or press its buttons; `fileman [DIR]`, the files - Enter goes into a directory or opens a file in its program (a picture in `view`, a sound in `player`, a film in `video`, anything else in `edit`), Backspace back, a picture or a text shows beside the list, Delete (or the right button's menu) removes a file after asking, each entry with its icon (a folder, a picture, a file); `view FILE`, a PNG or JPEG picture - `+` at its own size and the arrows to move round it, `-` to fit it again; `view` alone asks the file chooser for the picture (and `o` for another); `settings`, the pointer's speed, high contrast, the theme, the text, the windows' font (pixel or TrueType), the magnifier and the keyboard's layout. Tab moves between their buttons and fields, Enter presses.

`notify TEXT` shows a notification at the screen's top right for a few seconds. `display contrast on` (or `off`) draws the frames, the panel, the menu and the programs' windows in black, white and yellow (the terminal's text stays its pale grey-blue, on black); `display zoom 2` (or `3`, `1` for none) magnifies the desktop round the pointer. `display reader on` (or Ctrl+Alt+S, at any time - at the lock screen too) turns on the screen reader: a small voice of TheTaaJ's own says the window that gets the focus, the menu and its entries, the system's screen, notifications, and what the terminal shows once its output pauses (the editor: the line moved to, the character typed or moved over). It needs a sound card; `display reader off`, or Ctrl+Alt+S again, turns it off. Its voice, and `say`'s, follow the settings `speech.rate` (25 to 400, 130 normal), `speech.pitch` (50 to 300 Hz) and `speech.volume` (20 to 100: never silent) - `setting set speech.rate 200` is heard at the next phrase. The settings window's "Voice" page (beside "Volume and mute") sets the same three with buttons.

`terminal` opens another terminal, in a window of its own, with a shell of its own: run a program in one while you work in the other. Click a terminal to type in it. `exit`, or its close box, ends it.

**`edit [FILE]`** (or `edit +LINE[:COLUMN] FILE`, or `edit FILE:LINE[:COLUMN]` as compilers and grep write a place: opened there) - a text editor in a window, 76 by 23 characters under a menu bar (File, Edit, Search: F10 or a click opens it, the arrows move in it and between its menus, Enter chooses, Escape closes). With no FILE it starts empty and never touches your files itself: every file it opens or saves is one you pick in the file chooser's window, which gives it that file and nothing else. A text opened or saved that way is saved through the chooser again at each Ctrl+S:

| Key | What it does |
|---|---|
| characters, Enter, Tab | Typed at the cursor |
| Backspace, Delete | Remove before, or under, the cursor |
| arrows, Home, End, Page Up, Page Down | Move; Home goes to the line's text after its indentation, and pressed again to the line's start |
| Ctrl+Left, Ctrl+Right | Move by words (letters, digits and `_`; a run of punctuation is a word of its own); with Shift, select |
| Ctrl+Backspace, Ctrl+Delete | Delete the word before or after the cursor - one Ctrl+Z each. Delete in a line's leading spaces takes out up to the next stop |
| Alt+Up, Alt+Down | Move the line, or the selected lines, up or down - the cursor and the selection go with them; Alt+Shift+Down copies them below (Alt+Shift+Up the same, the cursor staying on the first). One Ctrl+Z each |
| Shift with a move, or a drag | Select; Ctrl+A selects everything, Escape drops the selection |
| Ctrl+Shift+C, Ctrl+Shift+X, Ctrl+Shift+V | Copy, cut, paste (between windows too) |
| Enter, Tab, Shift+Tab | A new line keeps the indentation of the one it was made from; Tab over several selected lines moves each a stop in (4 spaces; empty lines left), Shift+Tab moves the line or the selected lines a stop out - one Ctrl+Z each. Backspace in a line's leading spaces takes out back to the stop before |
| Ctrl+Z, Ctrl+Y | Undo, redo |
| Ctrl+F, then Ctrl+N | Find (asked in a dialog: type, then Enter or OK), find the next |
| Ctrl+L | Go to a line (asked in a dialog) |
| Ctrl+R | Replace: what, then with what (each asked in a dialog); then at each match, Replace (Enter), Stop (Escape) or All - all of them at once, one Ctrl+Z. A match is within a line, and whole letters: "e" is not found in an é written as e and its accent. Find and replace are smart about case: typed all in lower case they match any case ("taaj" finds TaaJ); with a capital, exactly |
| Ctrl+T (while asked what to find or replace) | A pattern instead of text, and back (the question says "find pattern:" / "replace pattern:"): `.` `[a-z]` `[^...]` `[[:digit:]]` (ASCII) `\d \w \s` (any script's digits, letters, spaces) `\p{Greek}` `\p{Lu}` `\P{L}` (Unicode scripts and categories) `^ $ \b` `( )` `(?: )` `|` `* + ? {m,n}` (lazy with a `?` after); in the replacement `\1`..`\9` are the groups, `\0` the whole match. Matched in linear time, and a Find or Replace All that would take more than about half a second stops with "pattern too slow on this text: nothing changed", so no pattern can hang the editor; back-references in a pattern are refused. Empty matches are passed over |
| Ctrl+W | Long lines wrapped onto the rows below, or cut at the window's edge |
| Ctrl+S | Save: to FILE (written beside it, then renamed over it, so a crash never leaves half a file; a symbolic link is followed and stays, and the file's mode and attributes are kept), or through the file chooser |
| Ctrl+O | Open another file, picked in the file chooser (twice, if there are unsaved changes) |
| File, Save as... | Save under a name picked in the file chooser |
| Ctrl+Q | Quit (twice, if there are unsaved changes) |

## Writing a program on TheTaaJ

TheTaaJ compiles C itself. The disk has TCC (a small C compiler), TheTaaJ's C library and its headers, `make`, and the sources of the C programs.

```
edit hello.c                 (write the program; Ctrl+S, Ctrl+Q)
tcc hello.c -o hello
hello
```

and with `make`, for a program of several files:

```
cd /src/libc/programs
with programs make
```

`source /src/build` rebuilds the whole C library and its programs on TheTaaJ, with TCC.

**Clang and LLVM** run on TheTaaJ too, but are big: they go on a disk of their own. On your machine, `make llvm-put` builds them and puts them on `build/llvm-disk.img` (the first time takes many minutes); then `make run64 RUN_DISK=build/llvm-disk.img`. With the `libc` and `libc-dev` packages in use (the run disk has them), clang needs no options, and no `with`: `clang hello.c -o hello` makes a program as TheTaaJ's own build makes them ([shared libraries](shared-libraries.md), 5c). `clang`, `ld.lld` and `llvm-ar` are in `/bin` and signed, so each runs by name with what its manifest gives it (`user/manifests/clang.manifest`): the files, `/tmp`, `/dev`, `/system` (the headers and libraries), and for clang the right to start `ld.lld`. `llvm-ar rcs libmine.a a.o b.o` makes a library. `llc`, `llvm-mc` and `llvm-tblgen` are in `/bin` and signed too, and get the files, `/tmp` and `/dev` (`llc -O2 x.ll -o x.s`, `llvm-mc -filetype=obj x.s -o x.o`). In a user's session a tool gets only those of its names the session has.

**Rust and cargo** run on TheTaaJ as well (rustc and cargo 1.100.0, x86_64 and AArch64), with no network: crates come from a local mirror on the disk. On your machine, `python3 tools/cargo-mirror.py MIRROR CRATE_DIR...` makes one from crates' sources (the release's `host-tools/rustc-1.100.0/vendor/NAME-VERSION`, or your own); put it on the disk, say as `/lib/crates`, and tell cargo in `/.cargo/config.toml` (cargo's home there):

```
[source.crates-io]
replace-with = "mirror"
[source.mirror]
local-registry = "/lib/crates"
```

Then a project whose `Cargo.toml` only names its dependencies (`itoa = "1"`) builds with `with programs cargo build`, as anywhere else. `make cargo64-mirror-test` shows the whole of it, the linker lines for that file included. Not yet: crates that need proc-macros (serde's derive), and crates.io itself.

**On your own machine**, building with clang for TheTaaJ and putting the program on the disk: see [Writing a C program for TheTaaJ](c-programs.md) - `make cput C=mine`, then `mine` at the prompt.

## The network

`make run64` gives TheTaaJ a network card on QEMU's own small network, which needs nothing from your machine: TheTaaJ is 10.0.2.15, the way out is 10.0.2.2.

| Line | What it does |
|---|---|
| `netinfo` | This machine's address, what the network service has counted, each interface and the routing table |
| `route` | Change the routing table: `route add 172.16.0.0/12 via 10.0.2.2`, `route del 172.16.0.0/12`, `route default 10.0.2.2` (or `none`, or `dhcp` for the lease's) |
| `ping 10.0.2.2` | Is the gateway there? (`ping ADDRESS COUNT BYTES`) |
| `httpd` | A web server for the files under `/www` |

QEMU's network lets nothing in from outside unless asked. To see `httpd`'s pages in your own browser, start TheTaaJ with a door from your port 8080 to TheTaaJ's 80:

```
make run64 RUN_NET="-netdev user,id=n0,hostfwd=tcp::8080-:80 -device virtio-net-pci,netdev=n0"
```

then `httpd` at TheTaaJ's prompt, and open `http://localhost:8080` on your machine.

## When something goes wrong

Every driver and service is an ordinary program, watched by `init`. One that crashes or stops answering is started again, and the kernel's log says so (`[init] fs ended ... - restarting it`). You can try it: **F12** crashes the keyboard driver, **F11** makes it hang - typing comes back by itself a moment later. `display stall 5` makes the screen freeze for five seconds, the same way; `fs stall 5` and `disk stall 5` the file service and the disk driver.

A program that does something it must not - reads memory it was not given, writes to its own code - is ended, and the log says why; the rest of the system goes on. It leaves a crash report: what it did, its registers, the addresses on its stack that point into its code, its memory, and the last lines it printed - in the system log (`log -s NAME`) and in a file of its own in `/var/log/crashes`, the newest also as `/var/log/crashes/latest`. If the kernel itself stops, its last words are in the system log after the next warm restart (`log -s crash`).

**Debugging the kernel with gdb.** A kernel built with the `gdb-stub` feature (`cargo build --release --features gdb-stub` in `kernel/kernel64`) waits for gdb at boot on COM2, the second serial port, and stops for it at its breakpoints, steps and panics until gdb detaches. On a real PC, connect COM2 to another machine with a serial cable and `target remote /dev/ttyS0` (or the USB adapter's device) in gdb, with the kernel's ELF file for its symbols. In QEMU, `-serial ... -serial tcp:127.0.0.1:1234,server=on,wait=off` and `target remote 127.0.0.1:1234`.

**The system log.** Everything the kernel and the programs write to the debug log is also kept on the disk, in `/var/log/system.log` (by the `logd` service): a line each, with the time, who wrote it and a level - `info`, `warn` (something went wrong and was dealt with: a driver restarted), `error` (something failed), `crit` (the system stopped). It is kept across a switch-off; at 1 MiB it becomes `system.log.1` and a new one begins. `log` shows the last 20 lines; `log -l warn` only what went wrong, `log -s fs` only what `fs` wrote (`kernel` for the kernel's), `log -b` only since the last start, `log -a` all of it.

## More

- [The journal](journal/README.md): how every part was built, step by step, with what went wrong.
- [Writing a C program for TheTaaJ](c-programs.md).
- `make test64` checks all of the above, and much more, automatically.
