# The terminal's control sequences

What TheTaaJ's terminal (`term`, drawing a `console::Grid`) does with the
bytes a program writes to it - since K269 (branch term-1), a subset of
xterm's. The shell sets `TERM=taaj` (term-taaj-1; `xterm-256color` before
it), its own variable, not exported (since shell-env-1 programs get the
exported variables, and exporting TERM is a step of its own). `taaj` is
TheTaaJ's own terminfo entry (below), and everything in this file is what
a program told that may send. A shell given a TERM in its environment
keeps that one instead, exported (winch-1): an SSH session's, the name of
the client's own terminal (pty-req) - or `taaj` when the client named
none.

## Characters and control codes

| Bytes | What happens |
|---|---|
| UTF-8 | A character in a cell (two for a wide one, none for a mark: with the character before it) |
| `\n` | To the start of the next line (the shell's line ends: no `\r` needed); at the scrolling region's bottom, the region scrolls |
| `\r` | To column 1 |
| `\b` | Left one column (nothing erased: `"\b \b"` erases) |
| `\t` | To the next multiple of 8, never past the last column; nothing written over (term-25: before, spaces were written up to it, wiping what was there) |
| `\v` | Down a line |
| `\f` (form feed) | Clears the screen, cursor home |
| BEL and the rest | Nothing |

## ESC sequences

| Sequence | Name | What happens |
|---|---|---|
| `ESC 7`, `ESC 8` | DECSC, DECRC | Save, restore the cursor and the colours |
| `ESC D` | IND | Down a line, scrolling the region at its bottom |
| `ESC E` | NEL | To the start of the next line, scrolling at the bottom |
| `ESC M` | RI | Up a line, scrolling the region down at its top |
| `ESC 6`, `ESC 9` | DECBI, DECFI | Back, forward index (k269-columns-1), as xterm: a column left, right; at the left (right) margin - the screen's edge while no margins are set - the columns between the margins move right (left) by one instead, in the scrolling region's rows: a blank column in at the left margin, or the left margin's column out and a blank one in at the right margin. The cursor stays. Outside the margins only a move, up to the screen's edge; at the margin from a row outside the region, nothing |
| `ESC c` | RIS | Full reset: the main screen, cleared; colours, modes and region as new. The history stays |
| `ESC ( B` and `ESC )`, `*`, `+`, `-`, `.`, `/`, `#`, `%`, space with a byte | Character sets, line sizes | Swallowed: one character set, UTF-8 |
| `ESC ]` ... BEL or `ESC \` | OSC | Never shown. `0` and `2` (term-17): the pane's title, its tab's name in the tabs' bar - control and bidi controls taken out, 64 characters at most. `52`: the clipboard set, **only with the setting `terminal.clipboard-write=allow`** (off by default: any output could put a command there), with a notice on the screen each time; asking what it holds (`?`) is never answered; more than 9 KiB, or not base64, refused. `10;?`, `11;?` (term-22): the terminal's text and background colours told, and `4;N;?` palette entry N's (at most four in one), always as `ESC ] 11 ; rgb:RRRR/GGGG/BBBB ESC \`, made from numbers alone, never from what the program sent, so no question can make the terminal type text back to the shell. Setting colours is not done: they are the user's (theme, high contrast). `7;file://HOST/PATH` (term-23): where the program is, recorded as the pane's directory, for the next start's layout (as the shell's own is, term-18), only for this machine (no host, or `localhost`), %-decoded, and only a path `abi::stream::directory_of` takes (absolute, UTF-8, no control character, 240 bytes at most). Never logged. `8;params;ADDRESS` ... `8;;` (term-24): a link. Its text is drawn underlined, in its colour, and keeps its link as it scrolls into the history. A Ctrl+click on it **shows its whole address** over the pane's bottom rows, inverted, until the next key or click. A second Ctrl+click on the same link within 10 s opens it, only if the address is a file's path: one starting with `/`, or `file:///...` (`file://localhost/...`) %-decoded. It opens the way a path Ctrl+clicked in the text does (the shell's OPEN, the path its own argument). Any other address (`http:`, `mailto:`, another machine's file) is shown and never opened: there is no browser yet. The address is kept cleaned as a title is (no control or bidi characters) and at most 512 bytes; one so changed is shown and never opened. 64 links at once per pane: past them the oldest becomes plain text. The address is never logged. Others (an icon's name): nothing |
| `ESC H` | HTS | A tab stop at the cursor's column (term-26) |
| `ESC P $ q` setting `ESC \` (or BEL) | DECRQSS | A program asks a setting (k269-reports-1). The cursor's shape (`SP q`) is answered `ESC P 1 $ r N SP q ESC \`, the pen (`m`) `ESC P 1 $ r 0;...m ESC \` as SGR, the scrolling region (`r`) `ESC P 1 $ r T;B r ESC \`, and the left and right margins (`s`, k269-margins-1) `ESC P 1 $ r L;R s ESC \` (the screen's edges while DECLRMM is off). Any other setting gets `ESC P 0 $ r ESC \`. The answer is made of the terminal's own numbers, never of the question's bytes |
| `ESC P` (any other), `ESC X`, `ESC ^`, `ESC _` ... `ESC \` | DCS, SOS, PM, APC | Swallowed whole |
| `ESC =`, `ESC >` | DECKPAM, DECKPNM | The keypad in the application's form (term-6): its digits, `.`, `+`, `-` and `*` send `ESC O` and xterm's letter (`p` to `y`, `n`, `k`, `m`, `j`), whatever Num Lock says, and its Enter and `/` `ESC O M` and `ESC O o` (term-12; terminfo's `kent`, `kpDIV`); back to its own characters |
| Any other | | Nothing |

## CSI sequences (`ESC [` ... final byte)

A missing number, or 0, is 1 for the counts. Up to 16 numbers; more and
the sequence is ignored. `:` is read as `;`.

| Sequence | Name | What happens |
|---|---|---|
| `CSI n A`, `B`, `C`, `D` | CUU, CUD, CUF, CUB | Up, down, right, left n; not out of the scrolling region from inside it, nor past the left and right margins from inside them (k269-margins-1) |
| `CSI n e`, `a` | VPR, HPR | Down, right n |
| `CSI n E`, `F` | CNL, CPL | Down, up n, to column 1 |
| `CSI n G`, `` ` `` | CHA, HPA | To column n (from the left margin in origin mode, k269-margins-1) |
| `CSI n d` | VPA | To row n |
| `CSI r ; c H`, `f` | CUP, HVP | To row r, column c (from 1) |
| `CSI n J` | ED | 0 to the end of the screen, 1 from its start, 2 all of it, 3 all and the history |
| `CSI n K` | EL | 0 to the end of the line, 1 from its start, 2 all of it |
| `CSI n L`, `M` | IL, DL | Lines in, out at the cursor's (inside the region); with left and right margins, only from inside them and only their columns, the cursor to the left margin (k269-margins-1) |
| `CSI n @`, `P`, `X` | ICH, DCH, ECH | Blanks in, characters out, characters blanked at the cursor; from inside the left and right margins, ICH and DCH move the cells up to the right margin only (k269-margins-1) |
| `CSI n ' }`, `CSI n ' ~` | DECIC, DECDC | n blank columns in, n columns out, at the cursor's column (k269-columns-1), as xterm: in every row of the scrolling region, up to the right margin (the screen's edge while none is set), each row as ICH or DCH would do it; the cursor stays; 0 or none is 1. With the cursor outside the region or the margins, nothing |
| `CSI n I`, `Z` | CHT, CBT | Forward, back n tab stops (term-25) |
| `CSI 0 g`, `CSI 3 g` | TBC | The tab stop at the cursor's column cleared, or every one (term-26) |
| `CSI ? 5 W` | DECST8C | A tab stop every 8 columns again, as at the start (k269-reports-1) |
| `CSI 2 $ w` | DECRQTSR | Answered `ESC P 2 $ u 1/9/17... ESC \` (DECTABSR): each tab stop's column from 1 (k269-reports-1); not answered if the list would not fit the replies' 128 bytes (a 320-column screen's 40 stops) |
| `CSI n SP q` | DECSCUSR | The cursor's shape (term-27): 1 and 2 a block, 3 and 4 an underline, 5 and 6 a bar; the odd ones blink (k269-reports-1: half a second shown, half hidden, in the pane with the keys while the window has them; shown again at once at a key or output). 0: the terminal's own, steady |
| `CSI ! p` | DECSTR | The soft reset (term-26) |
| `CSI n b` | REP | The character just put, n more times (term-25), wrapping as written ones do; nothing after a control code or another sequence |
| `CSI 4 h`, `l` | IRM | Insert mode (term-25): a character moves the rest of the row right, the end off the edge; or writes over (the default). Other ANSI modes: nothing |
| `CSI n S`, `T` | SU, SD | The region up, down n - between the left and right margins only, if they are set (k269-margins-1) |
| `CSI t ; b r` | DECSTBM | The scrolling region rows t to b (none: the whole screen); the cursor home |
| `CSI s`, `CSI u` | SCOSC, SCORC | Save, restore the cursor (`CSI s` only while DECLRMM is off) |
| `CSI ? 69 h`, `l` | DECLRMM | Left and right margins on (k269-margins-1): `CSI s` is DECSLRM, below. Off: the margins are the screen's edges again |
| `CSI l ; r s` | DECSLRM | While DECLRMM is on: the left and right margins, columns l to r (at least two; none: the whole width); the cursor home (k269-margins-1). Between them, as xterm: text wraps at the right margin to the left margin of the next row, CR goes to the left margin, a line feed at the region's bottom (and RI, SU, SD, IL, DL) scrolls only the columns between them, and nothing goes into the history. Outside them, a line feed at the bottom does not scroll. Origin mode counts columns from the left margin. The soft reset, the full reset and a resize put the margins at the edges |
| `CSI ... m` | SGR | Colours and style, below |
| `CSI ? 25 h`, `l` | DECTCEM | Show, hide the cursor |
| `CSI ? 7 h`, `l` | DECAWM | Wrap at the right edge (the default), or write over the last column |
| `CSI ? 1049 h`, `l` (and 47, 1047) | | The alternate screen: the main one kept aside with its cursor (and origin mode, as DECSC keeps it: k269-reports-1), a blank one shown; back as it was |
| `CSI ? 1000 h`, `l`; `CSI ? 1002 h`, `l` | | Mouse reports (K273): presses and releases; with moves while a button is held. One at a time: setting one replaces the other, resetting either ends them |
| `CSI ? 1006 h`, `l` | | The reports in SGR's form, `CSI < b ; x ; y M` (`m` for a release), any column |
| `CSI ? 1048 h`, `l` | | Save, restore the cursor |
| `CSI ? 1 h`, `l` | DECCKM | The cursor keys (and Home, End) in the application's form, `ESC O A`, or the normal one, `ESC [ A` (term-6) |
| `CSI ? 1003 h`, `l` | | Any-motion tracking (term-6): every move of the pointer over the pane reported, a button held or not - a move with none as button 3 and 32, xterm's `35`. One tracking mode with 1000 and 1002. The terminal asks the desktop for the moves with no button held only while some pane's program has 1003 on (term-8) |
| `CSI ? 1004 h`, `l` | | Focus reports (term-6): `CSI I` when the window gets the keys, `CSI O` when it loses them, to the pane that has the keys |
| `CSI ? 2004 h`, `l` | | Bracketed paste (term-6): a Ctrl+Shift+V paste, or a drop, comes between `CSI 200 ~` and `CSI 201 ~`. A program can ask the same with the mode (`abi::display::MODE_PASTE`, term-16), writing nothing to the screen: the shell's line editor does. Outside the canonical mode the marks go through the line discipline with the paste, so the end never overtakes it, and always arrives. A paste cannot end itself early: its escapes are dropped |
| `CSI 5 n` | DSR | Answered `CSI 0 n`: "in working order" (term-6) |
| `CSI 6 n` | DSR, CPR | Answered `CSI r ; c R`: the cursor's row and column, from 1 (term-6) |
| `CSI c`, `CSI 0 c` | DA | Answered `CSI ? 1 ; 2 c`: a VT100 with advanced video, what programs test for (term-6) |
| `CSI > c` | DA2 | Answered `CSI > 1 ; 10 ; 0 c`: a VT220, firmware 10 (term-6) |
| Any other | | Swallowed to its final byte, nothing done |

The answers to reports (term-6) are typed back to the program as if from
the keyboard, past the line discipline, as the mouse's reports are: a
program that asks reads raw keys. They are kept in the grid until the
terminal takes them, after each piece of the program's text; at most
`console::REPLIES_MAX` (128) bytes between two looks - an answer that
does not fit is dropped whole, never cut.

Erasing (ED, EL, ECH, IL, DL, ICH, DCH, the scrolls) fills with the
current background colour, as xterm's `bce`.

## SGR: colours and style

| Numbers | What |
|---|---|
| 0 (or none) | Everything back to the terminal's own |
| 1, 3, 4 (21), 7 | Bold, italic, underlined, inverse |
| 22, 23, 24, 27 | Each off again |
| 30-37, 90-97; 40-47, 100-107 | The 16 colours, text and background |
| 39, 49 | The terminal's own text, background colour |
| 38;5;n, 48;5;n | One of xterm's 256 |
| 38;2;r;g;b, 48;2;r;g;b | 24-bit colour, exact (term-7): up to 4096 different ones at once in a terminal's screen and history; one of xterm's 256 takes none of them. Past that, the history's colours that are not on the screen become the nearest of the 256, and what is on the screen stays exact |
| 2, 5, 8, 9 and the rest | Not drawn |

Bold, italic and underline are drawn from the 5x8 bitmap font (bold
doubled a pixel, italic slanted, underline its bottom row); characters
beyond ASCII, and every character in the TrueType face (below), get
bold and italic made from the regular face (term-2, K272). In high contrast every cell is pale text
on black, whatever colours it asked for; inverse is kept.

## The history

The last 20,000 lines that scrolled off the top of the main screen
(`console::HISTORY_LINES`), fewer if they are long - they share 960 KiB
(`console::HISTORY_BYTES`; k270-budget-1, 768 KiB and 5000 lines
before). A row costs eight bytes, a byte a character for ASCII and
Latin-1, two more for any other character of the Basic Multilingual
Plane (Cyrillic, Greek, Devanagari, Chinese, box drawing; k270-bmp-1,
four before), four more past it (an emoji), and six bytes a change of
colour or style: about 20,000 rows of a build's output, 11,000 plain
rows of 80 characters, 3000 of 320, 5200 of 60 Cyrillic or Devanagari
letters, 6000 rows of 39 Chinese characters.
Shift+Page Up and Shift+Page Down move a page (the window's rows less
one), the wheel three lines a click; any key typed, or any text shown,
goes back to the bottom. The alternate screen has none.

**Past that, a second history in the terminal's own memory**
(k270-more-1, `console::Deep`): the rows that leave the 960 KiB go
there instead of away - 8 MiB a pane by default, the setting
`terminal.scrollback` (MiB a pane, 0 for none, 256 at most; read when
the terminal starts, and taken at once when it changes while the
terminal runs: k270-more-2, a smaller value drops the oldest lines
there and then). With it a pane keeps about 149,000 rows of a build's
output, 93,000 plain rows of 80, 46,000 of 60 Cyrillic letters, 53,000
of 39 Chinese characters (k270-more-2; 135,000, 87,000, 45,000, 50,000
before, when its rows' list counted against the budget too). Scrolling, search, a double click's
word and a resize see one history: the newest 960 KiB, then the rest,
oldest at the top. Rows there keep their text; a 24-bit colour becomes
the nearest of the 256 and a link becomes plain text in its colour (the
colour and link tables are the screen's). When the terminal is short of
memory (its memory limit, or the heap says no) the oldest lines go
first; the terminal never fails for it.

**A cell's marks** (combining characters: an accent after its letter, a
vowel sign) are kept in both histories, up to three a cell as on the
screen (k270-more-2; before, they were dropped as the row scrolled off,
and "é" written as e and U+0301 came back as "e"). A marked cell costs
its marks' two bytes each, and its base's own bytes as before; a row
without marks costs what it did. A search compares a cell's base, as on
the screen.

**A search that finds nothing** in a full 8 MiB history takes about a
third of the time it did (k270-more-2, measured in its journal): each
history line's characters are read once, and a column is passed over at
once when the needle's first characters cannot start there.

**Through a crash of the terminal only the newest 960 KiB are kept**,
with the rest of its text, in the memory init keeps for it; the history
in the terminal's own memory goes with it. Every pane has its own; the
other panes' text through a crash is what their slots there hold (about
90 KiB each) - and, since small-term-1 (K270), their history up to 1 MiB
each: memory of the terminal's own left with init in its hold
(`history.1` to `history.3`), written again when the pane had output,
read back untrusted. A room holds only rows already gone into the
history (`Grid::kept_rows`), which never change; the slot holds the
newest rows and the screen (`Grid::kept_slot`). Both say the number of
their first row - rows pushed into the history since the pane began,
counted as rows (a long line's wrapped rows each count), not as lines -
and an epoch, bumped when the history's rows change otherwise (wrapped
again at a new width, cleared, a smaller scrollback, a reset). Put back,
the room's rows numbered below the slot's first come first, then the
slot (`console::join_kept`): no text compared, no line twice, one line
break between them. A room of another epoch is not used: the slot alone.
The log says `window W: pane P's history came back from init: N bytes
(its slot holds M; R older rows from its room)`.

## A new width: the text wrapped again (term-19)

When the window, or a pane, gets narrower or wider, the text is wrapped again at the new width:
- what a long line wrapped onto several rows is joined again when the window widens;
- what would now cross the edge goes onto the next row when it narrows.

That holds for the history and for the screen, as in VTE's and kitty's terminals; xterm cuts instead.

- **Which rows are one line:** a row that a long line filled to the edge and went on from is marked as going on (`Grid::wrapped`; in the history, a flag in the line's header). Those rows are one logical line.
- **Erasing breaks a line:** erasing a row to its end (`ESC [ K`) ends its line there. Clearing the screen ends the history's last line.
- **Wide characters** never part. One that does not fit at a row's end starts the next row, and the blanks it leaves are not part of the line.
- **The cursor** stays on the same character. If it was past its line's text (after blanks typed at the prompt), it stays as far past, and the rows up to it go on, so the line stays one.
- **Overflow:** rows that no longer fit above the cursor go into the history. Blank lines below the cursor give way first.
- **A selection** stays on the same characters, its ends found again by their logical line and cell (`Grid::spot`, `Grid::place`). The view scrolls to show where it starts.
- **The alternate screen** (`ESC [ ? 1049 h`) is not wrapped again: it is cut, as before. A full-screen program draws itself again at the new size. The main screen set aside meanwhile keeps the size it had. When the program leaves the alternate screen, the main screen is wrapped again at the window's size then (term-21), so a shell's lines come back whole after a resize while such a program was open. (No program of TheTaaJ's own uses the alternate screen yet: `edit` is a window of its own. Ported programs such as `vi` and `less` will.)
- **The cost is bounded:**
  - no memory is taken: the alternate screen's copy of the main one is the scratch space while the main screen is shown;
  - the history is walked a few times, and the screen once;
  - the worst case, a full history of 319-cell lines, takes about 1 ms (release build, host; 960 KiB since k270-budget-1: 5-20 ms);
  - a window drag that sends many sizes is wrapped again once per batch of events, before drawing, not once per size.
- **When the history does not fit** at the new width, its oldest lines go to the history in the terminal's own memory (k270-more-1; before, they were dropped). A line longer than the scratch space (38,400 cells), or a history whose lines would grow and shrink at once, is not wrapped again: the kept history is moved there whole instead (before, it was emptied).
- **The history in the terminal's own memory** is not copied at a resize: each of its lines is kept as the rows it scrolled off as, and only where its rows start at the new width is worked out again - counted for a line with no wide character, walked for one with. A line that goes on from it into the kept history is first moved to it whole, so no line is cut where the two meet. A full 8 MiB history takes about 2-30 ms (host, measured in k270-more-1's journal). A narrower width means more rows; they do not count against its budget (k270-more-2; before, at 8 bytes a row, a narrower window dropped the oldest lines for good). The list of where its rows start keeps at most a quarter of the budget's worth (262,144 rows of 8 MiB, every plain line of 80 down to 27 columns); past that the oldest rows are hidden, not dropped, and shown again when the window widens.
- **What the kept history gives up as it wraps** at a narrower width goes to the terminal's own history past its budget, lent - nothing older is dropped for it - and **comes back when the window widens again**: the kept history is filled again from the newest whole lines there (`Grid::refill`, k270-more-2), so a crash after a narrow moment keeps as much as before. A line that goes on into the kept history stays where it is.

## Fonts and zoom (K272)

The terminal starts in TheTaaJ's 5x8 bitmap font, each of its pixels
2x2 on a screen 800 or more wide: sharp, and what the boot tests read
the screen by. **Ctrl+=** (or Ctrl+plus, or the keypad's +) and
**Ctrl+-** step through DejaVu Sans Mono's sizes - 10, 12, 14, 16, 18,
20, 22, 24, 28, 32, 36, 40 and 48 pixels per em
(`gui::terminal::ZOOM_SIZES`) - drawn by TheTaaJ's TrueType rasteriser,
ASCII too; **Ctrl+0** goes back to the bitmap font. One step up from
the bitmap font at scale 2 (19 pixels per em) is 20, one down 18.

- **The window keeps its size**: as many cells as fit in it are used
  (`gui::terminal::zoomed`), and the text is wrapped again at the new
  width, as when the window is resized (below, term-19). A program asking the size
  (`stty size`) is told the new one.
- **The cell** is DejaVu Sans Mono's advance wide, its ascender to its
  descender high and a pixel more (`gui::terminal::mono_cell`): 12x25
  at 20 pixels per em.
- **Bold and italic** are made from the regular face: bold drawn twice,
  a sixteenth of the size apart (at least a pixel); italic each row
  moved right by a fifth of its height above the baseline. TheTaaJ
  carries no separate bold or italic faces: each would be another
  0.5 MB in the kernel's image, which is near what the UEFI loader can
  place (`fonts/README.txt`).
- **The zoom is not kept**: a new terminal, or one started again after
  a crash, starts in the bitmap font.

## Search and links (K274)

**Ctrl+Shift+F** opens a bar over the bottom row: what is typed there
is looked for in the screen and the whole history, from the newest
line back, letters whatever their case - Unicode's full case folding
since small-term-1: "STRASSE" finds "Straße" and "ﬁ" finds "fi", a
match starting and ending on a cell's edge. A character typed with
combining marks after it finds only a cell with those marks, in that
order; one typed without finds the letter whatever marks it has. (A
precomposed "é" and "e" with U+0301 are not the same to it: no
normalisation.) The match is shown
selected (Ctrl+Shift+C copies it), the view moved to it. Every other
match in sight is highlighted, dark on yellow, while the bar is open
(term-10; inverted in high contrast, which has no colours).

| Key | |
|---|---|
| typing, Backspace | the text looked for; looked for again from the end |
| Enter, Up, Ctrl+Shift+F | the next match further back |
| Down | the next match further on |
| Escape | closes the bar; the match stays selected |

A match lies within one line of the screen; "(not found)" on the bar
says there is none further that way (the search does not wrap round).
New output moves the view back to the bottom, as any output does.

**Ctrl+click** on an address or an absolute path
(`gui::terminal::link_at`):

- **a path** - '/' at the start of a word - is opened by the shell
  (`abi::stream::OPEN`): a directory in `fileman`, a `.png` or `.jpg`
  in `view`, any other file in `edit`, each in the background. A path
  that is not there is said on the screen. A place after it, as
  compilers and grep write one (`/src/a.c:12:5`), opens the editor
  there (edit-3) - unless a file has that whole name. The program is
  started with the path as an argument of its own, never as a line the
  shell's language reads (`gui::terminal::open_link`), and a path with
  a control character in it is refused.
- **an address** (`http://`, `https://`, `ftp://`, `file://`) is copied
  to the clipboard: TheTaaJ has no browser yet (K235). The log says
  so.

The punctuation after a link in a sentence (`.,;:!?`, a closing bracket
it did not open) is not part of it.

## Tabs and panes (K271)

| Key | |
|---|---|
| Ctrl+Shift+T | a new tab, with a shell of its own |
| Ctrl+Shift+D | the pane with the keys split: a new one beside it, with a shell of its own |
| Ctrl+Shift+E | the pane with the keys split: a new one below it (term-4) |
| | either split is refused when a pane would then have less than 8 columns or 2 rows in the window as it is (term-28). The pane with the keys then says why over its bottom rows, inverted, until the next key or click (k271-notice-1), and the log says `no room to split pane P beside` (or `below`) |
| Ctrl+Page Up, Ctrl+Page Down | the tab before, the next (round at the ends) |
| Ctrl+Shift+Left, Right, Up, Down | the keys to the pane that way in the tab shown (term-9): the nearest wholly on that side, the one sharing most of the edge if several are as near, the first if they share as much; at the window's edge they stay |
| Alt+Shift+Left, Right, Up, Down | the line nearest the pane with the keys that way (beside it for Left and Right, above or below for Up and Down) moved a twentieth of its part, a cell at least (term-11). Dragging the line with the pointer moves it too. Each pane keeps 8 columns and 2 rows; the shape is kept through a crash with the tabs |
| Ctrl+Shift+W | the pane with the keys closed (not the terminal's own first one) |
| a click | in a pane: it gets the keys; on the tabs' bar: that tab |

A new tab's or pane's shell **starts in the directory of the shell it
was opened from** - the one with the keys (shell-16), as any shell
started from a shell does. A layout put back at a start on purpose
(term-15) starts each pane's shell in the directory it was in when the
terminal last ran (`terminal.directory.N` in the settings, term-18).
The first pane's shell was started before the terminal read its
settings, so it is told afterwards (`\0start-in\0` and the directory,
`abi::stream::START_IN`, term-20): it goes there only if it has run no
line yet, and draws its prompt again if nothing has been typed on it.

`exit` in a pane's shell closes the pane; the last pane of a tab closes
the tab. The tabs' bar, across the top, is there only with more than one
tab: each tab's number, "split" if it has more than one pane, the one
shown inverted, the one with the keys underlined. A split shares its
part of the window half and half, a line between the halves, and either
half can be split again, either way (term-4); each is its own grid, history,
view, selection and search, and `stty size` in it says its own size.
Zoom (Ctrl+=) and high contrast are the window's, every pane's.

- **At most four shells** in one window (`PANES_MAX`): a pane's grid
  with its history is 1.7 MiB (k270-budget-1), what it shows 0.3 MiB
  more, and its history past that up to `terminal.scrollback` (8 MiB;
  k270-more-1), taken as it fills.
- **How a pane's shell is started**: the terminal sends `\0pane\0`
  (`abi::stream::PANE`) on the keys of the shell with the keys, which
  starts a shell as `terminal` does and sends the terminal its screen
  and keys (`abi::display::PANE`, display message 22). The terminal
  starts nothing itself: it has no right to.
- **A crash** (term-4): the first pane's grid is init's kept memory
  itself; the other panes' text - their screen and the newest of their
  history, about 200 KiB each, with their colours and styles (term-28;
  text alone before it) and their links' addresses (m8-small-1; a link
  whose address was changed comes back as text in its colour, never as
  a link to act on), wrapped lines wrapped again where they were,
  wide characters and their marks whole - is copied into the rest
  of that memory at most every half second, with the tabs' shapes. A
  restarted terminal puts each one's text back, and the tabs as they
  were. Since k271-crash-1 the other panes' **shells** survive too, and
  what runs in them: the terminal leaves a copy of each pane's screen
  and keys with init, in its hold (K146, `grant hold` in
  `term.service`, as the display leaves its windows), under "pane.N";
  N is written beside the pane's text. A restarted terminal takes them
  back and reads on: what the shell wrote meanwhile waits in its
  channel. Each pane's line discipline is written down with it, the
  first pane's too (m8-small-1): its mode - the shell's line editor's
  raw mode at a prompt, a program's raw mode - and the line typed so
  far in the canonical mode, so a restarted terminal goes on in the
  same mode with the same half-typed line (before, every pane started
  in the default mode, and a program that wanted raw keys had to ask
  again). What was written down is read untrusted: a mode bit not
  known, a line with a control character or too long, and nothing is
  put back. The log says `1 more panes were kept through the crash: 1
  with their shells, ...`, `pane 1's line discipline was kept: mode
  0xc, 0 bytes typed` and `pane 1 put back, its text kept (N bytes),
  its shell kept`.
  A pane whose shell is not held (no hold, or init did not answer) gets
  a new shell, asked of the first, with a line saying so, as before. A
  shell left with init that no kept pane names (opened after the text
  was last written down) gets a tab of its own.
- **A pane closed** (Ctrl+Shift+W) or whose shell ended: its screen and
  keys are closed, and init's copies let go of (k271-crash-1), so the
  shell sees the hang-up and ends. If the terminal is given up on by
  init (too many crashes), init lets them go, and the shells end.
- **A pane's size changes** (the window resized, a split, a pane
  closed, a line moved, zoom): the terminal sends `\0resized\0` and
  the new columns and rows (`abi::stream::RESIZED`, winch-1) on that
  pane's shell's keys, after the keys typed before it. The shell sends
  SIGWINCH to its foreground job's running programs (ignored unless
  caught, as on Unix), which ask the size again (`TIOCGWINSZ`); at the
  prompt it draws the line typed so far again if it wraps at the old
  width or the new. An SSH session's terminal (`input::pty`) sends the
  same on the client's window-change.
- **The panel's menu** starts programs through the first pane's shell.
- **The theme** (K231, term-4): `display theme light` (or the settings
  window) draws the terminal's own colours dark on pale (`gui::terminal::
  LIGHT`), `display theme dark` back. High contrast, when on, wins over
  both. A program's own colours are drawn as they are in either theme.

## Pasting at the shell's prompt (term-16)

Text pasted (Ctrl+Shift+V) or dropped on the terminal while the shell
waits for a line goes **into the line, not run**: its line ends and
tabs show as `↵` and `⇥`, it can be edited, and Enter runs all of it,
as the language reads a script. Before, each line end was an Enter, so
copied text holding a newline ran its lines one by one. A line of
several is kept for Up in the session, not in `.sh_history` (a line
each there).

A paste **cut short** - longer than a line holds (256 bytes), or than the
terminal keeps while the shell is busy (4 KiB) - is said on a row of its
own, and the line then needs **Enter twice** to run: a path cut short is
another path. The first Enter only says it was seen.

## The mouse (K273)

- **Selecting**: drag with the left button; a **double click** selects
  a word (letters, digits and what a path or an address holds,
  `-_.~/:@%+#=`). Either is copied to the clipboard when the button
  comes up, as Ctrl+Shift+C does.
- **Reports for programs**: a program that sets mode 1000 (presses and
  releases) or 1002 (also moves with a button held), in xterm's first
  form or SGR's (1006), gets the clicks, the drags and the wheel as
  xterm sends them, instead of the terminal selecting or scrolling.
  **Shift** with the pointer selects and scrolls all the same, as in
  xterm. Any-motion tracking (1003, term-6) reports a move with no
  button held too, one report a cell. The desktop tells a window of
  those moves only if it asks (desktop-11's `Window::motion`), and the
  terminal asks only while some pane's program has 1003 on, or Ctrl is
  held (below), and gives them back after (term-8): a move a frame is
  work nothing else needs.
- **Links under the pointer** (term-8, K274): with **Ctrl** held, the
  address or path under the pointer is underlined - what Ctrl+click
  opens. In rows of plain text; a row drawn whole (text beyond ASCII)
  shows no underline.

## The terminfo entry: taaj

TheTaaJ's terminal has its own entry (term-taaj-1, the user's decision):
`TERM=taaj`. Its source is `terminfo/taaj.ti` in the tree, which lists
what each capability is and why the ones left out are left out; the
compiled form, made by ncurses' `tic -x`, is kept beside it as
`terminfo/t/taaj`, so a disk does not depend on the host's tic.
`tools/terminfo-check.sh` compiles the source again and compares the two
(byte for byte, or by `infocmp -d` when the host's tic writes another
layout); `make terminfo-package64` runs it before it packs them.

On the machine both are in the `terminfo` package, which the run disks
have in use: **`/system/share/terminfo/t/taaj`** and
`/system/share/terminfo/taaj.ti`. That is ncurses' layout (a directory
named by the first letter). Nothing on TheTaaJ reads terminfo yet: there
is no curses, `tput`, `infocmp`, vim or tmux port, and libc has no
terminfo or termcap lookup. A port of ncurses is to be built with
`--with-terminfo-dirs=/system/share/terminfo` (or run with
`TERMINFO=/system/share/terminfo`).

