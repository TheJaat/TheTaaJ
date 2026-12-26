# 11. The Shell, the Terminal and the Tools

This chapter is about the text world of TheTaaJ: the console that turns bytes into characters on the screen, the terminal program that owns that console, the shell that reads what you type and runs programs, the small POSIX shell `sh` that scripts and `make` use, and the everyday tools (`grep`, `sed`, `awk`, `tar` and the rest) that make the system usable day to day. It follows the path of one key: from the keyboard driver, through the terminal's line discipline, to the shell, into a program's standard input, and back out as text on the screen.

Read [chapter 07](07-ipc-and-capabilities.md) first: everything here is built from channels and handles, and the shell's powers are capabilities. [Chapter 06](06-processes-and-system-calls.md) explains how a program is started and what it is handed at start, and [chapter 08](08-services-and-supervision.md) explains `init`, which starts every program the shell asks for. The pixels, windows and keyboard layouts under the terminal are in [chapter 15](15-graphics-desktop-and-input.md); the C library that `sh`, `less` and the tools are written against is in [chapter 12](12-the-c-library.md).

A note on history. The text world was built in many small steps over the life of the project, and several of them were later replaced. The console was first drawn by the display service, then moved to a program of its own (`term`). The shell first had its own small parser, then adopted the full POSIX language of `sh`. The shell first edited the typed line itself, then gave that job to the terminal, then took the prompt's line back with a real line editor. Each section below describes the code as it is now and says briefly how it got there.

---

## 1. The text console: a grid of characters, drawn in ring 3

### The idea

A **framebuffer** is a block of memory whose bytes are the pixels on the screen. To show text, something must turn each character into a small picture of it, a **glyph**, and copy that picture into the framebuffer. A **bitmap font** stores each glyph as a grid of on and off dots.

A **text console** sits between a program that writes bytes and the pixels. It keeps a **grid of character cells**: a fixed number of columns and rows, each cell holding one character. It has a **cursor**: the cell where the next character goes. It understands a few **control codes**, bytes below 0x20 that are not characters but instructions, inherited from teleprinters:

| Byte | Name | What a console does |
|---|---|---|
| 0x0A | line feed, `\n` | move to the next row (scroll if at the bottom) |
| 0x0D | carriage return, `\r` | move to column 0 |
| 0x08 | backspace | move one cell left, without erasing |
| 0x09 | tab | move to the next multiple of 8 columns |
| 0x0C | form feed | clear the screen, cursor to the top left |

Two problems decide how fast a console is. The first is **how much to redraw**. Redrawing the whole screen for every character is simple and very slow. Remembering what changed, the **damage**, and redrawing only that, is the usual answer. The second is **what to do when the writer is faster than the screen**. If text is thrown away, the screen has holes. If the writer is made to wait, the screen sets the pace. Slowing the fast side down to the speed of the slow side is called **backpressure**.

A console also has to decide **where it runs**. Many kernels draw the console themselves, because it is useful when everything else has failed. A microkernel moves it out, so that a bug in drawing code is the crash of one restartable program, not of the kernel.

### An analogy

The grid is a sheet of squared paper on which one person writes one letter per square, from left to right. The cursor is the pencil. A line feed moves the pencil down a row; when the sheet is full, the top row is cut off and a fresh row is glued to the bottom (scrolling). The damage list is the person telling the painter "I changed squares (3, 5) and (4, 5)", so the painter repaints two squares instead of the whole wall. The analogy stops being accurate with backspace: a pencil that moves back still leaves the old letter until something is written over it, which is exactly why the shell erases with "backspace, space, backspace".

### How TheTaaJ does it

In the beginning the kernel painted the screen. Journal entry 11 moved that out: the kernel wraps the framebuffer in a **device memory object** (a handle to fixed physical pages, see [chapter 04](04-memory.md)) and gives it to `init`, which hands it to a ring-3 service. Since entry 175 the console itself lives in its own program, `term`, which draws into a window like any other program (section 10). The logic of the console is a separate crate, `console`, with no hardware in it, tested on the host.

**The font is checked at build time.** TheTaaJ draws its own 5x8 font in a text file, `console/src/font.txt`, where each glyph is drawn with `#` and `.`. A line of it looks like this:

```
A .###. #...# #...# ##### #...# #...# #...# .....
```

The file is turned into bits by a `const fn`, a function that the Rust compiler itself can run while compiling:

`console/src/lib.rs:30-64`
```rust
    const SOURCE: &[u8] = include_bytes!("font.txt");
    const LINE: usize = 2 + 8 * (WIDTH + 1); // "c " + 8 rows of 5 and a separator

    /// Bits for 0x20..=0x7E. In each row, bit 4 is the leftmost pixel.
    static GLYPHS: [[u8; HEIGHT]; 95] = parse();

    /// Reads font.txt at compile time. A malformed line, or one out of
    /// order, stops the build rather than drawing garbage.
    const fn parse() -> [[u8; HEIGHT]; 95] {
        assert!(SOURCE.len() == 95 * LINE, "font.txt: 95 lines of 49 characters");
        let mut glyphs = [[0u8; HEIGHT]; 95];
        let mut g = 0;
        while g < 95 {
            let line = g * LINE;
            assert!(SOURCE[line] == 0x20 + g as u8, "font.txt: characters out of order");
            let mut row = 0;
            while row < HEIGHT {
                let mut bits = 0u8;
                let mut x = 0;
                while x < WIDTH {
                    bits <<= 1;
                    match SOURCE[line + 2 + row * (WIDTH + 1) + x] {
                        b'#' => bits |= 1,
                        b'.' => {}
                        _ => panic!("font.txt: pixels are '#' or '.'"),
                    }
                    x += 1;
                }
                glyphs[g][row] = bits;
                row += 1;
            }
            g += 1;
        }
        glyphs
    }
```

Rust notes for this snippet:

- `include_bytes!` is a **macro** (the `!` marks it) that pastes the bytes of a file into the program as a `&[u8]`, a borrowed slice of bytes.
- `static GLYPHS: ... = parse();` asks the compiler to compute the table. Because `parse` is a `const fn`, the work happens at compile time, and an `assert!` or `panic!` inside it becomes a **compile error**. A broken font cannot be shipped, because there is no font parser at run time at all.
- `const fn` bodies may not use `for` loops over iterators (they were not allowed in constant evaluation), which is why the code counts with `while` and an index.
- `[[u8; HEIGHT]; 95]` is an array of 95 arrays of 8 bytes: one byte per row of a glyph, 5 bits used.

This font covers printable ASCII only. Since entries 117 and 228 (see [chapter 15](15-graphics-desktop-and-input.md)) the terminal also draws other scripts from TrueType fonts; the grid then holds any Unicode character.

**The grid reports damage through a callback.** The grid's main operation takes one byte and a closure to call for each change:

`console/src/lib.rs:83-90`
```rust
/// What a write changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Damage {
    /// One cell now holds `character`.
    Cell { column: usize, row: usize, character: char },
    /// Everything moved (a scroll) or went (a clear): redraw it all.
    Scrolled,
}
```

An `enum` in Rust is a type that is one of several **variants**, and each variant can carry its own data: `Damage::Cell` carries a position and a character, `Damage::Scrolled` carries nothing. `#[derive(...)]` asks the compiler to write the code for copying, comparing and printing it.

The control codes are a `match` on the byte:

`console/src/lib.rs:331-343`
```rust
        match byte {
            b'\n' => self.newline(damage),
            b'\r' => self.column = 0,
            0x0C => {
                // Form feed: a new page - clear, cursor home.
                for row in &mut self.cells[..self.rows] {
                    *row = [BLANK; MAX_COLUMNS];
                }
                self.collect();
                (self.column, self.row) = (0, 0);
                damage(Damage::Scrolled);
            }
            0x08 => self.column = self.column.saturating_sub(1),
```

`saturating_sub(1)` subtracts but stops at 0 instead of wrapping around: a backspace in column 0 stays in column 0. The `clear` command of the shell simply prints a form feed (0x0C), the same convention as real terminals.

Before the match, `write` gathers UTF-8: a byte from 0xC2 to 0xF4 starts a multi-byte character, the following continuation bytes are collected, and the finished character is put in one cell (or two, for a wide Chinese character; zero for a combining mark, which joins the cell before it). Each cell is a `u32` holding a character number. The largest grid is `MAX_COLUMNS` 320 by `MAX_ROWS` 120.

**Drawing only what differs.** Journal entry 19 measured `cat` of a 270 KB file: more than 10 seconds. The console redrew the whole screen at every scroll, and every line at the bottom is a scroll. The fix was to keep a second copy of the grid: not what the screen *should* show, but what it *does* show. Drawing is then one rule, "bring the second in line with the first". Today this lives in `term`:

`user/src/bin/term.rs:330-368`
```rust
fn sync(surface: &mut Surface, place: &Place, colours: &Colours, grid: &Grid, shown: &mut Shown, selection: &Selection) -> Rect {
    let (columns, rows) = grid.size();
    let cursor = grid.cursor();
    let mut changed = Rect::default();
    for row in 0..rows {
        // ...
        shown.rows[row] = 0;
        for column in 0..columns {
            let c = grid.at(column, row);
            let here = (column, row);
            // A cell is stale if its character changed, or if the
            // cursor arrived or left, or the selection did (K120).
            let selected = selection.contains(column, row);
            if shown.cells[row][column] != c as u32 || (here == cursor) != (here == shown.cursor) || shown.selected[row][column] != selected {
                cell(surface, place, colours, column, row, c, here == cursor, selected);
                shown.cells[row][column] = c as u32;
                shown.selected[row][column] = selected;
                let (x, y) = (place.pad + column * place.cell_width, place.pad + row * place.cell_height);
                changed = changed.union(&Rect::new(x as i32, y as i32, place.cell_width as u32, place.cell_height as u32));
            }
        }
    }
    shown.cursor = cursor;
    changed
}
```

(The skipped lines draw a row that holds text beyond ASCII as a whole, so that it can be shaped; see [chapter 15](15-graphics-desktop-and-input.md).)

Comparing two numbers is thousands of times cheaper than painting a cell's pixels. A scroll moves every line up, but most of a line of ordinary output is blank before and after, and a blank cell that stays blank is not touched. The function also returns `changed`, the smallest rectangle that holds every repainted cell: the **damage rectangle** that `term` reports to the window server, which then copies only that part to the screen.

The journal points out a second benefit: this replaced three separate pieces of logic (changed cells, scrolls, the moving cursor) with one comparison, so there is no longer any way to "forget" to redraw something after a scroll.

Rust notes: `&mut Surface` is a **mutable borrow**: `sync` may change the pixels, and while it runs nothing else may touch them. `&Grid` is a shared borrow: `sync` may only read the grid. The compiler checks both at compile time.

**Taking all the text first.** The second waste was drawing after every message. Entry 19 added a wait with a deadline to the kernel, `object_wait_until` (a deadline of "now" asks "is anything ready?" without waiting), and the display loop became: take messages while more are waiting (up to a batch of 64), then draw once. Lines that scroll past between two frames are never drawn at all, as on any terminal.

**Backpressure, with a limit.** When the screen's queue (a channel holds 32 messages) is full, the program printing is made to wait, so no text is lost. But a display that has died must not hang every program that prints. The runtime's writer waits at most a second, then drops the message and remembers that this display is stalled:

`user/src/lib.rs:404-437`
```rust
pub fn write_to_display(channel: Handle, bytes: &[u8]) {
    use core::sync::atomic::AtomicBool;
    /// Ticks to wait for room before giving up on a message.
    const PATIENCE: u64 = 100;
    static STALLED: AtomicBool = AtomicBool::new(false);

    let mut message = [0u8; 256];
    for chunk in bytes.chunks(message.len() - 1) {
        message[0] = abi::display::TEXT;
        message[1..=chunk.len()].copy_from_slice(chunk);
        let started = ticks();
        loop {
            match send(channel, &message[..=chunk.len()], &[]) {
                Err(Error::QueueFull) if ticks() - started < PATIENCE && !STALLED.load(Ordering::Relaxed) => {
                    // Woken when the display takes a message (K64); a
                    // wait that ends with no room is the patience gone.
                    if !wait_writable(channel, Some(started + PATIENCE)).unwrap_or(false) {
                        STALLED.store(true, Ordering::Relaxed);
                        break; // dropped
                    }
                }
                Err(Error::QueueFull) => {
                    STALLED.store(true, Ordering::Relaxed);
                    break; // dropped
                }
                Ok(()) => {
                    STALLED.store(false, Ordering::Relaxed);
                    break;
                }
                Err(_) => break, // no display at all
            }
        }
    }
}
```

Each message is the byte `TEXT` followed by up to 255 bytes of text. A tick is 10 ms, so `PATIENCE` of 100 ticks is one second. The first version (entry 19) gave up the CPU with `yield_now` while waiting; the current one sleeps until the channel has room (`wait_writable`, added later with a "wait for room" kernel feature). `AtomicBool` is a boolean that several threads may read and write safely; `Ordering::Relaxed` says no other memory needs to be ordered around it.

**The slow part was not the drawing.** Entry 19's most useful finding was a measurement. After the drawing was fixed, `cat big` still took 4.1 s, and only about 1 s of that was painting. The other three seconds were the copy of every printed byte to the kernel's debug log on the serial line, written one byte at a time with interrupts off. The kernel now puts program output in a 64 KiB ring that the idle thread drains (see [chapter 18](18-observability-and-debugging.md)). The result:

| | Before | After |
|---|---|---|
| `cat big` (270 KB, 3,500 lines) | not finished after 10 s | 1.82 s |
| `ls` | 0.07 s | 0.02 s |

**The layout derives from one number.** Entry 20 is a one-line fix that shows a design rule. The title band had been left a third of the way down the screen from the days of a splash screen, and the console got only 20 rows. Moving the band to the top was one line, because the console's top and its row count were *derived* from the band, not written down twice: the console went to 33 rows. The only other place that had to change was the screenshot test, which had the old picture written into it.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the console runs | Ring 3: first the display service, since entry 175 its own program `term` | In the kernel: a drawing bug (an off-by-one past a row) corrupts the kernel instead of crashing one restartable process (entry 11) |
| The font | Drawn in a text file, compiled to bits by a `const fn` | Parsed at run time: a broken font could ship; here it fails the build (entry 11) |
| How to redraw | Compare the grid with a copy of what is shown; draw the difference | Track changed cells, scrolls and the cursor separately: three pieces of logic, and a scroll repainted every cell (entry 19) |
| When to redraw | After taking every waiting message, at most 64 | After every message: the screen is wrong again a microsecond later (entry 19) |
| A full screen queue | The writer waits, up to a second, then drops and marks the display stalled | Drop at once: a file shown with holes in it. Wait for ever: a hung display hangs every program (entry 19) |
| The background behind a cell | A function of the row (entry 11), later a plain colour | A saved copy of the background: memory, and one more thing to keep in step |

### See it work

- **Host, a few seconds:** `cd console && cargo test` runs the grid's and the font's tests: `test result: ok. 16 passed`.
- **TheTaaJ:** `make run64`. The terminal window shows the prompt. Type `abc`, Backspace twice, `xy`: the line reads `axy` (entry 11's check). `clear` empties the window. `time cat long` scrolls 300 lines and says `took N.NN s`.
- **Automated:** `make boot64-test` `cat`s a 300-line file and checks that the last line, `line 300 of 300`, reached the log (nothing lost under backpressure), then types `clear` and `echo screen` and counts the text pixels in a screenshot, failing if a leftover line remained.

### Read more

- [011 Memory objects, and a text console drawn in ring 3](../docs/journal/011-memory-objects-and-a-ring-3-console.md)
- [019 Faster text](../docs/journal/019-faster-text.md)
- [020 The console fills the screen](../docs/journal/020-the-console-fills-the-screen.md)

---

## 2. A shell with commands

### The idea

A **shell** is the program that reads a command line, works out what is meant, and runs it. It is "just a program": on Unix it has no special kernel privileges. What makes it a shell is that it holds things other programs need to be given: a terminal, the right to start programs, files.

Three general mechanisms are needed by every shell:

- **Waiting for more than one thing.** While a program runs, the shell must notice both "the program ended" and "the user pressed Ctrl+C". Unix calls this `select` or `poll`: wait until any of several things is ready.
- **Starting a program**, and getting a handle that lets it wait for that program's end and learn its **exit code** (a number the program returns; 0 means success).
- **Looking at the system** (`ps`, `uptime`, `mem`), which needs information about other processes.

### An analogy

A shell is a receptionist at a front desk. Visitors (you) say what they want. Some requests the receptionist handles personally ("what time is it?", `uptime`). Others need a specialist (a program); the receptionist cannot hire specialists, only the office manager (`init`) can, so the receptionist phones the manager, who sends one, and the receptionist waits by the phone and the door at the same time. The analogy stops where security begins: in TheTaaJ the receptionist can only send a specialist the keys it holds itself, and the manager only hires from a fixed list.

### How TheTaaJ does it

Journal entry 12 made the echoing loop into a shell, and each command needed something new underneath:

- **`object_wait`**, a system call that takes a list of handles and blocks until **any** of them is ready, and says which. A channel is ready when it has a message or its other end closed; a process when it has ended. It consumes nothing; the caller then does the receive or the wait, which is now certain not to block. This is TheTaaJ's `poll` (see [chapter 07](07-ipc-and-capabilities.md)).
- **The system handle**, for `ps` and `mem`. In a capability system, "which processes exist" is itself authority: a process list tells an attacker what to aim at. So `system_info` and `process_list` need a handle that the kernel gives to init and init gives only to the shell.
- **Running programs through init.** The shell holds no launcher. It sends init a request "run NAME"; init checks the name, starts the program and replies with a **process handle**, which carries only the right to wait (later also the right to kill, for Ctrl+C).

Today the shell's own commands are a short list; anything else is looked for as a program on the disk:

`user/src/bin/shell.rs:152-157`
```rust
/// The shell's own commands - the words `run_words` knows, and must be
/// kept the same as. They read no input, so in a pipeline one may only
/// stand first. (echo, cd, pwd, exit and source are the language's
/// builtins, sh.rs's, since J82.)
const OWN_COMMANDS: &[&str] =
    &["help", "clear", "uptime", "mem", "ps", "time", "run", "with", "fs", "display", "disk", "jobs", "kill", "wait", "services", "registry", "poweroff", "reboot", "stty", "terminal"];
```

`&[&str]` is a slice of string slices: a fixed list of text known at compile time.

What a program run from the disk may touch is decided by the shell, not the program. By default it gets its arguments, the keyboard and the screen, and the names its **manifest** lists; `with readonly`, `with files` and `with programs` give it more on the user's word. That is the capability model of [chapter 16](16-security.md) seen from the keyboard; `docs/using-taaj.md` has a table of it.

Everything the shell prints for a command goes both to the screen and to the kernel's debug log, and each line it runs is logged as `[shell] line: "..."`. The boot tests read that log.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Waiting | One general call, `object_wait`, on a list of handles | One call per kind of wait: init, the shell, Ctrl+C and timeouts all needed "any of these" (entry 12) |
| Seeing other processes | Behind the system handle, given only to the shell | Public to all: information is authority (entry 12) |
| Starting programs | Ask init, which keeps its own list of what may be run | The shell holding a launcher: it could start a second keyboard driver (entry 12) |
| The tests | Wait for the shell to say a command finished before typing the next | Typing at a fixed rate: "how tests become flaky" (entry 12) |

### See it work

On TheTaaJ (`make run64`), from entry 12's testing note and the boot test's `EXPECT_SHELL` and `EXPECT_RUN`:

| Type | You see |
|---|---|
| `ps` | a table with a `PID  NAME` header and `init` `running` |
| `mem` | `memory: N MiB used ...` |
| `run hello` | `hello exited with code 42` |
| `run peek` | `peek was killed ...` (it reads memory it was not given) |
| `uptime` | the time since boot |

### Read more

- [012 A shell with commands](../docs/journal/012-a-shell-with-commands.md)

---

## 3. Arguments and quoting: who decides where a word ends

### The idea

A command line is one string. A program needs a list of **arguments**. Somewhere the string must be divided into **words**, and there are two traditions:

| | Who divides | What a program receives |
|---|---|---|
| Windows, DOS | each program, in its C runtime | one string, the whole command line |
| Unix | the shell, once, before the program starts | a list: `argv[0]`, `argv[1]`, ... |

With the Unix design the rules live in **one** program. A program never sees a quote, so it cannot misread one.

**Quoting** is how a user says "this space is part of the word". POSIX shells have three tools: single quotes (`'...'`), in which every character is ordinary; double quotes (`"..."`), in which spaces are ordinary but `$`, `` ` `` and `\` still work; and the backslash, which makes the next character ordinary. Pieces that touch form one word: `a"b c"d` is the single word `ab cd`.

Once divided, the list must travel to the program without being merged again. C strings solve this with a **terminator**: a zero byte after each string.

### An analogy

Dividing a sentence into words is like a post office sorting a sack of letters into pigeon-holes. If every recipient had to sort the whole sack again by their own rule, letters would end up in different holes at every desk. With one sorter, every desk gets the same, already sorted, pile. Quotes are the string tied round a bundle of letters that must stay together. The analogy fails on the zero byte: post offices do not need an "end of letter" mark, because letters do not run into each other the way bytes do.

### How TheTaaJ does it

Before journal entry 30, TheTaaJ had drifted into the Windows design by accident: each program split its own text, `write` at the first space, `rm` at every space, so no program could be given a file name with a space in it. Entry 30 moved the split into the shell and changed what travels.

**The list travels with a zero after each argument.** This is in `abi`, the crate of agreements between the kernel and programs:

`kernel/abi/src/lib.rs:1807-1817`
```rust
    /// The arguments in `bytes`, in order. Bytes after the last zero -
    /// an argument that was cut off - are not one.
    pub fn decode(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
        let mut rest = bytes;
        core::iter::from_fn(move || {
            let end = rest.iter().position(|&byte| byte == 0)?;
            let (word, tail) = rest.split_at(end);
            rest = &tail[1..];
            Some(word)
        })
    }
```

`write "my file" hello` travels as `m y ␠ f i l e \0 h e l l o \0`. Three choices are visible:

- The zero byte, because it is the one byte that cannot be typed.
- A terminator after each argument, not a separator between them: with a separator, "no arguments" and "one empty argument" would both be zero bytes long. With a terminator, nothing is nothing and an empty argument is a single `\0`. This is exactly how C and Unix lay out `argv`, which let the C library later point `argv` straight into the message.
- Bytes after the last zero are not an argument: half a file name is worse than none.

Rust notes: `abi` has no heap (the kernel uses it too), so it cannot return a `Vec`. It returns an **iterator**. `core::iter::from_fn` turns a closure into an iterator; the closure is called each time the next item is wanted. `move` makes the closure own `rest` and shrink it. `impl Iterator<Item = &[u8]>` in the return type means "some iterator of byte slices; you need not know its exact type". The `?` after `position(...)` ends the iteration when there is no further zero. Every slice it yields is a view into the original message: nothing is copied.

A program receives the list with `taaj::arguments()`, a `Vec<String>`. Programs got shorter: `mv` checks its arguments with a **slice pattern**, `let [from, to] = &arguments[..] else { ... }`, which matches only a slice of exactly two elements.

**The splitter today is the `sh` language's lexer.** Entry 30 wrote a small three-state machine in `input::line`. Since entry 339 the keyboard's shell reads the full POSIX language (section 9), and `input::line` is gone: there is one parser, in `libc/src/sh.rs`. Its word reader keeps quoted and unquoted parts apart, because later steps (wildcards, field splitting) treat them differently:

`libc/src/sh.rs:902-947`
```rust
    /// A word, up to a blank or an operator outside quotes.
    fn word(&mut self) -> Result<Word, Refused> {
        let mut parts = Vec::new();
        let start = self.at;
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\n' | '|' | '&' | ';' | '<' | '>' | '(' | ')' => break,
                '\'' => {
                    self.at += 1;
                    let text = self.single_quoted()?;
                    push_text(&mut parts, &text, true);
                }
                '"' => {
                    self.at += 1;
                    self.double_quoted(&mut parts)?;
                }
                '\\' => {
                    self.at += 1;
                    match self.next() {
                        Some('\n') => {}
                        Some(c) => push_text(&mut parts, c.encode_utf8(&mut [0; 4]), true),
                        None => return Err(Refused::Syntax(String::from("a \\ at the end"))),
                    }
                }
                '$' => {
                    self.at += 1;
                    let part = self.dollar(false)?;
                    parts.push(part);
                }
                '`' => {
                    self.at += 1;
                    let script = self.backquoted()?;
                    parts.push(Part::Substitution { script, quoted: false });
                }
                '~' if self.at == start && matches!(self.peek_at(1), None | Some('/' | ' ' | '\t' | '\n' | ';' | '&' | '|' | ')')) => {
                    self.at += 1;
                    parts.push(Part::Home);
                }
                c => {
                    self.at += 1;
                    push_text(&mut parts, c.encode_utf8(&mut [0; 4]), false);
                }
            }
        }
        Ok(Word { parts })
    }
```

Rust notes: `Result<Word, Refused>` is the return type of something that can fail: `Ok(word)` or `Err(reason)`. The `?` operator after `self.single_quoted()` means "if this failed, return the error from this function now". `while let Some(c) = self.peek()` loops as long as there is a next character. The last argument of `push_text`, `true` or `false`, records whether the text was quoted: a quoted `*` is a star, an unquoted one is a wildcard.

A quote that is never closed is refused and nothing runs. A real shell would print a second prompt and wait for the rest; TheTaaJ does not have continuation lines yet. Guessing where the quote ends could run a command nobody wrote: `rm "old notes` would remove something.

`libc/src/sh.rs:1006-1015`
```rust
    fn single_quoted(&mut self) -> Result<String, Refused> {
        let mut text = String::new();
        loop {
            match self.next() {
                Some('\'') => return Ok(text),
                Some(c) => text.push(c),
                None => return Err(Refused::Syntax(String::from("a ' with no ' after it"))),
            }
        }
    }
```

There are no exceptions inside single quotes: there is always one way to write text exactly as it is.

### Why this way

From entry 30's design table, with the parser's home updated:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who divides the line | The shell, once | Each program: every one would have its own rules, and none could be told a space belongs to a name |
| What travels | A list, each argument ending in a zero byte | One string; or space- or newline-separated: both can appear in an argument |
| Terminator or separator | Terminator | Separator: cannot tell "none" from "one empty" |
| A quote never closed | The line is refused | Guessing where it ends: runs a command nobody wrote |
| Single and double quotes | Both, with the Unix difference | One kind: then the other character needs an escape everywhere |
| Unquoted text of several words (`write`, `echo`) | Joined by one space | Keeping the original spacing: impossible once the line is divided, and not what any shell does |
| Where the splitter lives | First `input::line`, host-tested; since entry 339 the `sh` lexer, also host-tested | Inside the shell binary: could not be tested without booting |

### See it work

On TheTaaJ, from the boot test's typed keys and `EXPECT_QUOTE`:

| Type | You see |
|---|---|
| `write quoted "two  words"` | `quoted: 11 bytes` (both spaces kept) |
| `write plain two  words` | `plain: 10 bytes` (one space) |
| `mkdir "my docs"`, then `write 'my docs/a file' x`, then `cd my\ docs` and `pwd` | `my docs/a file: 2 bytes`, then `/my docs` |
| `given 'a b' c ""` | `given: arguments "a b" "c" ""`: three arguments, the last empty |
| `echo a"b c"d` | `ab cd` |
| `echo "unclosed` | `syntax error: a " with no " after it` |
| `echo end\` | `syntax error: a \ at the end` |

After the boot, the host reads the disk and checks that `quoted` holds two spaces and `plain` one. On the host, `make libc-test` runs the `sh.rs` tests, including the splitting and quoting cases.

### Read more

- [030 Quoting](../docs/journal/030-quoting.md)
- [339 One shell language](../docs/journal/339-shell-1.md)

---
## 4. Standard output, standard input, standard error, and redirection

### The idea

The best idea in Unix is that **a program does not print to the screen**. It writes to **standard output**, something it is handed when it starts, and whoever starts it decides what that is: the screen, a file, another program. The same for **standard input**: a program reads it and does not know whether it is a file, a person typing, or the output of another program. A third stream, **standard error**, is for complaints ("no such file"), so that they still reach the person watching when the real output goes into a file.

On Unix these are **file descriptors** 0, 1 and 2, small numbers that index the process's table of open files. **Redirection** is the shell changing what they point at before the program starts: `> file` makes standard output a file (created empty, or truncated), `>> file` appends to it, `< file` makes standard input a file.

A **stream** is bytes in order, with no structure. Where one `write` ends and the next begins means nothing to the reader. The **end of a stream** must be signalled somehow; on Unix, `read` returning 0 means "end of file".

### An analogy

Standard output is a mail slot in the program's door. The program pushes its letters through and never sees where the slot leads: into the hall (the screen), into a filing cabinet (a file), or into the next house's letter box (a pipe). Standard error is a second slot, always leading to the hall, for notes like "I could not find what you asked for". The analogy fails on the end of the stream: a mail slot has no way to say "no more letters ever"; a channel does, by being closed.

### How TheTaaJ does it

Entry 31 made the three streams **channels** a program is handed at start. A channel carries messages, not a stream, so there is an agreement for carrying one on the other, in `abi`:

`kernel/abi/src/lib.rs:1648-1654`
```rust
pub mod stream {
    /// The same byte as display::TEXT: text for the screen is a stream.
    pub const DATA: u8 = super::display::TEXT;
    /// Most bytes in one message.
    pub const DATA_MAX: usize = super::MESSAGE_MAX as usize - 1;
    /// From the reader: it is waiting for input.
    pub const WANT: u8 = 0x57;
```

Three decisions sit in that:

- **Message boundaries mean nothing.** A reader must not expect a line per message. `wc` keeps an `in_word` flag from one piece to the next so a word cut between two messages is counted once.
- **The end is the channel closing**, not a special message. When the writer exits, normally or killed or crashed, the kernel closes its handles; the reader gets everything sent, then `PeerClosed`. A crashed writer never leaves a reader waiting for an "end" message it did not live to send.
- **`DATA` is the same byte as the display's `TEXT`.** Text for the screen is a stream, so a program writing to the screen and a program writing into a pipe send the same messages.

Every write a program makes goes through one function of the runtime, `taaj::write`:

`user/src/lib.rs:171-187`
```rust
pub fn write(bytes: &[u8]) -> Result<u64, Error> {
    match stdout() {
        Some(screen) if output_is_screen() => {
            write_to_display(screen, bytes);
            if LOG_IS_SCREEN {
                return Ok(bytes.len() as u64);
            }
            debug_write(bytes)
        }
        Some(output) => match write_to_stream(output, bytes) {
            Ok(()) => Ok(bytes.len() as u64),
            Err(Error::PeerClosed) => exit(abi::NO_READER),
            Err(error) => Err(error),
        },
        None => debug_write(bytes),
    }
}
```

Three cases, chosen by `match`: the screen (shown, and copied to the debug log so the serial line reads as the screen does), any other stream (sent, all of it, waiting as long as it takes: text for a file must not be dropped), and no output at all (a service: the debug log only). The runtime knows which by a startup flag, `SCREEN`, which is not a handle but a description of one. The `if output_is_screen()` after the pattern is a **match guard**: the arm is taken only if the condition is also true.

**The shell stands at the other end of a redirection.** Entry 31 weighed three ways to make `ls > list` work:

| | How | Problem |
|---|---|---|
| Give `ls` the file | The file service hands out a channel for one open file | The file service would hold state per open file; it is stateless and restartable by design |
| Give `ls` the file service | `ls` appends to the file itself | Every program would need to know about files, and would hold authority over the whole disk |
| **The shell writes it** | `ls` gets a plain channel; the shell reads the other end and appends to the file | The shell is in the path of every byte |

The third was chosen. So redirection is the one way the shell changes files itself, on the user's word, and a program that was granted no files still has none. In the shell, the far end of a redirected stream is described by two small enums:

`user/src/bin/shell.rs:760-783`
```rust
/// Where the output of what the shell runs goes, when not to the user.
#[derive(Clone)]
enum Sink {
    /// Added to the end of this file: a whole path from the root.
    File(String),
    /// Kept in memory (`Redirection::kept`), for the next command of a
    /// pipeline.
    Memory,
    /// The user's screen, said (j82-shell-1): `>&2` inside a redirection
    /// that sent the output elsewhere (`{ echo x >&2; } > f`). No sink
    /// at all means the same, where nothing said otherwise.
    Screen,
}

/// Where a program's input comes from, when the shell provides it.
enum Supply {
    /// This file: a whole path from the root.
    File(String),
    /// These bytes: what one of the shell's own commands printed.
    Memory(Vec<u8>),
    /// The keyboard: what is typed while the program is asking for
    /// input, a line at a time.
    Keyboard,
}
```

The shell's loop (`attend`, section 6) takes each message from a redirected output and appends it to the file, and sends a redirected input to the program a piece at a time, as fast as the channel takes it.

**Standard error** came in entry 37. Until then a complaint went to standard output, so `cat none > err` put `cat: none: no such file or directory` *into the file*, and the screen showed nothing. Now it is a second channel, found by the startup flag `STDERR`, and it points at the screen (unless `2>` sent it elsewhere, below):

`user/src/lib.rs:195-203`
```rust
pub fn write_error(bytes: &[u8]) -> Result<u64, Error> {
    if let Some(screen) = flagged_handle(abi::startup::STDERR) {
        write_to_display(screen, bytes);
        if LOG_IS_SCREEN {
            return Ok(bytes.len() as u64);
        }
    }
    debug_write(bytes)
}
```

`eprintln!` ends up here, and so does C's `write(2, ...)`. Every program was then read line by line to move complaints, usage lines and panics to standard error (for example `cp` moved 10 lines, `ls` 3).

**Standard error redirected, and here-documents (J82, j82-shell-1).** Until then the keyboard's shell had only `< FILE`, `> FILE` and `>> FILE`, and refused the rest by name. Now it also has `2> FILE`, `2>> FILE`, `2>&1`, `>&2` and here-documents (`<< END`, `<<- END`), with the meaning POSIX gives them and libc's `sh` has, so a line means the same typed or in a script. The language (`libc/src/sh.rs`) parses and expands them as before; what changed is the shell doing them:

- **Order counts.** The redirections of a command are applied left to right by `lineedit::redirect::resolve`, a pure function tested on the host: `ls > f 2>&1` sends both to `f`, `ls 2>&1 > f` sends the errors where the output was going (the screen) and the output to `f`. The answer says, for standard output and standard error, whether each goes where the command's output was going, where its errors were going, or to a named file.
- **A program's standard error** is a startup handle as before. With no redirection it is the screen. With `2>&1` it is a copy of the program's output channel, so the two stay in order. With `2> FILE` it is a channel of its own, whose other end the shell reads and adds to the file, as it does for `> FILE` (the job's `errors`, read by `attend`). The startup flag `ERROR_ELSEWHERE` tells the program its standard error is not the screen, so the runtime writes it as a stream: it waits for room and never drops it (a screen that stalls is given up on after a second), it does not copy it to the kernel's log, and libc's `isatty(2)` says no.
- **A builtin's complaints** (`cd nowhere 2> err`, `{ ...; } 2>&1`) go where the line's errors go. The shell's own messages ("unknown command", "cat exited with code 1") are the shell's, not the command's, and stay on the screen.
- **A here-document** is the program's standard input, sent down its input channel by the shell from memory, as an own command's output is before a `|`. No file is made in `/tmp`, so there is nothing to clean up and nothing another program can read. Its text is expanded unless the word was quoted (`<<'END'`), and `<<-` takes the leading tabs off, as `sh` does.

Still refused by name, with nothing run: descriptors other than 0, 1 and 2 (`3> FILE`, `2>&3`), `N>&-` and `<>`, since a program here is given those three and no others; and errors kept in `$(...)` while the output is sent elsewhere (`x=$(ls 2>&1 > f)`). `<<<` is not in POSIX and not in `sh` either. A script run by `sh -c` has the descriptors (section 8).

### Why this way

From entries 31 and 37:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What standard output is | A channel carrying a tagged byte stream | A file handle from the file service: per-open-file state in a stateless service |
| End of stream | The channel closing | An "end" message: a crashed writer never sends it |
| Who writes a redirected file | The shell, with its own authority | The program: it would need the file service, and the power that goes with it |
| A full channel, output is a file | Wait, for ever | Drop: a copy with a hole in it |
| A full channel, output is the screen | Wait a second, then drop | Wait for ever: a hung display would hang every program |
| How the runtime knows which | One startup flag, `SCREEN` | Guessing; or copying everything to the log, which blinds the tests |
| What standard error is | A second channel, found by a startup flag | A message type on the output channel: then every reader would have to filter |
| Where standard error points | Always the screen | Redirecting it (`2>`): wanted, but a separate piece of work |
| With no standard error | The debug log only | Falling back to standard output: exactly the bug being fixed |

### See it work

On TheTaaJ, from the boot test (`EXPECT_REDIR`) and entry 37's testing note:

| Type | You see |
|---|---|
| `echo first > out`, `echo second >> out`, `cat out` | `first`, then `second` |
| `wc long`, then `wc < long` | `long: 300 lines, 1200 words, 4692 bytes`, then the same without the name |
| `echo "a > b"` | `a > b` (a quoted `>` is text; no file `b`) |
| `echo x > docs` | `docs: is a directory` |
| `cat none > err` | `cat: none: no such file or directory` on the screen, and `err` stays empty |
| `chello err > cerr` | only `chello: this line is on standard error` on the screen |

`make boot64-test` then reads the disk from the host and checks, for example, that `long3` (made by `cat < long > long3`) is byte-identical to `long`, and that 50 KB of binary (`cat bin/ls bin/ls > big`) went through unchanged.

### Read more

- [031 Standard output, standard input, and redirection](../docs/journal/031-standard-output-input-and-redirection.md)
- [037 Standard error](../docs/journal/037-standard-error.md)

---

## 5. Pipes

### The idea

A **pipe** joins the standard output of one program to the standard input of another: `cat notes | wc`. On Unix it is a kernel object: a buffer with a write end and a read end. With pipes, small programs that each do one thing become a toolkit, because any output can be any input. This works only because of the previous section's rule: no program knows or cares where its output goes.

Two subtle rules make pipelines work:

- **The end of the stream comes only when every write end is closed.** If any process (the shell, by mistake) keeps a copy of the write end, the reader waits for ever. This is the classic bug of every first Unix shell: forgetting to close the pipe's write end in the parent.
- **When the reader leaves first**, the writer must be told, or a program like `yes` (which prints `y` for ever) never stops. Unix sends it the signal `SIGPIPE`, whose default action ends it.

All programs of a pipeline must run **at the same time**: a pipe holds only a little data, so running them one after another would stall once it is full.

### An analogy

A pipe is a conveyor belt between two workers. The first puts parts on, the second takes them off. If the belt is full, the first waits; if empty, the second waits. The shell sets up the belt and then walks away; it is not standing in the middle passing parts by hand. If the second worker goes home, the first must notice, or it will keep piling parts onto a belt nobody empties. The analogy fails on "the end": a real belt does not end when the first worker leaves; a pipe does, and that is how the second worker knows to stop.

### How TheTaaJ does it

Entry 32 needed nothing new in the kernel. A stream is already "messages on a channel, the end is the sender closing", and a channel already has two ends. For `A | B` the shell makes one channel and gives the sending end to A as standard output and the receiving end to B as standard input:

```
            shell:  (send, receive) = channel_create()