What it says, in short - xterm-256color's capabilities where the grid
does the same, and:

- **added:** the left and right margins (`smglr`, `smglp`, `smgrp`,
  `mgc`: DECLRMM and DECSLRM, k269-margins-1), which xterm-256color's
  entry leaves out; 24-bit colour (`Tc`, `setrgbf`, `setrgbb`); the
  title (`hs`, `tsl`, `fsl`, `dsl`: OSC 2); `U8#1` (line drawing as
  UTF-8);
- **as xterm-256color:** 256 colours (`setaf`, `setab`, `colors#0x100`,
  `pairs#0x10000`), bold, italic, underline, reverse, the alternate
  screen (`smcup` without xterm's title stack), bracketed paste (`BE`,
  `BD`, `PS`, `PE`), SGR mouse reports (`XM`, `xm`, `kmous=\E[<`),
  focus reports (`fe`, `fd`, `kxIN`, `kxOUT`, `XF`), the cursor's shape
  (`Ss`; `Se` is `CSI 0 SP q`, the terminal's own shape), insert and
  delete of lines and characters, insert mode, `ech`, `rep`, scrolling
  regions and `indn`/`rin`, tab stops (`hts`, `tbc`, `cbt`), `E3`, the
  reports (`u6`-`u9`, `RV`), DECSTR in `rs2`;
- **different from xterm-256color:** `kbs=^H` (Backspace sends 0x08);
  F1-F4 are `\E[11~`-`\E[14~`; `cud1=\E[B` and `ind=\ED`, because a line
  feed here also returns the carriage; the modified keys are only those
  sent (Ctrl and Alt with the arrows, Home, End and Delete - no Shift);
- **left out**, as the grid does not do them: dim, blink, invisible and
  crossed-out text, `acsc` (one character set), `flash`, `cvvis`, `bel`,
  setting colours (`initc`, `ccc`, `oc`), the cursor's colour, `Smulx`
  (SGR `4:3` is read as `4;3`), the meta key, the printer, `Ms` (OSC 52
  is refused unless the user allows it), XTVERSION, synchronized output.
  DECIC, DECDC, DECBI and DECFI have no terminfo capability.

**Another machine does not know `taaj`.** TheTaaJ's own `ssh` is to send
`xterm-256color` in pty-req (`ssh::REMOTE_TERM`) once it asks for a
terminal (it runs commands only today): the far end's programs then use
xterm's sequences, which this terminal does, except that line drawing
(`acsc`) shows as letters - with a UTF-8 locale, `NCURSES_NO_UTF8_ACS=1`
on the far end draws boxes as UTF-8. Someone logging in to another
machine from a TheTaaJ terminal by another client can copy
`/system/share/terminfo/taaj.ti` there and run `tic -x taaj.ti`. Coming
in to TheTaaJ's sshd, a client's TERM is kept (it is the client's own
terminal that reads the output); a client that sends none gets `taaj`.