      cat                                   wc
  standard output  ═══ one channel ═══►  standard input
      (send)                              (receive)
```

The shell is **not in the path**: the bytes go from `cat` to `wc` directly. And the classic bug is hard to commit, because sending a handle in a message *moves* it. When the shell sends the channel end to init, it leaves the shell; when init starts the program with it, it leaves init.

In `run_pipeline`, each program's input is the previous one's channel, and each but the last gets a new channel as its output:

`user/src/bin/shell.rs:1231-1253`
```rust
            let stdin = match carried.take() {
                Some(previous) => Ok(Some(previous)),
                None => self.input_end().map(|(theirs, feed)| {
                    ours.1 = feed;
                    theirs
                }),
            };
            // Only the first program can have the keyboard as its
            // input: the others read the program before them.
            let keyboard = n == 0 && matches!(&ours.1, Some(Feed { from: Supply::Keyboard, .. }));
            // Its output: the next program, or - for the last - the
            // file or the screen.
            let stdout = if n + 1 < programs.len() {
                taaj::channel_create().map(|(send, receive)| {
                    carried = Some(receive);
                    Output::Channel(send)
                })
            } else {
                self.output_end().map(|(theirs, kept)| {
                    ours.0 = kept;
                    theirs
                })
            };
```

`carried.take()` moves the value out of the `Option` and leaves `None` behind: the receiving end is handed to exactly one program. `.map(|...| ...)` transforms the success value of a `Result` and leaves an error as it is.

Before any program is started, every program of the line is found and read. A mistyped name at the end must not let the commands before it run: `rm notes | wcc` would have removed the file. All programs are then started first to last, and waited for together (section 6).

**When the reader leaves first**, TheTaaJ does not use a signal (entry 32 was written before TheTaaJ had any). The kernel tells a sender that the other end is closed: `send` fails with `PeerClosed`. The runtime acts on it in the one place every write goes through (the `write` function in section 4): `Err(Error::PeerClosed) => exit(abi::NO_READER)`. `NO_READER` is the exit code -1002, and the shell does not report it as a failure: it is how `yes | given` is meant to end. A program finds out only when it next writes: a silent program whose reader has left runs on (as `sleep 1000 | true` does on Unix).

**The shell's own commands** can only start a pipeline (`ps | wc`, `help | wc`): they read nothing. They have no process to connect, and the shell cannot write into the pipe directly (32 messages and the channel is full, with the shell itself stuck). So such a command runs to its end with its output kept in memory (at most 1 MiB, `KEPT_MAX`), and that is then fed to the next command the way a file is. Since entry 339 a builtin or a loop *after* a `|` runs as a copy of the `sh` program beside the others (section 9).

### Why this way

From entry 32:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a pipe is | A plain channel, one end to each program | A new kernel object: nothing it would add |
| The shell's part | Makes the channel, keeps neither end | Copying bytes between two channels: slower, and one more place to stall |
| Order of running | All started, all waited for together | One after another: more than 32 messages would never fit |
| A mistyped command | Every program is found before any is started | Start as you go: the earlier ones run anyway |
| The reader leaves | The writer's runtime ends it at its next write, with `NO_READER` | Each program checking its writes: none do |
| The shell's own commands | First only; run to the end, output kept (1 MiB) | Anywhere: they read nothing; unlimited: the shell runs out of memory |
| Reporting | Each program that failed is named; `NO_READER` is not a failure | One status for the pipeline |

### See it work

On TheTaaJ, from the boot test (`EXPECT_PIPE`):

| Type | You see |
|---|---|
| `echo one two three \| wc` | `1 line, 3 words, 14 bytes` |
| `time cat long \| wc` | `301 lines, 1212 words, ...` and `took N.NN s` |
| `yes \| given xpipe` | `given: arguments "xpipe"`, then the prompt: `yes` ended by itself |
| `echo "p \| q"` | `p \| q` |
| `ls \| nosuch2` | `unknown command: nosuch2`, and `ls` never ran |

The host then checks that `big3`, made by `cat bin/ls bin/ls | cat | cat > big3`, is byte-identical to the program `ls` twice over: 50 KB through three programs.

### Read more

- [032 Pipes](../docs/journal/032-pipes.md)

---

## 6. Background jobs: one loop looks after everything

### The idea

A **job** is what one command line started: one program, or all the programs of a pipeline. A **foreground** job has the shell's attention: the shell waits for it, and Ctrl+C stops it. A **background** job (`command &`) is started and not waited for; the shell takes the next line at once. `jobs` lists the background jobs, `kill N` ends one, `wait` waits for all.

Background is not something a program does. The program is exactly the same; only the shell's behaviour changes: it does not wait.

The hard part is **serving** background jobs. If a background job's output goes to a file, and the shell is the one writing the file, the shell must keep taking that output while it sits at the prompt and while it runs other commands. Otherwise the job's channel fills and the job stops.

### An analogy

A cook with several pots on the stove. The pot being stirred is the foreground job. The others are simmering in the background. The cook cannot stand by one pot until it is done: every so often, whatever else is happening, the cook must check every pot. TheTaaJ's shell does this with a single glance over everything at once, not by walking from pot to pot. The analogy fails on the glance: a cook looks at all pots; the shell sleeps until one of them calls it.

### How TheTaaJ does it

Entry 33's insight was that the shell already had a waiting loop that served a running program (its output, its input, Ctrl+C, typed keys) and another that waited for a key. They became **one list of jobs and one loop**, `attend`. The foreground job is just job number 0. "Waiting for a command" is that loop until job 0 is over; "waiting for a key" is the same loop until a key comes; `wait` is the same loop until every job is over.

`user/src/bin/shell.rs:390-413`
```rust
struct Job {
    /// What the user calls it: 1, 2, ... for a background job. 0 is
    /// the job in the foreground, which needs no name - there is at
    /// most one, and the shell is waiting for it.
    number: usize,
    /// The line that started it, to show in `jobs`.
    text: String,
    /// Its programs: names, process handles, and exit codes - None
    /// while a program is running. All three in the pipeline's order.
    names: Vec<String>,
    processes: Vec<Handle>,
    codes: Vec<Option<i64>>,
    /// The shell's end of the channel the last program writes to, if
    /// its output does not go to the screen.
    output: Option<Handle>,
    /// The file that output is added to. None for the foreground job:
    /// its output goes where the line being run says (`Shell::write`).
    /// A background job outlives its line, so it carries the path.
    sink: Option<String>,
    /// The input the shell is sending the first program, if any.
    feed: Option<Feed>,
    /// The first thing that went wrong writing `sink`.
    failed: Option<FileError>,
}
```

`Option<i64>` is "maybe a number": `None` while the program runs, `Some(code)` once it has ended. A job is over when every code is `Some` and its output and input channels are closed.

On each turn, `attend` builds one list of everything worth waiting for, and makes **one** `object_wait`:

`user/src/bin/shell.rs:2185-2206`
```rust
            let mut handles = Vec::new();
            let mut sources = Vec::new();
            let mut watch = |handle: Handle, source: Source| {
                handles.push(handle);
                sources.push(source);
            };
            if let Some(keys) = keys {
                watch(keys, Source::Keys);
            }
            for (at, job) in jobs.iter().enumerate() {
                for (n, &process) in job.processes.iter().enumerate() {
                    if job.codes[n].is_none() {
                        watch(process, Source::Process(at, n));
                    }
                }
                if let Some(output) = job.output {
                    watch(output, Source::Output(at));
                }
                if let Some(Feed { to, from: Supply::Keyboard, .. }) = &job.feed {
                    watch(*to, Source::Asking(at));
                }
            }
```

`handles` and `sources` are parallel lists: when the kernel says "handle 5 is ready", `sources[5]` says what it is (a key, a program that ended, output to take, a program asking for keyboard input). `watch` is a **closure**, a small function defined inline that captures the two lists mutably. The shell has one thread; this single wait is why it needs no more. The kernel waits on at most 32 handles at once, so the shell refuses a new background job when it is already watching too many (`WATCHED_MAX`), keeping room for a whole foreground pipeline.

**Numbers and endings.** A new job gets one more than the highest number in use, so a number is not reused while the user may still be thinking of the old job. That a job ended is said **before the next prompt**, never in the middle of another command's output:

`user/src/bin/shell.rs:746-753`
```rust
    fn prompt(&self) -> String {
        // Before the prompt is the moment to say which background jobs
        // have ended: never in the middle of another command's output.
        self.report_jobs();
        let text = alloc::format!("taaj:{}> ", path::display(&self.directory.borrow()));
        self.screen_only(text.as_bytes());
        text
    }
```

**`kill N` names a job, not a process number.** The shell can end exactly the programs it started, because those are the ones it holds handles to. There is no "kill any process by its number": that would be authority the shell does not have.

`user/src/bin/shell.rs:2421-2438`
```rust
    fn kill_job(&self, number: usize) {
        let mut jobs = self.jobs.borrow_mut();
        let Some(job) = jobs.iter_mut().find(|job| job.number == number) else {
            drop(jobs);
            return say!(self, "kill: no job {number} (see jobs)\n");
        };
        for (n, &process) in job.processes.iter().enumerate() {
            if job.codes[n].is_some() {
                continue;
            }
            // A kill that fails found the program already ended; the
            // wait then returns at once, with how it did end.
            let _ = taaj::kill(process);
            if let Ok((_, code)) = taaj::wait_any(&[process]) {
                job.codes[n] = Some(code);
            }
        }
    }
```

Rust notes: `self.jobs` is a `RefCell<Vec<Job>>`. A `RefCell` lets code that holds only a shared reference (`&self`) still change what is inside, checking the borrowing rules at run time instead of compile time: `borrow_mut()` panics if someone else is already borrowing it. `drop(jobs)` ends the borrow early, before `say!` runs. `let ... else { ... }` binds the found job or, if `find` returned `None`, runs the `else` block, which must leave the function.

A background program gets **no keyboard input**: two readers of one keyboard, with no way to say which was meant. One of the shell's own commands alone in the background is refused, unless it starts a program: `ps &` says "ps is one of the shell's own commands: it cannot run in the background".

### Why this way

From entry 33 (the `a & b` row is from entry 339, which changed it):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What background means | The shell does not wait | Anything in the program or the kernel: nothing there changes |
| The foreground command | A job like the others, number 0 | A separate code path: two loops serving the same jobs |
| Serving jobs | One loop, one `object_wait` over everything | A thread per job (the shell has one thread); polling each job in turn |
| A background job's file output | Served by the shell, at the prompt and during other commands | Refusing `> file &`: the most useful form |
| `kill` names | A job | A process number: the shell holds no handle to processes it did not start |
| Announcing an ending | Before the next prompt | At once: in the middle of whatever is on the screen |
| Too many jobs | Refuse the background job | Find out when a foreground command cannot be watched |
| `a & b` | Since entry 339, a valid list (as in sh) | Entry 33 refused it rather than guess; the sh language gave it a meaning |

### See it work

On TheTaaJ, from the boot test (`EXPECT_JOBS`):

| Type | You see |
|---|---|
| `cat bin/ls bin/ls \| cat > big4 &` | `[1] cat bin/ls bin/ls \| cat > big4` at once; later `[1] done  cat bin/ls bin/ls \| cat > big4` |
| `forever sleep > flog &`, `forever yield &` | `[2] forever sleep > flog`, `[3] forever yield` |
| `jobs` | `[2] running  forever sleep > flog` and `[3] running  forever yield` |
| `kill 3` | at the next prompt, `[3] stopped  forever yield` |
| `kill 9` | `kill: no job 9 (see jobs)` |
| `write bgfile bgmade & wait; cat bgfile` | `[N] write bgfile bgmade`, then `bgmade` |
| `echo "x & y"` | `x & y` |

### Read more

- [033 Background jobs](../docs/journal/033-background-jobs.md)

---

## 7. The keyboard as standard input: whose key is it?

### The idea

When a program runs and the user types, who gets the keys? The obvious answer, "the running program", is wrong. Typing ahead (typing the next command while the current one runs) would break, and a program that never reads would swallow the user's next command.

The right answer is: **a key belongs to whoever reads next**. If the program reads, the key was for the program; if it ends without reading, the key was for the shell. Nobody can know which at the moment the key is pressed.

Unix makes this work with the **terminal driver** (the "tty") in the kernel. Keys go into the terminal's queue; whoever calls `read` on the terminal next gets them. Reading is *pull*: the reader asks. The terminal driver also edits the line (Backspace, and so on) and hands over nothing until Enter. This is **cooked**, or **canonical**, mode, and it is why the simplest C program can ask a question and have Backspace work.

### An analogy

Keys are dishes coming out of a kitchen hatch. They are not addressed to a table. The waiter does not decide that every dish belongs to the table that ordered last; dishes wait at the hatch until someone holding a ticket ("I am ready for the next line") takes one. The analogy fails on Ctrl+C: when a table leaves, the dishes it was waiting for are thrown away, not served to the next table.

### How TheTaaJ does it

A channel is *push*: the sender decides when to send. To get "whoever reads next" over a channel, entry 43 added one message going the other way: the reader says when it is reading.

```
program                                shell
   |                                     |
   |   read(0, ...) and nothing held     |
   |------------- [WANT] --------------->|   "I am about to wait for input"
   |                                     |   the next line typed is
   |                                     |   this program's
   |<-------- [DATA] "ada\n" ------------|
   |                                     |   one asking, one line
```

A program learns that its input is a keyboard from a startup flag, `KEYBOARD`: a file-fed input must not be sent `WANT`s, which nobody would read. The change in the runtime is a few lines in `Input::read`, which every Rust and C program reads through:

`user/src/lib.rs:306-341`
```rust
    pub fn read(&mut self, out: &mut [u8]) -> usize {
        loop {
            if self.taken < self.held.len() {
                let n = out.len().min(self.held.len() - self.taken);
                out[..n].copy_from_slice(&self.held[self.taken..self.taken + n]);
                self.taken += n;
                return n;
            }
            let Some(channel) = self.channel else { return 0 };
            // A keyboard is asked before it is waited for. If the
            // asking cannot be sent, nobody is there to answer.
            if self.keyboard && !self.asked {
                if send(channel, &[abi::stream::WANT], &[]).is_err() {
                    self.channel = None;
                    return 0;
                }
                self.asked = true;
            }
            let mut message = [0u8; abi::MESSAGE_MAX as usize];
            match receive(channel, &mut message, &mut []) {
                // A message with no bytes in it is not the end: only a
                // closed channel is. Go round again.
                Ok((length, _)) if length >= 1 && message[0] == abi::stream::DATA => {
                    self.asked = false;
                    self.held.clear();
                    self.held.extend_from_slice(&message[1..length]);
                    self.taken = 0;
                }
                Ok(_) => {} // not part of the stream
                Err(_) => {
                    self.channel = None;
                    return 0;
                }
            }
        }
    }
```

`asked` makes sure **one asking gets one line**. A second `WANT` for the same wait would make the shell hold the next line for a program no longer waiting: the typed-ahead bug again. Because this is in the runtime, C's `read(0, ...)`, `fgets` and `getchar`, and Rust's `cat` and `wc`, all read the keyboard without knowing it.

In the shell, lines typed while a program runs go into `typed_ahead`, exactly as before. When the program has said `WANT`, the next line is taken from that queue and sent:

`user/src/bin/shell.rs:2356-2374`
```rust
    fn type_to(&self, feed: &mut Feed) -> bool {
        while feed.wanted {
            let Some(piece) = self.typed_ahead.borrow_mut().pop_front() else { break };
            if piece == CTRL_D {
                return false;
            }
            // A raw key marked as a key (J85: Ctrl+C or Ctrl+D in a raw
            // mode) goes to the program as the key it is.
            let piece = abi::stream::as_typed(&piece);
            let length = 1 + piece.len();
            feed.message[0] = abi::stream::DATA;
            feed.message[1..length].copy_from_slice(piece);
            feed.wanted = false;
            if taaj::send(feed.to, &feed.message[..length], &[]).is_err() {
                return false;
            }
        }
        true
    }
```

Returning `false` makes `attend` close the shell's end of the channel, which is how any input ends: **Ctrl+D is not a character the program receives**. There is no "end of file byte"; the end of an input is the absence of anything further, and Ctrl+D is the user's way of asking the shell to arrange it. **Ctrl+C** stops the foreground program and also throws away what was typed and not yet read, since those keys were meant for the program being stopped (Unix does the same).

Only the first program of a pipeline has the keyboard (`cask | wc` types to `cask`); a background program has none.

In entry 43 the shell also did the line editing for the program. Since entry 203 the *terminal* does it (section 11), and the shell receives finished lines; the "whoever reads next" rule stayed exactly as it was.

### Why this way

From entry 43:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Whose is a key typed while a program runs? | Whoever reads next | The running program's: typing ahead breaks, and a program that never reads swallows the user's next command |
| How the shell knows a program is reading | The program says so: `WANT`, up its own input channel | Guessing (it cannot be known); a kernel call "is anyone blocked on this channel?" (new kernel surface for one user) |
| Where the terminal lives | In the shell (entry 43); since entries 175 and 203 a terminal program | In the kernel: Unix's answer, not a microkernel's job |
| Channel for `WANT` | The input channel itself, in the other direction | A second channel: one more handle at startup for one byte |
| How a program knows to ask | A startup flag, `KEYBOARD` | Always asking: a file's sender would be sent messages it never reads |
| How many lines per asking | One | All typed so far: the lines after the first may be for the shell |
| Ctrl+D | Close the channel (start of line); send without new line (mid-line) | A special byte in the data: every reader must know it, and files could contain it |
| Ctrl+C | Also discards unread typed keys | Keeping them: they land on the shell's next line |
| Background programs | No input | The keyboard: two readers, and no way to say which was meant |

### See it work

On TheTaaJ, from the boot test's C programs (`EXPECT_C`) and `KEYBOARD_KEYS`:

| Type | You see |
|---|---|
| `cask`, then `ada` Enter, `40` Enter, `x` Enter, `2` Enter, Ctrl+D | `hello, ada (typed)`, `cask: not a number: x`, `total: 42` |
| `cask one`, `first` Enter, `echo after` Enter | `one line: first (typed)`, then `after`: the second line went to the shell |
| `echo ada > who`, then `cask one < who` | `one line: ada (from a file or another program)` |
| `wc`, `two words` Enter, Ctrl+D | `1 line, 2 words, 10 bytes` |
| `cat`, `abc` (no Enter), Ctrl+C, then `echo clean` | `cat was stopped`, then `clean`: `abc` did not reach the shell |

### Read more

- [043 The keyboard as standard input](../docs/journal/043-the-keyboard-as-standard-input.md)

---
## 8. The small shell `sh`: a POSIX language for scripts, `system` and `make`

### The idea

POSIX defines a **shell command language**, the language of `/bin/sh`. A C program calls `system("...")` or `popen("...")` to run a command line, and both are defined as `sh -c "..."`. `make` runs every line of a recipe through `sh`. So an operating system that wants to run ordinary C programs and Makefiles needs an `sh` that understands, at least:

- **lists**: `a; b` (one then the other), `a && b` (b only if a succeeded), `a || b` (b only if a failed);
- **pipelines** and `!` (negate the status);
- **redirections**: `<`, `>`, `>>`, `2>&1` and more, and **here-documents** (`<<END`, text given inline);
- **variables**: `NAME=value`, `$NAME`, `${NAME:-default}`, `"$@"` (all the arguments, each one word), `$?` (the last status);
- **command substitution**: `$(command)` or backquotes, replaced by the command's output;
- **field splitting** (an unquoted expansion is split into several words at the characters in `IFS`) and **wildcards** (`*.c`, matched against file names, also called globbing);
- **control flow**: `if`, `while`, `until`, `for`, `case`, `{ ...; }` groups, `( ... )` subshells, functions;
- **arithmetic**: `$((1 + 2))`;
- **builtins**: commands run inside the shell itself, because they must change the shell (`cd`, `export`, `exit`, `read`).

An important rule: words are **expanded when their command runs**, not when the script is read. In `X=1; echo $X`, the `$X` is expanded after `X=1` has run.

A **subshell** must not change its parent: `(cd /tmp; ls)` leaves the shell where it was. On Unix this is done by `fork`, which makes a copy of the whole process; the copy changes its own directory and ends.

### An analogy

The shell language is a recipe card written in a fixed format that every kitchen understands. A kitchen (an operating system) needs a cook who can read the card ("if the oven is hot, then bake; for each egg, crack it"), and a set of kitchen tools the cook can ask for (start a program, list a directory). TheTaaJ's design separates exactly these: the cook who reads cards, and the tools of one particular kitchen. The analogy fails on subshells: a cook cannot clone himself to try something without consequences, and on TheTaaJ, which has no `fork`, neither can the shell, so it does something else (below).

### How TheTaaJ does it

TheTaaJ has an `sh` program on every disk with C programs (`/bin/sh`), built from `libc/programs/sh.c`, whose `main` calls the language written in Rust in `libc/src/sh.rs` (about 4,800 lines with its tests). Journal entry 81 built lists, pipelines, redirections, variables, `$(...)`, quoting, wildcards and the builtins a recipe uses; entry 82 added control flow, functions, `${NAME%pattern}`, arithmetic, `read` and `eval`; entries 221 and 237 filled in POSIX details that the conformance suite's `wordexp` test found.

**The language does not know what system it runs on.** Everything it cannot do itself, it asks of a **trait**:

`libc/src/sh.rs:111-132`
```rust
/// What the shell needs done by the system it runs on.
pub trait System {
    /// What `redirect` keeps to put this shell's descriptors back.
    type Saved;
    /// Starts the commands, each one's output the next one's input,
    /// and waits for them: the last one's status, as `$?` has it (0 to
    /// 255; 128 + N for a program stopped by signal N; 127 for one not
    /// found, said on standard error).
    fn pipeline(&mut self, commands: &[Command]) -> i32;
    /// Runs a command - a copy of this shell - and gives what it wrote
    /// to standard output, and its status.
    fn capture(&mut self, command: &Command) -> (String, i32);
    /// The paths that match `pattern` (a backslash makes the next
    /// character itself), sorted; none if nothing does.
    fn glob(&mut self, pattern: &str) -> Vec<String>;
```

A **trait** in Rust is a set of functions a type promises to provide, like an interface in other languages. `type Saved;` is an **associated type**: each system chooses what it keeps to undo a redirection. The language is written as `Shell<S: System>`, a **generic** type that works with any `S` implementing the trait. There are three implementations:

| System | Where | Used for |
|---|---|---|
| a pretend system that records what it was asked | `sh.rs`'s tests, on the host | testing the whole language in milliseconds |
| `sh_system.rs` | the C library, on TheTaaJ | the `sh` program: `sh -c`, `system()`, `popen()`, make's recipes, `wordexp()` |
| `Keyboard` | `user/src/bin/shell.rs` | the shell you type at (section 9) |

The journal's lesson: "the language needs about eight things from the system. Behind a trait, the whole language is tested in milliseconds on the host, and every TheTaaJ boot only checks the eight."

**The script is parsed whole before anything runs.** The parser makes lists of and-or lists of pipelines of commands, and a command is one of:

`libc/src/sh.rs:1358-1383`
```rust
enum Cmd {
    Simple(Simple),
    /// `source`: the command as written, without its redirections (for
    /// a subshell, what is inside the parentheses) - what a copy of the
    /// shell runs when this one cannot.
    Compound { body: Compound, redirections: Vec<Redirect>, source: String },
    /// `name() command`; `source` the whole definition.
    Function { name: String, body: Box<Cmd>, source: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Compound {
    /// `{ list; }`
    Group(Vec<AndOr>),
    /// `( list )`: run by a copy of the shell, so that nothing it does
    /// changes this one.
    Subshell(Vec<AndOr>),
    /// `if list; then list; [elif list; then list;]... [else list;] fi`
    If { arms: Vec<(Vec<AndOr>, Vec<AndOr>)>, otherwise: Option<Vec<AndOr>> },
    /// `for name [in word...]; do list; done`: without `in`, "$@".
    For { name: String, words: Option<Vec<Word>>, body: Vec<AndOr> },
    /// `while list; do list; done`, and `until` (`until`).
    Loop { until: bool, condition: Vec<AndOr>, body: Vec<AndOr> },
    /// `case word in pattern|pattern) list;; ... esac`
    Case { word: Word, arms: Vec<(Vec<Word>, Vec<AndOr>)> },
}
```

This is a **syntax tree** written as Rust enums. `Box<Cmd>` puts the function's body on the heap: a `Cmd` that contained a `Cmd` directly would have infinite size, and a `Box` is a pointer of fixed size. Note the `source: String` fields: the parser keeps the text as written, because a copy of the shell may be asked to run it.

**A fork without fork.** TheTaaJ has no `fork` (see [chapter 06](06-processes-and-system-calls.md)). Where a Unix shell would fork a copy of itself, TheTaaJ's `sh` starts its own program file again, with the text to run:

`libc/src/sh_system.rs:370-381`
```rust
        let environment = environment_bytes(&command.environment);
        if let Some(copy) = &command.shell {
            let script = format!("{}{}", copy.functions, copy.script);
            // The copy's script and words go as text: kept bytes put back
            // (sh::outside), and kept again when the copy reads them.
            let mut words: Vec<String> = alloc::vec![String::from("sh"), String::from("-c"), crate::sh::outside(&script), crate::sh::outside(&copy.zero)];
            words.extend(command.words.iter().map(|word| crate::sh::outside(word)));
            Ok(Job { path: self.myself.clone(), words, actions, environment })
        } else {
            let words: Vec<String> = command.words.iter().map(|word| crate::sh::outside(word)).collect();
            Ok(Job { path: words[0].clone(), words, actions, environment })
        }
```

A builtin in a pipeline (`echo x | wc`) runs as `sh -c '"$@"' sh echo x`. A compound command in a pipeline or with redirections (`for ...; done > list`) runs as `sh -c 'FUNCTIONS SOURCE' ...`: the definitions of all functions go first, so a function called inside the copy exists there. Since entry 339 the variables that are not exported go first too, as assignments. A builtin with only redirections (`read x < file`) runs in this shell, with its descriptors changed and put back, so `read` sets `x` here.

**Expansion with care for quotes.** A `Word` keeps its parts apart (`Plain`, `Quoted`, `Parameter`, `Substitution`, `Arithmetic`, `Home`), so after expansion the shell knows which characters came from quotes: an expansion outside quotes is split at `IFS`, then each field with an unquoted wildcard is matched against files; a quoted `*` is passed to `glob` behind a backslash. Patterns in `case` and `${NAME%pattern}` carry a "was quoted" flag per character: `case $f in '*')` matches only a star.

**Precedence of names** follows POSIX: special builtins (`cd`, `exit`, `read`, `eval`, `return`, `break`, ...), then functions, then other builtins (`echo`, `test`, `printf`, ...), then programs.

**Errors refuse, they do not guess.** Unsupported syntax is refused by name, for the whole script, before anything runs: running "the part understood" of `if x; then rm y; fi` would run `rm y`. Division by zero in `$((...))` does not run the command and ends the script with status 2: `rm -f file$((n/0))` must not act on a wrong name.

**Later fixes to the words (entries 221 and 237).**

- `${NAME?word}` and `${NAME:?word}`: the value if set; if not, `sh: NAME: word` on standard error, and the script ends with status 2 before the command runs.
- `set -u`: using a variable that is not set is an error, `sh: NAME: parameter not set`. `${NAME-default}` still works.
- Quotes inside `${NAME-word}` within double quotes, and `~` starting a default word, now follow POSIX.
- **A `case` inside `$( )`.** `$(case $A in a) echo x;; esac)` ended at the pattern's `)`. Counting parentheses cannot tell a `case` pattern's `)` from the end of the substitution. The fix asks the grammar instead: the end is the first `)` after which the text so far parses as a script.

`libc/src/sh.rs:425-442`
```rust
fn command_end(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 1;
    let mut first = None;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let script: String = chars[start..i].iter().collect();
                    if parse(&script).is_ok() {
                        return Some(i + 1);
                    }
                    first.get_or_insert(i + 1);
                    depth = 1;
                }
            }
```

  `case $A in a` does not parse (it has no `esac`), so its `)` is skipped. If no candidate parses, the first `)` counting would choose is used, and the script's own mistake is reported as before.

- **Arithmetic expanded first.** POSIX expands `$((...))`'s text (as if in double quotes) and only then evaluates it, so `$((1+$((2))))` and `$(( ${X-1} + 1 ))` work. The evaluator was rewritten to climb precedence instead of recursing once per level, and nesting is limited to 1,000 parentheses, giving an error instead of a stack overflow (the conformance test's deepest case is 300).

### Why this way

From entries 81 and 82:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the shell runs | A program, `/sh`, started for each command that needs it | Inside `system`: `cd` and assignments would change the caller, and nothing could type `sh -c` |
| Language written in | Rust, in libc, behind a `System` trait; `sh.c` only calls it | C: the language would not be testable on the host without a system |
| A simple command in `system()` | Started by `system` itself | Always `sh -c`: one more program to start for the same result |
| A builtin in a pipeline | A copy of the shell runs it (`sh -c '"$@"'`) | Running it here into the pipe: it can fill the pipe before its reader is started |
| Expanding words | When the command runs | Before the script runs: `X=1; echo $X` would see nothing |
| Unsupported syntax | Refused by name, the whole script, exit 2 | Running the part understood |
| A compound command with redirections, or in a pipeline | A copy of sh runs its source text | Redirecting this shell's descriptors and putting them back for every case: more state, and a loop in a pipeline must run beside the others anyway |
| What a copy is given | The source text, and every function's definition | The parsed command, serialised: a second format to keep right |
| `{ ...; }` alone | Run here, so its `cd` and assignments stay | A copy: a group is not a subshell in sh |
| Arithmetic errors | The command is not run; the shell exits, 2 | 0 for the value: a command would act on a wrong name |
| Patterns | One matcher in sh.rs, for `case` and `${N%p}` | `glob()`: it matches paths, and cannot say which characters were quoted |
| `test -r`, `-w`, `-x` | True if the path exists | Inventing permissions: TheTaaJ has none to read |

### See it work

- **Host, seconds:** `make libc-test` builds `sh.rs` as a test (`rustc --test`) and runs it against the pretend system. Entry 339 counts 47 tests; they include 22 refused scripts with their messages, 15 patterns against the matcher, and the 5,000-deep arithmetic that must fail with an error and not a crash.
- **TheTaaJ** (`make run64`), from the journal testing notes:

| Type | You see |
|---|---|
| `sh -c 'A=a; echo $(case $A in a) echo x;; *) echo y;; esac) $((1+$((2))))'` | `x 3` |
| `sh -c 'set -u; echo $NOPE'` | `sh: NOPE: parameter not set` |
| `sh -c 'echo ${NOPE?no such}; echo never'` | `sh: NOPE: no such`, and nothing else |

- **Automated:** `make pipe64-test` drives `system()` and `popen()` through `sh` (74 checks in entry 81); `make make64-test` runs every recipe of the ported `make` through it; `make conformance64-test` runs libc-test's `functional/wordexp`.

### Since entry 376: `trap`, aliases, the rest of POSIX's builtins, `local` and `pipefail`

Entry 376 (`sh-1`) added what portable scripts use and the shell still refused, and from bash only the two things the user chose (J123):
- **`trap`**: a command run when the shell ends (`EXIT`) or a signal comes. A signal's trap runs between commands, as in other shells, with `$?` kept. On TheTaaJ, `sh` catches the signal through libc's `signal`, whose handler only sets a bit. A system that cannot catch signals refuses the trap instead of keeping one that would never run.
- **`alias` and `unalias`**: a command's first word read as other text. The parser does it, at the start of each command, splicing the alias's tokens in where its name stood; an alias is never expanded inside its own text, and one ending in a blank has the next word looked up too, as POSIX says.
- **`getopts`, `command`, `type`, `hash`, `readonly`, `umask`, `ulimit`, `times`**.
- **`local`** in a function, and **`set -o pipefail`**: a pipeline's status is its last failing command's.

`libc/src/sh.rs:1480-1514`

```rust
    fn expand_alias(&mut self) -> Result<(), Refused> {
        loop {
            let Some((Token::Word(word), start, end)) = self.tokens.get(self.at) else { return Ok(()) };
            let (start, end) = (*start, *end);
            let Some(name) = word.plain() else { return Ok(()) };
            let at = self.at;
            if self.expanded.iter().any(|(expanding, ends)| expanding == name && at < *ends) {
                return Ok(());
            }
            // ...
            let added = tokens.len();
            self.tokens.splice(at..=at, tokens.into_iter().map(|(token, _, _)| (token, start, end)));
            // ...
            self.expanded.push((name, at + added));
            // ...
        }
    }
```

A whole script is still read before any of it runs, so a script that cannot be read does not half run. But an alias must apply to the commands after it. So `Shell::run_text` runs the top-level commands one at a time, and after one that changed the aliases it reads the rest of the text again. A copy of the shell (a subshell, a function in a pipeline) is given the aliases first, then the variables and functions, so the functions are read with them.

Every new `System` method has a default, so the keyboard's shell (which includes `sh.rs`) builds unchanged; until it gives its own, `trap` of a signal is refused there and `command -v` finds builtins and functions but not programs.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When an alias applies | From the next top-level command, the rest re-read | Only from the next script read: `alias x=...` at the top of a script would do nothing |
| A signal's trap | Run between commands, from a bit the handler sets | Run in the handler: the shell's state may be half changed there |
| A system without signals | `trap` of a signal refused, said | Kept: a cleanup that would silently never run |
| `local NAME` with no value | Keeps the value it has, as dash and ash do | Unset, as bash does: the shells scripts for `sh` are tested on keep it |
| `hash` | Keeps no table, says what would not be found | A table: every program is looked for as it starts anyway |
| From bash | `local` and `pipefail` only | Arrays, `[[`, `<(...)`: the user's decision (J123) |

**See it work.** `make libc-test` runs 58 tests of `sh.rs`, 11 of them this entry's. `make pipe64-test` runs `posix.sh` with `sh` on TheTaaJ: an EXIT trap, an alias, `local`, `readonly` kept in a subshell, `getopts` over real arguments, `command -v pipes`, `umask`, `ulimit -n` and `pipefail` with two real programs.

### Read more

- [081 A small shell](../docs/journal/081-a-small-shell.md)
- Entry 376, sh-1: trap, alias, the rest of POSIX's builtins, local and pipefail ([the journal's list](../docs/journal/README.md))
- [082 Control flow in sh](../docs/journal/082-control-flow-in-sh.md)
- [221 The shell's words](../docs/journal/221-shell-words.md)
- [237 The shell's words, second part](../docs/journal/237-shell-words-2.md)

---

## 9. One shell language: the keyboard's shell reads sh

### The idea

Many systems have had two shell languages: an interactive one for people and a scripting one for programs. The cost is that a line that works when typed fails in a script, and the other way round. POSIX's answer is that the interactive shell and the script shell are the same program, with a few extras when interactive: job control, a **line editor** (cursor movement, **history** of earlier lines, **completion** of names with Tab), and errors that abandon the line instead of ending the shell.

### An analogy

Two dialects of one language: a phrase that works at home should work at the office. TheTaaJ chose to teach the receptionist (the interactive shell) the office language (sh) instead of keeping a simpler home dialect. The analogy fails on authority: the receptionist still holds keys the office does not (grants, jobs, the terminal), and keeps them.

### How TheTaaJ does it

Until entry 339 the keyboard's shell had its own parser: words, quotes, `<`, `>`, `>>`, `|` and a final `&`, nothing more. `sh -c` had the whole language. Entry 339 made the keyboard's shell include `libc/src/sh.rs` directly as a module:

`user/src/bin/shell.rs:128-130`
```rust
#[path = "../../../libc/src/sh.rs"]
#[allow(dead_code)]
mod sh;
```

`#[path = ...]` tells the compiler to take the module's source from that file. The file needs only `alloc` (the heap types), so the same source compiles into the C library and into the shell. The shell then implements the `System` trait itself:

`user/src/bin/shell.rs:2549-2558`
```rust
impl sh::System for Keyboard<'_> {
    type Saved = Saved;

    fn pipeline(&mut self, commands: &[sh::Command]) -> i32 {
        self.shell.run_commands(commands, None)
    }

    fn capture(&mut self, command: &sh::Command) -> (String, i32) {
        self.shell.capture(command)
    }
```

`Keyboard<'_>` has a **lifetime** parameter: `Keyboard` holds a reference to the `Shell` (`shell: &'a Shell`), and the `'_` says "whatever lifetime that reference has". The compiler then guarantees the `Keyboard` cannot outlive the `Shell` it points to.

What the keyboard's shell keeps of its own, through the trait's extra methods (each with a default that keeps a script's shell as it was):

- **Its own commands** (`owns`, `own`): `help`, `ps`, `run`, `with`, `jobs`, `kill`, `stty`, `terminal` and the rest, found after the language's special builtins and functions, before its other builtins and programs. `time COMMAND` is `Own::Around`: the language runs the command (`time source /src/build` works) and the shell reads its clocks before and after.
- **Jobs** (`backgrounds`, `background`): `&` is allowed anywhere in a list now (`write f x & wait; cat f`).
- **Ctrl+C in a loop of builtins** (`interrupted`). `while :; do :; done` starts no program for Ctrl+C to stop. The language asks the system at each turn of a loop and each function call; the shell polls its keys and answers yes for a Ctrl+C. The line ends with `stopped (Ctrl+C)`, status 130.
- **`$?`** is now kept: a program's exit code; 127 for a command that is not there; 126 for one that cannot be run; 128 + N for a program ended by signal N; for a pipeline, the last command that failed (as bash's `pipefail`).
- **Subshells and `$(...)`** run as a copy of the language inside the shell's own process (`run_copy`), with what they change kept to themselves; their nesting is bounded (`COPIES_MAX`, 8), and functions calling functions are bounded at 200 deep (`CALLS_MAX`), because `f() { f; }; f` used to end the shell by running out of stack.

**A script's jobs (J84: shell-4b, sh-jobs-2).** `/sh`, the shell for scripts, `system` and make, runs `&` too. Its `System` keeps the jobs (`sh_system.rs`), as the keyboard's does its own. shell-4b gave `$!`, `wait` (none, process numbers, `%N`; 127 for one that is not a job) and `jobs` (`[N] Running TEXT`, `Done`, `Done(STATUS)`), with a job's standard input from `/dev/null` unless redirected. sh-jobs-2 added:
- `kill` (`-s SIGNAL`, `-SIGNAL`, `-l`; a process or a job);
- `wait -n`;
- the job specs `%%`, `%+`, `%-`, `%TEXT` and `%?TEXT`;
- reaping ended jobs before each command;
- a signal with a trap ending `wait` (status 128 + N, the trap run, the job kept), even one that comes just before the wait begins: the handler also sends a byte on a channel the wait waits on (a self-pipe);
- `set -m`, which here only keeps a job's input.

`wait`, `jobs` and `kill` are regular builtins, so at the keyboard its own commands of those names come first, as before.

The keyboard's shell refuses what its programs cannot be given yet, by name: the programs it starts get **no environment** (`export X=1; prog` is refused: "the programs started here are given no environment yet"), because running them without it would quietly do something else than asked.

**The line editor (J83).** While the shell waits at its prompt, it asks the terminal for every key, unechoed, with only Ctrl+C still the terminal's (`MODE_SIGNALS`, section 11), and edits the line itself with a new crate, `lineedit`:

`user/src/bin/shell.rs:755-762`
```rust
    /// The prompt, and the line editor ready for a new line (J83): the
    /// terminal asked for every key, unshown - the editor shows them.
    fn begin_line(&self) {
        let prompt = self.prompt();
        self.set_mode(abi::display::MODE_SIGNALS);
        let columns = self.columns();
        self.editor.borrow_mut().begin(&prompt, columns);
    }
```

`lineedit` is pure logic: bytes in, bytes to show out. It understands Left, Right, Home, End (and Ctrl+B, F, A, E); Backspace, Delete; Ctrl+U, Ctrl+K, Ctrl+W; Up and Down through the history; Ctrl+R to search back; and Tab, for which it hands control back to the shell:

`lineedit/src/lib.rs:70-80`
```rust
/// What a piece of keys came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// More keys, please.
    Going,
    /// Enter: the line, done. Shown, with the new line after it.
    Line(String),
    /// Tab: the shell is to find what could go in place of `word()`,
    /// and give it to `complete`.
    Complete,
}
```

For Tab the shell offers, for a command's name, its own commands, the language's builtins and the files in `/` and `/bin`; for anything else, the names in the directory the word names. Since K267 (shell-6) what comes after a program's name is read from a **description** of the program (`lineedit::complete`): a short text, one rule a line - `-x` an option, offered when the word starts with `-`; `N KIND-OR-WORDS` what argument N is (`files`, `dirs`, `commands`, `services` - the registry's names -, `variables`, `none`, or the words themselves); `* ...` any other argument. It is read from `/etc/complete/NAME` if there is one, else from the descriptions built into `lineedit` for TheTaaJ's own programs and the shell's commands; with none, the argument is a file, as before. After `$` (or `${`) the language's variables are offered, whatever the program. The descriptions are files rather than each program answering `--complete`: nothing is started at a Tab, and a program that cannot be changed can still be described. The history (500 lines) is kept in `/.sh_history`, read at the start and written at `exit`, `poweroff` and `reboot`; `/.shrc`, if present, runs before the first prompt.

Neither of TheTaaJ's terminals moves the cursor by escape sequences, so the editor shows changes using only characters, spaces and Backspace (one cell back). A line longer than a row is edited at its end only, and a change that would have to cross back over a row's start is shown on a new row. Before running a line, the shell puts the terminal back in its default mode, so programs and `read` find it as they always have:

`user/src/bin/shell.rs:3253-3264`
```rust
fn run_typed(shell: &Shell, language: &mut sh::Shell<Keyboard>, mut text: String) -> bool {
    let mut end = text.len().min(LINE_MAX);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    // The terminal as it always was, for what the line runs - programs,
    // `read` - which edits their lines itself.
    shell.set_mode(abi::display::MODE_DEFAULT);
    println!("[shell] line: {text:?} (process {})", taaj::process_id());
    run_line(shell, language, &text);
    println!("[shell] ran {text:?}");
```

`is_char_boundary` makes sure the line is not cut in the middle of a multi-byte UTF-8 character, which would make an invalid `String`.

**Moving to sh changed some lines' meaning.** The journal compared both parsers on all 631 different lines the tests had typed: 598 read the same. Among the rest, `;` now ends a command, `(` starts a subshell, `/*` is a wildcard and `#` starts a comment, so tests that typed C source into `write` now quote it (`"int other(void);"`). Error messages became sh's ("syntax error: ..."), and `cd a b` is now refused ("cd: too many arguments") where it used to go to `a`.

### Why this way

The journal for entry 339 has no decision table; these rows are its stated reasons and bugs:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How many languages | One, `sh.rs`, at the keyboard too | Two: a line that worked in a script did not work when typed, and the other way round |
| Where the keyboard's extras live | Trait methods with defaults (`owns`, `background`, `interrupted`, ...) | A fork of `sh.rs`: two copies of one language to keep the same |
| Environment for programs started at the keyboard | Refused by name until there is one | Running without it: the program would quietly do something else than asked |
| Recursion | Bounded: 200 function calls, 8 nested copies | Unbounded: `f() { f; }; f` ended the user's shell |
| Editing at the prompt | The shell's own editor, the terminal raw | The terminal's line discipline: it has no arrows, no history, no Tab (inferred from J83's "Until now") |
| Drawing the edited line | Characters, spaces and Backspace only | Escape sequences: neither terminal understands them |

### See it work

On TheTaaJ, from the boot test (`LANGUAGE_KEYS`/`EXPECT_LANGUAGE`, `EDIT_KEYS`/`EXPECT_EDIT`, `SH_KEYS`/`EXPECT_C`):

| Type | You see |
|---|---|
| `x=$(echo inner); echo "got $x"` | `got inner` |
| `for f in a b; do echo "loop $f"; done` | `loop a`, `loop b` |
| `nosuch3; echo "status $?"` | `unknown command: nosuch3`, `status 127` |
| `echo welc*` | `welcome` |
| `if cat nofile2; then echo yes; else echo "no file"; fi` | `cat: nofile2: no such file ...`, `no file` |
| `while :; do :; done`, then Ctrl+C | `stopped (Ctrl+C)` |
| `echo piped \| while read w; do echo "got $w"; done` | `got piped` (the loop runs as `/bin/sh`) |
| `echo histone`, then Up, three Backspaces, `two`, Enter | `histone`, then `histtwo` |
| `echo tabf` Tab Tab (with files `tabfileq` and `tabfilez`) | the two names listed; the log says `[shell] Tab listed 2 names: tabfileq tabfilez` |

On the host: `make libc-test` (sh.rs, 47 tests in entry 339) and `cd lineedit && cargo test` (17 tests: `test result: ok. 17 passed`).

### Read more

- [339 One shell language: the keyboard's shell reads sh](../docs/journal/339-shell-1.md)

---
## 10. The terminal as a program, with a channel of its own

### The idea

A **terminal** was once a device: a screen and a keyboard on a serial cable. A **terminal emulator** is a program that plays that role in a window: it draws the text programs send it and turns key presses into the bytes a terminal would send. On Unix a **pseudo-terminal** (pty) is a pair of channels between the emulator and the programs running "on" it; the programs see a terminal device, and the emulator holds the other side. A terminal also answers questions about itself, the first being its size in rows and columns (the `TIOCGWINSZ` request, which `stty size` prints).

Running the emulator as an ordinary program means a crash in it is not a crash of the window system. The cost is one more process on every character's way, so the path from program to screen should be as short as possible.

### An analogy

The terminal is an interpreter in a booth between a speaker (the shell) and an audience (the screen and keyboard). If the interpreter faints, the conference hall (the window server) stays open; a new interpreter takes the booth and reads the transcript kept by the organiser (init) to catch up. The analogy fails on the transcript: a real interpreter could not see what was said before arriving, while TheTaaJ's new terminal finds the whole grid exactly as it was.

### How TheTaaJ does it

Until journal entry 175 the window server (`display`) drew the console inside its own process, so a bug in the console's drawing took the whole screen down. Entry 175 moved it into `term` (`user/src/bin/term.rs`), a program with a window like any other. Entry 176 then gave it its own channel, so text no longer passes through the display:

```
  shell, and every program it gives the screen to
        │  TEXT, MODE, READ, SIZE  (the terminal's own channel)
        ▼
      term ── draws into ──► its window's pixels ──► display composes the screen
        ▲                                               │
        └──────────────── Event::Key (bytes) ───────────┘
        │
        └── whole lines (or raw keys) ──► shell's keys channel
```

**The text outlives the terminal.** `init` keeps a block of memory for the grid (256 KiB) and lends it to each new `term`. The `Grid` struct is `#[repr(C)]` (laid out as C would, so its bytes in shared memory have a fixed shape) and holds plain integers, so whatever bytes a new terminal finds there are a value it can check (`adopt`). A new terminal after a crash says `[term] the text on the screen was kept: 30 lines shown again`. init also keeps both ends of the terminal's channel, so text sent while a terminal is being replaced waits for the new one. A compile-time assertion checks the grid fits:

`user/src/bin/term.rs:81-82`
```rust
// The kept grid must fit in the memory init keeps for it.
const _: () = assert!(core::mem::size_of::<Grid>() as u64 <= abi::display::KEPT_SIZE);
```

`const _: () = ...` declares an unnamed constant; evaluating it runs the `assert!` while compiling, so a grid that grows past the kept memory stops the build.

**What arrives on the terminal's channel** is a set of display messages, matched with slice patterns:

`user/src/bin/term.rs:739-774`
```rust
                    [abi::display::TEXT, bytes @ ..] => {
                        // New text moves what is on the screen: a
                        // selection would no longer be what was chosen.
                        if selection.any && !selection.dragging {
                            selection = Selection::default();
                        }
                        grid.write_all(bytes, &mut |_| {});
                        wrote = wrote.saturating_add(bytes.iter().filter(|&&b| (0x20..0x7F).contains(&b)).count() as u32);
                        if let Some(spoken) = spoken.as_mut() {
                            spoken.shown(bytes, taaj::ticks());
                        }
                    }
                    // ...
                    [abi::display::MODE, mode] => {
                        discipline.set_mode(*mode, &mut |piece: &[u8]| keys.send(piece, |message| sent(taaj::send(shell_keys, message, &[]))));
                    }
                    // The shell waits for the next piece: the keys kept
                    // meanwhile are taken, and shown, now.
                    [abi::display::READ] => {
                        discipline.read(&mut |shown: &[u8]| show(grid, &mut wrote, &mut spoken, shown), &mut |piece: &[u8]| {
                            keys.send(piece, |message| sent(taaj::send(shell_keys, message, &[])))
                        });
                    }
                    // How big this terminal is (K44): to the channel that
                    // came with the question.
                    [abi::display::SIZE] => {
                        if let [answer_to] = *handles {
                            let answer = abi::display::size_answer(place.columns as u16, place.rows as u16);
                            let _ = taaj::send(answer_to, &answer, &[]);
                            // Said for the record: a test reads it there
                            // (K40: the size after a resize), where the
                            // shell's own answer is only on this screen.
                            println!("[term] window {}: told its size, {}x{}", window.id(), place.columns, place.rows);
                        }
                    }
```

`[abi::display::TEXT, bytes @ ..]` matches a message whose first byte is `TEXT` and names the rest `bytes`. `[abi::display::SIZE]` matches a message of exactly one byte. Messages meant for the display (`display stall`, `display keys`) are passed on along a separate link, in order.

**The size question** carries its own answer channel. The asker creates a channel, sends `SIZE` with the sending end attached as a handle, and waits on the receiving end (the shell waits one second, `stty size`; C's `ioctl(TIOCGWINSZ)` does the same, section 12). The answer is five bytes:

`kernel/abi/src/lib.rs:2480-2484`
```rust
    /// A terminal's answer to SIZE.
    pub fn size_answer(columns: u16, rows: u16) -> [u8; SIZE_ANSWER] {
        let (c, r) = (columns.to_le_bytes(), rows.to_le_bytes());
        [SIZE, c[0], c[1], r[0], r[1]]
    }
```

`to_le_bytes` gives a number's bytes in little-endian order (lowest byte first). On a 1024x768 screen the terminal has 81 by 31 cells, so `stty size` prints `31 81` (rows first, as Unix does). On AArch64's serial terminal, the serial port's driver is the terminal and answers 80 by 24, what Unix assumes of a serial terminal it knows nothing about.

A test request, `display crash terminal`, makes `term` panic on purpose. init restarts it and the text comes back.

**The other panes' shells outlive it too (k271-crash-1).** A terminal window can hold up to four shells in tabs and split panes (K271). The first pane's shell writes to the terminal's own channel, whose ends init keeps, so it never noticed a crash. The other panes' channels came to the terminal alone, so before k271-crash-1 they closed with it. Their shells saw the screen gone and ended, and the new terminal asked for new shells. Now the terminal leaves a copy of each pane's two channel ends with init, in its *hold*. This is the same mechanism (K146) the file service uses for its clients' open files and the display for its windows. The new terminal takes them back: the shell, and whatever program was running in it, goes on, and what it wrote meanwhile waits in the channel. A pane closed on purpose is forgotten in the hold too; otherwise init's copy would keep the shell's keys open, and the shell would never get its hang-up.

**Its name: `TERM=taaj` (term-taaj-1).** A program finds out what a terminal understands by its name, the `TERM` variable, looked up in the **terminfo** database: one compiled file per terminal, listing *capabilities* such as `cup` (move the cursor) or `smglr` (set left and right margins) and the bytes for each. TheTaaJ's terminal has an entry of its own, `terminfo/taaj.ti`: xterm-256color's capabilities where the grid does the same thing, the left and right margins that xterm-256color's entry leaves out, and none of what the grid does not draw (dim, blink, line-drawing characters). The compiled file, from ncurses' `tic`, is kept in the tree (`terminfo/t/taaj`, checked against the source by `tools/terminfo-check.sh`) and goes on the run disks in the `terminfo` package, at `/system/share/terminfo/t/taaj`. The shell says `TERM=taaj` unless it was given a TERM: an SSH session's is the client's own terminal's name, which is kept, or `taaj` when the client sent none (`input::pty::session_term`). In the other direction, TheTaaJ's `ssh` is to tell another machine `xterm-256color`, a name every machine knows (chapter 14). [docs/terminal.md](../docs/terminal.md) lists every sequence and every capability. No program on TheTaaJ reads terminfo yet; the entry is there for the first curses port.

**And what each pane was doing at its keyboard (m8-small-1).** Two more things now survive a crash.

The first is the links. The other panes' text is written down as text with escape sequences, and since m8-small-1 a link is written with its address, as OSC 8 around its cells. So a link printed in a tab can still be opened after the crash. A link whose address was changed (cut, or characters taken out of it) comes back as plain text in its colour. It never comes back as a link that looks whole but points somewhere else.

The second is each pane's line discipline, the first pane's too: its mode, and the line typed so far. These are written down beside the text. A shell at its prompt reads raw keys for its own line editor, and a program may have asked for raw keys; after the crash both go on in the mode they had. A half-typed line in the canonical mode is still there to finish. Before this, every pane started again in the default mode, and a program that wanted raw keys had to ask again.

What was written down is read untrusted, because a crash may leave anything in memory. A mode bit that is not known, a line with a control character, or one longer than the discipline takes, and nothing is put back. The log says `[term] the first pane's line discipline was kept: mode 0xc, 0 bytes typed`, and the same for `pane 1`.

### Why this way

Entries 175 and 176 give their reasons in prose; the rows are taken from there:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who draws the console | `term`, a program with a window | The window server: a bug in the console took the whole screen down (entry 175) |
| Where the text is kept | Memory init keeps and lends to each terminal | In the terminal's own memory: lost with the terminal |
| Path of the text | The terminal's own channel (entry 176) | Through the display (entry 175's first step): one more process on every character's way, and a queue the display had to hold |
| The serial terminal's size | 80 by 24 | Asking the far end with an escape sequence: noted as missing; the line does not tell |
| The terminal's TERM | `taaj`, an entry of its own (term-taaj-1) | `xterm-256color`: it promises dim, blink and line drawing the grid does not draw, and has no `smglr` for the margins it does |

### See it work

- **TheTaaJ:** `stty size` prints `31 81` on the PC's 1024x768 screen (the boot test accepts `31 81` or `33 102`); on AArch64's serial terminal, `24 80`.
- **TheTaaJ:** `display crash terminal`: the terminal's window goes for a moment and comes back with the same text. The log has `[term] asked to crash`, `[init] term ended with code -2 - restarting it`, `[term] the text on the screen was kept: N lines shown again` (`EXPECT_TERMINAL` in `make boot64-test`).
- **TheTaaJ:** `echo $TERM` prints `taaj` (`make jobs64-test` checks it). `ls /system/share/terminfo/t` lists `taaj` on a run disk.
- **Host:** `tools/terminfo-check.sh`, then `infocmp -x -A terminfo taaj` shows the entry.

### Read more

- [175 The terminal, a program of its own](../docs/journal/175-display-split.md)
- [176 The terminal's own channel, and its size](../docs/journal/176-terminal-channel.md)

---

## 11. The line discipline, shared by `term` and the serial driver

### The idea

A Unix terminal driver contains a **line discipline**: the code that decides what happens to typed keys before any program reads them. Its main switches, from the POSIX terminal interface (termios):

- **canonical mode** (`ICANON`): keys are collected into a line, Backspace and Ctrl+U edit it, and the reader gets the whole line at Enter. Without it (**raw** or non-canonical mode), each key goes to the reader as it comes;
- **echo** (`ECHO`): typed keys are shown;
- **signals** (`ISIG`): Ctrl+C is not a key but a request to interrupt the program in front (`SIGINT`).

An editor, a pager like `less`, a game, or a password prompt that does not echo all need to switch these. The default is all three on.

### An analogy

The line discipline is a secretary taking dictation. In canonical mode the secretary types the whole sentence, fixes typos, and hands it over at the full stop. In raw mode, every keystroke is passed on as it happens, typos and all. With echo off, the secretary takes the dictation without reading it back. With signals on, "Stop!" is not written down but makes the secretary interrupt the meeting. The analogy fails on timing: TheTaaJ's secretary holds the dictation in a drawer, unseen, until the boss says "I am listening now" (READ), which a human secretary would not do.

### How TheTaaJ does it

Before journal entry 203 the shell edited every line: it was sent every key, showed it, and made the line. No program could get keys as they are typed. Entry 203 moved the line discipline into the terminal, as one piece of pure logic, `input::discipline::Discipline`, used by both terminals: `term` where there is a screen and the serial port's driver (`user/src/bin/serial.rs`) where there is not.

The mode is one byte with the same three bits as termios:

`kernel/abi/src/lib.rs:1679-1684`
```rust
    pub const MODE: u8 = 12;
    pub const MODE_CANONICAL: u8 = 1;
    pub const MODE_ECHO: u8 = 2;
    pub const MODE_SIGNALS: u8 = 4;
    /// A terminal's mode when it starts: all three, as a Unix terminal's.
    pub const MODE_DEFAULT: u8 = MODE_CANONICAL | MODE_ECHO | MODE_SIGNALS;
```

`term` and `serial` both check at compile time that the discipline's own constants equal these (`const _: () = assert!(...)`).

**A key arrives.** The discipline is told what to show (`echo`) and what to send (`send`) through two closures, so it does no input or output itself and is tested on the host:

`input/src/discipline.rs:178-201`
```rust
    pub fn key(&mut self, key: &[u8], echo: &mut impl FnMut(&[u8]), send: &mut impl FnMut(&[u8])) {
        if self.mode & SIGNALS != 0 && key == [CTRL_C] {
            // At once, waited for or not; what was typed before it was
            // for what it stops.
            self.kept_length = 0;
            self.length = 0;
            if self.mode & ECHO != 0 {
                echo(b"^C\n");
            }
            send(&[CTRL_C]);
            return;
        }
        if !self.waited {
            if key.is_empty() || key.len() > 255 || !self.has_room(key.len()) {
                self.dropped += 1;
                return;
            }
            self.kept[self.kept_length] = key.len() as u8;
            self.kept[self.kept_length + 1..self.kept_length + 1 + key.len()].copy_from_slice(key);
            self.kept_length += 1 + key.len();
            return;
        }
        self.take(key, echo, send);
    }
```

Rust notes: `&mut impl FnMut(&[u8])` is a parameter that accepts any closure that can be called with a byte slice and may change what it captured. The caller in `term` passes a closure that writes into the grid; the test passes one that records into a vector.

Two things happen before a key is edited:

- **With signals on, Ctrl+C is taken at once**, drops the line and anything kept, shows `^C` and sends the single byte 0x03, which the shell turns into `SIGINT` for the foreground job.
- **A key is taken only while the reader waits.** The shell says it waits with a one-byte message, `READ`, on its screen: when it waits for a command, and when a program has asked for input (`WANT`). Keys typed meanwhile are **kept, unseen** (up to 4 KiB, `KEPT_MAX`), and taken, edited and shown when the reader next waits.

That second rule came from a bug. The first version showed every key at once, as a Unix terminal does, and the boot test failed: a command typed while the C library's checks ran appeared in front of their output (`rtlibrary: 156 checks, all passed`, where `rt` was the next command). Unix scrambles the screen the same way; TheTaaJ now shows a typed-ahead command where the shell takes it, after the output of the one before.

**Canonical and raw.** In canonical mode, Backspace or DEL remove the last *character* (all its UTF-8 bytes), Ctrl+U the whole line; Enter sends the line with its `\n`; Ctrl+D on an empty line sends 0x04 alone (the end of the input), in a line sends the half line. In raw mode each key is sent as it comes:

`input/src/discipline.rs:239-259`
```rust
    fn take(&mut self, key: &[u8], echo: &mut impl FnMut(&[u8]), send: &mut impl FnMut(&[u8])) {
        let echoing = self.mode & ECHO != 0;
        if self.mode & CANONICAL == 0 {
            // Raw: the key as it is. Shown only if it is something to
            // see - a control code or an escape is not.
            if echoing && (key == b"\n" || key.first().is_some_and(|&b| b >= 0x20 && b != DELETE)) {
                echo(key);
            }
            self.waited = false;
            if key == [CTRL_C] || key == [CTRL_D] {
                // Alone, the shell would take "\x03" for SIGINT and
                // "\x04" for the end of the input. (A Ctrl+C with
                // signals on never gets here: `key` took it.)
                let mut marked = [0u8; LITERAL.len() + 1];
                marked[..LITERAL.len()].copy_from_slice(LITERAL);
                marked[LITERAL.len()] = key[0];
                send(&marked);
            } else {
                send(key);
            }
            return;
```

The **LITERAL** mark (the bytes `\0key\0` before the key) came with termios (entry 341): in raw mode a program that turned signals off must receive Ctrl+C as a key, but the shell, which hands keys on, would otherwise read a lone 0x03 as "send SIGINT" and a lone 0x04 as "end of input". The shell removes the mark (`abi::stream::as_typed`) where keys go to a program.

After every foreground job the shell sends `MODE_DEFAULT` again: a program that left the terminal raw, or crashed in raw mode, does not leave the shell's next line raw. A new terminal also starts in the default mode, unless it replaces one that crashed: then each pane's mode and half-typed line are taken from what the crashed one wrote down (m8-small-1, above).

**Keys typed before the greeting (entry 266).** A terminal that replaces one that crashed must start "as if asked", because its shell is already waiting and will not ask again. But a *first* terminal that did so showed keys typed very early ahead of the shell's greeting. The GUI test, which selects the first 7 cells of the first row expecting `Welcome`, once found `countWe` there: the test had typed `counter` as soon as the log said the shell was ready, and under load `term` took the keys before the greeting. The fix is a second constructor:

`input/src/discipline.rs:135-137`
```rust
    pub const fn not_asked() -> Self {
        Discipline { waited: false, ..Self::new() }
    }
```

`..Self::new()` is **struct update syntax**: every field not named is taken from `Self::new()`. And `term` chooses between the two:

`user/src/bin/term.rs:695-697`
```rust
    // A first terminal waits for its shell to ask before showing keys:
    // the shell's greeting comes first (term-first-keys' bug 1).
    let mut discipline = if restarted { Discipline::new() } else { Discipline::not_asked() };
```

The greeting and the first `READ` travel down the same channel, greeting first, so once a first terminal waits for the `READ`, the greeting is always drawn first. `term` knows it is a restart when init's memory for the text is not blank.

**Keys held, not dropped (entry 177).** Every keyboard driver used to do `let _ = taaj::send(...)` for each key: if the reader's queue (32 messages) was full, the key was gone, silently. One lost Enter made `rm notes` and `cat notes` run as one line, `rm notescat notes`. Now a small queue, `input::held::Held`, keeps what found no room and sends it first next time; only when that is full too is a key dropped, and the driver says so. The terminal keeps the pieces it sends to the shell the same way (`Held<32, PIECE_MAX>`). The keyboard side of this is in [chapter 15](15-graphics-desktop-and-input.md).

**A prompt and another process's line (entry 338).** Two processes can write to the same terminal: a service started beside the shell, and the shell's prompt. On the slower AArch64 machine `keyd`'s line once came after the prompt on the same line: `taaj:/> [keyd] ready: ...`. The program was right; the test's pattern was anchored at the start of a line. Such patterns now allow a prompt before them. The same happened in entry 339 with `aarch64-uefi-test`, whose patterns became `(^|> )booted by uefi`. The general lesson: a line written by a process that does not own the terminal at that moment can land after a prompt.

### Why this way

Entry 203 has no decision table; the reasons below are its stated ones:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who edits a line | The terminal (`term`, `serial`), with one shared piece of logic | The shell: no program could get raw keys, and two programs knew what Backspace means |
| When a typed key is shown | When the reader waits (`READ`) | At once, as Unix does: type-ahead scrambled a program's output |
| Keys while nobody waits | Kept, 4 KiB | Dropped: the tests and people type ahead |
| Ctrl+C with signals | Taken at once, drops kept keys | Kept like other keys: it is meant for what is running now |
| Ctrl+C, Ctrl+D in raw mode | Sent marked as keys (LITERAL) | Sent bare: the shell would read them as SIGINT and end of input (entry 341) |
| After a foreground job | The shell resets the mode | Leaving it: a crashed raw program would leave the shell raw |
| A first terminal | Starts "not asked" (entry 266) | "As if asked": early keys drawn before the greeting |
| A full reader queue | Hold and resend (entry 177) | Drop silently: one lost Enter joins two commands |

### See it work

- **Host, seconds:** `cd input && cargo test`: `test result: ok. 77 passed`. Among them `a_new_reader_sees_keys_typed_before_it_asked_after_its_own_text` (entry 266) and `raw_sends_ctrl_c_and_ctrl_d_marked_as_keys` (entry 341).
- **TheTaaJ:** `stty raw 3`, then `a`, Tab, Enter: `stty: reading 3 keys, raw`, then `raw: 61 | 09 | 0a`: no echo, no line made, Enter a key like any other (in `make boot64-test` and `make aarch64-keys-test`).
- **TheTaaJ:** while `cprimes 100000000` runs, type `echo hi` and Enter: it shows up after the program ends, at the prompt.
- **TheTaaJ:** `display deaf 3`, then type a long line at once: it runs whole after 3 seconds (`abcdefghijklmnopqrstuvwxyzabcd` in the boot test).

### Read more

- [203 The terminal edits the line](../docs/journal/203-line-discipline.md)
- [266 Keys typed before the shell's greeting](../docs/journal/266-term-first-keys.md)
- [177 Keys held, not dropped](../docs/journal/177-held-keys.md)
- [338 keyd's lines after the shell's prompt](../docs/journal/338-keyring-test-2.md)

---

## 12. termios from C

### The idea

**termios** is the POSIX interface by which a C program reads and changes its terminal's settings: `tcgetattr` fills a `struct termios` with the current settings, `tcsetattr` sets them, `cfmakeraw` turns a struct into "raw" settings. The struct has four flag words (`c_iflag` for input, `c_oflag` for output, `c_cflag` for the line, `c_lflag` for the local, line-discipline flags such as `ICANON`, `ECHO`, `ISIG`) and an array of special characters (`c_cc`: which key is erase, interrupt, end of file). `ioctl(fd, TIOCGWINSZ, &ws)` asks the terminal's size. `isatty(fd)` says whether a descriptor is a terminal at all.

The usual pattern of a full-screen program: save the settings, switch to raw, do its work, and put the saved settings back on exit.

### An analogy

termios is the settings panel of a typewriter with many switches. A program that wants raw keys flips three of them, and promises to flip them back. TheTaaJ's typewriter has only three working switches; the others are on the panel, remembered, and connected to nothing.

### How TheTaaJ does it

Journal entry 341 joined the C interface to the three-bit mode. `libc/include/termios.h` uses Linux's struct, flags and numbers, which ports compile against. `tcsetattr` takes only the three bits that exist:

`libc/c/termios.c:48-54`
```c
/* The terminal's mode from the three flags that it has. */
static int mode_of(const struct termios *t)
{
    return ((t->c_lflag & ICANON) ? MODE_CANONICAL : 0)
         | ((t->c_lflag & ECHO) ? MODE_ECHO : 0)
         | ((t->c_lflag & ISIG) ? MODE_SIGNALS : 0);
}
```

Everything else in the struct is kept as it was given, and `tcgetattr` gives it back, so a program that saves and restores finds its settings unchanged; but it changes nothing. `TCSADRAIN` and `TCSAFLUSH` act as `TCSANOW`: a write has already reached the terminal when it returns, and typed keys are the terminal's to keep.

The C side calls into Rust (the C library is part C, part Rust; see [chapter 12](12-the-c-library.md)):

`libc/src/terminal.rs:41-55`
```rust
#[no_mangle]
pub extern "C" fn __taaj_tty_mode(fd: c_int, mode: c_int) -> c_int {
    if isatty(fd) == 0 {
        return -1; // errno set by isatty
    }
    if mode < 0 {
        return 0;
    }
    let Some(screen) = terminal() else { return fail(ENOTTY) };
    let bits = (mode & c_int::from(abi::display::MODE_DEFAULT)) as u8;
    match taaj::send(screen, &[abi::display::MODE, bits], &[]) {
        Ok(()) => 0,
        Err(_) => fail(EIO),
    }
}
```

`#[no_mangle]` keeps the function's name exactly `__taaj_tty_mode` in the compiled object, and `extern "C"` makes it use C's calling convention, so C code can call it. `c_int` is Rust's name for C's `int`.

Which channel reaches the terminal? Standard output when it is the screen, else standard error, which a program started at the keyboard always has (a copy of the shell's screen). So `prog > file` still reaches its terminal, as `less` and `vi` must. `ioctl` understands `TCGETS`, `TCSETS`, `TCSETSW`, `TCSETSF` and `TIOCGWINSZ`; a pipe or a file still gets `ENOTTY`.

The test program `ctty` (in `libc/programs`) reports whether 0, 1 and 2 are terminals, the size, the mode, reads three keys raw with signals off, and restores the mode.

### Why this way

From entry 341's text:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The struct and constants | Linux's | Another layout: ports compile against Linux's |
| Flags the terminal lacks | Kept and returned, not acted on | Refusing them: a program that saves and restores would fail |
| Which channel is the terminal | The screen's: stdout if the screen, else stderr | Only stdout: `prog > file` could not reach its terminal |
| `TCSADRAIN`, `TCSAFLUSH` | Same as `TCSANOW` | Dropping typed keys: the terminal keeps them |

Still missing (from the entry): `VMIN` and `VTIME` (a raw read waits for one key), and pseudo-terminals a program can open.

### See it work

- **TheTaaJ:** `ctty`, then `a`, Ctrl+C, Tab once it says it is raw. The boot test expects `ctty: a terminal: in 1 out 1 err 1`, `ctty: size 31 81` (on 1024x768), `ctty: found: canonical echo signals`, `ctty: keys 61 03 09` (Ctrl+C read as a key, the program not stopped), and `ctty: back: canonical echo signals`.
- **Automated:** `make conformance64-test` includes libc-test's `api/termios`, which compiles since this entry.

### Read more

- [341 termios](../docs/journal/341-shell-2.md)

---

## 13. More than one terminal

### The idea

With one terminal, a program in the foreground has the keyboard until it ends; `&` helps only for programs that need no keys. The ordinary answer is a second terminal: another emulator window, with another shell of its own. Each terminal is the pair "emulator plus shell", joined by two channels: keys from the emulator to the shell, text from the shell (and what it runs) to the emulator.

### An analogy

A second telephone line with its own receptionist. Calls on one line do not block the other. The analogy fails on authority: the second receptionist was hired by the first, and has at most the keys the first one had.

### How TheTaaJ does it

Since `term` is a program (entry 175) and edits its own line (entry 203), another terminal is another `term` and another `shell`. Journal entry 207 added the shell command `terminal`:

`user/src/bin/shell.rs:1605-1623`
```rust
    fn open_terminal(&self) {
        let (Ok((keys_out, keys_in)), Ok((screen_out, screen_in))) = (taaj::channel_create(), taaj::channel_create()) else {
            return self.write(b"terminal: no channels for it\n");
        };
        let Some(terminal) = self.start("term", &[], None, Grant::Terminal, Output::Channel(keys_out), Stdin { channel: Some(screen_in), keyboard: false })
        else {
            close_all([keys_in, screen_out]);
            return;
        };
        let Some(shell) = self.start("shell", &[], None, Grant::Shell, Output::Channel(screen_out), Stdin { channel: Some(keys_in), keyboard: false })
        else {
            // A terminal with no shell: its screen's other end is gone,
            // and it ends by itself.
            self.terminals.borrow_mut().push(terminal);
            return;
        };
        self.terminals.borrow_mut().extend([terminal, shell]);
        self.write(b"terminal: opened, with a shell of its own\n");
    }
```

Read it as wiring:

```
           keys channel
   term ─────────────────────────► shell
   (its stdout)               (its stdin)

           screen channel
   term ◄───────────────────────── shell, and what it runs
   (its stdin)                (its stdout)
```

The new `term` is told it is an extra by its handles; it opens an ordinary window of 64x20 cells with a close box. The new `shell` gets every name the first shell has except "keys" and "display" (`Grant::Shell`), so it can do no more than the shell that opened it. `exit` ends an extra terminal's shell, which ends its terminal; in the first terminal, `exit` says it stays.

The first run found a neat bug: both programs printed their notes with `println!`, which writes to standard output, and each one's standard output is the other's input. The terminal's greeting went to the shell as keys, and when the shell ended, the terminal's next note found no reader and the runtime ended it with `NO_READER`. Now both take their standard streams at the start (`taaj::take_standard_streams`) and their notes go to the kernel log, as a service's do.

### Why this way

From entry 207's text:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What another terminal is | Another `term` and `shell`, started through init like programs | A new kind of service: nothing it would add |
| What the new shell may do | What the opening shell has, minus its keys and screen | More: a shell must not hand out more than it holds |
| Are they jobs? | No: their handles are kept apart (`Shell::terminals`) | Jobs: `jobs` would list them, and `wait` would wait for a terminal to close |
| Notes of `term` and `shell` | To the log, after taking the standard streams | To standard output: each one's output is the other's input |

### See it work

- **TheTaaJ:** `terminal` opens a second window with a shell. The log of `make gui64-test` has `terminal: opened, with a shell of its own`, `[term] another terminal 64x20, in window 3`, `[shell] ready in another terminal (process N)`, and after `exit`, `[term] window 3: its shell has ended - closing`.
- By hand: run `cprimes 100000000` in one terminal while typing `ls` in the other.

### Read more

- [207 More than one terminal](../docs/journal/207-more-terminals.md)

---

## 14. The pager and help

### The idea

A **pager** shows a long text one screen at a time and lets the reader move back and forth and search. It needs the terminal's raw mode (each key as it comes, unechoed) and the terminal's size. `more` was the first Unix pager; `less` is the common one. When its output is not a terminal (for example `less file > copy`), a pager simply copies the text, so it can sit anywhere in a pipeline.

### An analogy

A pager is a reading window cut in a card, slid over a long scroll. The analogy fails on search: a card cannot jump to the next occurrence of a word.

### How TheTaaJ does it

Journal entry 342 answered two problems. `help` had grown to 52 lines, more than the 31-row screen. Now `help` lists only the names, as many to a row as the terminal is wide, and `help NAME` shows the entry for NAME, from a table in the shell:

`user/src/bin/shell.rs:239-245`
```rust
const HELP: &[(&str, &str)] = &[
    ("help", "help [NAME]   the names there is help for; the help for NAME\n"),
    ("echo", "echo TEXT   print TEXT (a word with spaces: \"two words\", 'two words', two\\ words)\n"),
    ("clear", "clear   clear the screen\n"),
    ("uptime", "uptime   the time since the machine started\n"),
    ("mem", "mem   the memory: in use, free, the kernel's\n"),
    ("ps", "ps   the processes\n"),
```

`&[(&str, &str)]` is a slice of pairs: the names an entry is found by, and its text. An unknown name gives `help: nothing on NAME - help lists the names`, status 1.

The pager is a C program, `libc/programs/less.c`, standing on termios (section 12):

`libc/programs/less.c:409-422`
```c
    struct winsize screen;
    if (ioctl(1, TIOCGWINSZ, &screen) == 0 && screen.ws_row >= 2 && screen.ws_col >= 2) {
        rows = screen.ws_row;
        columns = screen.ws_col;
    }
    struct termios before, raw;
    if (tcgetattr(0, &before) != 0)
        fail("the terminal");
    raw = before;
    /* Every key as it comes, not shown; Ctrl+C a key too - it ends this
     * as q does, the terminal put back. */
    raw.c_lflag &= ~(tcflag_t)(ICANON | ECHO | ISIG);
    if (tcsetattr(0, TCSAFLUSH, &raw) != 0)
        fail("the terminal");
```

Its keys: Space, `f`, PgDn forward; `b`, PgUp back; Enter, `j`, Down one line; `k`, Up one line back; `g`, Home the start; `G`, End the end; `/TEXT` Enter search, `n` and `N` next and previous; `h` the keys; `q` or Ctrl+C quit.

Because neither terminal moves the cursor by escape sequences, `less` draws each screen whole after a form feed (which clears `term`'s screen), and breaks long lines itself a column short of the width, so it knows how many rows each line takes. If standard output is not the terminal, or standard input is not the keyboard, it copies the text out whole. That is why `COMMAND | less` prints everything rather than paging: keys reach a program only through its standard input, which is then the pipe, and TheTaaJ has no `/dev/tty` yet.

The first boot test failed with `less: long: this program was not given that`: a program started at the keyboard gets the files only if its **manifest** says so, and `less` had none. `user/manifests/less.manifest` now gives it the read-only file channel, as `cat` has.

### Why this way

From entry 342's text:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A help too long for the screen | Names only, `help NAME` for one | The whole text: its top scrolled away |
| Drawing | A whole screen after a form feed; lines broken by `less` itself | Escape sequences: neither terminal understands them; the terminal's wrapping: `less` could not count rows |
| Output not a terminal | Copy the text out | Refuse: `COMMAND \| less` should still print |
| Files for `less` | A read-only manifest | The full files: a pager only reads |

### See it work

- **Host:** entry 342 tested `less.c` built for Linux with sanitizers, driven in a pseudo-terminal of 10 rows by 40 columns.
- **TheTaaJ:** `less long` (a 300-line file), `/150` Enter, `G`, `q`. The boot test (`LESS_KEYS`) expects `less: long: lines 1-30 of 300`, `lines 150-...`, and `lines 271-300 of 300 (END)`.
- **TheTaaJ:** `help less` prints the entry starting `less FILE, COMMAND | less`; `help nosuch` prints `help: nothing on nosuch - help lists the names`.

### Read more

- [342 A pager, and help a command at a time](../docs/journal/342-shell-3.md)

---
## 15. The everyday tools

### The idea

The Unix toolbox is a set of small text programs that read standard input or files and write standard output, so they combine with pipes:

| Tool | Does |
|---|---|
| `head`, `tail` | the first or last lines (or bytes) |
| `sort` | sorts lines, by text or number, by a chosen field (`-k`) |
| `grep` | prints the lines that match a **regular expression** (a pattern language for text: `ap+le` is "a, one or more p, le") |
| `find` | walks a directory tree and selects files by name, type, size, age |
| `diff` | the smallest set of lines to remove and add to turn one file into another |
| `patch` | applies a `diff` to a file |
| `sed` | a stream editor: a small script applied to each line (`s/old/new/`) |
| `awk` | a small programming language for text in fields and records |
| `tar` | packs a directory tree into one archive file, and back |
| `xargs` | turns words from standard input into the arguments of a command |

A shell script, a Makefile or a configure script brought from elsewhere is made of these as much as of the shell itself. Where POSIX leaves a choice open, scripts are in practice written against GNU's behaviour.

### An analogy

These tools are the hand tools of a workshop: each simple, each doing one job, and useful mostly in combination. The analogy fails on testing: a hand tool is checked by using it; TheTaaJ's tools are checked by comparing every output, byte for byte, with another workshop's tools.

### How TheTaaJ does it

The tools are TheTaaJ's own C programs in `libc/programs`, written in standard C and POSIX only, against TheTaaJ's C library, and put in `/bin` on every disk (`C_TOOLS` in the Makefile: `head tail sort grep find diff xargs sed tar awk patch`). Three journal entries added them:

- **Entry 234 (J47):** `head`, `tail`, `sort`, `grep` (the C library's `regcomp`, which is musl's TRE on TheTaaJ), `find` (with `-exec`, by `posix_spawn`, since there is no `fork`) and `diff` (Myers' algorithm, as GNU's; default and unified `-u` output). The Rust file programs gained `cp -r`, `rm -r`, and `cp`/`mv` of several names into a directory. The C library gained `getline` and `getdelim`.
- **Entry 238 (J91):** `xargs` (380 lines), `sed` (1,260), `tar` (790) and `awk` (3,410, all of POSIX's language). `tar` writes POSIX ustar laid out as GNU's (names sorted, so the same tree always makes the same archive) and reads ustar, pax and GNU long names; it refuses to extract a name with `..`. TheTaaJ has no links, so a hard link in an archive becomes a copy and a symbolic link is reported and left out.
- **Entry 335 (J50):** `patch`, reading unified, context and normal diffs into one list of kept, removed and added lines, with offsets, fuzz, rejects in `FILE.rej`, `-R`, `-N`, `-p N`, and the "\ No newline at end of file" marker in all three forms.

**Held to GNU's tools.** The way these are tested is the interesting part. `make tools-check` builds every tool for the host from the same source, with the address and undefined-behaviour sanitizers, and runs each case through ours and through GNU's:

`tools/tools-check.sh:27-44`
```sh
same() {
    tool=$1
    shift
    "$BUILT/$tool" "$@" > "$WORK/ours" 2> "$WORK/ours.err" < "${INPUT:-/dev/null}"
    ours=$?
    "$tool" "$@" > "$WORK/theirs" 2> "$WORK/theirs.err" < "${INPUT:-/dev/null}"
    theirs=$?
    if [ "${SORTED:-}" = 1 ]; then
        sort -o "$WORK/ours" "$WORK/ours"
        sort -o "$WORK/theirs" "$WORK/theirs"
    fi
    cmp -s "$WORK/ours" "$WORK/theirs" || {
        diff "$WORK/theirs" "$WORK/ours" | head -10
        fail "$tool $* (input ${INPUT:-none}): ours differs from GNU's (above: < GNU's, > ours)"
    }
    [ "$ours" = "$theirs" ] || fail "$tool $*: exit status $ours, GNU's $theirs"
    cases=$((cases + 1))
}
```

The same bytes out, and the same exit status, in the C locale. The cases are the edges such tools get wrong: no new line at the end, an empty file, counts past the end, negative numbers and decimals, equal keys. The count grew from 199 (entry 234) to 644 (entry 238) to 690 (entry 335). `diff` is held differently, since two shortest edits can differ: ours must remove and add as many lines as GNU's, and `patch` must turn the first file into the second with it. The comparison found real mistakes before anything else saw them: `sort -n -u` treating `.5` and `-.5` as equal, `find` exiting 2 where GNU exits 1, `sed` dropping the blanks of `i\   text`, `patch` losing "\ No newline at end of file" in the normal form.

`awk` differs from gawk in three places on purpose, following POSIX: `010` is ten (gawk reads octal), only the first character of `RS` is used, and error messages are worded differently (the statuses match).

**On TheTaaJ itself**, `make tools64-test` boots both machines and runs commands at the shell, comparing each output line with what the host's build of the same tool prints:

`kernel/kernel64/scripts/tools-test.sh:51-59`
```sh
COMMANDS="sort -n -k 2 t/fruit
sort -u t/fruit
head -n 2 t/fruit
tail -n 2 t/fruit
grep -c apple t/fruit
grep -n -E 'ap+le|fig' t/fruit
find t -name '*.c'
find t -type d
diff t/a.c t/b.c"
```

A second list runs `sed`, `awk`, a `sort | awk` pipeline, `xargs`, `tar -c`, `-t` and `-x`, and `patch` forwards and with `-R`, each with the grant it needs (`with readonly`, `with files`, `with programs`). Only a pipeline's first program can be given more by `with`, which is why `xargs` reads its words from a file there (GNU's `-a`, added for this).

### Why this way

From entries 234, 238 and 335:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Ported or written | Our own, in standard C and POSIX | Porting GNU's: (the journal does not give a reason; inferred) they depend on far more of a system than TheTaaJ's C library had |
| Held to | GNU's tools: same output, same status, every case | POSIX alone: it leaves messages and choices open, and every script and person knows GNU's (entry 335) |
| Testing `diff` | Same counts as GNU's, and `patch` must apply it | Byte equality: two shortest edits can both be right |
| `patch` cut off inside a hunk | Refused, "malformed patch at line N", nothing changed | GNU's: fill with blank lines, then fail (entry 335) |
| Already-applied patch without `-N` | Rejected, as POSIX says | GNU's: ask at the terminal; there is no one to ask in a script |
| `FILE.orig` | Only with `-b` | Whenever a hunk fails: files the caller did not ask for |
| One form inside `patch` | All three diff forms read into one list | Three appliers: three sets of bugs |
| A `git`-like tool | Not now | Nothing on TheTaaJ needs one yet; `diff` and `patch` carry changes both ways |

### See it work

- **Host:** `make tools-check` (needs GNU's tools and GNU patch on the host): `tools-check: 690 cases, all the same as GNU's` at entry 335.
- **Both machines, booted:** `make tools64-test`: `the everyday tools (x86_64): N commands as the host's build says, tar -x, and cp -r, mv, rm -r`, and the same for aarch64.
- **TheTaaJ**, from the journal testing notes:

| Type | You see |
|---|---|
| `with readonly grep -n apple docs/readme` | the lines with `apple`, numbered |
| `with readonly awk '{ n += $2 } END { print n }' docs/readme` | the sum of the second words |
| `with files tar -cf all.tar docs`, then `with readonly tar -tf all.tar` | the archive made, then its names |
| `write a.txt one`, `write b.txt two`, `with readonly diff -u a.txt b.txt > ab.diff`, `with files patch -i ab.diff a.txt`, `cat a.txt` | `diff exited with code 1`, `patching file a.txt`, `two` |

### Read more

- [234 The everyday tools](../docs/journal/234-tools.md)
- [238 sed, awk, tar and xargs](../docs/journal/238-text-tools.md)
- [335 patch](../docs/journal/335-ports-patch.md)

---

## 16. Using TheTaaJ day to day

### The idea

All of the above adds up to a working text environment. This section is a short map of it, taken from `docs/using-taaj.md`, the project's own user guide, so that the pieces of this chapter can be seen together.

### An analogy

A tour of a house after reading its plans: the plans explain why each wall is where it is; the tour shows which door to use. The analogy fails in one place: this house's doors are capabilities, and a program you bring in sees only the rooms you open for it.

### How TheTaaJ does it

**Starting it.** `make run64` builds everything and boots TheTaaJ in QEMU (BIOS, four CPUs, 512 MiB). The QEMU window is the screen: the terminal is a window on a desktop. The terminal you started `make` in shows the kernel's log, the serial port. `make run-aarch64` runs the ARM machine (emulated, slower), where the serial line is the terminal. `poweroff` and `reboot` stop it in order.

**The shell line.** The shape is the usual one:

| Line | What it does |
|---|---|
| `ls`, `cat notes`, `wc notes` | run a program from the disk, with its arguments |
| `cat notes > copy`, `>> log`, `< input` | output into a file, added to one; input from one |
| `cat long \| wc` | the first's output is the second's input |
| `primes &`, `jobs`, `kill 1`, `wait` | background jobs |
| `time cat long` | run it, and say how long it took |
| `cd docs`, `cd ..`, `cd`, `pwd` | move around; `cd` alone goes to the root |
| `source script` | run a file's lines, stop at the first that fails |
| `echo "two words"` | quotes keep spaces in one argument |

Ctrl+C stops the foreground program; Ctrl+D ends what you type to a program reading the keyboard. At the prompt, the arrows, Home, End, Up/Down history, Ctrl+R and Tab work (section 9). `stty raw 5` shows the bytes the next five keys send.

**What a program may touch.** A program started by name opens no files at all unless its manifest gives it some. You decide what more it gets: `with readonly mine notes` (read every file, change none), `with files mine notes` (read and change), `with programs mine` (and start programs: `make`, a compiler driver). `mine < notes > out` needs none of them, because the shell opened those two files and handed over channels (section 4).

**Files and the host.** The disk `build/taaj-disk.img` is kept between runs. With QEMU closed, `tools/tfstool-rs/target/release/tfstool` lists, puts and gets files on it from the host.

**Writing programs on TheTaaJ.** `edit hello.c`, `tcc hello.c -o hello`, `hello`; and `cd /src/libc/programs`, `with programs make`. `source /src/build` rebuilds the C library and its programs on TheTaaJ (see [chapter 13](13-toolchains-and-self-hosting.md)).

**More terminals and windows.** `terminal` opens another terminal with its own shell; `counter &` opens a window program. The desktop's keys are in [chapter 15](15-graphics-desktop-and-input.md).

**When something goes wrong.** Every driver and service is a supervised program: F12 crashes the keyboard driver, F11 makes it hang, and typing comes back a moment later. `display stall 5`, `fs stall 5` and `disk stall 5` freeze a service the same way. A program that misbehaves is ended, with a crash report in `/var/log/crashes`; `log` shows the system log (see [chapter 18](18-observability-and-debugging.md)).

### Why this way

The guide states one rule that the whole chapter follows, and it is worth putting in the same table form:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a program started at the keyboard gets | Its arguments, the keyboard, the screen, and its manifest's names; more only by `with` | Everything the shell has: "a program reaches only what it was given" (`docs/using-taaj.md`) |
| Redirected files | Opened by the shell, handed over as channels | Given to the program: it would need the file service and its authority |

### See it work

Almost everything in this chapter's "See it work" parts is part of `make test64`, which checks the whole system automatically (the journal records runs of 45 to 52 minutes, longer when LLVM must be rebuilt). To use it by hand: `make run64`, then type at the prompt in QEMU's window.

### Read more

- [docs/using-taaj.md](../docs/using-taaj.md)

---

## Summary

- The console is a grid of character cells with a cursor, in a host-tested crate (`console`). Its 5x8 font is compiled from a text file at build time; a broken font fails the build.
- Drawing compares the grid with a copy of what is shown and paints only the difference, after taking every waiting message; the writer waits up to a second for a busy screen, then drops and marks it stalled. `cat` of 270 KB went from more than 10 s to 1.82 s, mostly by making the debug log asynchronous.
- The terminal is a program, `term`, with a window, its own channel, and a grid kept by init across crashes. It answers its size (`stty size`: `31 81` on 1024x768).
- The shell divides a line into words once, and arguments travel as zero-terminated strings, as `argv` does.
- Standard input, output and error are channels handed to a program at start; a stream ends when its channel closes. Redirection makes the shell the far end; a pipe is a plain channel the shell gives away and keeps no end of.
- A writer whose reader has gone is ended by its runtime with `NO_READER`, TheTaaJ's equivalent of `SIGPIPE`.
- Every job, foreground or background, is served by one loop and one `object_wait`. `kill` names jobs, because the shell holds handles only to what it started.
- A typed key belongs to whoever reads next: a program says `WANT` before it waits for keyboard input, and the terminal shows typed-ahead keys only when its reader says `READ`.
- The line discipline (canonical, echo, signals) is one piece of logic shared by `term` and the serial driver; termios's `tcsetattr` maps onto its three bits, and Ctrl+C and Ctrl+D in raw mode travel marked as keys.
- One shell language: `libc/src/sh.rs` is a full POSIX shell behind a `System` trait, used by `sh -c`, `system()`, `make`, `wordexp()` and the keyboard's shell. Where Unix would fork, it starts itself again with the text to run.
- The prompt has a real line editor (`lineedit`): cursor keys, history in `/.sh_history`, Ctrl+R, Tab completion.
- `terminal` opens another terminal with its own shell; `less` pages a file; `help NAME` shows one entry.
- The everyday tools are TheTaaJ's own C programs, each held byte for byte to GNU's on 690 cases.

## Glossary

- **argv**: the list of a program's arguments; in TheTaaJ, zero-terminated strings in one message.
- **Backpressure**: slowing a fast producer to the speed of a slow consumer instead of losing data.
- **Background job**: a job the shell starts and does not wait for (`&`).
- **Bitmap font**: glyphs stored as grids of on and off dots.
- **Builtin**: a command run inside the shell itself (`cd`, `export`, `read`).
- **Canonical mode**: the terminal collects and edits a line, and hands it over at Enter (`ICANON`).
- **Capture**: running a command and collecting its output, for `$(...)`.
- **Character cell**: one position of the console's grid, holding one character.
- **Command substitution**: `$(command)`, replaced by the command's output.
- **Compound command**: `if`, `while`, `for`, `case`, `{ }`, `( )`.
- **Control code**: a byte below 0x20 that is an instruction, not a character.
- **const fn**: a Rust function the compiler can run at compile time.
- **Damage**: the part of the screen that changed and must be redrawn; a damage rectangle bounds it.
- **Echo**: the terminal showing what is typed.
- **Exit code**: the number a program ends with; 0 means success.
- **Field splitting**: dividing an unquoted expansion into words at the characters in `IFS`.
- **Foreground job**: the job the shell waits for; Ctrl+C stops it.
- **Glob, wildcard**: a pattern (`*`, `?`, `[...]`) matched against file names.
- **Glyph**: the picture of one character.
- **Here-document**: text given inline to a command's input (`<<END`).
- **Job**: what one command line started: a program or a pipeline.
- **Line discipline**: the terminal's code that edits, echoes and signals before a program reads.
- **Line editor**: the shell's own editing of the prompt line (`lineedit`): cursor, history, completion.
- **LITERAL**: TheTaaJ's mark before a Ctrl+C or Ctrl+D sent as a key in raw mode.
- **Manifest**: a file listing what a program started at the keyboard is given (`user/manifests/NAME.manifest`).
- **NO_READER**: exit code -1002, given to a program whose output's reader has gone.
- **Pager**: a program that shows text a screen at a time (`less`).
- **Pipe**: a channel joining one program's standard output to the next one's standard input.
- **Pseudo-terminal**: a pair of channels between a terminal emulator and the programs on it.
- **Raw mode**: each key goes to the reader as it comes, unedited.
- **READ**: the shell's message to its terminal: "I wait for the next piece".
- **Redirection**: pointing a program's standard input or output at a file (`<`, `>`, `>>`).
- **Shell**: the program that reads command lines and runs them.
- **Signal**: a notification that interrupts a program; here mainly `SIGINT` from Ctrl+C.
- **Standard input, output, error**: the three streams a program is handed at start.
- **Stream**: bytes in order, with no message boundaries; ends when its channel closes.
- **Subshell**: `( ... )`, run so that it cannot change the shell around it.
- **System trait**: what `sh.rs` asks of the system it runs on.
- **termios**: the POSIX C interface to a terminal's settings.
- **Terminal emulator**: a program that plays the role of a terminal in a window (`term`).
- **Trait**: in Rust, a set of functions a type promises to provide.
- **Type-ahead**: keys typed before the reader asks for them.
- **WANT**: a program's message up its keyboard input: "I am about to wait for input".
