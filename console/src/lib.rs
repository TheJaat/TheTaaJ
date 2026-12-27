//! A text console: a font, and a grid of characters with a cursor.
//!
//! Two parts, both pure logic, so they are tested here on the host and
//! the display service only has to turn cells into pixels:
//!
//!   - the font: TheTaaJ's own 5x8 bitmap font for printable ASCII,
//!     drawn by hand in font.txt and turned into bits at compile time
//!   - the grid: what a terminal does with a stream of bytes - print,
//!     wrap at the right edge, scroll at the bottom, and the control
//!     codes a shell sends: newline, carriage return, backspace (move
//!     left, no erasing - "\x08 \x08" erases), tab, form feed (clear).
//!     Characters take the cells `script::cells` says (K117): a Chinese
//!     character two, the second cell marked as its; a mark, a joiner, a
//!     variation selector none - it goes with the character before it,
//!     kept beside it in the grid's table of marks.
//!
//! The grid reports what changed through a callback, so the screen is
//! redrawn only where it must be.

#![cfg_attr(not(test), no_std)]

mod reflow;
pub use reflow::Spot;

#[cfg(any(test, feature = "deep"))]
extern crate alloc;
#[cfg(any(test, feature = "deep"))]
mod deep;
#[cfg(any(test, feature = "deep"))]
pub use deep::{Deep, DEEP_BUDGET};

pub mod font {
    /// Glyph size in pixels.
    pub const WIDTH: usize = 5;
    pub const HEIGHT: usize = 8;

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

    /// The glyph for `c`; anything not printable ASCII shows as '?'.
    pub fn glyph(c: u8) -> &'static [u8; HEIGHT] {
        let c = if (0x20..=0x7E).contains(&c) { c } else { b'?' };
        &GLYPHS[(c - 0x20) as usize]
    }

    /// Whether pixel (x, y) of `c`'s glyph is set.
    pub fn pixel(c: u8, x: usize, y: usize) -> bool {
        x < WIDTH && y < HEIGHT && glyph(c)[y] & (1 << (WIDTH - 1 - x)) != 0
    }
}


/// Largest grid: enough for 1920x1080 at the smallest cell size.
pub const MAX_COLUMNS: usize = 320;
pub const MAX_ROWS: usize = 120;

/// What a write changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Damage {
    /// One cell now holds `character`.
    Cell { column: usize, row: usize, character: char },
    /// Everything moved (a scroll) or went (a clear): redraw it all.
    Scrolled,
}

/// A blank cell.
const BLANK: u32 = b' ' as u32;

/// The second cell of a wide character (K117): past Unicode, so never a
/// character itself.
const WIDE: u32 = 0x7FFF_FFFF;

/// A cell whose character has marks: this bit, and in the low bits the
/// place of its entry in the grid's `marks` (K117).
const MARKED: u32 = 0x8000_0000;

/// How many characters can have marks at once: a screen of Devanagari
/// is a few hundred - each consonant with a vowel sign or a virama.
pub const MARK_ENTRIES: usize = 4096;

/// Marks kept on one character; more are dropped. Three is a consonant,
/// its nukta, its virama and a joiner after it - all most text has.
pub const MARKS_EACH: usize = 3;

/// No cell: `last` before anything is put.
const NOWHERE: u32 = u32::MAX;

/// Rows kept above the screen (K270): what scrolled off its top, read
/// back with Shift+PageUp and the wheel - a long build's or a test's
/// output, a long listing. Thousands, as the item asks (xterm keeps 1024
/// by default, GNOME's terminal 10,000); a bound, so that the history
/// fits in the memory init keeps for the terminal. 20,000 since
/// k270-budget-1 (5000 since k270-scrollback-1, 1000 before): the bytes
/// below hold that many rows of a build's output.
pub const HISTORY_LINES: usize = 20_000;

/// The bytes the history is kept in: each row eight (its length, its
/// first look), then a byte a cell up to its last cell written (the
/// character itself when it is ASCII or Latin-1, with four more for any
/// other), and six for each change of look (k270-budget-1; a word a cell
/// before, two before k270-scrollback-1): short and plain lines take
/// little. 960 KiB (768 KiB before k270-budget-1, as much as init's kept
/// memory has room for beside the other panes' text and its margin, a
/// check in term.rs): 20,000 rows of a build's 36 characters, about
/// 11,000 plain rows of 80, 3000 of 80 in Cyrillic or Devanagari; rows
/// of a wide window filled to the edge, or a look changing at every
/// cell, are fewer, the oldest dropped first.
pub const HISTORY_BYTES: usize = 960 * 1024;

/// The most numbers one control sequence carries; more and it is
/// ignored. 16 is xterm's own limit (and SGR's longest useful form,
/// "38;2;R;G;B;48;2;R;G;B" and a style or two, fits).
const PARAMS: usize = 16;

/// The biggest number a control sequence's parameter is taken as: more
/// digits stop adding (no overflow, whatever is sent).
const PARAM_MAX: u32 = 65535;

/// A cell's look (K269): its colours and its style, in one u32 - a plain
/// number, as the cells are, so that a grid found in memory after a crash
/// is still a value, whatever its bits.
///
///   bits 0-12   the text's colour (`Colour`, 13 bits)
///   bits 13-25  the background's
///   bits 26-29  bold, italic, underlined, inverse
///
/// The default, 0, is the terminal's own colours, no style.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Attr(pub u32);

pub const BOLD: u32 = 1 << 26;
pub const ITALIC: u32 = 1 << 27;
pub const UNDERLINE: u32 = 1 << 28;
pub const INVERSE: u32 = 1 << 29;
const STYLES: u32 = BOLD | ITALIC | UNDERLINE | INVERSE;
/// A cell of a link (term-24, OSC 8): its look's text-colour bits name
/// the link's entry (`Grid::links`), which holds the colour and the
/// address. A look stays one u32, on the screen and in the history, and
/// a link's cells keep their link as they scroll: the entry they name is
/// only taken for another link once every cell naming it has been made
/// plain again (`forget_link`).
const LINK: u32 = 1 << 30;
/// The links a grid holds at once (term-24), each its own address and
/// colour: past them, the oldest is forgotten - its cells plain text.
pub const LINKS: usize = 64;
/// The longest link address kept (term-24). A longer one is cut, and
/// never acted on (`LinkTarget::whole`): an address is only opened as
/// it was given.
pub const LINK_BYTES: usize = 512;
/// A link entry's flags: in use, and changed from what the program gave
/// (cut, control or bidi characters taken out, not UTF-8).
const LINK_USED: u32 = 1;
const LINK_ALTERED: u32 = 2;

/// A link's entry (term-24).
#[derive(Clone, Copy)]
#[repr(C)]
struct LinkEntry {
    address: [u8; LINK_BYTES],
    length: u32,
    /// The text colour of its cells (13 bits, as a look's).
    colour: u32,
    flags: u32,
}

impl LinkEntry {
    const NONE: LinkEntry = LinkEntry { address: [0; LINK_BYTES], length: 0, colour: 0, flags: 0 };

    fn address(&self) -> &[u8] {
        &self.address[..(self.length as usize).min(LINK_BYTES)]
    }
}

/// A link's address as a cell shows it (term-24, `Grid::shown_link`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LinkTarget<'a> {
    /// The address, cleaned: what is shown to the user.
    pub address: &'a str,
    /// Whether it is exactly what the program gave. One that is not -
    /// cut, or with characters taken out - is shown, never acted on.
    pub whole: bool,
}
const COLOUR_MASK: u32 = 0x1FFF;
const BACKGROUND_SHIFT: u32 = 13;
/// A colour given in 24 bits (term-7): this bit, and below it the slot
/// of `Grid::direct` that holds the colour. A look stays one u32 - the
/// grid's memory and its history's do not grow - and a colour costs a
/// slot only while some cell, the pen or a saved cursor names it.
const DIRECT: u32 = 0x1000;
/// The 24-bit colours a grid holds at once (term-7): 12 bits of a look's
/// colour. A screen with a different colour in every cell, both its
/// colours, is 320 x 120 x 2 - more than this; past it, a new colour is
/// the nearest of the 256 (as before term-7, but at 8 bits a channel
/// for every colour that does fit).
pub const DIRECT_COLOURS: usize = 4096;
/// A slot in use: this bit and the colour, 0xRRGGBB. 0: free.
const DIRECT_IN_USE: u32 = 1 << 24;
/// Slots looked at for a colour, from its hash: the colour itself, or a
/// free slot. Bounded, so that a full table costs a few dozen reads a
/// colour, not 4096.
const DIRECT_PROBES: usize = 32;
/// The grid's layout (term-7): the first word of a grid, so that a
/// terminal finding one in init's kept memory knows whether it was
/// written by a terminal that lays a grid out as it does. "TG" and 2:
/// before term-7, looks had no slots (layout 1, with no such word -
/// a cell's character was first).
///
/// 3 (term-17): the OSC string, the title and the clipboard's request
/// at the grid's end. 4 (term-19): the rows' wrap marks, and the
/// history's flag for a line that goes on. 5 (term-21): the main
/// screen's size while the alternate one is shown. 6 (term-22): the
/// terminal's own colours, for OSC 10 and 11's answers. 7 (term-23):
/// the directory a program said (OSC 7). 8 (term-24): links (OSC 8).
/// 9 (term-scroll-1): the count of whole-screen scrolls, at the end.
/// 10 (term-26): the tab stops, at the end. (term-27's origin mode and
/// cursor shape are bits of the modes word, which every layout has: no
/// new layout, and no empty screen after an update.) 11
/// (k270-scrollback-1): the history's rows a look a change, not a cell,
/// and room for 5000 of them - a terminal started after an update finds
/// its old grid unlike its own, and starts empty, once. 12
/// (k269-margins-1): the left and right margins (DECSLRM), after the
/// scrolling region's rows. 13 (k270-budget-1): the history a byte a
/// cell, in 960 KiB, with room for 20,000 rows - again a blank screen,
/// once, after the update. 14 (k270-bmp-1): the rest of the Basic
/// Multilingual Plane in two bytes, not four (a row's characters outside
/// Latin-1 in UTF-16, without their columns) - a blank screen, once. 15
/// (k270-more-1): the link to the terminal's own history past this one
/// (`Deep`), at the grid's end - a blank screen, once. 16
/// (k270-more-2): a cell's marks kept in the history (bytes 0x82-0x84,
/// read as U+FFFD before) - a blank screen, once. 17 (small-term-1):
/// the history's rows numbered (`Grid::history_numbers`: rows pushed
/// ever, and an epoch), at the grid's end - a blank screen, once.
pub const LAYOUT: u32 = 0x5447_0011;

/// The cursor's shape a program asked for (DECSCUSR, `CSI Ps SP q`;
/// term-27): what `Grid::cursor_style` gives, with whether it blinks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CursorShape {
    /// The terminal's own (Ps 0, and before any was asked): what it drew
    /// before DECSCUSR was read - a line under the glyph. xterm's 0 is
    /// "the default", which is the terminal's to choose, as in kitty,
    /// foot and Alacritty.
    Default,
    /// The whole cell (Ps 1, 2).
    Block,
    /// A line along the cell's bottom (Ps 3, 4).
    Underline,
    /// A line along the cell's left (Ps 5, 6): where text typed goes.
    Bar,
}

/// How many matches a search has, and which of them is the one found
/// (`Grid::count`, term-find-count-1, K274): for the find bar's "3 of
/// 12".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Count {
    /// The found match's place, counted from the newest (1: the newest,
    /// the first a search finds); None if it is not a match, or is
    /// further back than the cap.
    pub place: Option<usize>,
    /// The matches counted: at most the cap.
    pub total: usize,
    /// There are more than the cap.
    pub more: bool,
}

/// One of a cell's two colours.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Colour {
    /// The terminal's own (its text or its background).
    Default,
    /// One of xterm's 256: 0-15 the named ones, 16-231 a 6x6x6 cube,
    /// 232-255 greys (`palette`).
    Index(u8),
    /// Red, green, blue - given in 24 bits (SGR 38;2), kept whole
    /// (term-7: in `Grid::direct`, a look names its slot).
    Rgb(u8, u8, u8),
}

impl Colour {
    /// A colour's 13 bits, for one that needs no slot (a 24-bit one is
    /// `Grid::encode`'s).
    fn encode(self) -> u32 {
        match self {
            Colour::Default => 0,
            Colour::Index(i) => u32::from(i) + 1,
            Colour::Rgb(..) => 0,
        }
    }

    /// Any 13 bits are a colour: the ones no encoding gives, the default.
    /// A slot's colour is read from `direct` - any word is a colour
    /// there too: a free slot, the default.
    fn decode(v: u32, direct: &[u32; DIRECT_COLOURS]) -> Colour {
        let v = v & COLOUR_MASK;
        match v {
            1..=256 => Colour::Index((v - 1) as u8),
            v if v & DIRECT != 0 => {
                let word = direct[(v & !DIRECT) as usize % DIRECT_COLOURS];
                if word & DIRECT_IN_USE == 0 {
                    return Colour::Default;
                }
                Colour::Rgb((word >> 16) as u8, (word >> 8) as u8, word as u8)
            }
            _ => Colour::Default,
        }
    }

    /// As red, green and blue; `default` for the terminal's own.
    pub fn rgb(self, default: (u8, u8, u8)) -> (u8, u8, u8) {
        match self {
            Colour::Default => default,
            Colour::Index(i) => palette(i),
            Colour::Rgb(r, g, b) => (r, g, b),
        }
    }
}

/// A look as a row keeps it outside the grid (k270-more-1, `Deep`): its
/// 24-bit colours the nearest of the 256 (their slots are the grid's, and
/// may name another colour later - `collect_colours` does the same to the
/// kept history when slots run short), a link plain text in its link's
/// colour (`forget_link`'s way: the entry may hold another address
/// later). Everything else - the 256, bold, underline - as it was.
#[cfg(any(test, feature = "deep"))]
fn settled(look: u32, direct: &[u32; DIRECT_COLOURS], links: &[LinkEntry; LINKS]) -> u32 {
    let look = if look & LINK != 0 { (look & !(LINK | COLOUR_MASK)) | (links[(look & COLOUR_MASK) as usize % LINKS].colour & COLOUR_MASK) } else { look };
    let mut attr = Attr(look);
    let nearer = |bits: u32| match Colour::decode(bits, direct) {
        Colour::Rgb(r, g, b) => Colour::Index(nearest(r, g, b)).encode(),
        _ => 0,
    };
    if attr.foreground_bits() & DIRECT != 0 {
        attr = attr.with_foreground(nearer(attr.foreground_bits()));
    }
    if attr.background_bits() & DIRECT != 0 {
        attr = attr.with_background(nearer(attr.background_bits()));
    }
    attr.0
}

/// The one of the 256 nearest to a colour (term-7): of the cube's and the
/// greys' (16 to 255), by the squares of the channels' differences -
/// for a 24-bit colour when every slot is taken.
fn nearest(r: u8, g: u8, b: u8) -> u8 {
    let distance = |i: u8| {
        let (pr, pg, pb) = palette(i);
        let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        d(r, pr) + d(g, pg) + d(b, pb)
    };
    (16..=255u8).min_by_key(|&i| distance(i)).unwrap_or(16)
}

/// xterm's 256 colours: its 16 named ones, the 6x6x6 cube, 24 greys.
pub fn palette(i: u8) -> (u8, u8, u8) {
    const NAMED: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 0, 0),
        (0, 205, 0),
        (205, 205, 0),
        (0, 0, 238),
        (205, 0, 205),
        (0, 205, 205),
        (229, 229, 229),
        (127, 127, 127),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (92, 92, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match i {
        0..=15 => NAMED[usize::from(i)],
        16..=231 => {
            let n = usize::from(i - 16);
            (LEVELS[n / 36], LEVELS[n / 6 % 6], LEVELS[n % 6])
        }
        _ => {
            let grey = 8 + 10 * (i - 232);
            (grey, grey, grey)
        }
    }
}

impl Attr {
    /// Its colours' 13 bits each (a slot, for a 24-bit one: read with
    /// `Grid::foreground` and `Grid::background`).
    fn foreground_bits(self) -> u32 {
        self.0 & COLOUR_MASK
    }
    fn background_bits(self) -> u32 {
        (self.0 >> BACKGROUND_SHIFT) & COLOUR_MASK
    }
    pub fn bold(self) -> bool {
        self.0 & BOLD != 0
    }
    pub fn italic(self) -> bool {
        self.0 & ITALIC != 0
    }
    pub fn underline(self) -> bool {
        self.0 & UNDERLINE != 0
    }
    pub fn inverse(self) -> bool {
        self.0 & INVERSE != 0
    }
    fn with_foreground(self, bits: u32) -> Attr {
        Attr(self.0 & !COLOUR_MASK | bits & COLOUR_MASK)
    }
    fn with_background(self, bits: u32) -> Attr {
        Attr(self.0 & !(COLOUR_MASK << BACKGROUND_SHIFT) | (bits & COLOUR_MASK) << BACKGROUND_SHIFT)
    }
}

/// One cell, read: its character and its marks, or the second half of
/// the wide character before it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cell {
    Char { c: char, marks: [char; MARKS_EACH], count: usize },
    WideTail,
}

impl Cell {
    /// The characters it holds, in order.
    pub fn chars(&self) -> impl Iterator<Item = char> + '_ {
        let (first, marks): (Option<char>, &[char]) = match self {
            Cell::Char { c, marks, count } => (Some(*c), &marks[..*count]),
            Cell::WideTail => (None, &[]),
        };
        first.into_iter().chain(marks.iter().copied())
    }
}

// Where a control sequence is, between bytes (`Grid::escape`): it may
// come split across writes.
/// Text: no sequence.
const GROUND: u32 = 0;
/// ESC seen: the next byte says what kind.
const ESCAPE: u32 = 1;
/// Inside "ESC [": numbers, then a final byte from 0x40 to 0x7E.
const CSI: u32 = 2;
/// A control sequence this grid will not act on (too many numbers, a
/// byte no sequence has): swallowed to its final byte.
const CSI_IGNORED: u32 = 3;
/// A string - OSC ("ESC ]", a window's title), DCS, SOS, PM, APC - up to
/// BEL or ST ("ESC \"): all ignored, none of it shown.
const STRING: u32 = 4;
/// ESC inside a string: "\" ends it, anything else ends it and starts a
/// new sequence.
const STRING_ESCAPE: u32 = 5;
/// ESC and one of "()*+-./#% ": a character set or the like - the next
/// byte is its name, swallowed.
const DESIGNATE: u32 = 6;
/// Inside "ESC ]" (term-17): an OSC string, kept (`osc`) to BEL or ST -
/// a title (0, 2) or a clipboard to set (52) - and acted on at its end.
const OSC: u32 = 7;
/// ESC inside an OSC string: "\" ends it (ST); anything else drops it.
const OSC_ESCAPE: u32 = 8;
/// Inside "ESC P" (k269-reports-1): a DCS string, kept in `osc` to ST -
/// DECRQSS (`$ q`, a program asking a setting) answered at its end, any
/// other ignored. BEL ends it too, as xterm takes it.
const DCS: u32 = 9;
/// ESC inside a DCS string: as OSC_ESCAPE.
const DCS_ESCAPE: u32 = 10;
/// The most of a DCS string kept: DECRQSS's longest question is two
/// bytes after "$q"; anything longer is no question this grid answers.
const DCS_MAX: usize = 16;

/// The most of an OSC string kept (term-17): enough for 9 KiB of
/// clipboard in base64. Longer: a title is cut, a clipboard refused.
pub const OSC_MAX: usize = 12 * 1024 + 16;
/// The most a program may put in the clipboard (OSC 52), decoded.
pub const OSC_CLIPBOARD_MAX: usize = 9 * 1024;
/// A title's most: characters, and their bytes.
pub const TITLE_CHARS: usize = 64;
pub const TITLE_BYTES: usize = 4 * TITLE_CHARS;
/// The longest directory OSC 7 may say (term-23): `abi::stream::
/// DIRECTORY_MAX`, which the terminal checks it against.
pub const DIRECTORY_BYTES: usize = 240;

// The modes (`Grid::modes`).
/// The alternate screen is shown (1049): the main one is kept aside.
const ALTERNATE: u32 = 1;
/// The cursor is hidden (25).
const HIDDEN: u32 = 2;
/// No wrapping at the right edge (7): the last column written over.
const NO_WRAP: u32 = 4;
/// Mouse reports (K273): a button's press and release (1000), and the
/// pointer's moves while one is held too (1002); in SGR's form (1006).
const MOUSE_PRESS: u32 = 8;
const MOUSE_DRAG: u32 = 16;
const MOUSE_SGR: u32 = 32;
/// The cursor keys in the application's form (DECCKM, 1): `ESC O A`, not
/// `ESC [ A` (term-6).
const CURSOR_KEYS: u32 = 64;
/// The keypad in the application's form (DECKPAM, `ESC =`; `ESC >` ends
/// it) (term-6).
const KEYPAD: u32 = 128;
/// Bracketed paste (2004): a paste between `ESC [ 200 ~` and `ESC [ 201 ~`.
const PASTE: u32 = 256;
/// Focus reports (1004): `ESC [ I` when the window gets the keys, `ESC [ O`
/// when it loses them.
const FOCUS: u32 = 512;
/// Any-motion tracking (1003): every move of the pointer reported, a
/// button held or not.
const MOUSE_MOTION: u32 = 1024;
/// Insert mode (IRM, `CSI 4 h`; `CSI 4 l` ends it) (term-25): a character
/// put moves the rest of the row right, not over it. xterm-256color's
/// terminfo says `smir`/`rmir`, so a curses program may insert with it.
/// A grid kept by a terminal that did not know this bit has it 0; one
/// that does not know it drops it at `adopt` (the MODES mask).
const INSERT: u32 = 2048;
/// Columns between two tab stops: fixed, as the VT100's at power-on and
/// xterm-256color's `it#8` (term-25: setting stops, HTS and TBC, is not
/// done - nothing kept per column).
const TAB: usize = 8;
/// The tab stops' words (term-26, K269): a bit per column there can be.
const STOP_WORDS: usize = MAX_COLUMNS.div_ceil(64);
/// A stop every TAB columns - VT100's at power-on, and every reset's.
const DEFAULT_STOPS: [u64; STOP_WORDS] = {
    let mut stops = [0u64; STOP_WORDS];
    let mut column = 0;
    while column < MAX_COLUMNS {
        stops[column / 64] |= 1 << (column % 64);
        column += TAB;
    }
    stops
};
/// Origin mode (DECOM, `CSI ? 6 h`; `CSI ? 6 l` ends it) (term-27): the
/// rows CUP, HVP and VPA name are counted from the scrolling region's
/// top, and kept inside it; the cursor's place is reported so.
const ORIGIN: u32 = 4096;
/// The cursor's shape (DECSCUSR, `CSI Ps SP q`) (term-27): Ps as sent,
/// 0-6, in three bits from SHAPE_SHIFT - 0 the terminal's own cursor.
/// In the modes, as INSERT is: kept in a grid that outlives its
/// terminal with no new field, so LAYOUT stays as it was. A grid kept
/// by a terminal that did not know these bits has them 0 (the
/// terminal's own cursor, origin mode off); one that does not know them
/// drops them at `adopt` (the MODES mask).
const SHAPE_SHIFT: u32 = 13;
const SHAPE: u32 = 7 << SHAPE_SHIFT;
/// The origin mode the saved cursor (DECSC, `ESC 7`) was saved with
/// (term-27): xterm saves it with the place and the pen, and DECRC
/// sets it back. A mode bit rather than a fourth word of `saved`, so
/// LAYOUT stays as it was.
const SAVED_ORIGIN: u32 = 1 << 16;
/// The origin mode the main screen's cursor was set aside with by 1049
/// (k269-reports-1): xterm saves it as DECSC does, and leaving the
/// alternate screen sets it back. A mode bit, as SAVED_ORIGIN is.
const MAIN_ORIGIN: u32 = 1 << 17;
/// Left and right margins on (DECLRMM, `CSI ? 69 h`; k269-margins-1):
/// `CSI Pl ; Pr s` sets them (DECSLRM) instead of saving the cursor, and
/// `left` and `right` hold - text wraps, scrolls, and lines and
/// characters go in and out between them. Off, the margins are the
/// screen's edges whatever the two words say.
const MARGINS: u32 = 1 << 18;
/// A character was just put in the right margin's column (k269-margins-1):
/// the cursor, one column past it, is about to wrap to the left margin -
/// as it is at the screen's edge when its column is `columns`. Gone at
/// any control code or sequence that may move the cursor (SGR does not:
/// a colour between two characters keeps the wrap, as xterm's).
const MARGIN_WRAP: u32 = 1 << 19;
const MODES: u32 = ALTERNATE | HIDDEN | NO_WRAP | MOUSE_PRESS | MOUSE_DRAG | MOUSE_SGR | CURSOR_KEYS | KEYPAD | PASTE | FOCUS | MOUSE_MOTION | INSERT | ORIGIN | SHAPE | SAVED_ORIGIN | MAIN_ORIGIN | MARGINS | MARGIN_WRAP;
/// Room for the answers to reports asked for (term-6) between two looks
/// by the terminal: a few dozen bytes each, so a program that asks many
/// times in one write loses the last ones, not the terminal its memory.
pub const REPLIES_MAX: usize = 128;

/// The lines that scrolled off the top (K270): a ring of bytes, each row
/// in the form `put_row` writes - its header, its first look, a byte a
/// cell, the characters that have no byte of their own in UTF-16, then a
/// (column, look) pair for each cell whose look is not the one before
/// it - the oldest dropped when there is no room. A row's look is kept
/// once, not once a cell (k270-scrollback-1); a plain character is one
/// byte, not a word (k270-budget-1): a line of a build's output costs
/// about a byte a character, and the same memory keeps four times the
/// rows; any other character of the BMP (Cyrillic, Greek, Devanagari,
/// CJK, box drawing) is three bytes, not five (k270-bmp-1). Plain numbers, as the grid: read through `%` wherever an index
/// comes from memory, so a history found after a crash is never read
/// outside itself, whatever is in it.
#[repr(C)]
struct History {
    bytes: [u8; HISTORY_BYTES],
    /// Where each row starts in `bytes`, a ring from `first`.
    starts: [u32; HISTORY_LINES],
    first: u32,
    count: u32,
    /// The next free byte.
    end: u32,
}

/// In a history row's header: the row goes on in the next one (term-19).
pub(crate) const CONTINUES: u32 = 1 << 31;
/// The header's cell count (at most MAX_COLUMNS, read through `min`).
const LENGTH: u32 = 0x3FF;
/// The header's count of the UTF-16 units its escaped characters take
/// (k270-bmp-1; two a cell at most), above LENGTH; and its count of look
/// changes (one a cell at most), above that: nine bits, MAX_COLUMNS is
/// 320.
const UNITS_SHIFT: u32 = 10;
const UNITS: u32 = 0x7FF;
const CHANGES_SHIFT: u32 = 21;
const COUNT: u32 = 0x1FF;
/// In a history row's header: one of its escaped characters is a
/// surrogate pair (k270-bmp-1), so an escaped cell's place in the list is
/// not the count of those before it - `cell_at` walks the list. Without
/// it (every row of text in the BMP) the count is the place.
///
/// k270-more-2: also set for a row with a marked cell (MARKED_CELL),
/// whose base and marks take more than one unit.
const PAIRS: u32 = 1 << 30;
/// The most UTF-16 units one cell's characters take (k270-more-2): a
/// marked cell's base (two, past the BMP) and its MARKS_EACH marks (one
/// each: only marks of the BMP are kept).
const UNITS_EACH: usize = 2 + MARKS_EACH;
const _: () = assert!(MAX_COLUMNS as u32 <= LENGTH && (UNITS_EACH * MAX_COLUMNS) as u32 <= UNITS && MAX_COLUMNS as u32 <= COUNT);
const _: () = assert!(LENGTH < 1 << UNITS_SHIFT && UNITS < 1 << (CHANGES_SHIFT - UNITS_SHIFT) && COUNT << CHANGES_SHIFT < PAIRS && PAIRS < CONTINUES);

/// A cell's byte (k270-budget-1): the character itself when it is ASCII
/// or Latin-1's letters and signs (U+00A0-00FF) - nearly all of what
/// programs write; WIDE_BYTE for a wide character's second cell; and for
/// any other character ESCAPED, the character then the row's next in its
/// list of escaped characters. 0x82-0x9F (the C1 controls, never a cell's
/// character) are never written; read from memory after a crash, they
/// are U+FFFD.
///
/// The list is UTF-16 (k270-bmp-1), in column order, without columns: a
/// character of the BMP is one unit, two bytes - Cyrillic, Devanagari,
/// CJK and the rest of what a terminal shows outside Latin-1 - and one
/// past it (an emoji) a surrogate pair, four. Before, each was a word
/// holding its column and the character (k270-budget-1): five bytes a
/// cell, now three. The cost: an escaped cell's place in the list is
/// found by counting the ESCAPED bytes before it (`cell_at`), not by
/// halving the list. A cell's cost is still its character's alone
/// (`units_of`), whatever row it is in, so a re-wrap still works in
/// place (reflow's sizes).
const WIDE_BYTE: u8 = 0x80;
const ESCAPED: u8 = 0x81;
/// A cell with marks (combining characters after its base; k270-more-2):
/// MARKED_CELL + its marks - 1 (0x82-0x84), its base then its marks in
/// the row's list, a unit each. Before, the marks were dropped as the
/// row scrolled off. A cell's cost is still its own alone (`cell_units`):
/// one byte, and two a unit of its base and marks - at most
/// 1 + 2 x UNITS_EACH = 11 bytes. A mark past the BMP (none of Unicode's
/// combining marks a terminal meets is) is dropped, so each mark is one
/// unit and the cell's count of marks is its byte. The row's PAIRS is set,
/// so an escaped cell's place is found by walking its list.
const MARKED_CELL: u8 = 0x82;
const MARKED_LAST: u8 = MARKED_CELL + MARKS_EACH as u8 - 1;
/// What a value that is not a character is kept as - a surrogate's
/// code point, or one past U+10FFFF: only a grid found after a crash
/// has one in a cell (or a marked cell whose entry is gone). Read back,
/// a broken surrogate pair is the same.
const REPLACEMENT: u32 = 0xFFFD;

/// The byte a cell's character is kept as, if it has one.
fn byte_of(c: u32) -> Option<u8> {
    match c {
        0..=0x7F | 0xA0..=0xFF => Some(c as u8),
        WIDE => Some(WIDE_BYTE),
        _ => None,
    }
}

/// The UTF-16 units a cell's character takes in its row's list
/// (k270-bmp-1): none for one with a byte of its own, two past the BMP,
/// else one (what is not a character is kept as U+FFFD, one). Depends
/// on the character alone: reflow's sizes need that.
pub(crate) fn units_of(c: u32) -> usize {
    match c {
        _ if byte_of(c).is_some() => 0,
        0x1_0000..=0x10_FFFF => 2,
        _ => 1,
    }
}

/// A grid cell's marked value read through its `marks` entry
/// (k270-more-2): the base, and the marks the history keeps.
pub(crate) fn entry_marks(marks: &[[u32; 1 + MARKS_EACH]; MARK_ENTRIES], v: u32) -> (u32, [u16; MARKS_EACH]) {
    let entry = &marks[((v & !MARKED) as usize) % MARK_ENTRIES];
    (entry[0], kept_marks(&entry[1..]).0)
}

/// A cell's marks as the history keeps them (k270-more-2): those of the
/// BMP that are characters, in order, the rest 0; and how many.
pub(crate) fn kept_marks(marks: &[u32]) -> ([u16; MARKS_EACH], usize) {
    let mut kept = [0u16; MARKS_EACH];
    let mut count = 0;
    for &m in marks {
        if count < MARKS_EACH && m != 0 && m <= 0xFFFF && char::from_u32(m).is_some() {
            kept[count] = m as u16;
            count += 1;
        }
    }
    (kept, count)
}

/// How a pushed cell's value is read when it is marked (`v & MARKED`,
/// k270-more-2): its base and its marks (0 where there is none). A grid
/// reads its `marks` entry; a re-wrap its scratch (`reflow::scratch_mark`).
pub(crate) type Resolve<'a> = &'a dyn Fn(u32) -> (u32, [u16; MARKS_EACH]);

/// No marks to read: a marked value is kept as what it is, U+FFFD.
#[cfg(test)]
pub(crate) fn no_marks(v: u32) -> (u32, [u16; MARKS_EACH]) {
    (v, [0; MARKS_EACH])
}

/// A cell's value made what the history keeps: the character, and its
/// marks' count with them (0 for none).
fn resolved(v: u32, resolve: Resolve) -> (u32, [u16; MARKS_EACH], usize) {
    if v & MARKED != 0 {
        let (base, marks) = resolve(v);
        let count = marks.iter().take_while(|&&m| m != 0).count();
        // With none kept (an entry whose marks are all past the BMP),
        // its base alone, as before k270-more-2.
        return (base, marks, count);
    }
    (v, [0; MARKS_EACH], 0)
}

/// The UTF-16 units a cell takes in its row's list (k270-more-2): its
/// character's (`units_of`), or for a marked cell its base's - in the
/// list even when it has a byte of its own - and a unit a mark. Depends
/// on the cell alone, as `units_of` on the character: reflow's sizes.
pub(crate) fn cell_units(v: u32, resolve: Resolve) -> usize {
    match resolved(v, resolve) {
        (c, _, 0) => units_of(c),
        (c, _, count) => char::from_u32(c).map_or(1, char::len_utf16) + count,
    }
}

/// The character at unit `i` of a row's list of `units` from `at`, and
/// the unit after it. Past the list's end, or a surrogate that is not
/// half of a pair (memory after a crash), U+FFFD - never a read outside
/// the row's list.
fn unit_char<S: Store + ?Sized>(bytes: &S, at: usize, units: usize, i: usize) -> (u32, usize) {
    if i >= units {
        return (REPLACEMENT, i);
    }
    let high = u32::from(get16(bytes, at + 2 * i));
    match high {
        0xD800..=0xDBFF if i + 1 < units => match u32::from(get16(bytes, at + 2 * i + 2)) {
            low @ 0xDC00..=0xDFFF => (0x1_0000 + ((high - 0xD800) << 10) + (low - 0xDC00), i + 2),
            _ => (REPLACEMENT, i + 1),
        },
        0xD800..=0xDFFF => (REPLACEMENT, i + 1),
        c => (c, i + 1),
    }
}

/// Where history rows are read from (k270-more-1): the kept ring, every
/// index `%` its size; or a row copied out of it into term's own memory
/// (`Deep`), a slice it fills - read there with no `%`, and a byte past
/// the slice is 0 (never, for a row `Deep` took whole), not a panic.
/// One reading of the form, for both: `cell_in`, `row_in`.
pub(crate) trait Store {
    fn byte(&self, at: usize) -> u8;
    /// How many of the bytes `from..from + len` are `byte`.
    fn count(&self, from: usize, len: usize, byte: u8) -> usize;
}

impl Store for [u8; HISTORY_BYTES] {
    fn byte(&self, at: usize) -> u8 {
        self[at % HISTORY_BYTES]
    }

    /// Counted a slice at a time (one, or two where the range wraps), so
    /// the compiler may count many at once - `cell_in` counts up to a
    /// row's ESCAPED cells for each escaped cell it reads.
    fn count(&self, from: usize, len: usize, byte: u8) -> usize {
        let from = from % HISTORY_BYTES;
        let len = len.min(HISTORY_BYTES);
        let first = len.min(HISTORY_BYTES - from);
        let count = |slice: &[u8]| slice.iter().filter(|&&b| b == byte).count();
        count(&self[from..from + first]) + count(&self[..len - first])
    }
}

impl Store for [u8] {
    fn byte(&self, at: usize) -> u8 {
        self.get(at).copied().unwrap_or(0)
    }

    fn count(&self, from: usize, len: usize, byte: u8) -> usize {
        let from = from.min(self.len());
        self[from..from + len.min(self.len() - from)].iter().filter(|&&b| b == byte).count()
    }
}

/// A word of the history, four bytes little-endian from `at` (each `%`
/// the ring, in the ring).
fn get32<S: Store + ?Sized>(bytes: &S, at: usize) -> u32 {
    u32::from_le_bytes(core::array::from_fn(|k| bytes.byte(at + k)))
}

fn put32(bytes: &mut [u8; HISTORY_BYTES], at: usize, value: u32) {
    for (k, byte) in value.to_le_bytes().into_iter().enumerate() {
        bytes[(at + k) % HISTORY_BYTES] = byte;
    }
}

fn get16<S: Store + ?Sized>(bytes: &S, at: usize) -> u16 {
    u16::from_le_bytes([bytes.byte(at), bytes.byte(at + 1)])
}

fn put16(bytes: &mut [u8; HISTORY_BYTES], at: usize, value: u16) {
    let [low, high] = value.to_le_bytes();
    (bytes[at % HISTORY_BYTES], bytes[(at + 1) % HISTORY_BYTES]) = (low, high);
}

/// A row's shape, from its header: cells, the UTF-16 units of its
/// escaped characters, look changes, whether it goes on. Whatever the
/// header holds, at most MAX_COLUMNS cells, UNITS_EACH units and one
/// change a cell.
fn row_shape(header: u32) -> (usize, usize, usize, bool) {
    let n = ((header & LENGTH) as usize).min(MAX_COLUMNS);
    let units = (((header >> UNITS_SHIFT) & UNITS) as usize).min(UNITS_EACH * n);
    let changes = (((header >> CHANGES_SHIFT) & COUNT) as usize).min(n);
    (n, units, changes, header & CONTINUES != 0)
}

/// The bytes a row of `n` cells, `units` UTF-16 units of escaped
/// characters and `changes` look changes takes: the header and the first
/// look, a byte a cell, two a unit, six a change (its column, its look).
/// Every cell and every change costs the same whichever row it is in, so
/// a line's bytes are eight a row plus what its cells and changes cost -
/// they grow and shrink with its rows when it is wrapped again
/// (reflow's in-place passes need that).
pub(crate) const fn row_bytes(n: usize, units: usize, changes: usize) -> usize {
    8 + n + 2 * units + 6 * changes
}

/// A row of `n` cells, `cell(k)` each: the units of its escaped
/// characters and its changes of look, as `put_row` writes them. `lead`:
/// the look the row goes on from, if it goes on from one.
fn row_counts(n: usize, cell: &impl Fn(usize) -> (u32, u32), lead: Option<u32>, resolve: Resolve) -> (usize, usize) {
    let (mut units, mut changes) = (0, 0);
    let mut before = lead;
    for k in 0..n {
        let (c, look) = cell(k);
        units += cell_units(c, resolve);
        changes += usize::from(before.is_some_and(|b| b != look));
        before = Some(look);
    }
    (units, changes)
}

/// A row of `n` cells, `cell(k)` each (character, look), written into the
/// ring from `start`: its length in bytes. `lead`: the row goes on from
/// the one before it whose last look was this one - a change at column 0
/// is kept when the row's first look differs from it, so that a line's
/// changes are the same however its rows are cut (reflow's sizes).
/// `resolve`: a marked cell's base and marks (k270-more-2), kept with it.
fn put_row(bytes: &mut [u8; HISTORY_BYTES], start: usize, n: usize, cell: impl Fn(usize) -> (u32, u32), lead: Option<u32>, more: bool, resolve: Resolve) -> usize {
    let n = n.min(MAX_COLUMNS);
    let (units, changes) = row_counts(n, &cell, lead, resolve);
    let (units_at, changes_at) = (start + 8 + n, start + 8 + n + 2 * units);
    let (mut unit, mut changed, mut pairs) = (0, 0, false);
    let mut before = lead;
    for k in 0..n {
        let (v, look) = cell(k);
        let (c, marks, count) = resolved(v, resolve);
        bytes[(start + 8 + k) % HISTORY_BYTES] = match byte_of(c) {
            Some(byte) if count == 0 => byte,
            _ => {
                // UTF-16, as `cell_units` counts it: the character (a
                // marked cell's base even when it has a byte), then the
                // marks, a unit each.
                let c = char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER);
                pairs |= c.len_utf16() == 2 || count > 0;
                for half in c.encode_utf16(&mut [0; 2]).iter().chain(&marks[..count]) {
                    put16(bytes, units_at + 2 * unit, *half);
                    unit += 1;
                }
                if count > 0 { MARKED_CELL + count as u8 - 1 } else { ESCAPED }
            }
        };
        if before.is_some_and(|b| b != look) {
            let at = changes_at + 6 * changed;
            bytes[at % HISTORY_BYTES] = k as u8;
            bytes[(at + 1) % HISTORY_BYTES] = (k >> 8) as u8;
            put32(bytes, at + 2, look);
            changed += 1;
        }
        before = Some(look);
    }
    put32(bytes, start + 4, if n > 0 { cell(0).1 } else { 0 });
    put32(bytes, start, n as u32 | (units as u32) << UNITS_SHIFT | (changes as u32) << CHANGES_SHIFT | if pairs { PAIRS } else { 0 } | if more { CONTINUES } else { 0 });
    row_bytes(n, units, changes)
}

/// Cell `column` (< its length) of the row that starts at `start` in
/// `bytes` (the ring, or a row in `Deep`): its character - its byte, or
/// the next of the row's escaped characters after those of the cells
/// before it - and its look - the last change at or before it, found by
/// halving, else the row's first look.
///
/// A marked cell (k270-more-2) gives its base with MARKED set: its marks
/// are `marks_in`'s. (A grid's MARKED values name its own entries; one
/// read from the history names none, and is never put on the screen as
/// it is - `Grid::shown` reads its marks.)
fn cell_in<S: Store + ?Sized>(bytes: &S, start: usize, column: usize) -> (u32, u32) {
    let (n, units, changes, _) = row_shape(get32(bytes, start));
    let c = match bytes.byte(start + 8 + column) {
        WIDE_BYTE => WIDE,
        byte @ (ESCAPED | MARKED_CELL..=MARKED_LAST) => {
            let at = start + 8 + n;
            let c = unit_char(bytes, at, units, unit_place(bytes, start, n, units, column)).0;
            if byte == ESCAPED { c } else { c | MARKED }
        }
        0x85..=0x9F => REPLACEMENT,
        byte => u32::from(byte),
    };
    // The changes are in column order: the first one past `column`.
    let at = start + 8 + n + 2 * units;
    let (mut low, mut high) = (0, changes);
    while low < high {
        let middle = (low + high) / 2;
        if get16(bytes, at + 6 * middle) as usize <= column {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    let look = if low == 0 { get32(bytes, start + 4) } else { get32(bytes, at + 6 * (low - 1) + 2) };
    (c, look)
}

/// Where the character of escaped or marked cell `column` starts in the
/// list of the row at `start` (`n` cells, `units` units). Its place
/// (k270-bmp-1): the escaped cells before it, counted. In a row without
/// a surrogate pair or a mark each is one unit, and the place is that
/// count; in one with (PAIRS) the list is walked a cell at a time - a
/// marked cell's base and its marks (k270-more-2).
fn unit_place<S: Store + ?Sized>(bytes: &S, start: usize, n: usize, units: usize, column: usize) -> usize {
    if get32(bytes, start) & PAIRS == 0 {
        return bytes.count(start + 8, column, ESCAPED);
    }
    let at = start + 8 + n;
    let mut i = 0;
    for k in 0..column {
        match bytes.byte(start + 8 + k) {
            ESCAPED => i = unit_char(bytes, at, units, i).1,
            byte @ MARKED_CELL..=MARKED_LAST => i = (unit_char(bytes, at, units, i).1 + usize::from(byte - MARKED_CELL) + 1).min(units),
            _ => {}
        }
    }
    i
}

/// The marks of cell `column` of the row at `start` (k270-more-2): 0
/// where there is none, and for a cell that is not marked. A mark read
/// past the list's end, or one that is a surrogate (memory after a
/// crash), is none: never a read outside the row's list.
fn marks_in<S: Store + ?Sized>(bytes: &S, start: usize, column: usize) -> [u16; MARKS_EACH] {
    let (n, units, _, _) = row_shape(get32(bytes, start));
    let mut marks = [0; MARKS_EACH];
    if column >= n {
        return marks;
    }
    if let byte @ MARKED_CELL..=MARKED_LAST = bytes.byte(start + 8 + column) {
        let at = start + 8 + n;
        let next = unit_char(bytes, at, units, unit_place(bytes, start, n, units, column)).1;
        read_marks(bytes, at, units, next, usize::from(byte - MARKED_CELL) + 1, &mut marks);
    }
    marks
}

/// `count` marks from unit `i` of a row's list of `units` at `at`, into
/// `marks`: those past the end, and surrogates, left 0.
fn read_marks<S: Store + ?Sized>(bytes: &S, at: usize, units: usize, i: usize, count: usize, marks: &mut [u16; MARKS_EACH]) {
    for (k, mark) in marks.iter_mut().enumerate().take(count) {
        if i + k < units {
            let m = get16(bytes, at + 2 * (i + k));
            if !(0xD800..=0xDFFF).contains(&m) {
                *mark = m;
            }
        }
    }
}

/// Every cell of the row that starts at `start`, in order, to `cell`
/// (column, (character, look), marks): what `cell_in` gives each - a
/// marked cell's base without MARKED, its marks beside it (k270-more-2) - read in one
/// walk of the row rather than a halving and a count a cell (a
/// re-wrap reads every row). The same as `cell_in` for any row this
/// code wrote; for one whose changes are out of order, or whose list
/// holds a surrogate pair its header does not say it has (PAIRS) -
/// memory after a crash - a different look or character, still from
/// inside the row.
fn row_in<S: Store + ?Sized>(bytes: &S, start: usize, mut cell: impl FnMut(usize, (u32, u32), [u16; MARKS_EACH])) {
    let (n, units, changes, _) = row_shape(get32(bytes, start));
    let (units_at, changes_at) = (start + 8 + n, start + 8 + n + 2 * units);
    let (mut unit, mut change) = (0, 0);
    let mut look = get32(bytes, start + 4);
    for column in 0..n {
        while change < changes && get16(bytes, changes_at + 6 * change) as usize <= column {
            look = get32(bytes, changes_at + 6 * change + 2);
            change += 1;
        }
        let mut marks = [0; MARKS_EACH];
        let c = match bytes.byte(start + 8 + column) {
            WIDE_BYTE => WIDE,
            ESCAPED => {
                let (c, next) = unit_char(bytes, units_at, units, unit);
                unit = next;
                c
            }
            byte @ MARKED_CELL..=MARKED_LAST => {
                // Its base, then its marks (k270-more-2).
                let (c, next) = unit_char(bytes, units_at, units, unit);
                let count = usize::from(byte - MARKED_CELL) + 1;
                read_marks(bytes, units_at, units, next, count, &mut marks);
                unit = (next + count).min(units);
                c
            }
            0x85..=0x9F => REPLACEMENT,
            byte => u32::from(byte),
        };
        cell(column, (c, look), marks);
    }
}


impl History {
    fn clear(&mut self) {
        (self.first, self.count, self.end) = (0, 0, 0);
    }

    fn sound(&self) -> bool {
        (self.first as usize) < HISTORY_LINES && self.count as usize <= HISTORY_LINES && (self.end as usize) < HISTORY_BYTES
    }

    fn len(&self) -> usize {
        (self.count as usize).min(HISTORY_LINES)
    }

    /// Where the row `back` rows up (1 the newest; `back` in 1..=len)
    /// starts.
    fn start_back(&self, back: usize) -> usize {
        self.starts[(self.first as usize + self.len() - back) % HISTORY_LINES] as usize % HISTORY_BYTES
    }

    /// The row that starts at `start`: its cells, its escaped
    /// characters' units, changes and whether it goes on.
    fn shape_at(&self, start: usize) -> (usize, usize, usize, bool) {
        row_shape(get32(&self.bytes, start))
    }

    /// Where the changes of the row that starts at `start` begin.
    fn changes_at(&self, start: usize) -> usize {
        let (n, units, _, _) = self.shape_at(start);
        start + 8 + n + 2 * units
    }

    /// Cell `column` (< its length) of the row that starts at `start`:
    /// its character - its byte, or the next of the row's escaped
    /// characters after those of the cells before it - and its look - the
    /// last change at or before it, found by halving, else the row's
    /// first look.
    fn cell_at(&self, start: usize, column: usize) -> (u32, u32) {
        cell_in(&self.bytes, start, column)
    }

    /// Every cell of the row that starts at `start`, in order: `row_in`.
    fn row_into(&self, start: usize, cell: impl FnMut(usize, (u32, u32), [u16; MARKS_EACH])) {
        row_in(&self.bytes, start, cell)
    }

    /// The last look of the newest row, if it goes on in the row about to
    /// be pushed. A row that goes on has a cell at least (`rows_of`, and
    /// `keep_line`'s wrapped rows); one found without (memory after a
    /// crash) starts the next row's line, as a re-wrap would read it.
    fn lead(&self) -> Option<u32> {
        if self.len() == 0 {
            return None;
        }
        let start = self.start_back(1);
        match self.shape_at(start) {
            (n, _, _, true) if n > 0 => Some(self.cell_at(start, n - 1).1),
            _ => None,
        }
    }

    /// A row of `n` cells, `cell(k)` each: the oldest rows dropped until
    /// there is room for it (and one byte more, so that the end never
    /// catches up with the oldest row's start - then "full" and "empty"
    /// would look the same).
    #[cfg(test)]
    fn push(&mut self, n: usize, cell: impl Fn(usize) -> (u32, u32)) {
        self.push_spilling(n, cell, |_, _| {}, &no_marks);
    }

    /// `push`, each row dropped for room first given to `spill` (its
    /// bytes, where it starts): the terminal's own history takes it
    /// (k270-more-1). `resolve`: a marked cell's base and marks
    /// (k270-more-2), from the grid's entries.
    fn push_spilling(&mut self, n: usize, cell: impl Fn(usize) -> (u32, u32), mut spill: impl FnMut(&[u8; HISTORY_BYTES], usize), resolve: Resolve) {
        let n = n.min(MAX_COLUMNS);
        let lead = self.lead();
        let (units, changes) = row_counts(n, &cell, lead, resolve);
        let need = row_bytes(n, units, changes);
        while self.count > 0 {
            let oldest = self.starts[self.first as usize % HISTORY_LINES] as usize % HISTORY_BYTES;
            let used = (self.end as usize % HISTORY_BYTES + HISTORY_BYTES - oldest) % HISTORY_BYTES;
            if self.len() < HISTORY_LINES && HISTORY_BYTES - used > need {
                break;
            }
            spill(&self.bytes, oldest);
            self.first = ((self.first as usize + 1) % HISTORY_LINES) as u32;
            self.count = (self.len() - 1) as u32;
        }
        // The row it goes on from may have been the one dropped (only
        // when the history held nothing else): then it starts the line.
        let lead = if self.len() > 0 { lead } else { None };
        let start = self.end as usize % HISTORY_BYTES;
        self.starts[(self.first as usize + self.len()) % HISTORY_LINES] = start as u32;
        self.count = (self.len() + 1) as u32;
        let wrote = put_row(&mut self.bytes, start, n, cell, lead, false, resolve);
        self.end = ((start + wrote) % HISTORY_BYTES) as u32;
    }

    /// The marks of a cell of the row `back` rows up (k270-more-2): 0
    /// where there is none.
    fn marks(&self, back: usize, column: usize) -> [u16; MARKS_EACH] {
        if back == 0 || back > self.len() {
            return [0; MARKS_EACH];
        }
        marks_in(&self.bytes, self.start_back(back), column)
    }

    /// Every cell's character of the row `back` rows up, in order, to
    /// `cell` (column, character): a marked cell's base (k270-more-2: the
    /// search's quick look, `Grid::find`). One walk of the row.
    fn row_chars(&self, back: usize, mut cell: impl FnMut(usize, u32)) {
        if back == 0 || back > self.len() {
            return;
        }
        self.row_into(self.start_back(back), |column, (c, _), _| cell(column, c));
    }

    /// The newest row's header marked as going on in the next (term-19),
    /// or not.
    pub(crate) fn set_newest_goes_on(&mut self, more: bool) {
        if self.len() > 0 {
            let start = self.start_back(1);
            let header = get32(&self.bytes, start);
            put32(&mut self.bytes, start, if more { header | CONTINUES } else { header & !CONTINUES });
        }
    }

    /// The newest row marked as going on in the next (term-19).
    fn mark_newest(&mut self) {
        self.set_newest_goes_on(true);
    }

    /// Every look of every row changed by `change` (term-7): its first
    /// look and its changes'.
    fn map_attrs(&mut self, mut change: impl FnMut(u32) -> u32) {
        for back in 1..=self.len() {
            let start = self.start_back(back);
            let (_, _, changes, _) = self.shape_at(start);
            let at = self.changes_at(start);
            let first = get32(&self.bytes, start + 4);
            put32(&mut self.bytes, start + 4, change(first));
            for k in 0..changes {
                let look = get32(&self.bytes, at + 6 * k + 2);
                put32(&mut self.bytes, at + 6 * k + 2, change(look));
            }
        }
    }

    /// Every look the row `back` rows up uses, to `see` (term-7's count
    /// of the colours in use): its first look and its changes', each
    /// once a run of cells rather than once a cell.
    fn looks(&self, back: usize, mut see: impl FnMut(u32)) {
        if back == 0 || back > self.len() {
            return;
        }
        let start = self.start_back(back);
        let (n, _, changes, _) = self.shape_at(start);
        if n > 0 {
            see(get32(&self.bytes, start + 4));
        }
        let at = self.changes_at(start);
        for k in 0..changes {
            see(get32(&self.bytes, at + 6 * k + 2));
        }
    }

    /// How many cells the row `back` rows up holds (0 for a row there is
    /// not).
    fn line_len(&self, back: usize) -> usize {
        if back == 0 || back > self.len() {
            return 0;
        }
        self.shape_at(self.start_back(back)).0
    }

    /// Whether the row `back` rows up goes on in the next (term-19's
    /// mark): false for a row there is not.
    fn continues(&self, back: usize) -> bool {
        if back == 0 || back > self.len() {
            return false;
        }
        self.shape_at(self.start_back(back)).3
    }

    /// A cell of the row `back` rows up (1 the newest), as stored: a
    /// blank past its end, or for a row there is not.
    fn cell(&self, back: usize, column: usize) -> (u32, u32) {
        if back == 0 || back > self.len() {
            return (BLANK, 0);
        }
        let start = self.start_back(back);
        if column >= self.shape_at(start).0 {
            return (BLANK, 0);
        }
        self.cell_at(start, column)
    }
}

/// A search's quick look at one line of the history (k270-more-2,
/// `Grid::find`): its cells' characters (None for a wide character's
/// second cell), read once, and the needle's first characters folded.
/// `may_start` says no only where `match_at` would: the needle's
/// characters compared, in order, as far as they lie inside the row. A
/// match running past the row (across a wrap) is left to `match_at`.
/// On the stack: the kernel's console has no heap.
struct Quick {
    /// The needle's first characters as compared (`Folded`, full case
    /// folding; its marks left out), and how many.
    folded: [char; QUICK_CHARS],
    count: usize,
    cells: [Option<char>; MAX_COLUMNS],
    /// The row's cells read (at most the screen's width); None: not a
    /// history line - every column may start a match.
    n: Option<usize>,
}

/// How many of the needle's characters the quick look compares.
const QUICK_CHARS: usize = 8;

impl Quick {
    fn new(needle: &[char]) -> Quick {
        let mut quick = Quick { folded: [' '; QUICK_CHARS], count: 0, cells: [None; MAX_COLUMNS], n: None };
        for (base, _) in Units(needle) {
            for c in Folded::of(base) {
                if quick.count == QUICK_CHARS {
                    return quick;
                }
                quick.folded[quick.count] = c;
                quick.count += 1;
            }
        }
        quick
    }

    /// Whether a match may start at `column` of the line read. A cell
    /// whose character folds to more than one (small-term-1: "ß" as
    /// "ss") ends the quick look with a yes: `match_at` decides.
    fn may_start(&self, column: usize) -> bool {
        let Some(n) = self.n else { return true };
        if column >= n {
            // A blank past the row's text (a line that ends there).
            return self.count == 0 || self.folded[0] == ' ';
        }
        let mut at = column;
        for j in 0..self.count {
            if at >= n {
                return true;
            }
            let Some(c) = self.cells[at] else { return false };
            let folded = Folded::of(c);
            if folded.len() > 1 {
                return true;
            }
            if folded.first() != Some(self.folded[j]) {
                return false;
            }
            at += 1;
            // A wide character's second cell is the match's.
            if at < n && self.cells[at].is_none() {
                at += 1;
            }
        }
        true
    }
}

/// A character as the search compares it whatever its case (K274,
/// k274-fold-1): Unicode's simple case folding - CaseFolding.txt's C and
/// S mappings, one character to one, so that a match still covers a cell
/// a character. Mostly a letter's lowercase (`char::to_lowercase`, when
/// it is one character); and the lowercase letters that fold to another
/// lowercase one: the Greek final sigma and symbol forms, the micro
/// sign, the long s,
/// the Cyrillic old forms (U+1C80-1C88), the iota subscript. A letter
/// whose lowercase is two characters (U+0130, I with a dot) is itself
/// here, and Turkish's dotless i is left alone (a language's own rule,
/// not Unicode's). The search folds fully since small-term-1: "ß" as
/// "ss", U+0130 as "i" and a dot above - `Folded`, which gives
/// `FULL_FOLD`'s two or three characters and this one's otherwise.
pub fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    match c {
        '\u{3C2}' => '\u{3C3}',             // ς → σ
        '\u{3D0}' => '\u{3B2}',             // ϐ → β
        '\u{3D1}' => '\u{3B8}',             // ϑ → θ
        '\u{3D5}' => '\u{3C6}',             // ϕ → φ
        '\u{3D6}' => '\u{3C0}',             // ϖ → π
        '\u{3F0}' => '\u{3BA}',             // ϰ → κ
        '\u{3F1}' => '\u{3C1}',             // ϱ → ρ
        '\u{3F5}' => '\u{3B5}',             // ϵ → ε
        '\u{17F}' => 's',                    // ſ → s
        '\u{B5}' => '\u{3BC}',              // the micro sign → μ
        '\u{1E9B}' => '\u{1E61}',           // ẛ → ṡ
        '\u{345}' | '\u{1FBE}' => '\u{3B9}', // iota subscript → ι
        '\u{1C80}' => '\u{432}',
        '\u{1C81}' => '\u{434}',
        '\u{1C82}' => '\u{43E}',
        '\u{1C83}' => '\u{441}',
        '\u{1C84}' | '\u{1C85}' => '\u{442}',
        '\u{1C86}' => '\u{44A}',
        '\u{1C87}' => '\u{463}',
        '\u{1C88}' => '\u{A64B}',
        _ => {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) => l,
                _ => c,
            }
        }
    }
}

/// A character as the search compares it (small-term-1, K274): Unicode's
/// full case folding - the one to three characters it folds to: "ß" and
/// "ẞ" as "ss", "ﬁ" as "fi", "ŉ" as "ʼn" (`FULL_FOLD`); else `fold`'s
/// one. A match may so cover fewer or more cells than the needle has
/// characters ("STRASSE" finds "Straße").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Folded {
    chars: [char; 3],
    /// How many of `chars` are left (taken from the front by `next`).
    count: u8,
    at: u8,
}

impl Folded {
    const NONE: Folded = Folded { chars: [' '; 3], count: 0, at: 0 };

    fn of(c: char) -> Folded {
        // ASCII, most text: no table to look in (the first entry is ß).
        if c < FULL_FOLD[0].0 {
            return Folded { chars: [fold(c), ' ', ' '], count: 1, at: 0 };
        }
        match FULL_FOLD.binary_search_by_key(&c, |&(from, _)| from) {
            Ok(k) => {
                let chars = FULL_FOLD[k].1;
                Folded { chars, count: if chars[2] == '\0' { 2 } else { 3 }, at: 0 }
            }
            Err(_) => Folded { chars: [fold(c), ' ', ' '], count: 1, at: 0 },
        }
    }

    fn len(&self) -> usize {
        usize::from(self.count - self.at)
    }

    fn first(&self) -> Option<char> {
        (self.at < self.count).then(|| self.chars[usize::from(self.at)])
    }
}

impl Iterator for Folded {
    type Item = char;
    fn next(&mut self) -> Option<char> {
        let c = self.first()?;
        self.at += 1;
        Some(c)
    }
}

/// CaseFolding.txt's F mappings (Unicode 16.0.0, as Python's str.casefold):
/// a character and the two or three it folds to, sorted. Written by
/// tools/full-fold.py.
const FULL_FOLD: [(char, [char; 3]); 104] = [
    ('\u{DF}', ['\u{73}', '\u{73}', '\0']),
    ('\u{130}', ['\u{69}', '\u{307}', '\0']),
    ('\u{149}', ['\u{2BC}', '\u{6E}', '\0']),
    ('\u{1F0}', ['\u{6A}', '\u{30C}', '\0']),
    ('\u{390}', ['\u{3B9}', '\u{308}', '\u{301}']),
    ('\u{3B0}', ['\u{3C5}', '\u{308}', '\u{301}']),
    ('\u{587}', ['\u{565}', '\u{582}', '\0']),
    ('\u{1E96}', ['\u{68}', '\u{331}', '\0']),
    ('\u{1E97}', ['\u{74}', '\u{308}', '\0']),
    ('\u{1E98}', ['\u{77}', '\u{30A}', '\0']),
    ('\u{1E99}', ['\u{79}', '\u{30A}', '\0']),
    ('\u{1E9A}', ['\u{61}', '\u{2BE}', '\0']),
    ('\u{1E9E}', ['\u{73}', '\u{73}', '\0']),
    ('\u{1F50}', ['\u{3C5}', '\u{313}', '\0']),
    ('\u{1F52}', ['\u{3C5}', '\u{313}', '\u{300}']),
    ('\u{1F54}', ['\u{3C5}', '\u{313}', '\u{301}']),
    ('\u{1F56}', ['\u{3C5}', '\u{313}', '\u{342}']),
    ('\u{1F80}', ['\u{1F00}', '\u{3B9}', '\0']),
    ('\u{1F81}', ['\u{1F01}', '\u{3B9}', '\0']),
    ('\u{1F82}', ['\u{1F02}', '\u{3B9}', '\0']),
    ('\u{1F83}', ['\u{1F03}', '\u{3B9}', '\0']),
    ('\u{1F84}', ['\u{1F04}', '\u{3B9}', '\0']),
    ('\u{1F85}', ['\u{1F05}', '\u{3B9}', '\0']),
    ('\u{1F86}', ['\u{1F06}', '\u{3B9}', '\0']),
    ('\u{1F87}', ['\u{1F07}', '\u{3B9}', '\0']),
    ('\u{1F88}', ['\u{1F00}', '\u{3B9}', '\0']),
    ('\u{1F89}', ['\u{1F01}', '\u{3B9}', '\0']),
    ('\u{1F8A}', ['\u{1F02}', '\u{3B9}', '\0']),
    ('\u{1F8B}', ['\u{1F03}', '\u{3B9}', '\0']),
    ('\u{1F8C}', ['\u{1F04}', '\u{3B9}', '\0']),
    ('\u{1F8D}', ['\u{1F05}', '\u{3B9}', '\0']),
    ('\u{1F8E}', ['\u{1F06}', '\u{3B9}', '\0']),
    ('\u{1F8F}', ['\u{1F07}', '\u{3B9}', '\0']),
    ('\u{1F90}', ['\u{1F20}', '\u{3B9}', '\0']),
    ('\u{1F91}', ['\u{1F21}', '\u{3B9}', '\0']),
    ('\u{1F92}', ['\u{1F22}', '\u{3B9}', '\0']),
    ('\u{1F93}', ['\u{1F23}', '\u{3B9}', '\0']),
    ('\u{1F94}', ['\u{1F24}', '\u{3B9}', '\0']),
    ('\u{1F95}', ['\u{1F25}', '\u{3B9}', '\0']),
    ('\u{1F96}', ['\u{1F26}', '\u{3B9}', '\0']),
    ('\u{1F97}', ['\u{1F27}', '\u{3B9}', '\0']),
    ('\u{1F98}', ['\u{1F20}', '\u{3B9}', '\0']),
    ('\u{1F99}', ['\u{1F21}', '\u{3B9}', '\0']),
    ('\u{1F9A}', ['\u{1F22}', '\u{3B9}', '\0']),
    ('\u{1F9B}', ['\u{1F23}', '\u{3B9}', '\0']),
    ('\u{1F9C}', ['\u{1F24}', '\u{3B9}', '\0']),
    ('\u{1F9D}', ['\u{1F25}', '\u{3B9}', '\0']),
    ('\u{1F9E}', ['\u{1F26}', '\u{3B9}', '\0']),
    ('\u{1F9F}', ['\u{1F27}', '\u{3B9}', '\0']),
    ('\u{1FA0}', ['\u{1F60}', '\u{3B9}', '\0']),
    ('\u{1FA1}', ['\u{1F61}', '\u{3B9}', '\0']),
    ('\u{1FA2}', ['\u{1F62}', '\u{3B9}', '\0']),
    ('\u{1FA3}', ['\u{1F63}', '\u{3B9}', '\0']),
    ('\u{1FA4}', ['\u{1F64}', '\u{3B9}', '\0']),
    ('\u{1FA5}', ['\u{1F65}', '\u{3B9}', '\0']),
    ('\u{1FA6}', ['\u{1F66}', '\u{3B9}', '\0']),
    ('\u{1FA7}', ['\u{1F67}', '\u{3B9}', '\0']),
    ('\u{1FA8}', ['\u{1F60}', '\u{3B9}', '\0']),
    ('\u{1FA9}', ['\u{1F61}', '\u{3B9}', '\0']),
    ('\u{1FAA}', ['\u{1F62}', '\u{3B9}', '\0']),
    ('\u{1FAB}', ['\u{1F63}', '\u{3B9}', '\0']),
    ('\u{1FAC}', ['\u{1F64}', '\u{3B9}', '\0']),
    ('\u{1FAD}', ['\u{1F65}', '\u{3B9}', '\0']),
    ('\u{1FAE}', ['\u{1F66}', '\u{3B9}', '\0']),
    ('\u{1FAF}', ['\u{1F67}', '\u{3B9}', '\0']),
    ('\u{1FB2}', ['\u{1F70}', '\u{3B9}', '\0']),
    ('\u{1FB3}', ['\u{3B1}', '\u{3B9}', '\0']),
    ('\u{1FB4}', ['\u{3AC}', '\u{3B9}', '\0']),
    ('\u{1FB6}', ['\u{3B1}', '\u{342}', '\0']),
    ('\u{1FB7}', ['\u{3B1}', '\u{342}', '\u{3B9}']),
    ('\u{1FBC}', ['\u{3B1}', '\u{3B9}', '\0']),
    ('\u{1FC2}', ['\u{1F74}', '\u{3B9}', '\0']),
    ('\u{1FC3}', ['\u{3B7}', '\u{3B9}', '\0']),
    ('\u{1FC4}', ['\u{3AE}', '\u{3B9}', '\0']),
    ('\u{1FC6}', ['\u{3B7}', '\u{342}', '\0']),
    ('\u{1FC7}', ['\u{3B7}', '\u{342}', '\u{3B9}']),
    ('\u{1FCC}', ['\u{3B7}', '\u{3B9}', '\0']),
    ('\u{1FD2}', ['\u{3B9}', '\u{308}', '\u{300}']),
    ('\u{1FD3}', ['\u{3B9}', '\u{308}', '\u{301}']),
    ('\u{1FD6}', ['\u{3B9}', '\u{342}', '\0']),
    ('\u{1FD7}', ['\u{3B9}', '\u{308}', '\u{342}']),
    ('\u{1FE2}', ['\u{3C5}', '\u{308}', '\u{300}']),
    ('\u{1FE3}', ['\u{3C5}', '\u{308}', '\u{301}']),
    ('\u{1FE4}', ['\u{3C1}', '\u{313}', '\0']),
    ('\u{1FE6}', ['\u{3C5}', '\u{342}', '\0']),
    ('\u{1FE7}', ['\u{3C5}', '\u{308}', '\u{342}']),
    ('\u{1FF2}', ['\u{1F7C}', '\u{3B9}', '\0']),
    ('\u{1FF3}', ['\u{3C9}', '\u{3B9}', '\0']),
    ('\u{1FF4}', ['\u{3CE}', '\u{3B9}', '\0']),
    ('\u{1FF6}', ['\u{3C9}', '\u{342}', '\0']),
    ('\u{1FF7}', ['\u{3C9}', '\u{342}', '\u{3B9}']),
    ('\u{1FFC}', ['\u{3C9}', '\u{3B9}', '\0']),
    ('\u{FB00}', ['\u{66}', '\u{66}', '\0']),
    ('\u{FB01}', ['\u{66}', '\u{69}', '\0']),
    ('\u{FB02}', ['\u{66}', '\u{6C}', '\0']),
    ('\u{FB03}', ['\u{66}', '\u{66}', '\u{69}']),
    ('\u{FB04}', ['\u{66}', '\u{66}', '\u{6C}']),
    ('\u{FB05}', ['\u{73}', '\u{74}', '\0']),
    ('\u{FB06}', ['\u{73}', '\u{74}', '\0']),
    ('\u{FB13}', ['\u{574}', '\u{576}', '\0']),
    ('\u{FB14}', ['\u{574}', '\u{565}', '\0']),
    ('\u{FB15}', ['\u{574}', '\u{56B}', '\0']),
    ('\u{FB16}', ['\u{57E}', '\u{576}', '\0']),
    ('\u{FB17}', ['\u{574}', '\u{56D}', '\0']),
];

/// Whether a needle's marks are a cell's (small-term-1): the same, in the
/// same order. Marks have no case.
fn same_marks(wanted: &[char], cell: &[char]) -> bool {
    wanted == cell
}

/// A needle's characters as the search reads them (small-term-1, K274):
/// each with the marks typed after it (`script::cells` 0, what the grid
/// puts in a character's cell with it). A mark with nothing before it is
/// a character of its own, as the grid gives it a cell of its own.
struct Units<'a>(&'a [char]);

impl<'a> Iterator for Units<'a> {
    type Item = (char, &'a [char]);
    fn next(&mut self) -> Option<(char, &'a [char])> {
        let (&base, rest) = self.0.split_first()?;
        let marks = rest.iter().take_while(|&&c| script::cells(c) == 0).count();
        self.0 = &rest[marks..];
        Some((base, &rest[..marks]))
    }
}

/// `ESC [ row ; column R`, the answer to CSI 6 n (term-6), into `out`: its
/// length.
/// A history room's mark (`Grid::kept_rows`, small-term-1).
const KEPT_ROWS_MAGIC: &[u8; 4] = b"TPH2";
/// A history room's header: the mark, the epoch (u32), the first row's
/// number (u64), the rows (u32); each row then its length (u32, with
/// KEPT_GOES_ON for a row that goes on in the next) and its bytes.
pub const KEPT_ROWS_HEADER: usize = 20;
const KEPT_GOES_ON: u32 = 1 << 31;
/// A slot's header (`Grid::kept_slot`): the epoch (u32), the number of
/// its first line (u64).
pub const KEPT_SLOT_HEADER: usize = 12;

/// A pane's text after a crash (small-term-1): the history room's rows
/// numbered below the slot's first line, then the slot's text - given
/// to `put` in pieces, a row's end as `kept_text` ends it ("\r\n", or
/// nothing for a row that goes on in the next), so the two meet with
/// exactly one line break or none. The room only if it reads whole and
/// is of the slot's epoch; a gap between them (rows the slot does not
/// reach back to, the room written too long before) is a line's end.
/// Both read untrusted, as memory a crashed terminal wrote: any bytes
/// give an answer, never a panic, in one pass. Returns the bytes put,
/// and how many of the room's rows were used.
pub fn join_kept(room: &[u8], slot: &[u8], mut put: impl FnMut(&[u8])) -> (usize, usize) {
    let Some(header) = slot.get(..KEPT_SLOT_HEADER) else { return (0, 0) };
    let epoch = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let first = u64::from_le_bytes(header[4..12].try_into().unwrap_or([0; 8]));
    let text = &slot[KEPT_SLOT_HEADER..];
    let (mut size, mut used) = (0, 0);
    let mut put = |bytes: &[u8]| {
        size += bytes.len();
        put(bytes);
    };
    if room.get(..4) == Some(&KEPT_ROWS_MAGIC[..]) && room.len() >= KEPT_ROWS_HEADER && u32::from_le_bytes([room[4], room[5], room[6], room[7]]) == epoch {
        let oldest = u64::from_le_bytes(room[8..16].try_into().unwrap_or([0; 8]));
        let count = u32::from_le_bytes([room[16], room[17], room[18], room[19]]);
        let mut at = KEPT_ROWS_HEADER;
        // The last row put: whether it goes on, and its number.
        let mut last: Option<(bool, u64)> = None;
        for k in 0..u64::from(count) {
            let number = oldest.wrapping_add(k);
            if number >= first || number < oldest {
                break;
            }
            let Some(word) = room.get(at..at + 4) else { break };
            let word = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
            let length = (word & !KEPT_GOES_ON) as usize;
            let Some(row) = room.get(at + 4..(at + 4).saturating_add(length)) else { break };
            put(row);
            let goes_on = word & KEPT_GOES_ON != 0;
            if !goes_on {
                put(b"\r\n");
            }
            last = Some((goes_on, number));
            used += 1;
            at += 4 + length;
        }
        // A row that went on into one not put: ended here.
        if let Some((true, number)) = last {
            if number.wrapping_add(1) != first {
                put(b"\r\n");
            }
        }
    }
    put(text);
    (size, used)
}

/// `value` in decimal digits, written at the end of `buffer`: the
/// digits' slice (term-22's colour answers).
fn decimal(mut value: u64, buffer: &mut [u8; 20]) -> &[u8] {
    let mut at = buffer.len();
    loop {
        at -= 1;
        buffer[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return &buffer[at..];
        }
    }
}

/// `;` and `value` in decimal, given to `put` (an SGR's number, for
/// `Grid::kept_look`).
fn put_number(value: u8, put: &mut impl FnMut(&[u8])) {
    put(b";");
    put(decimal(u64::from(value), &mut [0; 20]));
}

/// Set in `Grid::defaults`' words once the terminal has said its colours.
const COLOUR_KNOWN: u32 = 1 << 24;
/// The most palette entries one OSC 4 is answered for: each answer is
/// about 30 bytes of the replies' room.
const COLOUR_QUERIES: usize = 4;

fn report_position(out: &mut [u8; 16], row: usize, column: usize) -> usize {
    let mut n = 0;
    let mut put = |byte: u8| {
        out[n] = byte;
        n += 1;
    };
    put(0x1b);
    put(b'[');
    for (k, value) in [row, column].into_iter().enumerate() {
        if k > 0 {
            put(b';');
        }
        let value = value.min(9999);
        let mut started = false;
        for div in [1000, 100, 10, 1] {
            let digit = (value / div) % 10;
            if digit != 0 || started || div == 1 {
                put(b'0' + digit as u8);
                started = true;
            }
        }
    }
    put(b'R');
    n
}

/// The mouse reports a program asked for (K273, `Grid::mouse`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mouse {
    /// Moves with a button held reported too (1002), not only presses and
    /// releases (1000).
    pub drag: bool,
    /// Every move reported, no button held too (1003, term-6): as a drag
    /// of "no button" (3).
    pub motion: bool,
    /// In SGR's form (1006): `ESC [ < b ; x ; y M` (or `m` for a
    /// release), any column; else xterm's first form, `ESC [ M` and three
    /// bytes, columns and rows to 223.
    pub sgr: bool,
}

/// What a mouse report is of (K273).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Report {
    /// A button went down: 0 the left, 1 the middle, 2 the right.
    Press(u8),
    /// It came up.
    Release(u8),
    /// The pointer moved while it is held.
    Drag(u8),
    /// The pointer moved with no button held (1003, term-6).
    Motion,
    /// The wheel: up (away from the user) or down.
    Wheel { up: bool },
}

impl Mouse {
    /// The bytes of `report` at cell (`column`, `row`) (from 0), for the
    /// program: into `out`, their length - 0 if this form cannot say it
    /// (xterm's first form past column or row 223; a drag when only
    /// presses were asked for).
    pub fn encode(self, report: Report, column: usize, row: usize, out: &mut [u8; 32]) -> usize {
        let (button, release) = match report {
            Report::Press(b) => (u32::from(b.min(2)), false),
            Report::Release(b) => (u32::from(b.min(2)), true),
            Report::Drag(_) if !self.drag => return 0,
            Report::Drag(b) => (32 + u32::from(b.min(2)), false),
            Report::Motion if !self.motion => return 0,
            // "No button" (3), moving (32): xterm's code for a plain move.
            Report::Motion => (35, false),
            Report::Wheel { up } => (if up { 64 } else { 65 }, false),
        };
        let (x, y) = (column + 1, row + 1);
        let mut n = 0;
        let mut put = |bytes: &[u8]| {
            out[n..n + bytes.len()].copy_from_slice(bytes);
            n += bytes.len();
        };
        if self.sgr {
            // The button that came up is named, with a final 'm'.
            let mut number = [0u8; 10];
            put(b"\x1b[<");
            for (k, value) in [button as usize, x, y].into_iter().enumerate() {
                if k > 0 {
                    put(b";");
                }
                let mut digits = 0;
                let mut v = value.min(99_999);
                loop {
                    number[digits] = b'0' + (v % 10) as u8;
                    digits += 1;
                    v /= 10;
                    if v == 0 {
                        break;
                    }
                }
                number[..digits].reverse();
                put(&number[..digits]);
            }
            put(if release { b"m" } else { b"M" });
        } else {
            if x > 223 || y > 223 {
                return 0;
            }
            // A release is button 3: which one is not said.
            let button = if release { 3 } else { button };
            put(&[0x1B, b'[', b'M', (32 + button) as u8, (32 + x) as u8, (32 + y) as u8]);
        }
        n
    }
}

#[repr(C)]
pub struct Grid {
    /// LAYOUT, once `reset` has made this a grid (term-7): checked by
    /// `adopt` before anything else is believed.
    layout: u32,
    /// Each cell a character (K43), as its number: a plain integer, so
    /// whatever bytes a grid found in memory holds are a value - whether
    /// a character is `at`'s question.
    cells: [[u32; MAX_COLUMNS]; MAX_ROWS],
    /// Each cell's look (K269): an `Attr`'s number.
    attrs: [[u32; MAX_COLUMNS]; MAX_ROWS],
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    /// Inside a UTF-8 sequence: its remaining continuation bytes, and
    /// the character's bits so far.
    continuation: u8,
    partial: u32,
    /// Where the last character was put (column, row), for a mark that
    /// follows it; NOWHERE after a control code.
    last: (u32, u32),
    /// The characters with marks: each entry the character, then its
    /// marks (0 where there is none); an entry whose character is 0 is
    /// free.
    marks: [[u32; 1 + MARKS_EACH]; MARK_ENTRIES],
    /// Where to look for a free entry first.
    next_entry: u32,
    /// The look the next character is written with (SGR, K269).
    pen: u32,
    /// The scrolling region (DECSTBM): its first and last rows.
    top: u32,
    bottom: u32,
    /// The left and right margins (DECSLRM, k269-margins-1): their first
    /// and last columns. Only while MARGINS is on, and only if they make
    /// sense (`margins`): left < right < columns.
    left: u32,
    right: u32,
    /// ALTERNATE, HIDDEN, NO_WRAP.
    modes: u32,
    /// The cursor saved by ESC 7 or CSI s: column, row, pen.
    saved: [u32; 3],
    /// The control sequence being read: GROUND and the rest, its
    /// numbers - `count` the index of the one being read - its private
    /// marker ('?') and an intermediate byte.
    escape: u32,
    params: [u32; PARAMS],
    count: u32,
    private: u32,
    intermediate: u32,
    /// Each screen row that a long line went on from, into the next
    /// (term-19): its cells of text plus one (fewer than the row's when
    /// a wide character did not fit at its end and started the next),
    /// else 0. What `reflow` joins again when the width changes.
    wrapped: [u32; MAX_ROWS],
    /// The main screen's, while the alternate one is shown.
    main_wrapped: [u32; MAX_ROWS],
    /// The main screen while the alternate one is shown (1049): its
    /// cells, their looks, and its cursor (column, row, pen). Free
    /// otherwise: `reflow`'s scratch space (term-19).
    main_cells: [[u32; MAX_COLUMNS]; MAX_ROWS],
    main_attrs: [[u32; MAX_COLUMNS]; MAX_ROWS],
    main_cursor: [u32; 3],
    /// The main screen's columns and rows when it was set aside (term-21):
    /// a resize while the alternate screen is shown leaves the main one
    /// as it was, laid out at this size, and wraps it again when it comes
    /// back. 0 while it is not aside.
    main_size: [u32; 2],
    /// The terminal's own text and background colours (term-22): what
    /// OSC 10 and 11 asked with "?" are told, as 0xRRGGBB with KNOWN
    /// set; 0 while the terminal has not said (the kernel's console):
    /// then they are not answered.
    defaults: [u32; 2],
    history: History,
    /// Answers to reports, not yet taken by the terminal (term-6).
    replies: [u8; REPLIES_MAX],
    replied: u32,
    /// The 24-bit colours in use (term-7): each 0 (free) or
    /// DIRECT_IN_USE and 0xRRGGBB. Looks name them by slot.
    direct: [u32; DIRECT_COLOURS],
    /// New slots taken since the last `collect_colours`: a full table is
    /// gone through again only after this many, so that a program
    /// asking for colour after colour does not make every one a search
    /// of the whole grid.
    direct_taken: u32,
    /// Bumped each time slots are freed (term-7): a slot may then name
    /// another colour, so what the terminal drew with it is stale.
    direct_generation: u32,
    /// The OSC string being read (term-17), and whether it was longer
    /// than OSC_MAX.
    osc: [u8; OSC_MAX],
    osc_length: u32,
    osc_overflow: u32,
    /// The title a program set (OSC 0 or 2), cleaned (`clean_title`),
    /// and whether it is new since `take_title`.
    title: [u8; TITLE_BYTES],
    title_length: u32,
    title_new: u32,
    /// The directory a program said it is in (term-23, OSC 7), decoded
    /// from its `file://` address, not yet taken by the terminal (which
    /// checks it: `abi::stream::directory_of`); `directory_new` 1 when
    /// there is one.
    directory: [u8; DIRECTORY_BYTES],
    directory_length: u32,
    directory_new: u32,
    /// The links its cells name (term-24, OSC 8); `link_open` the one
    /// being written (its entry plus one; 0: none), `link_next` the
    /// entry taken next when no entry has the same address and colour.
    links: [LinkEntry; LINKS],
    link_open: u32,
    link_next: u32,
    /// What a program asked of the clipboard (OSC 52) since
    /// `take_clipboard`: CLIP_* and, for CLIP_SET, the bytes.
    clip: [u8; OSC_CLIPBOARD_MAX],
    clip_length: u32,
    clip_state: u32,
    /// Lines the whole screen has scrolled up, ever, wrapping
    /// (term-scroll-1): a terminal that moves its drawn pixels up by as
    /// many draws only the new lines (`scrolls`). Any value is sound.
    scrolls: u32,
    /// The tab stops (term-26, K269): a bit per column, set by ESC H and
    /// cleared by CSI g; every TAB columns after a reset. What `\t`,
    /// CSI I and CSI Z move to. A bit per column of the widest screen,
    /// in the grid itself: the kernel's console has no heap. Any value
    /// is sound (no stops at all: a tab goes to the last column).
    stops: [u64; STOP_WORDS],
    /// The terminal's own history past the kept one (k270-more-1): the
    /// `Deep` it lent (`attach`), or none. Kept with the grid by init, but
    /// never followed after a crash - `adopt` and `reset` forget it - so
    /// what outlives the terminal is the kept history alone.
    deep: DeepLink,
    /// Rows pushed into the history, ever (small-term-1): with the
    /// history's length, the number of its oldest row - so a copy of the
    /// history written at one time and one of the newest text written at
    /// another can be put together without a row twice
    /// (`kept_rows`, `kept_slot`, `join_kept`). Any value is sound.
    pushed: u64,
    /// Bumped whenever the history's rows change other than by new ones
    /// pushed and the oldest dropped (small-term-1): wrapped again,
    /// cleared, its newest row ended, a smaller budget, a reset. Rows of
    /// two epochs are not numbered alike. Any value is sound.
    epoch: u32,
}

/// Where a grid's `Deep` is (k270-more-1): an address in the terminal's
/// heap, or null. A pointer, not a borrow, because the grid lives in
/// memory init keeps and is reached through the terminal's own handle to
/// it, as plain numbers; only `attach`'s caller makes it non-null.
#[repr(transparent)]
#[derive(Clone, Copy)]
struct DeepLink(*mut u8);

impl DeepLink {
    const NONE: DeepLink = DeepLink(core::ptr::null_mut());
}

// SAFETY: a grid is used from one thread at a time (the terminal's, or
// the kernel's console, which never attaches one); the link is followed
// only through the grid, as `attach` requires. Sent with its grid, the
// Deep's one user moves with it: nothing is left behind that reaches it.
unsafe impl Send for DeepLink {}
// SAFETY: a DeepLink is a plain address (Copy, never written through by
// itself): what sharing it would share is the `Deep` behind it, and the
// grid reaches that only as `attach`'s caller allows. Through a shared
// grid only `Grid::deep` follows it, for reading - but `Deep` is not
// Sync (`Deep::hint`, a Cell, changes on reads), so two threads reading
// one attached grid at once would race. What makes this sound is the
// rule `attach` states and its one caller keeps: the attached grid is
// the terminal's (user/src/bin/term.rs, a `static mut` its main thread
// alone touches; its voice thread never sees the grid), touched by
// nothing but that grid, so no `&Grid` with a Deep behind it is ever
// on two threads. Every other grid's link is null (`DeepLink::NONE`:
// the kernel's console, init's kept copy after `adopt` or `reset`),
// and `deep` then reads nothing. Grid needs Sync only to stay what it
// was before k270-more-1 gave it this pointer (plain data, Send and
// Sync), not to be shared while attached.
unsafe impl Sync for DeepLink {}

const CLIP_NONE: u32 = 0;
const CLIP_SET: u32 = 1;
const CLIP_QUERY: u32 = 2;
const CLIP_TOO_LONG: u32 = 3;
const CLIP_BAD: u32 = 4;

/// What a program asked of the clipboard (OSC 52, term-17).
#[derive(Debug, PartialEq, Eq)]
pub enum ClipboardRequest<'a> {
    /// To hold these bytes.
    Set(&'a [u8]),
    /// What it holds ("?"): never answered - a program in the terminal
    /// does not read what the user copied elsewhere.
    Query,
    /// More than OSC_CLIPBOARD_MAX.
    TooLong,
    /// Not base64.
    Bad,
}

/// OSC 7's address (term-23) - `file://HOST/PATH` - as this machine's
/// path, %-decoded into `out`: its length. None for another host's, a
/// path that is not absolute, a bad %-escape, a NUL, or one longer than
/// DIRECTORY_BYTES. What else a path may not hold is the terminal's to
/// check (`abi::stream::directory_of`: no control characters, UTF-8).
pub fn local_directory(address: &[u8], out: &mut [u8; DIRECTORY_BYTES]) -> Option<usize> {
    let rest = address.strip_prefix(b"file://")?;
    let at = rest.iter().position(|&b| b == b'/')?;
    let (host, path) = rest.split_at(at);
    if !(host.is_empty() || host.eq_ignore_ascii_case(b"localhost")) {
        return None;
    }
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let (mut n, mut i) = (0, 0);
    while i < path.len() {
        let byte = if path[i] == b'%' {
            let byte = hex(*path.get(i + 1)?)? << 4 | hex(*path.get(i + 2)?)?;
            i += 3;
            byte
        } else {
            i += 1;
            path[i - 1]
        };
        if byte == 0 || n == DIRECTORY_BYTES {
            return None;
        }
        out[n] = byte;
        n += 1;
    }
    Some(n)
}

/// A title as a program wrote it (OSC 0, 2), made safe to show (term-17):
/// not UTF-8 replaced, control characters (C0, DEL, C1) left out, and the
/// bidi controls - embeddings, overrides, isolates, marks - too, so that
/// a title cannot turn itself round to look like another; at most
/// TITLE_CHARS characters. Into `out`; its length.
/// A link's address (term-24) as it is kept: control and bidi characters
/// taken out, as a title's are; what is not UTF-8 taken out; at most
/// LINK_BYTES. Its length, and whether anything was changed.
pub fn clean_link(raw: &[u8], out: &mut [u8; LINK_BYTES]) -> (usize, bool) {
    let bidi = |c: char| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}');
    let (mut length, mut altered) = (0, false);
    for chunk in raw.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c.is_control() || bidi(c) || length + c.len_utf8() > LINK_BYTES {
                altered = true;
            } else {
                c.encode_utf8(&mut out[length..]);
                length += c.len_utf8();
            }
        }
        altered |= !chunk.invalid().is_empty();
    }
    (length, altered)
}

pub fn clean_title(raw: &[u8], out: &mut [u8; TITLE_BYTES]) -> usize {
    let bidi = |c: char| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}');
    let (mut length, mut count) = (0, 0);
    let mut put = |c: char, length: &mut usize, count: &mut usize| {
        if *count < TITLE_CHARS && *length + c.len_utf8() <= TITLE_BYTES {
            c.encode_utf8(&mut out[*length..]);
            *length += c.len_utf8();
            *count += 1;
        }
    };
    for chunk in raw.utf8_chunks() {
        for c in chunk.valid().chars() {
            if !c.is_control() && !bidi(c) {
                put(c, &mut length, &mut count);
            }
        }
        if !chunk.invalid().is_empty() {
            put('\u{FFFD}', &mut length, &mut count);
        }
    }
    length
}

/// Base64 (RFC 4648's alphabet, '=' at the end only) into `out`: the
/// length, or None if it is not that or does not fit.
pub fn decode_base64(text: &[u8], out: &mut [u8]) -> Option<usize> {
    let value = |b: u8| match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let body = text.strip_suffix(b"==").or_else(|| text.strip_suffix(b"=")).unwrap_or(text);
    // Padded, the whole is in fours (unpadded is taken too).
    if text.len() > body.len() && !text.len().is_multiple_of(4) {
        return None;
    }
    let (mut bits, mut have, mut n) = (0u32, 0u32, 0usize);
    for &b in body {
        bits = (bits << 6) | u32::from(value(b)?);
        have += 6;
        if have >= 8 {
            have -= 8;
            *out.get_mut(n)? = (bits >> have) as u8;
            n += 1;
        }
    }
    // Leftover bits must be zero padding, fewer than a byte.
    (have < 6 && bits & ((1 << have) - 1) == 0).then_some(n)
}

impl Grid {
    /// An empty grid, clamped to the maximum size.
    pub const fn new(columns: usize, rows: usize) -> Grid {
        let mut grid = Grid::zeroed();
        let columns = if columns > MAX_COLUMNS { MAX_COLUMNS } else if columns == 0 { 1 } else { columns };
        let rows = if rows > MAX_ROWS { MAX_ROWS } else if rows == 0 { 1 } else { rows };
        grid.cells = [[BLANK; MAX_COLUMNS]; MAX_ROWS];
        grid.columns = columns;
        grid.rows = rows;
        grid.bottom = (rows - 1) as u32;
        grid.last = (NOWHERE, NOWHERE);
        grid.stops = DEFAULT_STOPS;
        grid
    }

    /// All zeros - not yet a grid: `reset` makes it one. For a static,
    /// which then takes no room in the program's file (a grid with its
    /// history is over a megabyte).
    pub const fn zeroed() -> Grid {
        Grid {
            layout: 0,
            cells: [[0; MAX_COLUMNS]; MAX_ROWS],
            attrs: [[0; MAX_COLUMNS]; MAX_ROWS],
            columns: 0,
            rows: 0,
            column: 0,
            row: 0,
            continuation: 0,
            partial: 0,
            last: (0, 0),
            marks: [[0; 1 + MARKS_EACH]; MARK_ENTRIES],
            next_entry: 0,
            pen: 0,
            top: 0,
            bottom: 0,
            left: 0,
            right: 0,
            modes: 0,
            saved: [0; 3],
            escape: GROUND,
            params: [0; PARAMS],
            count: 0,
            private: 0,
            intermediate: 0,
            wrapped: [0; MAX_ROWS],
            main_wrapped: [0; MAX_ROWS],
            main_cells: [[0; MAX_COLUMNS]; MAX_ROWS],
            main_attrs: [[0; MAX_COLUMNS]; MAX_ROWS],
            main_cursor: [0; 3],
            main_size: [0; 2],
            defaults: [0; 2],
            history: History { bytes: [0; HISTORY_BYTES], starts: [0; HISTORY_LINES], first: 0, count: 0, end: 0 },
            replies: [0; REPLIES_MAX],
            replied: 0,
            direct: [0; DIRECT_COLOURS],
            direct_taken: 0,
            direct_generation: 0,
            osc: [0; OSC_MAX],
            osc_length: 0,
            osc_overflow: 0,
            title: [0; TITLE_BYTES],
            directory: [0; DIRECTORY_BYTES],
            directory_length: 0,
            directory_new: 0,
            links: [LinkEntry::NONE; LINKS],
            link_open: 0,
            link_next: 0,
            title_length: 0,
            title_new: 0,
            clip: [0; OSC_CLIPBOARD_MAX],
            clip_length: 0,
            clip_state: CLIP_NONE,
            scrolls: 0,
            stops: [0; STOP_WORDS],
            deep: DeepLink::NONE,
            pushed: 0,
            epoch: 0,
        }
    }

    /// Made empty, in place, as `new` makes one: no grid-sized value on
    /// the stack (a program's stack is smaller than a grid).
    pub fn reset(&mut self, columns: usize, rows: usize) {
        let columns = columns.clamp(1, MAX_COLUMNS);
        let rows = rows.clamp(1, MAX_ROWS);
        for row in self.cells.iter_mut() {
            *row = [BLANK; MAX_COLUMNS];
        }
        for row in self.attrs.iter_mut() {
            *row = [0; MAX_COLUMNS];
        }
        (self.columns, self.rows, self.column, self.row) = (columns, rows, 0, 0);
        (self.continuation, self.partial, self.last) = (0, 0, (NOWHERE, NOWHERE));
        for entry in self.marks.iter_mut() {
            *entry = [0; 1 + MARKS_EACH];
        }
        self.next_entry = 0;
        (self.pen, self.top, self.bottom, self.modes, self.saved) = (0, 0, (rows - 1) as u32, 0, [0; 3]);
        (self.left, self.right) = (0, (columns - 1) as u32);
        self.replied = 0;
        self.direct = [0; DIRECT_COLOURS];
        self.direct_taken = 0;
        self.direct_generation = self.direct_generation.wrapping_add(1);
        self.stops = DEFAULT_STOPS;
        self.layout = LAYOUT;
        (self.escape, self.count, self.private, self.intermediate) = (GROUND, 0, 0, 0);
        (self.osc_length, self.osc_overflow, self.title_length, self.title_new, self.clip_length, self.clip_state) = (0, 0, 0, 0, 0, CLIP_NONE);
        self.directory_new = 0;
        for entry in self.links.iter_mut() {
            entry.flags = 0;
        }
        (self.link_open, self.link_next) = (0, 0);
        self.main_cursor = [0; 3];
        self.main_size = [0; 2];
        (self.wrapped, self.main_wrapped) = ([0; MAX_ROWS], [0; MAX_ROWS]);
        self.history.clear();
        self.epoch = self.epoch.wrapping_add(1);
        // Whatever the memory held (k270-more-1): a terminal attaches its
        // own history again.
        self.deep = DeepLink::NONE;
    }

    pub fn size(&self) -> (usize, usize) {
        (self.columns, self.rows)
    }

    /// Takes over a grid found in memory that outlived whoever wrote it
    /// last - a display that was replaced. True if it is a grid of this
    /// size that can simply be carried on with; then it is, with any
    /// cell that holds no character made a space.
    ///
    /// What was there may be anything: the last writer may have died
    /// halfway through a change, or never have been there at all. Every
    /// field is a plain number, so reading them is safe; what must hold
    /// is what `write` relies on - the cursor inside the grid, the grid
    /// inside the array. False means: start empty (the caller does).
    /// What is not worth refusing a grid for is put right: a control
    /// sequence half read is dropped, a scrolling region or a saved
    /// cursor out of the grid is the whole screen or its corner, a
    /// history that cannot be read is emptied.
    pub fn adopt(&mut self, columns: usize, rows: usize) -> bool {
        // The terminal that lent its history is gone (k270-more-1): what
        // was kept is the kept history alone. Forgotten whether or not the
        // grid is carried on with.
        self.deep = DeepLink::NONE;
        let sound = self.layout == LAYOUT
            && self.columns == columns
            && self.rows == rows
            && (1..=MAX_COLUMNS).contains(&columns)
            && (1..=MAX_ROWS).contains(&rows)
            && self.column <= self.columns // == columns: about to wrap
            && self.row < self.rows
            && self.continuation <= 3
            && (self.next_entry as usize) < MARK_ENTRIES
            && (self.last == (NOWHERE, NOWHERE) || ((self.last.0 as usize) < self.columns && (self.last.1 as usize) < self.rows));
        if sound {
            let printable = |v: u32| char::from_u32(v).is_some_and(|c| !c.is_control());
            // The marks: a character that is not one frees its entry; a
            // mark that is not one goes.
            for entry in self.marks.iter_mut() {
                if !printable(entry[0]) {
                    *entry = [0; 1 + MARKS_EACH];
                }
                for mark in &mut entry[1..] {
                    if !printable(*mark) {
                        *mark = 0;
                    }
                }
            }
            let marks = &self.marks;
            let alternate = self.modes & ALTERNATE != 0;
            let main: &mut [[u32; MAX_COLUMNS]] = if alternate { &mut self.main_cells[..] } else { &mut [] };
            for cell in self.cells.iter_mut().flatten().chain(main.iter_mut().flatten()) {
                let sound = match *cell {
                    WIDE => true,
                    v if v & MARKED != 0 => ((v & !MARKED) as usize) < MARK_ENTRIES && marks[(v & !MARKED) as usize][0] != 0,
                    v => printable(v),
                };
                if !sound {
                    *cell = BLANK;
                }
            }
            // Entries no cell holds are free.
            self.collect();
            self.modes &= MODES;
            // Answers for a program that crashed with the terminal: not
            // the new shell's to read.
            self.replied = 0;
            (self.escape, self.count, self.private, self.intermediate) = (GROUND, 0, 0, 0);
            // Nor a clipboard request (term-17): the new shell's program
            // did not make it.
            (self.osc_length, self.osc_overflow, self.title_new, self.clip_state) = (0, 0, 0, CLIP_NONE);
            // Nor a directory said by a program that is gone (term-23).
            self.directory_new = 0;
            // A link its program left open ends with it (term-24); the
            // links its cells name are kept.
            self.link_open = 0;
            if self.top >= self.bottom || self.bottom as usize >= rows {
                (self.top, self.bottom) = (0, (rows - 1) as u32);
            }
            for cursor in [&mut self.saved, &mut self.main_cursor] {
                cursor[0] = cursor[0].min((columns - 1) as u32);
                cursor[1] = cursor[1].min((rows - 1) as u32);
            }
            if !self.history.sound() {
                self.history.clear();
                self.epoch = self.epoch.wrapping_add(1);
            }
            for wrapped in self.wrapped.iter_mut() {
                *wrapped = (*wrapped).min(columns as u32 + 1);
            }
            // The main screen aside keeps its own size (term-21): its
            // marks are held to the widest row there can be.
            for wrapped in self.main_wrapped.iter_mut() {
                *wrapped = (*wrapped).min(MAX_COLUMNS as u32 + 1);
            }
        }
        sound
    }

    /// A new size (K40: the terminal's window resized), clamped as `new`
    /// clamps. The text stays where it is, from the top left: what no
    /// longer fits across is hidden, not wrapped again; rows lost at the
    /// bottom take the text up with them - into the history (K270) - so
    /// that the cursor's line is still the last one shown, as a terminal
    /// does. Cells that come into view are blank. The scrolling region
    /// is the whole screen again.
    ///
    /// A new width on the main screen (term-19): every line wrapped again
    /// at it instead (`reflow`) - the history's and the screen's - with
    /// the cursor on the same character. The alternate screen is a
    /// program's, which draws it again at the new size.
    pub fn resize(&mut self, columns: usize, rows: usize) {
        let columns = columns.clamp(1, MAX_COLUMNS);
        let rows = rows.clamp(1, MAX_ROWS);
        // Columns that come with a wider screen get the stops a reset
        // gives (term-26); those already there keep what was set, and
        // a narrower screen keeps the stops past its edge for when it
        // widens again (as the cells' text does not, but stops are the
        // program's settings, not text).
        for column in self.columns.min(MAX_COLUMNS)..columns {
            self.set_stop(column, DEFAULT_STOPS[column / 64] & 1 << (column % 64) != 0);
        }
        if columns != self.columns && !self.alternate() && self.reflow_fits() {
            self.epoch = self.epoch.wrapping_add(1);
            self.reflow(columns, rows);
            (self.columns, self.rows) = (columns, rows);
            (self.top, self.bottom) = (0, (rows - 1) as u32);
            self.full_margins();
            self.last = (NOWHERE, NOWHERE);
            return;
        }
        if self.row >= rows {
            let up = self.row + 1 - rows;
            self.scroll_up(0, self.rows - 1, up, true);
            self.row -= up;
        }
        if columns > self.columns {
            for row in 0..rows.max(self.rows) {
                self.cells[row][self.columns..columns].fill(BLANK);
                self.attrs[row][self.columns..columns].fill(0);
            }
        }
        if rows > self.rows {
            for row in self.rows..rows {
                self.cells[row] = [BLANK; MAX_COLUMNS];
                self.attrs[row] = [0; MAX_COLUMNS];
                self.wrapped[row] = 0;
            }
        }
        if columns < self.columns {
            // Cut, not wrapped (the alternate screen): no row goes on.
            self.wrapped = [0; MAX_ROWS];
        }
        self.column = self.column.min(columns);
        (self.columns, self.rows) = (columns, rows);
        (self.top, self.bottom) = (0, (rows - 1) as u32);
        self.full_margins();
        self.last = (NOWHERE, NOWHERE);
    }

    /// How many rows hold any text.
    pub fn rows_used(&self) -> usize {
        self.cells[..self.rows].iter().filter(|row| row[..self.columns].iter().any(|&c| c != BLANK)).count()
    }

    pub fn cursor(&self) -> (usize, usize) {
        // About to wrap at the right margin (k269-margins-1): shown on
        // the margin's column, as xterm, not one past it outside.
        if self.modes & MARGIN_WRAP != 0 {
            return (self.column.min(self.margins().1), self.row);
        }
        (self.column, self.row)
    }

    /// Whether the cursor is to be drawn: a program may hide it (25).
    pub fn cursor_shown(&self) -> bool {
        self.modes & HIDDEN == 0
    }

    /// The cursor's shape (DECSCUSR, term-27), and whether the program
    /// asked for it to blink: odd Ps blink, even ones are steady, 0 is
    /// the terminal's own (not blinking).
    pub fn cursor_style(&self) -> (CursorShape, bool) {
        // Every value of the three bits is a shape: a grid found in
        // memory (`adopt`) may hold 7, which DECSCUSR never stores.
        match (self.modes & SHAPE) >> SHAPE_SHIFT {
            1 => (CursorShape::Block, true),
            2 => (CursorShape::Block, false),
            3 => (CursorShape::Underline, true),
            4 => (CursorShape::Underline, false),
            5 => (CursorShape::Bar, true),
            6 => (CursorShape::Bar, false),
            _ => (CursorShape::Default, false),
        }
    }

    /// Whether origin mode is on (DECOM, `CSI ? 6 h`; term-27).
    pub fn origin_mode(&self) -> bool {
        self.modes & ORIGIN != 0
    }

    /// The mouse reports a program asked for (K273): None, or whether
    /// moves with a button held are reported too, and whether in SGR's
    /// form (1006) rather than the old bytes.
    pub fn mouse(&self) -> Option<Mouse> {
        (self.modes & (MOUSE_PRESS | MOUSE_DRAG | MOUSE_MOTION) != 0).then_some(Mouse {
            drag: self.modes & (MOUSE_DRAG | MOUSE_MOTION) != 0,
            motion: self.modes & MOUSE_MOTION != 0,
            sgr: self.modes & MOUSE_SGR != 0,
        })
    }

    /// Whether the cursor keys are to be sent in the application's form
    /// (DECCKM, term-6): `ESC O A` for up, not `ESC [ A`.
    pub fn cursor_keys_application(&self) -> bool {
        self.modes & CURSOR_KEYS != 0
    }

    /// Whether the keypad is in the application's form (DECKPAM, term-6).
    pub fn keypad_application(&self) -> bool {
        self.modes & KEYPAD != 0
    }

    /// Whether a paste is to be bracketed (2004, term-6).
    pub fn bracketed_paste(&self) -> bool {
        self.modes & PASTE != 0
    }

    /// Whether the program asked to be told of the focus (1004, term-6).
    pub fn focus_reports(&self) -> bool {
        self.modes & FOCUS != 0
    }

    /// The answers to reports the program asked for (term-6: the cursor's
    /// place, CSI 6 n; the device, CSI c), since the last call: for the
    /// terminal to send back as if typed. Taken: the next call has only
    /// newer ones.
    pub fn take_replies(&mut self, out: &mut [u8; REPLIES_MAX]) -> usize {
        let n = (self.replied as usize).min(REPLIES_MAX);
        out[..n].copy_from_slice(&self.replies[..n]);
        self.replied = 0;
        n
    }

    /// A DCS string ended (k269-reports-1): DECRQSS, `DCS $ q Pt ST`, a
    /// program asking what a setting is - answered `DCS 1 $ r ... ST`
    /// for the cursor's shape (`SP q`), the pen (`m`, as SGR) and the
    /// scrolling region (`r`); `DCS 0 $ r ST` for any other setting.
    /// The answer is made of the grid's own numbers only, never of the
    /// question's bytes (term-22's rule). Any other DCS: nothing.
    fn dcs_done(&mut self) {
        let length = (self.osc_length as usize).min(DCS_MAX);
        if self.osc_overflow != 0 || length < 2 || self.osc[..2] != *b"$q" {
            return;
        }
        let mut question = [0u8; DCS_MAX];
        question[..length - 2].copy_from_slice(&self.osc[2..length]);
        let question = &question[..length - 2];
        let mut out = [0u8; REPLIES_MAX];
        let mut n = 0;
        let mut put = |bytes: &[u8]| {
            if n + bytes.len() <= out.len() {
                out[n..n + bytes.len()].copy_from_slice(bytes);
            }
            n += bytes.len();
        };
        match question {
            b" q" => {
                put(b"\x1bP1$r");
                put(&[b'0' + ((self.modes & SHAPE) >> SHAPE_SHIFT).min(6) as u8, b' ', b'q']);
            }
            b"m" => {
                put(b"\x1bP1$r");
                // `kept_look`'s SGR without its "ESC [".
                let mut skip = 2;
                self.kept_look(Attr(self.pen), &mut |bytes: &[u8]| {
                    let from = skip.min(bytes.len());
                    skip -= from;
                    put(&bytes[from..]);
                });
            }
            b"r" => {
                put(b"\x1bP1$r");
                let (top, bottom) = (self.top as u64 + 1, self.bottom as u64 + 1);
                put(decimal(top, &mut [0; 20]));
                put(b";");
                put(decimal(bottom, &mut [0; 20]));
                put(b"r");
            }
            // The left and right margins (k269-margins-1): the screen's
            // edges while DECLRMM is off, as xterm.
            b"s" => {
                put(b"\x1bP1$r");
                let (left, right) = self.margins();
                put(decimal(left as u64 + 1, &mut [0; 20]));
                put(b";");
                put(decimal(right as u64 + 1, &mut [0; 20]));
                put(b"s");
            }
            _ => put(b"\x1bP0$r"),
        }
        put(b"\x1b\\");
        if n <= out.len() {
            self.reply(&out[..n]);
        }
    }

    /// A mode's state as DECRQM reports it (k269-decrqm-1): `private`
    /// for `CSI ? Ps $ p`, else an ANSI mode (`CSI Ps $ p`). 1 set, 2
    /// reset, 3 set for good, 4 reset for good, 0 a mode this terminal
    /// does not know. Every mode `private_mode` and ANSI's `h`/`l`
    /// change is answered with what it is now; the ANSI ones it never
    /// changes are answered with what it always does.
    fn mode_state(&self, mode: u32, private: bool) -> u8 {
        let on = |bit: u32| if self.modes & bit != 0 { 1 } else { 2 };
        let off = |bit: u32| if self.modes & bit != 0 { 2 } else { 1 };
        let tracking = self.modes & (MOUSE_PRESS | MOUSE_DRAG | MOUSE_MOTION);
        let is = |yes: bool| if yes { 1 } else { 2 };
        if !private {
            return match mode {
                // Keyboard action (KAM): the keyboard is never locked.
                2 => 4,
                4 => on(INSERT),
                // Send/receive (SRM): set is no local echo, and this
                // terminal never echoes what is typed itself.
                12 => 3,
                // Line feed/new line (LNM): a line feed never returns
                // the carriage here.
                20 => 4,
                _ => 0,
            };
        }
        match mode {
            1 => on(CURSOR_KEYS),
            6 => on(ORIGIN),
            7 => off(NO_WRAP),
            25 => off(HIDDEN),
            47 | 1047 | 1049 => on(ALTERNATE),
            69 => on(MARGINS),
            // Saving the cursor is an action, not a state: as xterm
            // answers it when nothing is saved for the screen in use.
            1048 => 2,
            // One tracking mode at a time (`private_mode`): 1000 is
            // presses alone, 1002 presses and drags, 1003 any motion.
            1000 => is(tracking == MOUSE_PRESS),
            1002 => is(tracking == MOUSE_PRESS | MOUSE_DRAG),
            1003 => on(MOUSE_MOTION),
            1004 => on(FOCUS),
            1006 => on(MOUSE_SGR),
            2004 => on(PASTE),
            _ => 0,
        }
    }

    /// DECRQM's answer (DECRPM, k269-decrqm-1): `CSI ? Ps ; Pm $ y` for
    /// a private mode, `CSI Ps ; Pm $ y` for an ANSI one.
    fn report_mode(&mut self, mode: u32, private: bool) {
        let mut out = [0u8; 32];
        let mut n = 0;
        let mut put = |bytes: &[u8]| {
            out[n..n + bytes.len()].copy_from_slice(bytes);
            n += bytes.len();
        };
        put(if private { b"\x1b[?" } else { b"\x1b[" });
        put(decimal(u64::from(mode), &mut [0; 20]));
        put(b";");
        put(&[b'0' + self.mode_state(mode, private)]);
        put(b"$y");
        self.reply(&out[..n]);
    }

    /// The tab stops' report (DECTABSR, `DCS 2 $ u Pt ST`, k269-reports-1)
    /// to `CSI 2 $ w`: each stop's column from 1, between slashes, within
    /// the screen's width. Not answered if it does not fit the replies'
    /// room (40 stops of a 320-column screen are longer than it).
    fn report_stops(&mut self) {
        let mut out = [0u8; REPLIES_MAX];
        let mut n = 0;
        let mut put = |bytes: &[u8]| {
            if n + bytes.len() <= out.len() {
                out[n..n + bytes.len()].copy_from_slice(bytes);
            }
            n += bytes.len();
        };
        put(b"\x1bP2$u");
        let mut first = true;
        for column in (0..self.columns).filter(|&c| self.stop_at(c)) {
            if !first {
                put(b"/");
            }
            first = false;
            put(decimal(column as u64 + 1, &mut [0; 20]));
        }
        put(b"\x1b\\");
        if n <= out.len() {
            self.reply(&out[..n]);
        }
    }

    /// An OSC string ended (term-17): a title (0, 2) kept, cleaned; a
    /// clipboard request (52) kept for the terminal, which decides; the
    /// rest (an icon's name, colours) nothing.
    fn osc_done(&mut self) {
        let length = (self.osc_length as usize).min(OSC_MAX);
        let overflow = self.osc_overflow != 0;
        let string = &self.osc[..length];
        let Some(at) = string.iter().position(|&b| b == b';') else { return };
        let (kind, rest) = (&string[..at], &string[at + 1..]);
        match kind {
            b"0" | b"2" => {
                self.title_length = clean_title(rest, &mut self.title) as u32;
                self.title_new = 1;
            }
            // Colours asked (term-22): 10 the text's, 11 the background's,
            // 4 a palette entry's - each answered only for "?", in the
            // fixed form `reply_colour` makes. Setting them is not done:
            // the terminal's colours are the user's (themes, contrast).
            b"10" | b"11" => {
                let at = if kind == b"10" { 0 } else { 1 };
                let colour = self.defaults[at];
                if rest == b"?" && colour & COLOUR_KNOWN != 0 {
                    let rgb = ((colour >> 16) as u8, (colour >> 8) as u8, colour as u8);
                    self.reply_colour(10 + at as u32, None, rgb);
                }
            }
            b"4" => {
                // "index;spec" pairs, any number of them.
                // The indices asked, at most COLOUR_QUERIES of them -
                // gathered first: the answers are written to the grid.
                let mut asked = [0u8; COLOUR_QUERIES];
                let mut count = 0;
                let mut parts = rest.split(|&b| b == b';');
                while let (Some(index), Some(spec)) = (parts.next(), parts.next()) {
                    let index = core::str::from_utf8(index).ok().filter(|t| !t.is_empty() && t.len() <= 3 && t.bytes().all(|b| b.is_ascii_digit())).and_then(|t| t.parse::<u8>().ok());
                    if let (Some(index), b"?") = (index, spec) {
                        if count < COLOUR_QUERIES {
                            asked[count] = index;
                            count += 1;
                        }
                    }
                }
                for &index in &asked[..count] {
                    self.reply_colour(4, Some(index), palette(index));
                }
            }
            // Where the program is (term-23): `file://HOST/PATH`, the path
            // %-encoded. Only this machine's - no host, or "localhost" -
            // is kept, decoded, for the terminal to check and record.
            b"7" => {
                if let Some(n) = local_directory(rest, &mut self.directory) {
                    self.directory_length = n as u32;
                    self.directory_new = 1;
                }
            }
            // A link (term-24): "params;address" starts one - the cells
            // written next name it - and an empty address ends it. The
            // address is cleaned as a title is (no control or bidi
            // characters) and cut to LINK_BYTES; one so changed is marked,
            // to be shown but never acted on. The terminal decides what a
            // click does; the grid only keeps it.
            b"8" => {
                let Some(at) = rest.iter().position(|&b| b == b';') else { return };
                let address = &rest[at + 1..];
                if address.is_empty() {
                    self.link_open = 0;
                    return;
                }
                let mut cleaned = [0u8; LINK_BYTES];
                let (length, altered) = clean_link(address, &mut cleaned);
                let slot = self.take_link(&cleaned[..length], altered || overflow);
                self.link_open = slot as u32 + 1;
            }
            b"52" => {
                // "Pc;Pd": which clipboards (any: there is one), the data.
                let Some(at) = rest.iter().position(|&b| b == b';') else { return };
                let data = &rest[at + 1..];
                self.clip_length = 0;
                self.clip_state = if data == b"?" {
                    CLIP_QUERY
                } else if overflow {
                    CLIP_TOO_LONG
                } else {
                    match decode_base64(data, &mut self.clip) {
                        Some(n) => {
                            self.clip_length = n as u32;
                            CLIP_SET
                        }
                        None if data.len() / 4 * 3 > OSC_CLIPBOARD_MAX => CLIP_TOO_LONG,
                        None => CLIP_BAD,
                    }
                };
            }
            _ => {}
        }
    }

    /// The directory a program said (term-23, OSC 7), if one since the
    /// last call: decoded bytes, for the terminal to check.
    pub fn take_directory(&mut self) -> Option<&[u8]> {
        if core::mem::replace(&mut self.directory_new, 0) == 0 {
            return None;
        }
        Some(&self.directory[..(self.directory_length as usize).min(DIRECTORY_BYTES)])
    }

    /// The title a program set (term-17, OSC 0 or 2), if it set one since
    /// the last call: cleaned, never empty of meaning - an empty one is
    /// "no title" (Some("")).
    pub fn take_title(&mut self) -> Option<&str> {
        if self.title_new == 0 {
            return None;
        }
        self.title_new = 0;
        core::str::from_utf8(&self.title[..(self.title_length as usize).min(TITLE_BYTES)]).ok()
    }

    /// What a program asked of the clipboard (term-17, OSC 52) since the
    /// last call - the last request, if several.
    pub fn take_clipboard(&mut self) -> Option<ClipboardRequest<'_>> {
        let state = core::mem::replace(&mut self.clip_state, CLIP_NONE);
        match state {
            CLIP_SET => Some(ClipboardRequest::Set(&self.clip[..(self.clip_length as usize).min(OSC_CLIPBOARD_MAX)])),
            CLIP_QUERY => Some(ClipboardRequest::Query),
            CLIP_TOO_LONG => Some(ClipboardRequest::TooLong),
            CLIP_BAD => Some(ClipboardRequest::Bad),
            _ => None,
        }
    }

    /// The terminal's own text and background colours (term-22), for
    /// programs that ask (OSC 10 and 11 with "?": whether the screen is
    /// dark or light, as `vim` and `delta` ask).
    pub fn set_default_colours(&mut self, text: (u8, u8, u8), background: (u8, u8, u8)) {
        let packed = |(r, g, b): (u8, u8, u8)| COLOUR_KNOWN | (r as u32) << 16 | (g as u32) << 8 | b as u32;
        self.defaults = [packed(text), packed(background)];
    }

    /// A colour's answer (term-22): `ESC ] kind ; [index ;] rgb:RRRR/GGGG/BBBB
    /// ESC \`, made here from numbers alone - never from what the program
    /// sent, so no query can make the terminal type text of its choice
    /// back to the shell (the classic reply-injection hole).
    fn reply_colour(&mut self, kind: u32, index: Option<u8>, (r, g, b): (u8, u8, u8)) {
        let mut out = [0u8; 48];
        let mut at = 0;
        let mut put = |bytes: &[u8], out: &mut [u8; 48]| {
            out[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(b"\x1b]", &mut out);
        put(decimal(kind as u64, &mut [0; 20]), &mut out);
        if let Some(index) = index {
            put(b";", &mut out);
            put(decimal(index as u64, &mut [0; 20]), &mut out);
        }
        put(b";rgb:", &mut out);
        for (n, channel) in [r, g, b].into_iter().enumerate() {
            if n > 0 {
                put(b"/", &mut out);
            }
            // xterm's form: each channel in four hex digits, the byte twice.
            let hex = |v: u8| b"0123456789abcdef"[v as usize];
            put(&[hex(channel >> 4), hex(channel & 15), hex(channel >> 4), hex(channel & 15)], &mut out);
        }
        put(b"\x1b\\", &mut out);
        let length = at;
        self.reply(&out[..length]);
    }

    /// An answer kept for `take_replies`; dropped whole if there is no room.
    fn reply(&mut self, bytes: &[u8]) {
        let at = (self.replied as usize).min(REPLIES_MAX);
        if at + bytes.len() <= REPLIES_MAX {
            self.replies[at..at + bytes.len()].copy_from_slice(bytes);
            self.replied = (at + bytes.len()) as u32;
        }
    }

    /// Whether the alternate screen is shown (1049): a full-screen
    /// program's, which has no history.
    pub fn alternate(&self) -> bool {
        self.modes & ALTERNATE != 0
    }

    /// The character in a cell (without its marks); a space for the
    /// second cell of a wide character.
    pub fn at(&self, column: usize, row: usize) -> char {
        self.character(self.cells[row][column])
    }

    fn character(&self, v: u32) -> char {
        let v = if v & MARKED != 0 && v != WIDE { self.marks[((v & !MARKED) as usize) % MARK_ENTRIES][0] } else { v };
        char::from_u32(v).filter(|c| !c.is_control()).unwrap_or(' ')
    }

    /// A cell's look (K269), as it is drawn: a link's (term-24) in its
    /// colour, underlined.
    pub fn attr(&self, column: usize, row: usize) -> Attr {
        self.look(self.attrs[row][column])
    }

    /// Lines the whole screen has scrolled up so far, wrapping
    /// (term-scroll-1). Two readings' difference is how far up every row
    /// moved in between - unless something else changed the rows too,
    /// which a terminal finds when it compares the cells: so moving what
    /// was drawn by that much is never wrong, only sometimes no help.
    /// A scroll of part of the screen (a region, DECSTBM) is not counted.
    pub fn scrolls(&self) -> u32 {
        self.scrolls
    }

    /// The layout word a grid found in memory holds (term-7): LAYOUT if
    /// a terminal like this one wrote it.
    pub fn layout(&self) -> u32 {
        self.layout
    }

    /// A look's text colour (term-7: a 24-bit one read from its slot).
    pub fn foreground(&self, attr: Attr) -> Colour {
        Colour::decode(attr.foreground_bits(), &self.direct)
    }

    /// A look's background colour.
    pub fn background(&self, attr: Attr) -> Colour {
        Colour::decode(attr.background_bits(), &self.direct)
    }

    /// Changes each time slots of 24-bit colours are freed (term-7): a
    /// look the terminal drew may since name another colour, so what it
    /// keeps of what it drew is to be forgotten.
    pub fn colours_generation(&self) -> u32 {
        self.direct_generation
    }

    /// The 13 bits of `colour` in a look (term-7). A 24-bit one that is
    /// exactly one of the 256 (16 to 255: the cube and the greys, not the
    /// named ones a theme might one day change) takes no slot; any other
    /// its slot - found, or a free one taken, slots no look names freed
    /// if none is. With none to be had, the nearest of the 256.
    fn encode(&mut self, colour: Colour) -> u32 {
        let Colour::Rgb(r, g, b) = colour else { return colour.encode() };
        if let Some(i) = (16..=255u8).find(|&i| palette(i) == (r, g, b)) {
            return Colour::Index(i).encode();
        }
        let word = DIRECT_IN_USE | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
        // Fibonacci hashing: neighbouring colours (a gradient) spread out.
        let home = (word.wrapping_mul(0x9E37_79B9) >> 20) as usize % DIRECT_COLOURS;
        for attempt in 0..2 {
            let mut free = None;
            for k in 0..DIRECT_PROBES {
                let slot = (home + k) % DIRECT_COLOURS;
                match self.direct[slot] {
                    w if w == word => return DIRECT | slot as u32,
                    0 if free.is_none() => free = Some(slot),
                    _ => {}
                }
            }
            if let Some(slot) = free {
                self.direct[slot] = word;
                self.direct_taken = self.direct_taken.saturating_add(1);
                return DIRECT | slot as u32;
            }
            if attempt == 0 && self.direct_taken as usize >= DIRECT_COLOURS / 16 {
                self.collect_colours();
            } else {
                break;
            }
        }
        Colour::Index(nearest(r, g, b)).encode()
    }

    /// Frees every slot no look names (term-7): the screen's cells -
    /// every row, those a smaller window hides too - the main screen's
    /// while the alternate one is shown, the history's lines, the pen
    /// and the saved cursors' pens. If that leaves few free - a long
    /// gradient in the history - the history gives its colours up: its
    /// looks that name a slot the screen does not take the nearest of
    /// the 256, and those slots are freed. What is on the screen keeps
    /// its colours exactly; what scrolled away keeps them close.
    fn collect_colours(&mut self) {
        fn mark(used: &mut [bool; DIRECT_COLOURS], attr: u32) {
            for bits in [attr & COLOUR_MASK, (attr >> BACKGROUND_SHIFT) & COLOUR_MASK] {
                if bits & DIRECT != 0 {
                    used[(bits & !DIRECT) as usize % DIRECT_COLOURS] = true;
                }
            }
        }
        let mut screen = [false; DIRECT_COLOURS];
        let main: &[[u32; MAX_COLUMNS]] = if self.alternate() { &self.main_attrs[..] } else { &[] };
        for &attr in self.attrs.iter().chain(main.iter()).flatten() {
            mark(&mut screen, attr);
        }
        for attr in [self.pen, self.saved[2], self.main_cursor[2]] {
            mark(&mut screen, attr);
        }
        // A link's colour is in its entry (term-24); kept while it is in
        // use, wherever its cells are.
        for entry in self.links.iter().filter(|e| e.flags & LINK_USED != 0) {
            mark(&mut screen, entry.colour);
        }
        let mut used = screen;
        for back in 1..=self.history.len() {
            self.history.looks(back, |look| mark(&mut used, look));
        }
        if used.iter().filter(|&&u| !u).count() < DIRECT_COLOURS / 8 {
            let direct = &self.direct;
            self.history.map_attrs(|attr| {
                let mut attr = Attr(attr);
                let (fg, bg) = (attr.foreground_bits(), attr.background_bits());
                let given_up = |bits: u32| bits & DIRECT != 0 && !screen[(bits & !DIRECT) as usize % DIRECT_COLOURS];
                let nearer = |bits: u32| match Colour::decode(bits, direct) {
                    Colour::Rgb(r, g, b) => Colour::Index(nearest(r, g, b)).encode(),
                    _ => 0,
                };
                if given_up(fg) {
                    attr = attr.with_foreground(nearer(fg));
                }
                if given_up(bg) {
                    attr = attr.with_background(nearer(bg));
                }
                attr.0
            });
            used = screen;
        }
        for (slot, used) in self.direct.iter_mut().zip(used) {
            if !used {
                *slot = 0;
            }
        }
        self.direct_taken = 0;
        self.direct_generation = self.direct_generation.wrapping_add(1);
    }

    /// A cell: its character and marks, or a wide character's second half.
    pub fn cell(&self, column: usize, row: usize) -> Cell {
        let mut marks = [' '; MARKS_EACH];
        let mut count = 0;
        match self.cells[row][column] {
            WIDE => return Cell::WideTail,
            v if v & MARKED != 0 => {
                let entry = &self.marks[((v & !MARKED) as usize) % MARK_ENTRIES];
                for &m in &entry[1..] {
                    if let Some(m) = char::from_u32(m).filter(|_| m != 0) {
                        marks[count] = m;
                        count += 1;
                    }
                }
            }
            _ => {}
        }
        Cell::Char { c: self.at(column, row), marks, count }
    }

    /// Whether a row holds anything but printable ASCII: the terminal
    /// draws such a row whole (`gui::glyphs::line`), its clusters
    /// shaped and in the order they are shown.
    pub fn row_is_plain(&self, row: usize) -> bool {
        self.cells[row][..self.columns].iter().all(|&v| (0x20..0x7F).contains(&v))
    }

    /// Lines of history to scroll back through (K270): none while the
    /// alternate screen is shown, as xterm. The kept history's, then the
    /// terminal's own past it (k270-more-1), one history to read.
    pub fn history_len(&self) -> usize {
        if self.alternate() {
            0
        } else {
            self.history.len() + self.deep_len()
        }
    }

    /// The terminal's own history past the kept one, lent to this grid
    /// (k270-more-1): rows leaving the kept history go there instead of
    /// away, and reading, searching and re-wrapping see both as one. Cut
    /// again at the width the kept history is wrapped at.
    ///
    /// # Safety
    ///
    /// `deep` must stay where it is, alive, and touched by nothing but
    /// this grid until the grid forgets it: `detach`, `reset`, `adopt`,
    /// or the grid's end. (The terminal keeps it in a `Box` beside the
    /// pane's grid.)
    #[cfg(any(test, feature = "deep"))]
    pub unsafe fn attach(&mut self, deep: *mut Deep) {
        self.deep = DeepLink(deep.cast());
        let width = self.history_width();
        // SAFETY: the caller's.
        if let Some(deep) = unsafe { deep.as_mut() } {
            deep.set_width(width);
        }
    }

    /// A new budget for the terminal's history lent to this grid
    /// (k270-more-2: `terminal.scrollback` changed while the terminal
    /// runs, `Deep::set_budget`) - the oldest lines dropped to fit a
    /// smaller one, at once. Nothing without one.
    #[cfg(any(test, feature = "deep"))]
    pub fn set_scrollback(&mut self, bytes: usize) {
        let before = self.deep_len();
        if let Some(deep) = Grid::deep_mut(self.deep) {
            deep.set_budget(bytes);
        }
        if self.deep_len() != before {
            self.epoch = self.epoch.wrapping_add(1);
        }
    }

    /// The terminal's history forgotten: the grid reads the kept one
    /// alone again.
    pub fn detach(&mut self) {
        self.deep = DeepLink::NONE;
    }

    /// The width the kept history's rows are wrapped at: the main
    /// screen's, aside or not.
    #[cfg(any(test, feature = "deep"))]
    fn history_width(&self) -> usize {
        if self.alternate() && self.main_size[0] != 0 {
            (self.main_size[0] as usize).clamp(1, MAX_COLUMNS)
        } else {
            self.columns
        }
    }

    /// The `Deep` attached, if any.
    #[cfg(any(test, feature = "deep"))]
    fn deep(&self) -> Option<&Deep> {
        // SAFETY: `attach`'s contract - alive, and only reached here.
        unsafe { self.deep.0.cast::<Deep>().as_ref() }
    }

    /// The `Deep` attached, to change - not borrowed from the grid, so
    /// that the kept history can be changed beside it.
    #[cfg(any(test, feature = "deep"))]
    #[allow(clippy::mut_from_ref)]
    fn deep_mut<'a>(link: DeepLink) -> Option<&'a mut Deep> {
        // SAFETY: `attach`'s contract; the caller holds no other
        // reference to it.
        unsafe { link.0.cast::<Deep>().as_mut() }
    }

    /// Rows in the terminal's history past the kept one.
    fn deep_len(&self) -> usize {
        #[cfg(any(test, feature = "deep"))]
        if let Some(deep) = self.deep() {
            return deep.len();
        }
        0
    }

    /// A cell of the history's row `back` up (1 the newest): the kept
    /// history's rows first, then the terminal's own (k270-more-1).
    fn history_cell(&self, back: usize, column: usize) -> (u32, u32) {
        let kept = self.history.len();
        if back <= kept {
            return self.history.cell(back, column);
        }
        #[cfg(any(test, feature = "deep"))]
        if let Some(deep) = self.deep() {
            return deep.cell(back - kept, column);
        }
        (BLANK, 0)
    }

    /// The marks of a cell of the history's row `back` up (k270-more-2).
    fn history_marks(&self, back: usize, column: usize) -> [u16; MARKS_EACH] {
        let kept = self.history.len();
        if back <= kept {
            return self.history.marks(back, column);
        }
        #[cfg(any(test, feature = "deep"))]
        if let Some(deep) = self.deep() {
            return deep.marks(back - kept, column);
        }
        [0; MARKS_EACH]
    }

    /// Whether the history's row `back` up goes on in the next.
    fn history_continues(&self, back: usize) -> bool {
        let kept = self.history.len();
        if back <= kept {
            return self.history.continues(back);
        }
        #[cfg(any(test, feature = "deep"))]
        if let Some(deep) = self.deep() {
            return deep.continues(back - kept);
        }
        false
    }

    /// How many cells the history's row `back` up holds.
    fn history_line_len(&self, back: usize) -> usize {
        let kept = self.history.len();
        if back <= kept {
            return self.history.line_len(back);
        }
        #[cfg(any(test, feature = "deep"))]
        if let Some(deep) = self.deep() {
            return deep.line_len(back - kept);
        }
        0
    }

    /// What takes the kept history's oldest row as it leaves (`History::
    /// push`, `rewrap`): the attached `Deep`, its looks settled with this
    /// grid's colours and links; else nothing, and the row is gone.
    /// `lent`: it leaves because the text is wrapped again (a resize), not
    /// because new text came (`Deep::take`, k270-more-2). `lost`, if
    /// given, is set when a row could not be taken (one bigger than the
    /// budget) while the `Deep` still holds older rows: a row gone from
    /// the middle, so the older rows' numbers moved (small-term-1: the
    /// caller bumps the epoch).
    fn spill_to<'a>(link: DeepLink, direct: &'a [u32; DIRECT_COLOURS], links: &'a [LinkEntry; LINKS], lent: bool, lost: Option<&'a core::cell::Cell<bool>>) -> impl FnMut(&[u8; HISTORY_BYTES], usize) + use<'a> {
        #[cfg(any(test, feature = "deep"))]
        {
            move |ring: &[u8; HISTORY_BYTES], start: usize| {
                if let Some(deep) = Grid::deep_mut(link) {
                    if !deep.take(ring, start, |look| settled(look, direct, links), lent) && !deep.is_empty() {
                        if let Some(lost) = lost {
                            lost.set(true);
                        }
                    }
                }
            }
        }
        #[cfg(not(any(test, feature = "deep")))]
        {
            let _ = (link, direct, links, lent, lost);
            |_: &[u8; HISTORY_BYTES], _: usize| {}
        }
    }

    /// The newest line of the history ends (`CSI 2 J`, a re-wrap that
    /// could not take it with the screen): the kept history's newest row,
    /// or when it has none the terminal's own newest line.
    pub(crate) fn end_history_line(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.history.end_newest();
        #[cfg(any(test, feature = "deep"))]
        if self.history.len() == 0 {
            if let Some(deep) = Grid::deep_mut(self.deep) {
                deep.close();
            }
        }
    }

    /// The whole history dropped (`CSI 3 J`): the terminal's own too.
    fn clear_history(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.history.clear();
        #[cfg(any(test, feature = "deep"))]
        if let Some(deep) = Grid::deep_mut(self.deep) {
            deep.clear();
        }
    }

    /// What row `row` of the screen shows with the view `back` lines up
    /// into the history (K270; 0 the grid as it is, more than there is
    /// the oldest line at the top): a line of the history, or a row of
    /// the grid moved down.
    fn view(&self, back: usize, row: usize) -> Result<usize, usize> {
        let back = back.min(self.history_len());
        if row < back {
            Ok(back - row)
        } else {
            Err(row - back)
        }
    }

    /// A cell as `back` shows it: its character and marks, and its look.
    /// A line of the history keeps its marks since k270-more-2 (they were
    /// dropped as it scrolled off).
    pub fn shown(&self, back: usize, column: usize, row: usize) -> (Cell, Attr) {
        match self.view(back, row) {
            Err(row) => (self.cell(column, row), self.attr(column, row)),
            Ok(line) => {
                let (v, attr) = self.history_cell(line, column);
                let mut marks = [' '; MARKS_EACH];
                let mut count = 0;
                if v != WIDE && v & MARKED != 0 {
                    for m in self.history_marks(line, column) {
                        if let Some(m) = char::from_u32(u32::from(m)).filter(|_| m != 0) {
                            marks[count] = m;
                            count += 1;
                        }
                    }
                }
                let cell = if v == WIDE { Cell::WideTail } else { Cell::Char { c: self.character(v & !MARKED), marks, count } };
                (cell, self.look(attr))
            }
        }
    }

    /// The character in a cell as `back` shows it (`at`).
    pub fn shown_at(&self, back: usize, column: usize, row: usize) -> char {
        match self.shown(back, column, row).0 {
            Cell::Char { c, .. } => c,
            Cell::WideTail => ' ',
        }
    }

    /// `row_is_plain`, as `back` shows it.
    pub fn shown_row_is_plain(&self, back: usize, row: usize) -> bool {
        match self.view(back, row) {
            Err(row) => self.row_is_plain(row),
            Ok(line) => (0..self.columns).all(|column| (0x20..0x7F).contains(&self.history_cell(line, column).0)),
        }
    }

    /// Every line there is to read (K274): the history's, oldest first,
    /// then the screen's rows. Line `n` of them is `line_at`'s.
    pub fn lines(&self) -> usize {
        self.history_len() + self.rows
    }

    /// The character at `column` of line `line` (`lines`): a space past
    /// a line's end or past the last line.
    pub fn line_at(&self, line: usize, column: usize) -> char {
        let history = self.history_len();
        if column >= self.columns || line >= history + self.rows {
            return ' ';
        }
        // Seen from the oldest line (`back` = history), line n is row n.
        self.shown_at(history, column, line)
    }

    /// The view (`shown`'s `back`) that shows line `line` (`lines`), as
    /// near the middle of the screen as the text allows, and the row it
    /// is shown on there. For a search's find (K274).
    pub fn view_of(&self, line: usize) -> (usize, usize) {
        let history = self.history_len();
        let line = line.min(history + self.rows - 1);
        // Row r of view `back` shows line history - back + r.
        let back = (history + self.rows / 2).saturating_sub(line).min(history);
        (back, line + back - history)
    }

    /// If line `line` (`lines`) goes on in the next - a line longer than
    /// the screen is wide, wrapped (term-19's marks, on the screen and in
    /// the history) - how many of its cells are its text: a wrapped row
    /// keeps its blanks, they are text in the middle of its line. None
    /// for a line that ends (and for the last line, which has no next).
    /// Public for a double click's word across a wrap (k273-wrap-word-1,
    /// `gui::terminal::word_across`).
    pub fn goes_on(&self, line: usize) -> Option<usize> {
        let history = self.history_len();
        if line + 1 >= history + self.rows {
            return None;
        }
        if line < history {
            let back = history - line;
            self.history_continues(back).then(|| self.history_line_len(back))
        } else {
            let row = line - history;
            (self.wrapped[row] != 0).then(|| (self.wrapped[row] as usize - 1).min(self.columns))
        }
    }

    /// The cells of line `line` a match may start at: its text if it goes
    /// on, else the whole width.
    fn starts(&self, line: usize) -> usize {
        self.goes_on(line).unwrap_or(self.columns)
    }

    /// The place `column` cells into line `line`, read on into the next
    /// line where a line goes on (K274: a match may run across a wrap):
    /// None past the width of a line that ends.
    fn walk(&self, mut line: usize, mut column: usize) -> Option<(usize, usize)> {
        loop {
            match self.goes_on(line) {
                // `goes_on` is None for the last line, so this ends.
                Some(text) if column >= text => {
                    column -= text;
                    line += 1;
                }
                None if column >= self.columns => return None,
                _ => return Some((line, column)),
            }
        }
    }

    /// The grid's lines - its history and its screen, the newest that
    /// fit in `out` - as bytes that, written to a grid of the same size,
    /// show them again (term-28, K271: a pane's text kept through a
    /// terminal's crash). Its length. Each line as UTF-8 with its marks,
    /// its looks as SGR (`kept_look`) - colours and styles - and its
    /// links as OSC 8 (m8-small-1: before, a link came back as text in
    /// its colour, its address gone) - each line starting and ending with
    /// the plain look and no link open, so the oldest
    /// one kept needs nothing before it. A line that ends has its plain
    /// blanks dropped and "\r\n" after it; a wrapped one (term-19's marks)
    /// is written its whole width with nothing after it, so it wraps
    /// again where it did. The empty lines at the bottom are left out.
    /// Before term-28 the terminal kept the text alone, a wide
    /// character's second cell written as a space after it.
    pub fn kept_text(&self, out: &mut [u8]) -> usize {
        self.kept_text_from(out).0
    }

    /// `kept_text`, and the first line it wrote (of `lines`).
    fn kept_text_from(&self, out: &mut [u8]) -> (usize, usize) {
        let mut last = self.lines();
        while last > 0 && self.kept_line(last - 1, &mut |_| {}) == 0 {
            last -= 1;
        }
        // From the newest back, as many as fit.
        let mut first = last;
        let mut size = 0;
        while first > 0 {
            let more = self.kept_line(first - 1, &mut |_| {}) + if first < last { self.kept_end(first - 1).len() } else { 0 };
            if size + more > out.len() {
                break;
            }
            size += more;
            first -= 1;
        }
        let mut at = 0;
        for n in first..last {
            self.kept_line(n, &mut |bytes| {
                out[at..at + bytes.len()].copy_from_slice(bytes);
                at += bytes.len();
            });
            if n + 1 < last {
                let end = self.kept_end(n);
                out[at..at + end.len()].copy_from_slice(end);
                at += end.len();
            }
        }
        (at, first)
    }

    /// The history's rows as numbered (small-term-1): the epoch, and the
    /// number of its oldest row - rows pushed ever, less those it holds.
    /// The alternate screen shown or not.
    pub fn history_numbers(&self) -> (u32, u64) {
        (self.epoch, self.pushed.wrapping_sub((self.history.len() + self.deep_len()) as u64))
    }

    /// The history's newest rows that fit, written into `out` for a crash
    /// (small-term-1: a pane's history room) - each row whole, as
    /// `kept_text` writes it, after a header saying the epoch and the
    /// first row's number (`history_numbers`): `join_kept` puts them
    /// before the newest text (`kept_slot`) written at another time,
    /// without a row twice. The screen's rows are not in it: they still
    /// change. Its mark is cleared first and set last, so a crash in
    /// the middle leaves nothing to read. Bytes written; 0 (and nothing
    /// in a room too small for the header; 0 with `out` left as it was in
    /// the alternate screen, whose history is not shown - the caller
    /// writes it again later (its rows are still numbered alike).
    pub fn kept_rows(&self, out: &mut [u8]) -> usize {
        if out.len() < KEPT_ROWS_HEADER {
            if let Some(mark) = out.get_mut(..4) {
                mark.fill(0);
            }
            return 0;
        }
        if self.alternate() {
            return 0;
        }
        out[..4].fill(0);
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
        let history = self.history_len();
        let room = out.len() - KEPT_ROWS_HEADER;
        let (mut from, mut size) = (history, 0);
        while from > 0 {
            let more = 4 + self.kept_line(from - 1, &mut |_| {});
            if size + more > room {
                break;
            }
            size += more;
            from -= 1;
        }
        let mut at = KEPT_ROWS_HEADER;
        for n in from..history {
            let word = at;
            at += 4;
            let length = self.kept_line(n, &mut |bytes| {
                out[at..at + bytes.len()].copy_from_slice(bytes);
                at += bytes.len();
            });
            let goes_on = if self.goes_on(n).is_some() { KEPT_GOES_ON } else { 0 };
            out[word..word + 4].copy_from_slice(&(length as u32 | goes_on).to_le_bytes());
        }
        let (epoch, oldest) = self.history_numbers();
        out[4..8].copy_from_slice(&epoch.to_le_bytes());
        out[8..16].copy_from_slice(&oldest.wrapping_add(from as u64).to_le_bytes());
        out[16..20].copy_from_slice(&((history - from) as u32).to_le_bytes());
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
        out[..4].copy_from_slice(KEPT_ROWS_MAGIC);
        at
    }

    /// `kept_text` after a header saying the epoch and the number of its
    /// first line (small-term-1: a pane's slot): what `join_kept` puts
    /// after a history room's older rows. In the alternate screen its
    /// lines are numbered after every row of the history (they are the
    /// program's screen, not the history's). Bytes written; 0 if `out`
    /// has no room for the header.
    pub fn kept_slot(&self, out: &mut [u8]) -> usize {
        if out.len() < KEPT_SLOT_HEADER {
            return 0;
        }
        let (length, first) = self.kept_text_from(&mut out[KEPT_SLOT_HEADER..]);
        let (epoch, oldest) = self.history_numbers();
        let number = if self.alternate() { u64::MAX } else { oldest.wrapping_add(first as u64) };
        out[..4].copy_from_slice(&epoch.to_le_bytes());
        out[4..12].copy_from_slice(&number.to_le_bytes());
        KEPT_SLOT_HEADER + length
    }

    /// What follows line `line` in `kept_text`: nothing if it goes on.
    fn kept_end(&self, line: usize) -> &'static [u8] {
        if self.goes_on(line).is_some() { b"" } else { b"\r\n" }
    }

    /// Line `line` of `kept_text`, given to `put` in pieces; its length.
    fn kept_line(&self, line: usize, put: &mut impl FnMut(&[u8])) -> usize {
        let history = self.history_len();
        let mut size = 0;
        let mut put = |bytes: &[u8]| {
            size += bytes.len();
            put(bytes);
        };
        let blank = |column: usize| matches!(self.shown(history, column, line), (Cell::Char { c: ' ', count: 0, .. }, Attr(0)));
        let end = if self.goes_on(line).is_some() {
            self.columns
        } else {
            (0..self.columns).rev().find(|&column| !blank(column)).map_or(0, |column| column + 1)
        };
        let mut pen = Attr(0);
        let mut open: Option<&[u8]> = None;
        for column in 0..end {
            let (cell, look) = self.shown(history, column, line);
            if cell == Cell::WideTail {
                continue;
            }
            let (look, link) = self.kept_link(history, column, line, look);
            if look != pen {
                self.kept_look(look, &mut put);
                pen = look;
            }
            if link != open {
                if open.is_some() {
                    put(b"\x1b]8;;\x1b\\");
                }
                if let Some(address) = link {
                    put(b"\x1b]8;;");
                    put(address);
                    put(b"\x1b\\");
                }
                open = link;
            }
            for c in cell.chars() {
                put(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
        if open.is_some() {
            put(b"\x1b]8;;\x1b\\");
        }
        if pen != Attr(0) {
            put(b"\x1b[m");
        }
        size
    }

    /// A cell's link for `kept_text` (m8-small-1): its address, if it is
    /// a link given whole - and its look without the underline every link
    /// is drawn with (`look`), unless its own pen had one, so that the
    /// link written again looks the same and, forgotten, the same as
    /// before. A link whose address was changed (cut, characters taken
    /// out) is kept as text in its look: written again its address would
    /// read as whole, and be acted on.
    fn kept_link(&self, back: usize, column: usize, row: usize, look: Attr) -> (Attr, Option<&[u8]>) {
        let raw = match self.view(back, row) {
            Err(row) => self.attrs[row][column],
            Ok(line) => self.history_cell(line, column).1,
        };
        if raw & LINK == 0 {
            return (look, None);
        }
        let entry = &self.links[(raw & COLOUR_MASK) as usize % LINKS];
        if entry.flags & LINK_USED == 0 || entry.flags & LINK_ALTERED != 0 {
            return (look, None);
        }
        (Attr((look.0 & !UNDERLINE) | (raw & UNDERLINE)), Some(entry.address()))
    }

    /// `look` as one SGR from the plain look: reset, its styles, its
    /// colours (an index as 38;5 / 48;5, 24 bits as 38;2 / 48;2).
    fn kept_look(&self, look: Attr, put: &mut impl FnMut(&[u8])) {
        put(b"\x1b[0");
        for (on, code) in [(look.bold(), &b";1"[..]), (look.italic(), b";3"), (look.underline(), b";4"), (look.inverse(), b";7")] {
            if on {
                put(code);
            }
        }
        for (colour, kind) in [(self.foreground(look), b'3'), (self.background(look), b'4')] {
            match colour {
                Colour::Default => {}
                Colour::Index(i) => {
                    put(&[b';', kind, b'8', b';', b'5']);
                    put_number(i, put);
                }
                Colour::Rgb(r, g, b) => {
                    put(&[b';', kind, b'8', b';', b'2']);
                    for part in [r, g, b] {
                        put_number(part, put);
                    }
                }
            }
        }
        put(b"m");
    }

    /// Whether `needle` is at `column` of line `line`, running on across
    /// a wrap - letters matched whatever their case (`fold`).
    fn matches_at(&self, needle: &[char], line: usize, column: usize) -> bool {
        self.match_at(needle, line, column).is_some()
    }

    /// The cell at `column` of line `line` as a search reads it
    /// (term-26): its character, or None for a wide character's second
    /// cell - which holds no character of its own, and which a match
    /// steps over rather than reading as a space (`line_at` does).
    fn line_cell(&self, line: usize, column: usize) -> Option<char> {
        let history = self.history_len();
        if column >= self.columns || line >= history + self.rows {
            return Some(' ');
        }
        match self.shown(history, column, line).0 {
            Cell::Char { c, .. } => Some(c),
            Cell::WideTail => None,
        }
    }

    /// If `needle` is at `column` of line `line`, the cells the match
    /// covers (term-26): one per character, and the second cell of each
    /// wide one - so "日本" covers four. None where it is not, and where
    /// `column` is a wide character's second cell (no match starts in
    /// the middle of a character).
    ///
    /// Letters are compared by Unicode's full case folding (`Folded`,
    /// small-term-1): "ss" finds "ß", and "ß" finds "ss". A match starts
    /// and ends on a cell's edge: "s" does not find half of "ß". A
    /// needle's character typed with marks (small-term-1) is found only
    /// in a cell of its own with the same marks, in order ("é" as e and
    /// U+0301 is not "e" alone); one typed without finds the character
    /// whatever marks its cell has, as before.
    fn match_at(&self, needle: &[char], line: usize, column: usize) -> Option<usize> {
        let mut cells = 0;
        // What is left of the last cell's folded character, and its marks.
        let mut pending = Folded::NONE;
        let mut marks = ([' '; MARKS_EACH], 0usize);
        for (base, wanted) in Units(needle) {
            if !wanted.is_empty() && pending.len() > 0 {
                return None;
            }
            for c in Folded::of(base) {
                if pending.len() == 0 {
                    let (l, at) = self.walk(line, column + cells)?;
                    let (next, its_marks) = self.line_cell_marks(l, at)?;
                    (pending, marks) = (Folded::of(next), its_marks);
                    cells += 1;
                    // A wide character's second cell, if one follows: the match's.
                    if self.walk(line, column + cells).is_some_and(|(l, at)| self.line_cell(l, at).is_none()) {
                        cells += 1;
                    }
                }
                if pending.next() != Some(c) {
                    return None;
                }
            }
            if !wanted.is_empty() && (pending.len() > 0 || !same_marks(wanted, &marks.0[..marks.1])) {
                return None;
            }
        }
        (pending.len() == 0 && cells > 0).then_some(cells)
    }

    /// `line_cell`, with the cell's marks (small-term-1).
    fn line_cell_marks(&self, line: usize, column: usize) -> Option<(char, ([char; MARKS_EACH], usize))> {
        let history = self.history_len();
        if column >= self.columns || line >= history + self.rows {
            return Some((' ', ([' '; MARKS_EACH], 0)));
        }
        match self.shown(history, column, line).0 {
            Cell::Char { c, marks, count } => Some((c, (marks, count))),
            Cell::WideTail => None,
        }
    }

    /// The cells a match of `needle` found at `column` of line `line`
    /// covers (term-26): more than its characters where some are wide;
    /// the characters' count where it is not found there. What
    /// `match_end` is given, to select the match whole.
    pub fn match_cells(&self, needle: &[char], line: usize, column: usize) -> usize {
        self.match_at(needle, line, column).unwrap_or(needle.len())
    }

    /// The place of the last cell of a match of `length` cells found at
    /// `column` of line `line` (`find`'s): on a later line if it runs
    /// across a wrap. For selecting it whole.
    pub fn match_end(&self, line: usize, column: usize, length: usize) -> (usize, usize) {
        self.walk(line, column + length.max(1) - 1).unwrap_or((line, self.columns.saturating_sub(1)))
    }

    /// Every match of `needle` that is on line `line` (`lines`), as
    /// `find` matches (term-10, K274: every match shown while searching):
    /// each given to `found` as its cells on this line, `start..end`, and
    /// whether it began on a line above that goes on into this one (a
    /// match across a wrap is given on each of its lines; counted once,
    /// where it begins). Matches may overlap ("aa" in "aaa" twice). No
    /// memory taken: the kernel's console uses this crate too.
    pub fn matches_on(&self, needle: &[char], line: usize, mut found: impl FnMut(usize, usize, bool)) {
        // A match covers at most two cells a character (term-26: wide
        // ones), so no match begun further above than that reaches here.
        // Each of the needle's characters folds to one to three
        // (small-term-1: "ﬃ" finds "ffi"), each matching a cell or a wide
        // character's two (marks take none).
        let most: usize = Units(needle).map(|(base, _)| Folded::of(base).len().saturating_mul(2)).sum();
        if most == 0 || line >= self.lines() {
            return;
        }
        let width = self.starts(line);
        // Matches begun above: `before` is how many cells lie between the
        // end of line `p` and the start of this one. A match at `s` of
        // line `p` has `text - s + before` cells above this line.
        let (mut p, mut before) = (line, 0usize);
        while p > 0 && before < most {
            let Some(text) = self.goes_on(p - 1) else { break };
            p -= 1;
            for s in text.saturating_sub(most - before)..text {
                let above = text - s + before;
                if let Some(cells) = self.match_at(needle, p, s).filter(|&cells| above < cells) {
                    found(0, (cells - above).min(width), true);
                }
            }
            before += text;
        }
        for s in 0..width {
            if let Some(cells) = self.match_at(needle, line, s) {
                found(s, (s + cells).min(width), false);
            }
        }
    }

    /// Where `needle` is next found (K274): the line (`lines`) and column
    /// it starts at, searching from just before `from` towards the
    /// oldest text (`older`), or from just after it towards the newest -
    /// letters matched whatever their case, in every script (`fold`,
    /// k274-fold-1; ASCII's only before). A `from` past the
    /// last line starts at the very end; a `from` column of usize::MAX
    /// going on starts at its line's first column. A match may run across
    /// a wrap into the next line where a line goes on (a line longer than
    /// the screen is wide), not across a line's real end. None if it is
    /// nowhere further: the search does not wrap round, so that "no more"
    /// can be said.
    ///
    /// A line of the history is read once, whole, first (`Quick`,
    /// k270-more-2): a column where the needle cannot start, as far as
    /// that line shows, is passed over without `matches_at`, which reads
    /// each cell through the history again. A search finding nothing in
    /// a full 8 MiB history took 0.2 s that way.
    pub fn find(&self, needle: &[char], from: (usize, usize), older: bool) -> Option<(usize, usize)> {
        let lines = self.lines();
        if needle.is_empty() {
            return None;
        }
        let mut quick = Quick::new(needle);
        let (from_line, from_column) = from;
        if older {
            // `column`: the columns before it are left to look at.
            let (mut line, mut column) = if from_line >= lines { (lines - 1, self.starts(lines - 1)) } else { (from_line, from_column.min(self.starts(from_line))) };
            loop {
                self.quick_line(line, &mut quick);
                while column > 0 {
                    column -= 1;
                    if quick.may_start(column) && self.matches_at(needle, line, column) {
                        return Some((line, column));
                    }
                }
                if line == 0 {
                    return None;
                }
                line -= 1;
                column = self.starts(line);
            }
        } else {
            let (mut line, mut column) = (from_line, from_column.wrapping_add(1));
            while line < lines {
                self.quick_line(line, &mut quick);
                while column < self.starts(line) {
                    if quick.may_start(column) && self.matches_at(needle, line, column) {
                        return Some((line, column));
                    }
                    column += 1;
                }
                line += 1;
                column = 0;
            }
            None
        }
    }

    /// Line `line` (`lines`) read for `find`'s quick look: a history
    /// line's cells as `line_cell` reads them, in one walk of its row; a
    /// screen row is not (`Quick::none`: every column looked at).
    fn quick_line(&self, line: usize, quick: &mut Quick) {
        let history = self.history_len();
        quick.n = None;
        if line >= history {
            return;
        }
        let back = history - line;
        let n = self.history_line_len(back).min(self.columns).min(MAX_COLUMNS);
        let cells = &mut quick.cells;
        let mut put = |column: usize, v: u32| {
            if column < n {
                cells[column] = if v == WIDE { None } else { Some(char::from_u32(v & !MARKED).filter(|c| !c.is_control()).unwrap_or(' ')) };
            }
        };
        let kept = self.history.len();
        if back <= kept {
            self.history.row_chars(back, &mut put);
        } else {
            #[cfg(any(test, feature = "deep"))]
            if let Some(deep) = self.deep() {
                deep.row_chars(back - kept, &mut put);
            }
        }
        quick.n = Some(n);
    }

    /// How many matches of `needle` there are (term-find-count-1, K274):
    /// every one `find` finds - in the history and on the screen, one
    /// across a wrap counted once, where it begins, overlapping ones each;
    /// and the place of the one at `at` (a line of `lines` and a
    /// column, as `find` gives), counted from the newest.
    ///
    /// From the newest, because that is where a search starts and where
    /// Enter goes from: the first match found is 1, the next one back 2.
    /// And so the cap counts the matches nearest the end, where the one
    /// found usually is. At most `cap` are counted, so a query matching
    /// most of a long history ("e") costs no more than `cap` finds; one
    /// matching little costs one pass over the text, what a search that
    /// finds nothing costs already. No memory taken: the kernel's
    /// console uses this crate too.
    pub fn count(&self, needle: &[char], at: Option<(usize, usize)>, cap: usize) -> Count {
        let mut count = Count::default();
        // `find` from the very end, then from each match back: each goes
        // on where the last stopped, so the whole is one pass.
        let mut from = (usize::MAX, 0);
        while let Some(found) = self.find(needle, from, true) {
            if count.total == cap {
                count.more = true;
                break;
            }
            count.total += 1;
            if Some(found) == at {
                count.place = Some(count.total);
            }
            from = found;
        }
        count
    }

    /// One byte of a terminal stream.
    pub fn write(&mut self, byte: u8, damage: &mut impl FnMut(Damage)) {
        // Inside a control sequence (K269): the byte is its.
        if self.escape != GROUND {
            self.escape_byte(byte, damage);
            return;
        }
        // UTF-8 (K43): a character's bits gathered from its bytes, put in
        // one cell when the last arrives. Cut short - a byte that is not
        // a continuation where one was due - it is one U+FFFD, and the
        // byte is taken afresh.
        if self.continuation > 0 {
            if byte & 0xC0 == 0x80 {
                self.partial = (self.partial << 6) | u32::from(byte & 0x3F);
                self.continuation -= 1;
                if self.continuation == 0 {
                    // Overlong forms and surrogates are not characters.
                    let c = char::from_u32(self.partial).filter(|_| self.partial >= 0x80).unwrap_or('\u{FFFD}');
                    self.put(c, damage);
                }
                return;
            }
            self.continuation = 0;
            self.put('\u{FFFD}', damage);
        }
        match byte {
            // Where the last character went is kept through `ESC [` to
            // the sequence's end, for REP (term-25): any other escape, or
            // a sequence that ends without acting, forgets it.
            0x1B => self.escape = ESCAPE,
            0x00..=0x1F | 0x7F => self.control(byte, damage),
            0xC2..=0xF4 => {
                (self.continuation, self.partial) = match byte {
                    0xC2..=0xDF => (1, u32::from(byte & 0x1F)),
                    0xE0..=0xEF => (2, u32::from(byte & 0x0F)),
                    _ => (3, u32::from(byte & 0x07)),
                };
            }
            0x20..=0x7E => self.put(char::from(byte), damage),
            // A continuation with nothing before it, or a byte UTF-8
            // never has.
            _ => self.put('\u{FFFD}', damage),
        }
    }

    pub fn write_all(&mut self, bytes: &[u8], damage: &mut impl FnMut(Damage)) {
        for &b in bytes {
            self.write(b, damage);
        }
    }

    /// A control code (not ESC): also in the middle of a control
    /// sequence, where a terminal acts on it as anywhere else.
    fn control(&mut self, byte: u8, damage: &mut impl FnMut(Damage)) {
        self.last = (NOWHERE, NOWHERE);
        // Where a wrap at the right margin was due (k269-margins-1): the
        // margin's column, for a backspace; and no longer due after a
        // code that moves the cursor (a bell keeps it, as xterm).
        if self.modes & MARGIN_WRAP != 0 && matches!(byte, b'\n' | 0x0B | 0x0C | b'\r' | 0x08 | b'\t') {
            self.column = self.column.min(self.margins().1);
            self.modes &= !MARGIN_WRAP;
        }
        match byte {
            // A line's end: to the start of the next (the shell's "\n"
            // means both, as a terminal's line discipline makes it) - the
            // left margin's column (k269-margins-1).
            b'\n' => {
                self.carriage_return();
                self.linefeed(damage);
            }
            // Vertical tab: down a line, as xterm.
            0x0B => self.linefeed(damage),
            b'\r' => self.carriage_return(),
            0x0C => {
                // Form feed: a new page - clear, cursor home.
                for row in 0..self.rows {
                    self.erase(row, 0, MAX_COLUMNS);
                }
                self.collect();
                (self.column, self.row) = (0, 0);
                damage(Damage::Scrolled);
            }
            // Not left of the left margin from inside the margins
            // (k269-margins-1), as xterm.
            0x08 => {
                let left = self.margins().0;
                self.column = if self.column == left { left } else { self.column.saturating_sub(1) };
            }
            // A tab moves the cursor to the next stop, writing nothing
            // (term-25): before, it wrote spaces up to it, which wiped
            // what was there - and curses, told `it#8` by xterm-256color,
            // moves right over drawn text with tabs. Never past the last
            // column, as xterm; one about to wrap stays so.
            b'\t' => self.column = self.tab_forward(self.column, 1),
            _ => {} // other control codes: ignored (the bell)
        }
    }

    /// A byte inside a control sequence (K269). Whatever the bytes, the
    /// sequence ends - at its final byte, or at a byte none has - and
    /// nothing it says moves the cursor out of the grid.
    fn escape_byte(&mut self, byte: u8, damage: &mut impl FnMut(Damage)) {
        match self.escape {
            ESCAPE => {
                self.escape = GROUND;
                if byte != b'[' {
                    self.last = (NOWHERE, NOWHERE);
                }
                match byte {
                    b'[' => {
                        self.escape = CSI;
                        (self.params, self.count, self.private, self.intermediate) = ([0; PARAMS], 0, 0, 0);
                    }
                    b']' => (self.escape, self.osc_length, self.osc_overflow) = (OSC, 0, 0),
                    b'P' => (self.escape, self.osc_length, self.osc_overflow) = (DCS, 0, 0),
                    b'X' | b'^' | b'_' => self.escape = STRING,
                    b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' | b'#' | b'%' | b' ' => self.escape = DESIGNATE,
                    b'7' => self.save_cursor(),
                    b'8' => {
                        self.modes &= !MARGIN_WRAP;
                        self.restore_cursor();
                    }
                    // The keypad's forms (term-6): application, numeric.
                    b'=' => self.modes |= KEYPAD,
                    b'>' => self.modes &= !KEYPAD,
                    // Index, next line, reverse index.
                    b'D' => {
                        self.modes &= !MARGIN_WRAP;
                        self.linefeed(damage);
                    }
                    b'E' => {
                        self.carriage_return();
                        self.linefeed(damage);
                    }
                    b'M' => {
                        self.modes &= !MARGIN_WRAP;
                        self.reverse_index(damage);
                    }
                    // Back and forward index (DECBI, DECFI; k269-columns-1):
                    // a column left or right, or at the margin the columns
                    // between the margins scroll sideways instead.
                    b'6' => self.column_index(true, damage),
                    b'9' => self.column_index(false, damage),
                    // A full reset: as new, but for the history.
                    b'c' => {
                        self.leave_alternate();
                        (self.pen, self.modes, self.saved, self.link_open) = (0, 0, [0; 3], 0);
                        (self.top, self.bottom) = (0, (self.rows - 1) as u32);
                        self.full_margins();
                        self.stops = DEFAULT_STOPS;
                        self.control(0x0C, damage);
                    }
                    // A tab stop where the cursor is (HTS, term-26).
                    b'H' => self.set_stop(self.column.min(self.columns - 1), true),
                    0x1B => self.escape = ESCAPE,
                    // Cancelled.
                    0x18 | 0x1A => {}
                    // A control code in the middle: done, and the
                    // sequence goes on.
                    0x00..=0x1F => {
                        self.escape = ESCAPE;
                        self.control(byte, damage);
                    }
                    // The keypad's modes ('=', '>') and the rest: nothing
                    // a grid shows.
                    _ => {}
                }
            }
            CSI | CSI_IGNORED => match byte {
                b'0'..=b'9' => {
                    if self.escape == CSI {
                        let p = &mut self.params[(self.count as usize).min(PARAMS - 1)];
                        *p = ((*p).min(PARAM_MAX) * 10 + u32::from(byte - b'0')).min(PARAM_MAX);
                    }
                }
                // ':' separates as ';' does (38:5:n): close enough to be
                // read as meant in the common cases, and never harmful.
                b';' | b':' => {
                    if (self.count as usize) + 1 < PARAMS {
                        self.count += 1;
                    } else {
                        self.escape = CSI_IGNORED;
                    }
                }
                // A private marker: only first.
                b'<'..=b'?' => {
                    if self.private == 0 && self.count == 0 && self.params[0] == 0 {
                        self.private = u32::from(byte);
                    } else {
                        self.escape = CSI_IGNORED;
                    }
                }
                0x20..=0x2F => self.intermediate = u32::from(byte),
                0x40..=0x7E => {
                    let act = self.escape == CSI && self.intermediate == 0;
                    // The two sequences with an intermediate a grid acts
                    // on: the soft reset (DECSTR, CSI ! p; term-26) and
                    // the cursor's shape (DECSCUSR, CSI Ps SP q;
                    // term-27). The rest with one change nothing a grid
                    // shows.
                    let plain = self.escape == CSI && self.private == 0;
                    let soft_reset = plain && self.intermediate == u32::from(b'!') && byte == b'p';
                    let shape = plain && self.intermediate == u32::from(b' ') && byte == b'q';
                    // The tab stops' report asked (DECTABSR's request,
                    // CSI 2 $ w; k269-reports-1).
                    let stops_asked = plain && self.intermediate == u32::from(b'$') && byte == b'w' && self.params[0] == 2 && self.count == 0;
                    // A mode's state asked (DECRQM, CSI ? Ps $ p and
                    // CSI Ps $ p; k269-decrqm-1): the first number only.
                    let private = self.private == u32::from(b'?');
                    let mode_asked = self.escape == CSI && (self.private == 0 || private) && self.intermediate == u32::from(b'$') && byte == b'p';
                    // Columns in or out (DECIC, CSI Pn ' }; DECDC,
                    // CSI Pn ' ~; k269-columns-1).
                    let columns_moved = plain && self.intermediate == u32::from(b'\'') && matches!(byte, b'}' | b'~');
                    self.escape = GROUND;
                    if act {
                        self.csi(byte, damage);
                    } else {
                        self.last = (NOWHERE, NOWHERE);
                        if soft_reset {
                            self.soft_reset();
                        }
                        // 0-6, as xterm: 0 and 1 a blinking block in
                        // xterm, 0 the terminal's own here (`CursorShape::
                        // Default`); a larger number is ignored, the shape
                        // left as it was. Only the first number counts.
                        if shape && self.params[0] <= 6 {
                            self.modes = (self.modes & !SHAPE) | (self.params[0] << SHAPE_SHIFT);
                        }
                        if stops_asked {
                            self.report_stops();
                        }
                        if mode_asked {
                            self.report_mode(self.params[0], private);
                        }
                        if columns_moved {
                            // Only the first number; 0 or none is 1, as
                            // xterm. At most the screen's width (no row
                            // has more columns to move).
                            // A wrap due ends only if they act: ignored,
                            // they change nothing, as in xterm.
                            let n = self.param(0, 1).min(MAX_COLUMNS);
                            let at = self.last_column();
                            if self.scroll_sideways(at, at, n, byte == b'}') {
                                self.wrap_column();
                                damage(Damage::Scrolled);
                            }
                        }
                    }
                }
                0x1B => (self.escape, self.last) = (ESCAPE, (NOWHERE, NOWHERE)),
                0x18 | 0x1A => (self.escape, self.last) = (GROUND, (NOWHERE, NOWHERE)),
                0x00..=0x1F => self.control(byte, damage),
                // DEL, and bytes past ASCII: no sequence has them.
                _ => self.escape = CSI_IGNORED,
            },
            STRING => match byte {
                0x07 | 0x18 | 0x1A => self.escape = GROUND,
                0x1B => self.escape = STRING_ESCAPE,
                _ => {}
            },
            OSC => match byte {
                0x07 => {
                    self.escape = GROUND;
                    self.osc_done();
                }
                // Cancelled: nothing done.
                0x18 | 0x1A => self.escape = GROUND,
                0x1B => self.escape = OSC_ESCAPE,
                // Other control codes in it are nothing.
                0..=0x1F | 0x7F => {}
                _ => {
                    let at = self.osc_length as usize;
                    if at < OSC_MAX {
                        self.osc[at] = byte;
                        self.osc_length += 1;
                    } else {
                        self.osc_overflow = 1;
                    }
                }
            },
            OSC_ESCAPE => {
                self.escape = GROUND;
                if byte == b'\\' {
                    self.osc_done();
                } else {
                    self.escape = ESCAPE;
                    self.escape_byte(byte, damage);
                }
            }
            DCS => match byte {
                0x07 => {
                    self.escape = GROUND;
                    self.dcs_done();
                }
                0x18 | 0x1A => self.escape = GROUND,
                0x1B => self.escape = DCS_ESCAPE,
                0..=0x1F | 0x7F => {}
                _ => {
                    let at = self.osc_length as usize;
                    if at < DCS_MAX {
                        self.osc[at] = byte;
                        self.osc_length += 1;
                    } else {
                        self.osc_overflow = 1;
                    }
                }
            },
            DCS_ESCAPE => {
                self.escape = GROUND;
                if byte == b'\\' {
                    self.dcs_done();
                } else {
                    self.escape = ESCAPE;
                    self.escape_byte(byte, damage);
                }
            }
            STRING_ESCAPE => {
                self.escape = GROUND;
                if byte != b'\\' {
                    self.escape = ESCAPE;
                    self.escape_byte(byte, damage);
                }
            }
            // DESIGNATE's name, and a state no grid is ever in (memory
            // found after a crash): back to text.
            _ => self.escape = GROUND,
        }
    }

    /// The `i`th number of the sequence; `default` if it was not given
    /// (or given as 0, which means the default for these).
    fn param(&self, i: usize, default: usize) -> usize {
        match self.params.get(i) {
            Some(&p) if i <= self.count as usize && p != 0 => p as usize,
            _ => default,
        }
    }

    /// A control sequence's final byte: what it does.
    fn csi(&mut self, last: u8, damage: &mut impl FnMut(Damage)) {
        let (columns, rows) = (self.columns, self.rows);
        let (top, bottom) = (self.top as usize, self.bottom as usize);
        // A count: at least 1, at most the screen's size (no loop longer
        // than that, whatever number was sent).
        let n = self.param(0, 1).min(MAX_COLUMNS.max(MAX_ROWS));
        // Moves start from the last column when the cursor is past it,
        // about to wrap - at the screen's edge, or at the right margin
        // (k269-margins-1), whose wrap any sequence but SGR ends.
        let column = if self.modes & MARGIN_WRAP != 0 { self.column.min(self.margins().1) } else { self.column.min(columns - 1) };
        if !matches!(last, b'm' | b'b') && self.modes & MARGIN_WRAP != 0 {
            self.modes &= !MARGIN_WRAP;
            self.column = column;
        }
        let (left, right) = self.margins();
        // Inside the left and right margins: what lines and characters
        // going in and out, and moves sideways, keep to (k269-margins-1).
        let inside = (left..=right).contains(&column);
        // Where the last character was put, for REP (`b`) below.
        let previous = self.last;
        self.last = (NOWHERE, NOWHERE);
        if self.private == u32::from(b'?') {
            if let b'h' | b'l' = last {
                for i in 0..=(self.count as usize).min(PARAMS - 1) {
                    self.private_mode(self.params[i], last == b'h', damage);
                }
            }
            // DECST8C (CSI ? 5 W, k269-reports-1): a stop every 8
            // columns again, as at power-on.
            if last == b'W' && self.params[0] == 5 && self.count == 0 {
                self.stops = DEFAULT_STOPS;
            }
            return;
        }
        // The secondary device attributes (CSI > c, term-6): a VT220 type
        // (1), firmware 10, no cartridge - what a program asking expects
        // of a terminal that is not xterm.
        if self.private == u32::from(b'>') && last == b'c' && self.param(0, 0) == 0 {
            self.reply(b"\x1b[>1;10;0c");
            return;
        }
        if self.private != 0 {
            return;
        }
        match last {
            // Up and down: not out of the scrolling region from inside it.
            b'A' => {
                let floor = if self.row >= top { top } else { 0 };
                (self.column, self.row) = (column, self.row.saturating_sub(n).max(floor));
            }
            b'B' | b'e' => {
                let ceiling = if self.row <= bottom { bottom } else { rows - 1 };
                (self.column, self.row) = (column, (self.row + n).min(ceiling));
            }
            // Not past a margin from inside the margins (k269-margins-1).
            b'C' | b'a' => self.column = (column + n).min(if column <= right { right } else { columns - 1 }),
            b'D' => self.column = column.saturating_sub(n).max(if column >= left { left } else { 0 }),
            // Tabs forward and back (CHT, CBT; term-25): xterm-256color's
            // `cbt` is `CSI Z`, which curses uses to move left.
            b'I' => self.column = self.tab_forward(self.column, n),
            b'Z' => {
                let mut to = column;
                for _ in 0..n {
                    to = self.stop_before(to);
                }
                self.column = if column >= left { to.max(left) } else { to };
            }
            // Tab stops cleared (TBC, term-26): 0 the one at the cursor,
            // 3 every one; other numbers nothing (xterm's).
            b'g' => match self.param(0, 0) {
                0 => self.set_stop(column, false),
                3 => self.stops = [0; STOP_WORDS],
                _ => {}
            },
            // Repeat the character before (REP, term-25): xterm-256color's
            // `rep`, which curses sends for a run of one character - a
            // line of a box, a row of blanks. Only straight after a
            // character, as ECMA-48 says: after a control code or another
            // sequence there is none to repeat. A count is at most the
            // screen's size (`n`), so a huge one costs no more than that.
            b'b' => {
                let (c, r) = (previous.0 as usize, previous.1 as usize);
                if previous.0 != NOWHERE && c < columns && r < rows {
                    let character = self.at(c, r);
                    for _ in 0..n {
                        self.put(character, damage);
                    }
                }
            }
            // ANSI modes: only insert (4, IRM; term-25). The others -
            // keyboard lock (2), send/receive (12), newline (20) - are
            // left as they are.
            b'h' | b'l' => {
                for i in 0..=(self.count as usize).min(PARAMS - 1) {
                    if self.params[i] == 4 {
                        if last == b'h' {
                            self.modes |= INSERT;
                        } else {
                            self.modes &= !INSERT;
                        }
                    }
                }
            }
            b'E' => {
                self.row = (self.row + n).min(if self.row <= bottom { bottom } else { rows - 1 });
                self.carriage_return();
            }
            b'F' => {
                self.row = self.row.saturating_sub(n).max(if self.row >= top { top } else { 0 });
                self.carriage_return();
            }
            // Columns from the left margin in origin mode
            // (k269-margins-1), as rows from the region's top.
            b'G' | b'`' => self.column = self.column_named(n),
            // Rows named from the screen's top, or in origin mode
            // (DECOM, term-27) from the scrolling region's, and then kept
            // inside it, as xterm and the VT100: a program that set a
            // region and origin mode moves inside the region as if it
            // were the whole screen.
            b'd' => (self.column, self.row) = (column, self.row_named(n)),
            b'H' | b'f' => (self.row, self.column) = (self.row_named(self.param(0, 1)), self.column_named(self.param(1, 1))),
            b'J' => {
                let (from, to) = match self.param(0, 0) {
                    0 => {
                        self.erase(self.row, column, MAX_COLUMNS);
                        (self.row + 1, rows)
                    }
                    1 => {
                        self.erase(self.row, 0, column + 1);
                        (0, self.row)
                    }
                    // 3: the history too, as xterm ("clear" sends it).
                    p => {
                        if p == 3 {
                            self.clear_history();
                        }
                        // The screen's first line no longer goes on from
                        // the history's last (term-19).
                        self.end_history_line();
                        (0, rows)
                    }
                };
                for row in from..to {
                    self.erase(row, 0, MAX_COLUMNS);
                }
                damage(Damage::Scrolled);
            }
            b'K' => {
                let (from, to) = match self.param(0, 0) {
                    0 => (column, MAX_COLUMNS),
                    1 => (0, column + 1),
                    _ => (0, MAX_COLUMNS),
                };
                self.erase(self.row, from, to);
                damage(Damage::Scrolled);
            }
            // Lines in or out at the cursor's, inside the region - and
            // between the margins, from inside them (k269-margins-1).
            b'L' | b'M' => {
                if (top..=bottom).contains(&self.row) && inside {
                    if last == b'L' {
                        self.scroll_down(self.row, bottom, n);
                    } else {
                        self.scroll_up(self.row, bottom, n, false);
                    }
                    self.column = left;
                    damage(Damage::Scrolled);
                }
            }
            // Characters in or out: up to the right margin from inside
            // the margins (k269-margins-1), else the screen's edge.
            b'@' => {
                self.insert_blanks(self.row, column, n, if inside { right + 1 } else { columns });
                damage(Damage::Scrolled);
            }
            b'P' => {
                self.delete_cells(self.row, column, n, if inside { right + 1 } else { columns });
                damage(Damage::Scrolled);
            }
            b'X' => {
                self.erase(self.row, column, (column + n).min(columns));
                damage(Damage::Scrolled);
            }
            b'S' => {
                self.scroll_up(top, bottom, n, false);
                damage(Damage::Scrolled);
            }
            b'T' => {
                self.scroll_down(top, bottom, n);
                damage(Damage::Scrolled);
            }
            b'r' => {
                let (first, end) = (self.param(0, 1) - 1, self.param(1, rows).min(rows) - 1);
                if first < end {
                    (self.top, self.bottom) = (first as u32, end as u32);
                    // Home: the region's top in origin mode (term-27),
                    // and its left margin (k269-margins-1).
                    (self.column, self.row) = (self.column_named(1), self.row_named(1));
                }
            }
            b'm' => self.select_graphic_rendition(),
            // The left and right margins (DECSLRM, k269-margins-1) while
            // DECLRMM is on - at least two columns, else nothing - and
            // the cursor home; the saved cursor (SCOSC) while it is off,
            // as xterm. `CSI s` alone, with DECLRMM on, is the whole width.
            b's' if self.modes & MARGINS != 0 => {
                let (first, end) = (self.param(0, 1) - 1, self.param(1, columns).min(columns) - 1);
                if first < end {
                    (self.left, self.right) = (first as u32, end as u32);
                    (self.column, self.row) = (self.column_named(1), self.row_named(1));
                }
            }
            b's' => self.save_cursor(),
            b'u' => self.restore_cursor(),
            // Reports (term-6), answered through `take_replies`: the
            // terminal's state (CSI 5 n: "OK"), the cursor's place (CSI 6
            // n: row and column from 1 - the row from the scrolling
            // region's top in origin mode, term-27, as xterm, so that
            // what is reported is what CUP takes), and what the terminal
            // is (CSI c: a VT100 with the advanced video option - the
            // answer most programs test for).
            b'n' => match self.param(0, 0) {
                5 => self.reply(b"\x1b[0n"),
                6 => {
                    let mut answer = [0u8; 16];
                    let (from, start) = if self.modes & ORIGIN != 0 { (top, left) } else { (0, 0) };
                    let n = report_position(&mut answer, self.row.saturating_sub(from) + 1, column.saturating_sub(start) + 1);
                    self.reply(&answer[..n]);
                }
                _ => {}
            },
            b'c' if self.param(0, 0) == 0 => self.reply(b"\x1b[?1;2c"),
            // The rest - modes, window operations: nothing here.
            _ => {}
        }
    }

    /// A DEC private mode set (h) or reset (l).
    fn private_mode(&mut self, mode: u32, set: bool, damage: &mut impl FnMut(Damage)) {
        let flag = |modes: &mut u32, bit: u32, on: bool| {
            if on {
                *modes |= bit
            } else {
                *modes &= !bit
            }
        };
        match mode {
            // Origin mode (DECOM, term-27): set or reset, the cursor goes
            // home - the region's top-left, or the screen's.
            6 => {
                flag(&mut self.modes, ORIGIN, set);
                (self.column, self.row) = (self.column_named(1), self.row_named(1));
            }
            // Left and right margins (DECLRMM, k269-margins-1): reset,
            // they are the screen's edges again, as xterm.
            69 => {
                flag(&mut self.modes, MARGINS, set);
                if !set {
                    self.full_margins();
                }
            }
            7 => flag(&mut self.modes, NO_WRAP, !set),
            25 => flag(&mut self.modes, HIDDEN, !set),
            // The alternate screen. 1049 saves the cursor as well, and
            // clears; 47 and 1047 taken as the same (what programs use
            // them for).
            47 | 1047 | 1049 => {
                if set {
                    self.enter_alternate();
                } else {
                    self.leave_alternate();
                }
                damage(Damage::Scrolled);
            }
            1048 => {
                if set {
                    self.save_cursor();
                } else {
                    self.restore_cursor();
                }
            }
            // Mouse reports (K273): one tracking mode at a time, as in
            // xterm - setting one replaces the other, resetting either
            // ends the reports; the form (1006) apart.
            1000 | 1002 => {
                flag(&mut self.modes, MOUSE_PRESS | MOUSE_DRAG | MOUSE_MOTION, false);
                if set {
                    flag(&mut self.modes, if mode == 1000 { MOUSE_PRESS } else { MOUSE_PRESS | MOUSE_DRAG }, true);
                }
            }
            1006 => flag(&mut self.modes, MOUSE_SGR, set),
            // term-6: the cursor keys' form, any-motion tracking (one
            // tracking mode at a time, as 1000 and 1002), focus reports,
            // bracketed paste.
            1 => flag(&mut self.modes, CURSOR_KEYS, set),
            1003 => {
                flag(&mut self.modes, MOUSE_PRESS | MOUSE_DRAG | MOUSE_MOTION, false);
                flag(&mut self.modes, MOUSE_MOTION, set);
            }
            1004 => flag(&mut self.modes, FOCUS, set),
            2004 => flag(&mut self.modes, PASTE, set),
            _ => {}
        }
    }

    fn enter_alternate(&mut self) {
        if self.alternate() {
            return;
        }
        // The main screen aside, as it is - every row, those a smaller
        // window hides too, so that no stale row comes back: its cells
        // keep their marks' entries (`collect` looks there too while it
        // is aside).
        self.main_cells.copy_from_slice(&self.cells);
        self.main_attrs.copy_from_slice(&self.attrs);
        self.main_cursor = [self.column.min(self.columns - 1) as u32, self.row as u32, self.pen];
        // Origin mode with it, as DECSC saves it (k269-reports-1).
        let origin = if self.modes & ORIGIN != 0 { MAIN_ORIGIN } else { 0 };
        self.modes = (self.modes & !MAIN_ORIGIN) | origin;
        self.main_size = [self.columns as u32, self.rows as u32];
        (self.main_wrapped, self.wrapped) = (self.wrapped, [0; MAX_ROWS]);
        self.modes |= ALTERNATE;
        for row in 0..MAX_ROWS {
            self.cells[row] = [BLANK; MAX_COLUMNS];
            self.attrs[row] = [0; MAX_COLUMNS];
        }
    }

    fn leave_alternate(&mut self) {
        if !self.alternate() {
            return;
        }
        self.modes &= !ALTERNATE;
        // The alternate screen's marks are no cell's now: `collect`
        // frees them when the table is next full.
        self.cells.copy_from_slice(&self.main_cells);
        self.attrs.copy_from_slice(&self.main_attrs);
        self.wrapped = self.main_wrapped;
        // Back at the size it was set aside at (term-21) - every row of
        // it was kept - and then made this one, as any resize of the main
        // screen is: its text wrapped again at the new width (`reflow`),
        // which was not done while it was aside (its space was the
        // scratch's).
        let now = (self.columns, self.rows);
        let [columns, rows] = self.main_size.map(|n| n as usize);
        if (1..=MAX_COLUMNS).contains(&columns) && (1..=MAX_ROWS).contains(&rows) {
            (self.columns, self.rows) = (columns, rows);
        }
        self.main_size = [0; 2];
        let [column, row, pen] = self.main_cursor;
        self.column = (column as usize).min(self.columns - 1);
        self.row = (row as usize).min(self.rows - 1);
        self.pen = pen;
        let origin = if self.modes & MAIN_ORIGIN != 0 { ORIGIN } else { 0 };
        self.modes = (self.modes & !(ORIGIN | MAIN_ORIGIN)) | origin;
        (self.top, self.bottom) = (0, (self.rows - 1) as u32);
        self.last = (NOWHERE, NOWHERE);
        if (self.columns, self.rows) != now {
            self.resize(now.0, now.1);
        }
    }

    /// The row CUP, HVP and VPA mean by `n` (from 1): the screen's, or
    /// in origin mode (DECOM, term-27) the scrolling region's, kept
    /// inside it.
    fn row_named(&self, n: usize) -> usize {
        let n = n.max(1) - 1;
        if self.modes & ORIGIN != 0 {
            (self.top as usize).saturating_add(n).min(self.bottom as usize).min(self.rows - 1)
        } else {
            n.min(self.rows - 1)
        }
    }

    /// The column `n` (from 1) names (k269-margins-1): from the screen's
    /// left, or in origin mode from the left margin, kept inside the
    /// margins - as `row_named` with the scrolling region.
    fn column_named(&self, n: usize) -> usize {
        let n = n.max(1) - 1;
        if self.modes & ORIGIN != 0 {
            let (left, right) = self.margins();
            left.saturating_add(n).min(right)
        } else {
            n.min(self.columns - 1)
        }
    }

    /// The left and right margins' columns (k269-margins-1): the screen's
    /// edges unless DECLRMM is on and the two make sense - a grid adopted
    /// from memory may hold any numbers.
    fn margins(&self) -> (usize, usize) {
        let (left, right) = (self.left as usize, self.right as usize);
        if self.modes & MARGINS != 0 && left < right && right < self.columns {
            (left, right)
        } else {
            (0, self.columns - 1)
        }
    }

    /// Whether margins narrower than the screen are set (k269-margins-1).
    fn narrowed(&self) -> bool {
        self.margins() != (0, self.columns - 1)
    }

    /// The margins the screen's edges (k269-margins-1).
    fn full_margins(&mut self) {
        (self.left, self.right) = (0, (self.columns - 1) as u32);
        self.modes &= !MARGIN_WRAP;
    }

    /// CR: to the left margin's column (k269-margins-1), or the screen's
    /// first if the cursor is left of the margin, as xterm.
    fn carriage_return(&mut self) {
        self.modes &= !MARGIN_WRAP;
        let left = self.margins().0;
        self.column = if self.column >= left { left } else { 0 };
    }

    /// DECSC: the cursor's place, the pen, and origin mode (term-27:
    /// xterm saves it too, and DECRC sets it back).
    fn save_cursor(&mut self) {
        self.saved = [self.column.min(self.columns - 1) as u32, self.row as u32, self.pen];
        let origin = if self.modes & ORIGIN != 0 { SAVED_ORIGIN } else { 0 };
        self.modes = (self.modes & !SAVED_ORIGIN) | origin;
    }

    /// DECRC. The place is put back as it was saved, not moved into the
    /// region: what xterm does.
    fn restore_cursor(&mut self) {
        let [column, row, pen] = self.saved;
        self.column = (column as usize).min(self.columns - 1);
        self.row = (row as usize).min(self.rows - 1);
        self.pen = pen;
        let origin = if self.modes & SAVED_ORIGIN != 0 { ORIGIN } else { 0 };
        self.modes = (self.modes & !ORIGIN) | origin;
    }

    /// SGR: the pen's colours and style.
    fn select_graphic_rendition(&mut self) {
        let count = (self.count as usize).min(PARAMS - 1) + 1;
        let mut pen = Attr(self.pen);
        let mut i = 0;
        while i < count {
            let p = self.params[i];
            i += 1;
            match p {
                0 => pen = Attr(0),
                1 => pen.0 |= BOLD,
                3 => pen.0 |= ITALIC,
                4 | 21 => pen.0 |= UNDERLINE,
                7 => pen.0 |= INVERSE,
                22 => pen.0 &= !BOLD,
                23 => pen.0 &= !ITALIC,
                24 => pen.0 &= !UNDERLINE,
                27 => pen.0 &= !INVERSE,
                30..=37 => pen = pen.with_foreground(Colour::Index((p - 30) as u8).encode()),
                90..=97 => pen = pen.with_foreground(Colour::Index((p - 90 + 8) as u8).encode()),
                39 => pen = pen.with_foreground(Colour::Default.encode()),
                40..=47 => pen = pen.with_background(Colour::Index((p - 40) as u8).encode()),
                100..=107 => pen = pen.with_background(Colour::Index((p - 100 + 8) as u8).encode()),
                49 => pen = pen.with_background(Colour::Default.encode()),
                // 256 colours (5;n) and 24-bit ones (2;r;g;b); numbers
                // missing or too big make no colour, and are used up.
                38 | 48 => {
                    let get = |k: usize| (k < count).then(|| self.params[k]);
                    let colour = match get(i) {
                        Some(5) => {
                            i += 2;
                            get(i - 1).filter(|&n| n < 256).map(|n| Colour::Index(n as u8))
                        }
                        Some(2) => {
                            i += 4;
                            match (get(i - 3), get(i - 2), get(i - 1)) {
                                (Some(r), Some(g), Some(b)) if r < 256 && g < 256 && b < 256 => Some(Colour::Rgb(r as u8, g as u8, b as u8)),
                                _ => None,
                            }
                        }
                        _ => {
                            i = count;
                            None
                        }
                    };
                    if let Some(colour) = colour {
                        // The pen as it is so far: its other colour is in
                        // use, should slots be freed to make room.
                        self.pen = pen.0;
                        let bits = self.encode(colour);
                        pen = if p == 38 { pen.with_foreground(bits) } else { pen.with_background(bits) };
                    }
                }
                // Dim, blinking, hidden, crossed out, fonts: not drawn.
                _ => {}
            }
        }
        self.pen = pen.0 & (STYLES | COLOUR_MASK | COLOUR_MASK << BACKGROUND_SHIFT);
        // A link being written in another colour now (term-24): an entry
        // of its own, the same address.
        if self.link_open != 0 {
            let entry = self.links[(self.link_open - 1) as usize % LINKS];
            if entry.colour != self.pen & COLOUR_MASK {
                let slot = self.take_link(entry.address(), entry.flags & LINK_ALTERED != 0);
                self.link_open = slot as u32 + 1;
            }
        }
    }

    /// What a character is written with (term-24): the pen, or - while a
    /// link is open - the pen with its link's entry in place of the
    /// text colour (which the entry holds).
    fn ink(&self) -> u32 {
        match self.link_open {
            0 => self.pen,
            open => (self.pen & !COLOUR_MASK) | LINK | ((open - 1) % LINKS as u32),
        }
    }

    /// A look as it is drawn (term-24): a link's cell with its entry's
    /// colour, underlined.
    fn look(&self, attr: u32) -> Attr {
        if attr & LINK == 0 {
            return Attr(attr);
        }
        let entry = &self.links[(attr & COLOUR_MASK) as usize % LINKS];
        Attr((attr & !(LINK | COLOUR_MASK)) | (entry.colour & COLOUR_MASK) | UNDERLINE)
    }

    /// An entry for a link (term-24): the one with this address and the
    /// pen's colour if there is one, or the next in turn - forgotten
    /// first if it was in use.
    fn take_link(&mut self, address: &[u8], altered: bool) -> usize {
        let colour = self.pen & COLOUR_MASK;
        let flags = LINK_USED | if altered { LINK_ALTERED } else { 0 };
        if let Some(slot) = self.links.iter().position(|e| e.flags == flags && e.colour == colour && e.address() == address) {
            return slot;
        }
        let slot = self.link_next as usize % LINKS;
        self.link_next = ((slot + 1) % LINKS) as u32;
        if self.links[slot].flags & LINK_USED != 0 {
            self.forget_link(slot);
        }
        let length = address.len().min(LINK_BYTES);
        let entry = &mut self.links[slot];
        entry.address[..length].copy_from_slice(&address[..length]);
        (entry.length, entry.colour, entry.flags) = (length as u32, colour, flags);
        slot
    }

    /// A link forgotten (term-24): every cell naming its entry - on the
    /// screen, the main screen set aside, the history - made plain text
    /// in the link's colour, so that the entry may hold another address
    /// and no cell is ever taken for a link it was not written as.
    fn forget_link(&mut self, slot: usize) {
        let colour = self.links[slot].colour & COLOUR_MASK;
        let plain = |attr: u32| if attr & LINK != 0 && (attr & COLOUR_MASK) as usize % LINKS == slot { (attr & !(LINK | COLOUR_MASK)) | colour } else { attr };
        for attr in self.attrs.iter_mut().chain(self.main_attrs.iter_mut()).flatten() {
            *attr = plain(*attr);
        }
        self.history.map_attrs(plain);
        self.links[slot].flags = 0;
        if self.link_open == slot as u32 + 1 {
            self.link_open = 0;
        }
    }

    /// The link of a cell as `back` shows it (term-24, OSC 8), if it is
    /// one.
    pub fn shown_link(&self, back: usize, column: usize, row: usize) -> Option<LinkTarget<'_>> {
        if column >= self.columns || row >= self.rows {
            return None;
        }
        let attr = match self.view(back, row) {
            Err(row) => self.attrs[row][column],
            Ok(line) => self.history_cell(line, column).1,
        };
        if attr & LINK == 0 {
            return None;
        }
        let entry = &self.links[(attr & COLOUR_MASK) as usize % LINKS];
        if entry.flags & LINK_USED == 0 {
            return None;
        }
        let address = core::str::from_utf8(entry.address()).ok()?;
        Some(LinkTarget { address, whole: entry.flags & LINK_ALTERED == 0 })
    }

    /// The look of erased cells: the pen's background, as xterm (bce).
    fn erase_attr(&self) -> u32 {
        self.pen & (COLOUR_MASK << BACKGROUND_SHIFT)
    }

    /// Cells `from..to` of `row` made blank (cut to the array), and a
    /// wide character half inside them all blank.
    fn erase(&mut self, row: usize, from: usize, to: usize) {
        let to = to.min(MAX_COLUMNS);
        if from >= to {
            return;
        }
        self.clear(from, row);
        self.clear(to - 1, row);
        if to >= self.columns {
            // Its end erased: the row no longer goes on (term-19).
            self.wrapped[row] = 0;
        }
        let attr = self.erase_attr();
        for column in from..to {
            self.free(self.cells[row][column]);
            self.cells[row][column] = BLANK;
            self.attrs[row][column] = attr;
        }
    }

    /// A cell's entry of marks, if it has one, freed.
    fn free(&mut self, v: u32) {
        if v & MARKED != 0 && v != WIDE {
            self.marks[((v & !MARKED) as usize) % MARK_ENTRIES] = [0; 1 + MARKS_EACH];
        }
    }

    /// Down a line - at the scrolling region's bottom, the region up.
    fn linefeed(&mut self, damage: &mut impl FnMut(Damage)) {
        // Outside the left and right margins (k269-margins-1), the region
        // does not scroll: the cursor stays on its last row, as xterm.
        if self.row == self.bottom as usize {
            if self.column_inside() {
                self.scroll_up(self.top as usize, self.bottom as usize, 1, true);
                damage(Damage::Scrolled);
            }
        } else if self.row + 1 < self.rows {
            self.row += 1;
        }
    }

    /// Up a line - at the region's top, the region down.
    fn reverse_index(&mut self, damage: &mut impl FnMut(Damage)) {
        if self.row == self.top as usize {
            if self.column_inside() {
                self.scroll_down(self.top as usize, self.bottom as usize, 1);
                damage(Damage::Scrolled);
            }
        } else {
            self.row = self.row.saturating_sub(1);
        }
    }

    /// Rows `top..=bottom` up by `n`, blank rows in below. `keep`: the
    /// rows that go off the top of the whole main screen go into the
    /// history (K270) - lines a program deletes do not.
    fn scroll_up(&mut self, top: usize, bottom: usize, n: usize, keep: bool) {
        let bottom = bottom.min(self.rows - 1);
        if top > bottom {
            return;
        }
        let n = n.min(bottom + 1 - top);
        // Between the left and right margins only (k269-margins-1): no
        // line leaves the screen whole, so none goes into the history.
        if self.narrowed() {
            self.scroll_columns(top, bottom, n, true);
            return;
        }
        if keep && top == 0 && bottom + 1 == self.rows && !self.alternate() {
            for row in 0..n {
                self.keep_line(row);
            }
        }
        // Counted whatever screen it is (the alternate one too): what is
        // drawn of it moves the same.
        if top == 0 && bottom + 1 == self.rows {
            self.scrolls = self.scrolls.wrapping_add(n as u32);
        }
        for row in top..top + n {
            self.free_row(row);
        }
        self.cells.copy_within(top + n..bottom + 1, top);
        self.attrs.copy_within(top + n..bottom + 1, top);
        self.wrapped.copy_within(top + n..bottom + 1, top);
        self.blank_rows(bottom + 1 - n, bottom + 1);
        self.moved(top, bottom, -(n as isize));
    }

    /// Rows `top..=bottom` down by `n`, blank rows in above.
    fn scroll_down(&mut self, top: usize, bottom: usize, n: usize) {
        let bottom = bottom.min(self.rows - 1);
        if top > bottom {
            return;
        }
        let n = n.min(bottom + 1 - top);
        if self.narrowed() {
            self.scroll_columns(top, bottom, n, false);
            return;
        }
        for row in bottom + 1 - n..=bottom {
            self.free_row(row);
        }
        self.cells.copy_within(top..bottom + 1 - n, top + n);
        self.attrs.copy_within(top..bottom + 1 - n, top + n);
        self.wrapped.copy_within(top..bottom + 1 - n, top + n);
        self.blank_rows(top, top + n);
        self.moved(top, bottom, n as isize);
    }

    /// Rows `top..=bottom` up (or down) by `n` (at most their count)
    /// between the left and right margins only (k269-margins-1), blanks
    /// in where they leave. A wide character cut by a margin is blank
    /// (`mend`, and `clear` at the edges); the rows no longer go on into
    /// the next as a line (`wrapped`), their text having moved apart.
    fn scroll_columns(&mut self, top: usize, bottom: usize, n: usize, up: bool) {
        let (left, right) = self.margins();
        for row in top..=bottom {
            self.split_wide(row, left);
            self.split_wide(row, right + 1);
            self.wrapped[row] = 0;
        }
        let (gone, kept) = if up { (top..top + n, top + n..bottom + 1) } else { (bottom + 1 - n..bottom + 1, top..bottom + 1 - n) };
        for row in gone {
            for column in left..=right {
                self.free(self.cells[row][column]);
            }
        }
        let attr = self.erase_attr();
        // Row by row, in the order that never reads a row already written.
        let count = kept.len();
        for k in 0..count {
            let row = if up { kept.start + k } else { kept.end - 1 - k };
            let to = if up { row - n } else { row + n };
            let (cells, attrs) = (self.cells[row], self.attrs[row]);
            self.cells[to][left..=right].copy_from_slice(&cells[left..=right]);
            self.attrs[to][left..=right].copy_from_slice(&attrs[left..=right]);
        }
        let blank = if up { bottom + 1 - n..bottom + 1 } else { top..top + n };
        for row in blank {
            self.cells[row][left..=right].fill(BLANK);
            self.attrs[row][left..=right].fill(attr);
        }
        for row in top..=bottom {
            self.mend(row);
        }
        // The last character put moves with them only if it was between
        // the margins.
        if (left..=right).contains(&(self.last.0 as usize)) {
            self.moved(top, bottom, if up { -(n as isize) } else { n as isize });
        }
    }

    /// A wide character across the line between `at - 1` and `at` (a
    /// margin, or where cells move apart) made blank, both halves, its
    /// entry freed (k269-margins-1). Nothing if none crosses there.
    fn split_wide(&mut self, row: usize, at: usize) {
        if (1..MAX_COLUMNS).contains(&at) && self.cells[row][at] == WIDE && self.cells[row][at - 1] != WIDE {
            self.free(self.cells[row][at - 1]);
            self.cells[row][at - 1] = BLANK;
            self.cells[row][at] = BLANK;
        }
    }

    /// Whether the cursor is between the left and right margins
    /// (k269-margins-1): where a line feed at the region's bottom
    /// scrolls it.
    fn column_inside(&self) -> bool {
        let (left, right) = self.margins();
        (left..=right).contains(&self.column.min(self.columns - 1)) || self.modes & MARGIN_WRAP != 0
    }

    /// The cursor's column for a sequence that may move it or act at it
    /// (k269-columns-1): a cursor about to wrap is on its last column -
    /// the right margin's, or the screen's - as in xterm, which keeps it
    /// there with a flag; and the wrap is no longer due.
    fn wrap_column(&mut self) -> usize {
        let column = self.last_column();
        self.modes &= !MARGIN_WRAP;
        self.column = column;
        column
    }

    /// The column `wrap_column` puts the cursor on, the cursor left as it is.
    fn last_column(&self) -> usize {
        if self.modes & MARGIN_WRAP != 0 {
            self.column.min(self.margins().1)
        } else {
            self.column.min(self.columns - 1)
        }
    }

    /// DECBI (`back`, ESC 6) and DECFI (ESC 9), as xterm's
    /// `xtermColIndex` (k269-columns-1): the cursor a column left (right);
    /// at the left (right) margin, the columns between the margins move
    /// right (left) by one instead - a blank column in at the left
    /// margin, or the left margin's column out and a blank in at the
    /// right one - in the scrolling region's rows, the cursor staying.
    /// Exactly at the margin: a cursor outside the margins moves, up to
    /// the screen's edge, and never scrolls them.
    fn column_index(&mut self, back: bool, damage: &mut impl FnMut(Damage)) {
        let column = self.wrap_column();
        let (left, right) = self.margins();
        if back {
            if column == left {
                if self.scroll_sideways(column, left, 1, true) {
                    damage(Damage::Scrolled);
                }
            } else if column > 0 {
                self.column = column - 1;
            }
        } else if column == right {
            if self.scroll_sideways(column, left, 1, false) {
                damage(Damage::Scrolled);
            }
        } else if column + 1 < self.columns {
            self.column = column + 1;
        }
    }

    /// `n` blank columns in at column `at` (`insert`), or `n` columns out
    /// there, in every row of the scrolling region, up to the right margin
    /// (k269-columns-1): xterm's `xtermColScroll`, which DECIC, DECDC,
    /// DECBI and DECFI share. Each row as ICH or DCH would do it at `at`,
    /// so wide characters and marks are kept or cut the same way. Only
    /// while the cursor (its row, and `column`: its column, a wrap due
    /// counted as on the last) is inside the region and the margins: from
    /// outside either, nothing (xterm ignores it). The cursor does not
    /// move. Returns whether anything moved.
    fn scroll_sideways(&mut self, column: usize, at: usize, n: usize, insert: bool) -> bool {
        let (left, right) = self.margins();
        let (top, bottom) = (self.top as usize, (self.bottom as usize).min(self.rows - 1));
        // `at` needs no check of its own: it is the cursor's column
        // (DECIC, DECDC) or the left margin (DECBI, DECFI).
        if !(top..=bottom).contains(&self.row) || !(left..=right).contains(&column) {
            return false;
        }
        for row in top..=bottom {
            if insert {
                self.insert_blanks(row, at, n, right + 1);
            } else {
                self.delete_cells(row, at, n, right + 1);
            }
            // The rows' text moved apart across them: none goes on into
            // the next as one line any more, else `reflow` would join a
            // line with a column cut out of it (as `scroll_columns`).
            self.wrapped[row] = 0;
        }
        true
    }

    fn blank_rows(&mut self, from: usize, to: usize) {
        let attr = self.erase_attr();
        for row in from..to {
            self.wrapped[row] = 0;
            self.cells[row] = [BLANK; MAX_COLUMNS];
            self.attrs[row] = [attr; MAX_COLUMNS];
        }
    }

    /// Rows `top..=bottom` moved by `by`: the last character put moves
    /// with them, or is gone.
    fn moved(&mut self, top: usize, bottom: usize, by: isize) {
        let row = self.last.1 as usize;
        if self.last.1 != NOWHERE && (top..=bottom).contains(&row) {
            match row.checked_add_signed(by).filter(|r| (top..=bottom).contains(r)) {
                Some(row) => self.last.1 = row as u32,
                None => self.last = (NOWHERE, NOWHERE),
            }
        }
    }

    /// A row going off the top into the history: its characters, their
    /// marks (k270-more-2; dropped before) and looks, up to its last cell
    /// that is not a plain blank.
    fn keep_line(&mut self, row: usize) {
        let (cells, attrs, marks) = (&self.cells[row], &self.attrs[row], &self.marks);
        // A row that goes on in the next keeps its blanks: they are text
        // in the middle of its line (term-19).
        let more = self.wrapped[row] != 0;
        let mut n = if more { (self.wrapped[row] as usize - 1).min(self.columns) } else { self.columns };
        while !more && n > 0 && cells[n - 1] == BLANK && attrs[n - 1] == 0 {
            n -= 1;
        }
        let resolve = |v: u32| entry_marks(marks, v);
        let lost = core::cell::Cell::new(false);
        self.history.push_spilling(n, |k| (cells[k], attrs[k]), Grid::spill_to(self.deep, &self.direct, &self.links, false, Some(&lost)), &resolve);
        self.pushed = self.pushed.wrapping_add(1);
        // A row lost between the terminal's history and the kept one:
        // the older rows' numbers moved (small-term-1).
        if lost.get() {
            self.epoch = self.epoch.wrapping_add(1);
        }
        if more {
            self.history.mark_newest();
        }
    }

    /// The column `n` tab stops right of `column` (term-25): at most the
    /// last one; a cursor past it, about to wrap, stays where it is.
    fn tab_forward(&self, column: usize, n: usize) -> usize {
        // Not past the right margin from inside it (k269-margins-1).
        let right = self.margins().1;
        let last = if column <= right { right } else { self.columns - 1 };
        if column >= last {
            return column;
        }
        let mut at = column;
        for _ in 0..n.min(self.columns) {
            match (at + 1..=last).find(|&c| self.stop_at(c)) {
                Some(stop) => at = stop,
                // No stop further on: the last column, as a VT100.
                None => return last,
            }
        }
        at
    }

    /// The nearest tab stop before `column` (CSI Z, term-26), or the
    /// first column if there is none.
    fn stop_before(&self, column: usize) -> usize {
        (0..column.min(self.columns)).rev().find(|&c| self.stop_at(c)).unwrap_or(0)
    }

    /// Whether column `column` has a tab stop (term-26).
    fn stop_at(&self, column: usize) -> bool {
        column < MAX_COLUMNS && self.stops[column / 64] & 1 << (column % 64) != 0
    }

    /// A tab stop set or cleared at `column` (term-26).
    fn set_stop(&mut self, column: usize, on: bool) {
        if column < MAX_COLUMNS {
            let bit = 1u64 << (column % 64);
            if on {
                self.stops[column / 64] |= bit;
            } else {
                self.stops[column / 64] &= !bit;
            }
        }
    }

    /// The soft reset (DECSTR, term-26), as xterm does it: the modes a
    /// program sets back to their start - insert off, the cursor shown,
    /// wrapping on, the keypad and cursor keys normal, origin mode off
    /// (term-27) - the pen plain, the scrolling region the whole screen,
    /// the saved cursor at home (and without origin mode), the cursor's
    /// shape the terminal's own (term-27: a program that changed it and
    /// ends with DECSTR leaves the shell's cursor as it was). What is on
    /// the screen, the screen shown, the mouse's modes and the tab stops
    /// stay. The cursor does not move.
    fn soft_reset(&mut self) {
        self.modes &= !(INSERT | HIDDEN | NO_WRAP | KEYPAD | CURSOR_KEYS | ORIGIN | SAVED_ORIGIN | SHAPE);
        (self.pen, self.saved) = (0, [0; 3]);
        (self.top, self.bottom) = (0, (self.rows - 1) as u32);
        // The left and right margins too (k269-margins-1); DECLRMM stays.
        self.full_margins();
    }

    /// `n` blanks in at `column` of `row` (the cursor's, or each row of a
    /// column scroll, k269-columns-1), what was there moved right (and
    /// off at `columns`: the screen's edge, or one past the right margin,
    /// k269-margins-1).
    fn insert_blanks(&mut self, row: usize, column: usize, n: usize, columns: usize) {
        let n = n.min(columns - column);
        // A wide character the cursor is on the second half of is cut;
        // one that would go off half is blank. The rest move whole, with
        // their marks (Bugs: `clear` here freed the marks of the
        // character at the cursor, which moves right and is kept).
        self.split_wide(row, column);
        self.split_wide(row, columns - n);
        for c in columns - n..columns {
            self.free(self.cells[row][c]);
        }
        self.cells[row].copy_within(column..columns - n, column + n);
        self.attrs[row].copy_within(column..columns - n, column + n);
        let attr = self.erase_attr();
        self.cells[row][column..column + n].fill(BLANK);
        self.attrs[row][column..column + n].fill(attr);
        self.mend(row);
    }

    /// `n` cells out at `column` of `row`, what was right of them moved left,
    /// blanks in at `columns` (the screen's edge, or the right margin's,
    /// k269-margins-1).
    fn delete_cells(&mut self, row: usize, column: usize, n: usize, columns: usize) {
        let n = n.min(columns - column);
        self.clear(column, row);
        self.clear(column + n - 1, row);
        // One across the right margin is cut (k269-margins-1).
        if columns < self.columns {
            self.split_wide(row, columns);
        }
        for c in column..column + n {
            self.free(self.cells[row][c]);
        }
        self.cells[row].copy_within(column + n..columns, column);
        self.attrs[row].copy_within(column + n..columns, column);
        let attr = self.erase_attr();
        self.cells[row][columns - n..columns].fill(BLANK);
        self.attrs[row][columns - n..columns].fill(attr);
        self.mend(row);
    }

    /// A wide character's second half with no first half before it
    /// (cells moved along a row): blank.
    fn mend(&mut self, row: usize) {
        for column in 0..MAX_COLUMNS {
            if self.cells[row][column] == WIDE && (column == 0 || matches!(self.cells[row][column - 1], WIDE | BLANK)) {
                self.cells[row][column] = BLANK;
            }
        }
    }

    fn put(&mut self, c: char, damage: &mut impl FnMut(Damage)) {
        let width = script::cells(c);
        // A mark, a joiner: with the character before it, in its cell.
        if width == 0 {
            let (column, row) = (self.last.0 as usize, self.last.1 as usize);
            if self.last.0 != NOWHERE && column < self.columns && row < self.rows {
                self.add_mark(column, row, c);
                damage(Damage::Cell { column, row, character: self.at(column, row) });
                return;
            }
            // Nothing to go with: a cell of its own.
        }
        // Where the line ends (k269-margins-1): one past the right margin
        // for a cursor inside the margins - or about to wrap at it - else
        // the screen's edge.
        let (left, right) = self.margins();
        let pending = self.modes & MARGIN_WRAP != 0;
        self.modes &= !MARGIN_WRAP;
        let edge = if self.column <= right || pending { right + 1 } else { self.columns };
        // Where a wrap goes on: the left margin's column, at the margin.
        let start = if edge == right + 1 { left } else { 0 };
        // Not wrapping (7): the last column written over.
        if self.modes & NO_WRAP != 0 {
            self.column = self.column.min(edge.saturating_sub(width.max(1)));
        }
        // Where the row's text ends if it wraps here (term-19): before any
        // blanks a wide character leaves when it does not fit.
        let text_end = self.column;
        // A wide character that would not fit: on the next line.
        if width == 2 && self.column + 1 >= edge && edge - start >= 2 && self.modes & NO_WRAP == 0 {
            while self.column < edge {
                self.clear(self.column, self.row);
                self.cells[self.row][self.column] = BLANK;
                self.attrs[self.row][self.column] = self.pen;
                damage(Damage::Cell { column: self.column, row: self.row, character: ' ' });
                self.column += 1;
            }
        }
        if self.column >= edge {
            // Wrap: this row goes on in the next (term-19) - unless the
            // margins are narrower than the screen (k269-margins-1): then
            // the text is a column of the screen, not a line of it, and
            // to the left margin's column of the next row.
            if edge == self.columns && left == 0 {
                self.wrapped[self.row] = (text_end.min(self.columns) + 1) as u32;
            }
            self.column = start;
            self.linefeed(damage);
        }
        let (column, row) = (self.column, self.row);
        // Insert mode (term-25): the rest of the row moves right by the
        // character's cells first, its end off the edge; each moved cell
        // redrawn.
        if self.modes & INSERT != 0 {
            let cells = width.max(1);
            let end = if column <= right { right + 1 } else { self.columns };
            self.insert_blanks(row, column, cells.min(end - column), end);
            for c in column + cells..end {
                damage(Damage::Cell { column: c, row, character: self.at(c, row) });
            }
        }
        self.clear(column, row);
        self.cells[row][column] = c as u32;
        self.attrs[row][column] = self.ink();
        damage(Damage::Cell { column, row, character: c });
        self.column += 1;
        if width == 2 && self.column < self.columns {
            self.clear(self.column, row);
            self.cells[row][self.column] = WIDE;
            self.attrs[row][self.column] = self.ink();
            damage(Damage::Cell { column: self.column, row, character: ' ' });
            self.column += 1;
        }
        // The right margin's column filled, short of the screen's edge
        // (k269-margins-1): the next character wraps to the left margin.
        if self.column == right + 1 && right + 1 < self.columns && column <= right {
            self.modes |= MARGIN_WRAP;
        }
        self.last = (column as u32, row as u32);
    }

    /// A cell about to be written over: its entry freed, and the other
    /// half of a wide character it was part of made blank.
    fn clear(&mut self, column: usize, row: usize) {
        let v = self.cells[row][column];
        self.free(v);
        if v == WIDE && column > 0 {
            let head = self.cells[row][column - 1];
            if head != WIDE {
                self.free(head);
                self.cells[row][column - 1] = BLANK;
            }
        } else if column + 1 < MAX_COLUMNS && self.cells[row][column + 1] == WIDE {
            self.cells[row][column + 1] = BLANK;
        }
    }

    /// `mark` on the character at (column, row).
    fn add_mark(&mut self, column: usize, row: usize, mark: char) {
        let v = self.cells[row][column];
        if v == WIDE {
            return;
        }
        let entry = if v & MARKED != 0 {
            ((v & !MARKED) as usize) % MARK_ENTRIES
        } else {
            let Some(entry) = self.free_entry() else { return };
            self.marks[entry] = [v, 0, 0, 0];
            self.cells[row][column] = MARKED | entry as u32;
            entry
        };
        if let Some(slot) = self.marks[entry][1..].iter_mut().find(|m| **m == 0) {
            *slot = mark as u32;
        }
    }

    /// A free entry of `marks`; if none, the ones no cell holds any more
    /// are freed first.
    fn free_entry(&mut self) -> Option<usize> {
        for pass in 0..2 {
            let start = self.next_entry as usize % MARK_ENTRIES;
            if let Some(found) = (0..MARK_ENTRIES).map(|k| (start + k) % MARK_ENTRIES).find(|&e| self.marks[e][0] == 0) {
                self.next_entry = ((found + 1) % MARK_ENTRIES) as u32;
                return Some(found);
            }
            if pass == 0 {
                self.collect();
            }
        }
        None
    }

    /// Every entry no cell holds, freed (cells hidden by a narrower
    /// grid count: they come back if it widens; so do the main screen's
    /// while the alternate one is shown).
    fn collect(&mut self) {
        let mut used = [false; MARK_ENTRIES];
        let main: &[[u32; MAX_COLUMNS]] = if self.alternate() { &self.main_cells[..] } else { &[] };
        for &v in self.cells.iter().chain(main.iter()).flatten() {
            if v & MARKED != 0 && v != WIDE {
                used[((v & !MARKED) as usize) % MARK_ENTRIES] = true;
            }
        }
        for (entry, used) in self.marks.iter_mut().zip(used) {
            if !used {
                *entry = [0; 1 + MARKS_EACH];
            }
        }
    }

    /// A row about to go (scrolled off the top): its entries freed.
    fn free_row(&mut self, row: usize) {
        for column in 0..MAX_COLUMNS {
            self.free(self.cells[row][column]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_text(g: &Grid, row: usize) -> String {
        let (columns, _) = g.size();
        (0..columns).map(|c| g.at(c, row)).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn a_smaller_grid_keeps_the_cursors_line_in_view() {
        let mut g = grid(10, 4);
        write(&mut g, "one\ntwo\nthree\nfour");
        g.resize(3, 2);
        assert_eq!(g.size(), (3, 2));
        // Wrapped again (term-19): "four" is "fou" and "r", the cursor
        // after the r; what no longer fits above went into the history.
        assert_eq!((row_text(&g, 0), row_text(&g, 1)), ("fou".into(), "r".into()));
        assert_eq!(g.cursor(), (1, 1));
        assert_eq!(g.history_len(), 4, "one, two, thr, ee: nothing lost");
        // Writing goes on at the cursor.
        write(&mut g, "x");
        assert_eq!(row_text(&g, 1), "rx");
    }

    #[test]
    fn a_bigger_grid_joins_what_it_had_wrapped() {
        let mut g = grid(10, 2);
        write(&mut g, "abcdefghij");
        g.resize(4, 2);
        // term-19: wrapped at 4, the first row into the history.
        assert_eq!((row_text(&g, 0), row_text(&g, 1)), ("efgh".into(), "ij".into()));
        assert_eq!(g.cursor(), (2, 1));
        g.resize(10, 4);
        // Joined again, from the history too; the cursor at the edge,
        // about to wrap, as before.
        assert_eq!(row_text(&g, 0), "abcdefghij");
        assert_eq!((row_text(&g, 2), row_text(&g, 3)), (String::new(), String::new()));
        assert_eq!(g.history_len(), 0);
        assert_eq!(g.cursor(), (10, 0));
        assert_eq!(g.size(), (10, 4));
        // Clamped, as `new`.
        g.resize(0, 10_000);
        assert_eq!(g.size(), (1, MAX_ROWS));
    }

    #[test]
    fn a_grid_left_behind_is_carried_on_with() {
        let mut g = grid(20, 4);
        write(&mut g, "one\ntwo\nthr");
        assert!(g.adopt(20, 4));
        assert_eq!((row_text(&g, 0), row_text(&g, 1), row_text(&g, 2)), ("one".into(), "two".into(), "thr".into()));
        assert_eq!(g.rows_used(), 3);
        // ... exactly where it was.
        write(&mut g, "ee");
        assert_eq!(row_text(&g, 2), "three");
        // A cursor past the last column is one about to wrap: still sound.
        let mut g = grid(3, 2);
        write(&mut g, "abc");
        assert!(g.adopt(3, 2));
        write(&mut g, "d");
        assert_eq!(row_text(&g, 1), "d");
    }

    #[test]
    fn a_grid_that_cannot_be_trusted_is_refused() {
        let good = || {
            let mut g = grid(20, 4);
            write(&mut g, "text");
            g
        };
        // Another size: the screen is not the one it was written for.
        assert!(!good().adopt(21, 4));
        assert!(!good().adopt(20, 5));
        // Each field that `write` indexes with, out of range.
        let mut g = good();
        g.column = 21;
        assert!(!g.adopt(20, 4));
        let mut g = good();
        g.row = 4;
        assert!(!g.adopt(20, 4));
        let mut g = good();
        g.continuation = 4;
        assert!(!g.adopt(20, 4));
        // Sizes no grid has, even if asked for.
        let mut g = good();
        (g.columns, g.rows) = (MAX_COLUMNS + 1, 4);
        assert!(!g.adopt(MAX_COLUMNS + 1, 4));
        let mut g = good();
        (g.columns, g.rows) = (0, 4);
        assert!(!g.adopt(0, 4));
        // Memory that was never a grid: all zeros, all ones.
        for fill in [0u8, 0xFF] {
            let mut g = good();
            // SAFETY: every field of Grid is a plain integer; any bytes are a value.
            unsafe { core::ptr::write_bytes(&mut *g as *mut Grid as *mut u8, fill, core::mem::size_of::<Grid>()) };
            assert!(!g.adopt(20, 4), "filled with {fill:#x}");
        }
    }

    #[test]
    fn cells_that_hold_no_character_become_spaces() {
        let mut g = grid(20, 4);
        write(&mut g, "abc");
        g.cells[0][1] = 0;
        g.cells[3][19] = 0x90;
        g.cells[3][18] = 0xD800; // a surrogate: no character
        g.cells[3][17] = 0x11_0000; // past Unicode
        g.cells[3][16] = 'Ж' as u32;
        assert!(g.adopt(20, 4));
        assert_eq!(row_text(&g, 0), "a c");
        assert_eq!(g.at(19, 3), ' ');
        assert_eq!((g.at(18, 3), g.at(17, 3), g.at(16, 3)), (' ', ' ', 'Ж'));
    }

    /// A grid on the heap: with its history it is over a megabyte, more
    /// than a test thread's stack has room for (a few at once).
    fn grid(columns: usize, rows: usize) -> Box<Grid> {
        // SAFETY: every field of Grid is a plain integer: all zeros is a
        // value (`Grid::zeroed`), made a grid by `reset`.
        let mut g = unsafe { Box::<Grid>::new_zeroed().assume_init() };
        g.reset(columns, rows);
        g
    }

    fn write(g: &mut Grid, s: &str) -> Vec<Damage> {
        let mut damage = Vec::new();
        g.write_all(s.as_bytes(), &mut |d| damage.push(d));
        damage
    }

    fn replies(g: &mut Grid) -> Vec<u8> {
        let mut out = [0u8; REPLIES_MAX];
        let n = g.take_replies(&mut out);
        out[..n].to_vec()
    }

    #[test]
    fn links_are_kept_with_their_cells_and_shown_underlined() {
        let mut g = grid(20, 3);
        write(&mut g, "a\x1b]8;;/docs/x.md\x1b\\\x1b[32mdoc\x1b]8;;\x1b\\ b");
        let link = |g: &Grid, back: usize, column: usize, row: usize| g.shown_link(back, column, row).map(|l| (std::string::String::from(l.address), l.whole));
        assert_eq!(link(&g, 0, 0, 0), None);
        for column in 1..=3 {
            assert_eq!(link(&g, 0, column, 0), Some(("/docs/x.md".into(), true)));
            // Drawn in its colour, underlined.
            assert_eq!(g.foreground(g.attr(column, 0)), Colour::Index(2));
            assert!(g.attr(column, 0).0 & UNDERLINE != 0);
        }
        assert_eq!(link(&g, 0, 5, 0), None);
        assert!(g.attr(5, 0).0 & UNDERLINE == 0);
        // Written over: plain again.
        write(&mut g, "\r\x1b[0mxy");
        assert_eq!(link(&g, 0, 1, 0), None);
        assert_eq!(link(&g, 0, 2, 0), Some(("/docs/x.md".into(), true)));
        // Kept as it scrolls into the history.
        write(&mut g, "\r\n\r\n\r\n");
        assert_eq!(link(&g, 1, 2, 0), Some(("/docs/x.md".into(), true)));
        assert!(g.shown(1, 2, 0).1 .0 & UNDERLINE != 0);
        // A colour changed within a link: the same address.
        write(&mut g, "\x1b]8;id=1;/a\x07p\x1b[31mq\x1b]8;;\x07");
        let row = g.cursor().1;
        assert_eq!(link(&g, 0, 0, row), Some(("/a".into(), true)));
        assert_eq!(link(&g, 0, 1, row), Some(("/a".into(), true)));
        assert_eq!(g.foreground(g.attr(1, row)), Colour::Index(1));
        assert_eq!(g.foreground(g.attr(0, row)), Colour::Default);
    }

    #[test]
    fn a_link_s_address_is_cleaned_cut_and_then_never_whole() {
        let mut g = grid(20, 3);
        let link = |g: &Grid, column: usize| g.shown_link(0, column, 0).map(|l| (std::string::String::from(l.address), l.whole));
        // Bidi and control characters taken out: shown, not whole.
        write(&mut g, "\x1b]8;;/a\u{202E}gpj.exe\x07x\x1b]8;;\x07");
        assert_eq!(link(&g, 0), Some(("/agpj.exe".into(), false)));
        // Not UTF-8.
        write(&mut g, "\r");
        for &byte in b"\x1b]8;;/a\xffb\x07y\x1b]8;;\x07" {
            g.write(byte, &mut |_| {});
        }
        assert_eq!(link(&g, 0), Some(("/ab".into(), false)));
        // Too long: cut, not whole; one that fits is whole.
        let long = std::format!("/{}", "a".repeat(LINK_BYTES));
        write(&mut g, &std::format!("\r\x1b]8;;{long}\x07z\x1b]8;;\x07"));
        let (address, whole) = link(&g, 0).unwrap();
        assert_eq!((address.len(), whole), (LINK_BYTES, false));
        let fits = std::format!("/{}", "a".repeat(LINK_BYTES - 1));
        write(&mut g, &std::format!("\r\x1b]8;;{fits}\x07z\x1b]8;;\x07"));
        assert_eq!(link(&g, 0), Some((fits, true)));
    }

    #[test]
    fn a_forgotten_link_s_cells_are_plain_never_another_s() {
        let mut g = grid(80, 3);
        write(&mut g, "\x1b[33m\x1b]8;;/first\x07F\x1b]8;;\x07\x1b[0m");
        // LINKS more links, each another address: the first's entry is
        // taken again, and its cell is plain text in its colour.
        for n in 0..LINKS {
            write(&mut g, &std::format!("\x1b]8;;/l{n}\x07\x1b]8;;\x07"));
        }
        assert_eq!(g.shown_link(0, 0, 0), None);
        assert_eq!(g.foreground(g.attr(0, 0)), Colour::Index(3));
        assert!(g.attr(0, 0).0 & UNDERLINE == 0);
        // The same address again takes the entry it has.
        write(&mut g, "\x1b]8;;/l5\x07A\x1b]8;;\x07\x1b]8;;/l5\x07B\x1b]8;;\x07");
        assert_eq!(g.attrs[0][1], g.attrs[0][2]);
        assert!(g.attrs[0][1] & LINK != 0);
        // A reset forgets them all; a link left open ends with a crash.
        write(&mut g, "\x1b]8;;/open\x07");
        assert!(g.adopt(80, 3));
        write(&mut g, "C");
        assert_eq!(g.shown_link(0, 3, 0), None);
        assert!(g.shown_link(0, 1, 0).is_some(), "kept across a crash");
        g.reset(80, 3);
        write(&mut g, "D");
        assert_eq!(g.shown_link(0, 0, 0), None);
    }

    #[test]
    fn a_program_s_directory_is_taken_only_as_this_machine_s_path() {
        let mut g = grid(20, 5);
        assert_eq!(g.take_directory(), None);
        write(&mut g, "\x1b]7;file:///home/a%20b\x07");
        assert_eq!(g.take_directory(), Some(&b"/home/a b"[..]));
        assert_eq!(g.take_directory(), None, "taken once");
        write(&mut g, "\x1b]7;file://localhost/etc\x1b\\");
        assert_eq!(g.take_directory(), Some(&b"/etc"[..]));
        // Not this machine's, not an address, not a path, a bad escape,
        // a NUL, too long: nothing.
        let long = std::format!("\x1b]7;file:///{}\x07", "a".repeat(DIRECTORY_BYTES));
        for said in ["\x1b]7;file://elsewhere/etc\x07", "\x1b]7;/etc\x07", "\x1b]7;file://\x07", "\x1b]7;file:///a%2\x07", "\x1b]7;file:///a%zz\x07", "\x1b]7;file:///a%00b\x07", long.as_str()] {
            write(&mut g, said);
            assert_eq!(g.take_directory(), None, "{said:?}");
        }
        // Control characters decode, for the terminal's check to refuse
        // (abi::stream::directory_of): the grid does not judge them.
        write(&mut g, "\x1b]7;file:///a%0Ab\x07");
        assert_eq!(g.take_directory(), Some(&b"/a\nb"[..]));
    }

    #[test]
    fn colours_asked_are_told_in_a_fixed_form_only() {
        let mut g = grid(20, 5);
        // The terminal has not said its colours: not answered.
        write(&mut g, "\x1b]11;?\x07");
        assert!(replies(&mut g).is_empty());
        g.set_default_colours((0xE0, 0xE8, 0xF0), (0x10, 0x18, 0x30));
        write(&mut g, "\x1b]11;?\x07\x1b]10;?\x1b\\");
        assert_eq!(replies(&mut g), b"\x1b]11;rgb:1010/1818/3030\x1b\\\x1b]10;rgb:e0e0/e8e8/f0f0\x1b\\");
        // A palette entry; its number written, not echoed ("001" is 1).
        write(&mut g, "\x1b]4;001;?;9;?\x07");
        assert_eq!(replies(&mut g), b"\x1b]4;1;rgb:cdcd/0000/0000\x1b\\\x1b]4;9;rgb:ffff/0000/0000\x1b\\");
        // Setting is not done, nor answered; nor anything but a bare "?".
        for asked in [
            "\x1b]10;rgb:ff/00/00\x07",
            "\x1b]11;?;\x1b[31mrm -rf /\r\x07",
            "\x1b]11;?rm -rf /\r\x07",
            "\x1b]4;1;?x\x07",
            "\x1b]4;1x;?\x07",
            "\x1b]4;256;?\x07",
            "\x1b]4;;?\x07",
            "\x1b]12;?\x07",
        ] {
            write(&mut g, asked);
            assert!(replies(&mut g).is_empty(), "{asked:?} was answered");
        }
        // Whatever is asked, an answer holds only the fixed form's bytes.
        write(&mut g, "\x1b]4;1;?;2;?;3;?;4;?;5;?;6;?\x07\x1b]11;?\x07");
        let answered = replies(&mut g);
        assert!(!answered.is_empty());
        assert!(answered.iter().all(|&b| b == 0x1b || b"]0123456789;rgb:/abcdef\\".contains(&b)), "{answered:?}");
        // The text and background as the terminal says them now.
        g.set_default_colours((0x20, 0x28, 0x38), (0xF4, 0xF6, 0xFA));
        write(&mut g, "\x1b]11;?\x07");
        assert_eq!(replies(&mut g), b"\x1b]11;rgb:f4f4/f6f6/fafa\x1b\\");
    }

    #[test]
    fn mouse_reports_are_asked_for_and_encoded() {
        let mut g = grid(20, 5);
        assert_eq!(g.mouse(), None);
        write(&mut g, "\x1b[?1000h");
        assert_eq!(g.mouse(), Some(Mouse { drag: false, motion: false, sgr: false }));
        write(&mut g, "\x1b[?1002h\x1b[?1006h");
        assert_eq!(g.mouse(), Some(Mouse { drag: true, motion: false, sgr: true }));
        // Kept through a grid taken over, as the other modes are.
        assert!(g.adopt(20, 5));
        assert_eq!(g.mouse(), Some(Mouse { drag: true, motion: false, sgr: true }));
        write(&mut g, "\x1b[?1002l\x1b[?1006l");
        assert_eq!(g.mouse(), None);
        let encode = |mouse: Mouse, report, column, row| {
            let mut out = [0u8; 32];
            let n = mouse.encode(report, column, row, &mut out);
            out[..n].to_vec()
        };
        let old = Mouse { drag: false, motion: false, sgr: false };
        // xterm's first form: 32 + button, 32 + column + 1, 32 + row + 1.
        assert_eq!(encode(old, Report::Press(0), 0, 0), b"\x1b[M !!");
        assert_eq!(encode(old, Report::Release(2), 9, 4), b"\x1b[M#*%");
        assert_eq!(encode(old, Report::Drag(0), 1, 1), b"", "no drags asked for");
        assert_eq!(encode(old, Report::Wheel { up: true }, 0, 0), b"\x1b[M`!!");
        assert_eq!(encode(old, Report::Press(0), 223, 0), b"", "past what a byte can say");
        let sgr = Mouse { drag: true, motion: false, sgr: true };
        assert_eq!(encode(sgr, Report::Press(0), 0, 0), b"\x1b[<0;1;1M");
        assert_eq!(encode(sgr, Report::Release(2), 299, 4), b"\x1b[<2;300;5m");
        assert_eq!(encode(sgr, Report::Drag(0), 11, 2), b"\x1b[<32;12;3M");
        assert_eq!(encode(sgr, Report::Wheel { up: false }, 4, 0), b"\x1b[<65;5;1M");
    }

    #[test]
    fn reports_and_modes_of_term_6() {
        let mut g = Grid::new(20, 5);
        let mut out = [0u8; REPLIES_MAX];
        // Nothing asked, nothing to answer.
        assert_eq!(g.take_replies(&mut out), 0);
        // The cursor's place (rows and columns from 1), the state, what
        // the terminal is, its second answer - in the order asked.
        write(&mut g, "ab\r\n   x\x1b[6n\x1b[5n\x1b[c\x1b[0c\x1b[>c");
        let n = g.take_replies(&mut out);
        assert_eq!(&out[..n], b"\x1b[2;5R\x1b[0n\x1b[?1;2c\x1b[?1;2c\x1b[>1;10;0c");
        // Taken: none left; reports with other numbers are not answered.
        assert_eq!(g.take_replies(&mut out), 0);
        write(&mut g, "\x1b[7n\x1b[1c\x1b[>1c");
        assert_eq!(g.take_replies(&mut out), 0);
        // Far down and right: more than one digit each.
        let mut big = Grid::new(120, 40);
        write(&mut big, "\x1b[33;101H\x1b[6n");
        let n = big.take_replies(&mut out);
        assert_eq!(&out[..n], b"\x1b[33;101R");
        // A program asking without end loses answers, never more memory.
        for _ in 0..100 {
            write(&mut g, "\x1b[6n");
        }
        let n = g.take_replies(&mut out);
        assert!(n <= REPLIES_MAX && n.is_multiple_of(6), "whole answers only: {n}");
        // The modes: set, said, reset.
        assert!(!g.cursor_keys_application() && !g.keypad_application() && !g.bracketed_paste() && !g.focus_reports());
        write(&mut g, "\x1b[?1h\x1b=\x1b[?2004h\x1b[?1004h");
        assert!(g.cursor_keys_application() && g.keypad_application() && g.bracketed_paste() && g.focus_reports());
        write(&mut g, "\x1b[?1l\x1b>\x1b[?2004l\x1b[?1004l");
        assert!(!g.cursor_keys_application() && !g.keypad_application() && !g.bracketed_paste() && !g.focus_reports());
        // Any motion (1003): one tracking mode at a time.
        write(&mut g, "\x1b[?1003h\x1b[?1006h");
        let mouse = g.mouse().expect("1003 is a tracking mode");
        assert!(mouse.motion && mouse.drag && mouse.sgr);
        let mut bytes = [0u8; 32];
        let n = mouse.encode(Report::Motion, 4, 2, &mut bytes);
        assert_eq!(&bytes[..n], b"\x1b[<35;5;3M");
        write(&mut g, "\x1b[?1000h");
        assert_eq!(g.mouse(), Some(Mouse { drag: false, motion: false, sgr: true }));
        assert_eq!(g.mouse().unwrap().encode(Report::Motion, 4, 2, &mut bytes), 0, "no plain moves under 1000");
        write(&mut g, "\x1b[?1003h\x1b[?1003l");
        assert_eq!(g.mouse(), None);
        // A full reset ends them all.
        write(&mut g, "\x1b[?2004h\x1bc");
        assert!(!g.bracketed_paste());
    }

    #[test]
    fn twenty_four_bit_colours_of_term_7() {
        let mut g = Grid::new(80, 24);
        let rgb = |g: &Grid, column: usize, row: usize| (g.foreground(g.attr(column, row)), g.background(g.attr(column, row)));
        // Exact, both colours; the same colour twice takes one slot.
        write(&mut g, "\x1b[38;2;12;34;56;48;2;200;100;7mab");
        assert_eq!(rgb(&g, 0, 0), (Colour::Rgb(12, 34, 56), Colour::Rgb(200, 100, 7)));
        assert_eq!(g.attr(0, 0), g.attr(1, 0));
        assert_eq!(g.direct.iter().filter(|&&w| w != 0).count(), 2);
        // One of the 256 (the cube's 95,135,175 is 16 + 36 + 12 + 3) takes
        // no slot.
        write(&mut g, "\x1b[0;38;2;95;135;175mc");
        assert_eq!(rgb(&g, 2, 0).0, Colour::Index(67));
        assert_eq!(g.direct.iter().filter(|&&w| w != 0).count(), 2);
        // A reset grid has no slots; one of another layout is not adopted.
        g.reset(80, 24);
        assert!(g.direct.iter().all(|&w| w == 0));
        assert!(g.adopt(80, 24));
        g.layout = 1;
        assert!(!g.adopt(80, 24), "another layout is not taken for this one");
        // Any word in a slot is a colour.
        g.direct = [u32::MAX; DIRECT_COLOURS];
        let _ = (g.foreground(Attr(DIRECT | 5)), g.background(Attr(u32::MAX)));
    }

    #[test]
    #[cfg_attr(miri, ignore)] // 40000 colours: more than an hour there (night-b19, run 3)
    fn more_colours_than_slots_of_term_7() {
        // A gradient over many screens: every colour exact while it is in
        // sight - slots of colours scrolled away and gone from the history
        // are freed and taken again.
        let mut g = Grid::new(80, 24);
        for n in 0..40_000u32 {
            let (r, gr, b) = ((n >> 8) as u8, n as u8, (n * 7) as u8);
            write(&mut g, &format!("\x1b[38;2;{r};{gr};{b}mx"));
            let (column, row) = g.cursor();
            let (column, row) = if column == 0 { (79, row.saturating_sub(1)) } else { (column - 1, row) };
            let colour = g.foreground(g.attr(column, row));
            let exact = colour == Colour::Rgb(r, gr, b);
            let cube = matches!(colour, Colour::Index(16..=255));
            assert!(exact || cube, "colour {n}: {colour:?}");
        }
        // The screen keeps its colours exactly: the history gave its up
        // (the nearest of the 256) when the slots ran short.
        for row in 0..24 {
            for column in 0..80 {
                assert!(matches!(g.foreground(g.attr(column, row)), Colour::Rgb(..)), "cell {column},{row} not exact");
            }
        }
        let oldest = g.history.len();
        assert!(oldest >= 400);
        // Every cell of the history its own colour or the nearest of the
        // 256 to it - never another's (k270-scrollback-1: a row's looks
        // are its first and its changes', each counted and changed).
        let lines = 40_000 / 80;
        assert_eq!(oldest + 24, lines);
        for back in 1..=oldest {
            for column in 0..80 {
                let n = ((lines - 24 - back) * 80 + column) as u32;
                let (r, gr, b) = ((n >> 8) as u8, n as u8, (n * 7) as u8);
                let colour = g.foreground(Attr(g.history.cell(back, column).1));
                assert!(colour == Colour::Rgb(r, gr, b) || colour == Colour::Index(nearest(r, gr, b)), "history row {back}, cell {column}: {colour:?} for {n}");
            }
        }
        assert!(matches!(g.foreground(Attr(g.history.cell(oldest, 0).1)), Colour::Index(16..=255)), "the oldest history line kept close");
        assert!(matches!(g.foreground(Attr(g.history.cell(1, 79).1)), Colour::Rgb(..)), "the newest kept exactly");
        // A reset grid has no slots.
        g.reset(80, 24);
        assert!(g.direct.iter().all(|&w| w == 0));
        assert!(g.adopt(80, 24));
        // The slots change, and the terminal is told to draw again.
        let mut g = Grid::new(10, 2);
        let before = g.colours_generation();
        for n in 0..(DIRECT_COLOURS as u32 + 10) {
            write(&mut g, &format!("\x1b[2J\x1b[3J\x1b[38;2;{};{};{}mx", n >> 8, n & 255, 1));
        }
        assert_ne!(g.colours_generation(), before);
    }

    #[test]
    #[cfg_attr(miri, ignore)] // 40000 colours: too slow there
    fn a_gradient_in_lines_gives_its_colours_up_close() {
        // k270-scrollback-1: as more_colours_than_slots_of_term_7, but in
        // lines of 79 cells, each ended: no row goes on from another, so
        // each row's first look is its own word (a row that goes on keeps
        // its first cell's change as a change). Every cell of the history
        // keeps its colour or the nearest of the 256, never another's.
        let mut g = Grid::new(80, 24);
        for n in 0..40_000u32 {
            let (r, gr, b) = ((n >> 8) as u8, n as u8, (n * 7) as u8);
            write(&mut g, &format!("\x1b[38;2;{r};{gr};{b}mx"));
            if n % 79 == 78 {
                write(&mut g, "\r\n");
            }
        }
        let (_, row) = g.cursor();
        let lines = 40_000 / 79;
        let kept = g.history.len();
        assert_eq!(kept + row, lines);
        let mut given_up = 0;
        for back in 1..=kept {
            for column in 0..79 {
                let n = ((kept - back) * 79 + column) as u32;
                let (r, gr, b) = ((n >> 8) as u8, n as u8, (n * 7) as u8);
                let colour = g.foreground(Attr(g.history.cell(back, column).1));
                given_up += usize::from(colour != Colour::Rgb(r, gr, b));
                assert!(colour == Colour::Rgb(r, gr, b) || colour == Colour::Index(nearest(r, gr, b)), "history row {back}, cell {column}: {colour:?} for {n}");
            }
        }
        assert!(given_up > 0, "the history gave colours up");
    }

    #[test]
    fn every_match_on_a_line_term_10() {
        let mut g = grid(12, 3);
        write(&mut g, "Aa aaa\r\nno");
        let needle: Vec<char> = "aa".chars().collect();
        let mut at = Vec::new();
        g.matches_on(&needle, g.lines() - 3, |c, _, _| at.push(c));
        assert_eq!(at, [0, 3, 4], "any case, overlapping");
        at.clear();
        g.matches_on(&needle, g.lines() - 2, |c, _, _| at.push(c));
        assert!(at.is_empty());
        g.matches_on(&needle, 99, |c, _, _| at.push(c));
        g.matches_on(&[], 0, |c, _, _| at.push(c));
        assert!(at.is_empty(), "no line, no needle: nothing");
    }

    #[test]
    fn a_search_finds_text_in_the_history_and_on_the_screen() {
        let mut g = grid(10, 3);
        // Five lines on a screen of three: two go into the history.
        write(&mut g, "apple\nBanana\ncherry\napple pie\nend");
        assert_eq!(g.lines(), 2 + 3);
        assert_eq!((0..6).map(|c| g.line_at(1, c)).collect::<String>(), "Banana");
        assert_eq!(g.line_at(4, 0), 'e');
        assert_eq!((g.line_at(5, 0), g.line_at(0, 10)), (' ', ' '));
        let needle: Vec<char> = "APPLE".chars().collect();
        // From the very end towards the oldest: the newest one first.
        let first = g.find(&needle, (usize::MAX, 0), true);
        assert_eq!(first, Some((3, 0)));
        let second = g.find(&needle, first.unwrap(), true);
        assert_eq!(second, Some((0, 0)));
        // None older: no wrapping round.
        assert_eq!(g.find(&needle, second.unwrap(), true), None);
        // And back towards the newest.
        assert_eq!(g.find(&needle, (0, 0), false), Some((3, 0)));
        assert_eq!(g.find(&needle, (3, 0), false), None);
        // Several on a line, from the right.
        let mut g = grid(12, 2);
        write(&mut g, "ab ab ab");
        let ab: Vec<char> = "ab".chars().collect();
        assert_eq!(g.find(&ab, (usize::MAX, 0), true), Some((0, 6)));
        assert_eq!(g.find(&ab, (0, 6), true), Some((0, 3)));
        // Nothing, or more than a line that ends, is never found.
        assert_eq!(g.find(&[], (0, 0), false), None);
        assert_eq!(g.find(&['x'; 13], (0, 0), false), None);
    }

    #[test]
    fn a_search_matches_every_scripts_letters_whatever_their_case() {
        // k274-fold-1: Unicode's simple case folding, not ASCII's alone.
        let mut g = grid(40, 4);
        write(&mut g, "ΟΔΥΣΣΕΥΣ Привет Straße\r\nKelvin ſun ǅemal Ꭰ\r\nİstanbul");
        let find = |g: &Grid, text: &str| g.find(&text.chars().collect::<Vec<_>>(), (usize::MAX, 0), true);
        assert_eq!(find(&g, "οδυσσευς"), Some((0, 0)), "Greek, the final sigma too");
        assert_eq!(find(&g, "ПРИВЕТ"), Some((0, 9)), "Cyrillic");
        assert_eq!(find(&g, "STRASSE"), Some((0, 16)), "ß is ss (small-term-1: full case folding)");
        assert_eq!(find(&g, "STRAẞE"), Some((0, 16)), "capital sharp s folds to ß");
        assert_eq!(find(&g, "\u{212A}ELVIN"), Some((1, 0)), "the Kelvin sign is a K");
        assert_eq!(find(&g, "SUN"), Some((1, 7)), "the long s is an s");
        assert_eq!(fold('\u{B5}'), fold('Μ'), "the micro sign is a mu");
        assert_eq!(find(&g, "ǄEMAL"), Some((1, 11)), "a titlecase digraph");
        assert_eq!(find(&g, "ꭰ"), Some((1, 17)), "Cherokee's small letters fold to its capitals");
        assert_eq!(find(&g, "istanbul"), None, "İ folds to i and a dot above: not i alone");
        assert_eq!(find(&g, "İSTANBUL"), Some((2, 0)));
        // Every character folds to one that folds to itself: the fold is
        // stable, so either side of a comparison may be folded first.
        for c in (0..0x3_0000u32).filter_map(char::from_u32) {
            assert_eq!(fold(fold(c)), fold(c), "{c:?} ({:#x})", u32::from(c));
        }
        // The count (term-find-count-1) agrees with the search.
        assert_eq!(g.count(&"σ".chars().collect::<Vec<_>>(), None, 100).total, 3);
    }

    #[test]
    fn a_search_folds_a_letter_to_several_and_compares_marks() {
        // small-term-1 (K274): full case folding - a match may cover
        // fewer or more cells than the needle's characters - and a
        // needle's marks compared with a cell's.
        let mut g = grid(40, 4);
        write(&mut g, "Straße STRASSE ﬁle\r\ncafe\u{301} cafe e\u{301}\u{302} ǰ\r\nŉ x");
        let find = |g: &Grid, text: &str| g.find(&text.chars().collect::<Vec<_>>(), (usize::MAX, 0), true);
        let every = |g: &Grid, text: &str| {
            let needle: Vec<char> = text.chars().collect();
            let mut all = Vec::new();
            let mut from = (0, usize::MAX);
            while let Some(found) = g.find(&needle, from, false) {
                all.push((found, g.match_cells(&needle, found.0, found.1)));
                from = found;
            }
            all
        };
        assert_eq!(every(&g, "strasse"), [((0, 0), 6), ((0, 7), 7)], "ß and SS alike, ß one cell");
        assert_eq!(every(&g, "straß"), [((0, 0), 5), ((0, 7), 6)], "ß finds SS: two cells");
        assert_eq!(every(&g, "ẞ"), [((0, 4), 1), ((0, 11), 2)], "capital sharp s");
        assert_eq!(every(&g, "s"), [((0, 0), 1), ((0, 7), 1), ((0, 11), 1), ((0, 12), 1)], "never half of ß");
        assert_eq!(every(&g, "file"), [((0, 15), 3)], "the fi ligature is f and i");
        assert_eq!(find(&g, "ﬁ"), Some((0, 15)));
        assert_eq!(find(&g, "f"), Some((1, 7)), "not half of the ligature: the f of cafe");
        assert_eq!(find(&g, "\u{2BC}N"), Some((2, 0)), "ŉ is ʼn");
        assert_eq!(find(&g, "J\u{30C}"), None, "ǰ folds to j and a caron, but a typed caron is a mark: a cell's");
        // Marks: a needle's character with marks finds only a cell with them.
        assert_eq!(every(&g, "cafe\u{301}"), [((1, 0), 4)], "the marked e only");
        assert_eq!(every(&g, "cafe"), [((1, 0), 4), ((1, 5), 4)], "unmarked: the base, as before");
        assert_eq!(every(&g, "CAFÉ").len(), 0, "a precomposed é is not e and a mark (no normalising)");
        assert_eq!(every(&g, "e\u{301}"), [((1, 3), 1)], "the cell with one mark, not the one with two");
        assert_eq!(every(&g, "e\u{301}\u{302}"), [((1, 10), 1)], "both, in order");
        assert_eq!(every(&g, "e\u{302}\u{301}").len(), 0, "the other order");
        assert_eq!(every(&g, "\u{301}").len(), 0, "a mark alone is a character: no cell is one");
        // The count agrees.
        assert_eq!(g.count(&"ss".chars().collect::<Vec<_>>(), None, 100).total, 2, "ß and SS");
        // A marked character starts and ends on a cell's edge.
        let mut g = grid(10, 3);
        write(&mut g, "\u{DF}\u{301}\r\nffiff\r\n");
        assert_eq!(every(&g, "\u{DF}\u{301}"), [((0, 0), 1)]);
        assert_eq!(every(&g, "SS\u{301}").len(), 0, "the marked S would start half way through ß");
        assert_eq!(every(&g, "ẞ\u{301}").len(), 1, "the capital, marked");
        assert_eq!(every(&g, "s\u{301}s").len(), 0, "the mark wanted half way through ß");
        assert_eq!(every(&g, "s\u{301}").len(), 0);
        // A match begun far up a wrapped line (two ligatures, six cells,
        // five of them on the line above) is shown on the line below.
        let mut g = grid(5, 3);
        write(&mut g, "ffiffi");
        let mut on = Vec::new();
        g.matches_on(&['\u{FB03}', '\u{FB03}'], 1, |start, end, above| on.push((start, end, above)));
        assert_eq!(on, [(0, 1, true)]);
        // Wide characters: two cells each, so three of them begun four
        // cells up are shown on the line below too.
        let mut g = grid(5, 3);
        write(&mut g, "x\u{4E2D}\u{4E2D}\u{4E2D}");
        let mut on = Vec::new();
        g.matches_on(&['\u{4E2D}'; 3], 1, |start, end, above| on.push((start, end, above)));
        assert_eq!(on, [(0, 2, true)]);
        // The table: sorted, and each folding stable.
        assert!(FULL_FOLD.windows(2).all(|w| w[0].0 < w[1].0));
        for (from, to) in FULL_FOLD {
            assert_eq!(Folded::of(from).len(), if to[2] == '\0' { 2 } else { 3 });
            for c in to.into_iter().filter(|&c| c != '\0') {
                assert_eq!(Folded::of(c).collect::<Vec<_>>(), [c], "{from:?}: {c:?} folds to itself");
            }
        }
    }

    /// K274: a long line the width wrapped is searched as one - from the
    /// history into the screen and between the screen's rows - but a
    /// match never runs across a line's real end.
    #[test]
    fn a_search_steps_over_a_wide_characters_second_cell() {
        // term-26 (K274): "日本" covers four cells; it is found, and the
        // match covers all four.
        let mut g = grid(20, 2);
        write(&mut g, "x日本y");
        let chars = |t: &str| t.chars().collect::<Vec<char>>();
        let wide = chars("日本");
        let line = g.lines() - 2;
        assert_eq!(g.find(&wide, (0, usize::MAX), false), Some((line, 1)));
        assert_eq!(g.match_cells(&wide, line, 1), 4);
        assert_eq!(g.match_end(line, 1, g.match_cells(&wide, line, 1)), (line, 4));
        assert_eq!(g.find(&chars("本Y"), (0, usize::MAX), false), Some((line, 3)), "a wide one then a narrow one");
        assert_eq!(g.find(&chars("x日"), (0, usize::MAX), false), Some((line, 0)));
        // A second cell is no space: "日 " is not there, and no match
        // starts inside a character.
        assert_eq!(g.find(&chars("日 "), (0, usize::MAX), false), None);
        assert_eq!(g.match_cells(&chars("本"), line, 2), 1, "from a second cell: not found (the count of characters)");
        let mut at = Vec::new();
        g.matches_on(&wide, line, |start, end, above| at.push((start, end, above)));
        assert_eq!(at, vec![(1, 5, false)], "highlighted whole");
        // Across a wrap: on 5 columns "abcd" fills four, and 日 does not
        // fit in the last one, so it starts the next row.
        let mut w = grid(5, 3);
        write(&mut w, "abcd日本");
        let first = w.lines() - 3;
        let dw = chars("d日");
        assert_eq!(w.find(&dw, (0, usize::MAX), false), Some((first, 3)));
        assert_eq!(w.match_end(first, 3, w.match_cells(&dw, first, 3)), (first + 1, 1));
        let mut on_next = Vec::new();
        w.matches_on(&dw, first + 1, |start, end, above| on_next.push((start, end, above)));
        assert_eq!(on_next, vec![(0, 2, true)], "its wide part on the next row, begun above");
    }

    #[test]
    fn a_search_runs_across_a_wrapped_line() {
        let mut g = grid(10, 3);
        // "aaaaaaaa/usr/lib/thing" wraps into three rows; with "one" and
        // "end", five lines on three rows: "one" and the long line's first
        // row go into the history (it marked as going on).
        write(&mut g, "one\r\naaaaaaaa/usr/lib/thing\r\nend");
        assert_eq!(g.lines(), 5);
        assert_eq!(g.history_len(), 2);
        let chars = |t: &str| t.chars().collect::<Vec<char>>();
        // From the history's last line into the screen's first row.
        let usr = chars("/USR/lib");
        assert_eq!(g.find(&usr, (usize::MAX, 0), true), Some((1, 8)));
        assert_eq!(g.find(&usr, (0, 0), false), Some((1, 8)));
        assert_eq!(g.match_end(1, 8, usr.len()), (2, 5), "its last cell on the next line");
        // Between two of the screen's rows.
        let thing = chars("thing");
        assert_eq!(g.find(&thing, (0, usize::MAX), false), Some((2, 7)));
        assert_eq!(g.match_end(2, 7, thing.len()), (3, 1));
        // Longer than the screen is wide, across all three rows.
        let whole = chars("aaaaaaaa/usr/lib/thing");
        assert_eq!(g.find(&whole, (usize::MAX, 0), true), Some((1, 0)));
        assert_eq!(g.match_end(1, 0, whole.len()), (3, 1));
        // Each line's piece, counted where it begins.
        let on = |line: usize, needle: &[char]| {
            let mut at = Vec::new();
            g.matches_on(needle, line, |start, end, above| at.push((start, end, above)));
            at
        };
        assert_eq!(on(1, &usr), [(8, 10, false)]);
        assert_eq!(on(2, &usr), [(0, 6, true)]);
        assert_eq!(on(2, &thing), [(7, 10, false)]);
        assert_eq!(on(3, &thing), [(0, 2, true)]);
        assert_eq!(on(3, &whole), [(0, 2, true)]);
        assert_eq!(on(2, &whole), [(0, 10, true)]);
        // Not across a real end: "one" ends, the long line is the next.
        assert_eq!(g.find(&chars("onea"), (usize::MAX, 0), true), None);
        assert_eq!(g.find(&chars("ngend"), (usize::MAX, 0), true), None);
        assert!(on(4, &chars("gend")).is_empty());
        // Going on from usize::MAX starts at the line's first column.
        assert_eq!(g.find(&chars("one"), (0, usize::MAX), false), Some((0, 0)));
    }

    #[test]
    fn matches_are_counted_across_wraps_and_the_history() {
        // term-find-count-1 (K274): the find bar's "N of M".
        let mut g = grid(10, 3);
        // As `a_search_runs_across_a_wrapped_line`: five lines on three
        // rows, two in the history, the long one wrapped over three rows.
        write(&mut g, "one\r\naaaaaaaa/usr/lib/thing\r\nend");
        let chars = |t: &str| t.chars().collect::<Vec<char>>();
        let count = |g: &Grid, t: &str, at: Option<(usize, usize)>, cap: usize| g.count(&chars(t), at, cap);
        // "/usr/lib" runs from the history into the screen: one match.
        assert_eq!(count(&g, "/usr/lib", Some((1, 8)), 999), Count { place: Some(1), total: 1, more: false });
        // "aa" overlapping, seven times on the history's line; "n" in
        // "one", "thing" and "end" - the history and the screen.
        assert_eq!(count(&g, "aa", None, 999).total, 7);
        assert_eq!(count(&g, "n", None, 999).total, 3);
        // Not across a real end, so nothing; and nothing at all: 0.
        assert_eq!(count(&g, "onea", None, 999), Count::default());
        assert_eq!(count(&g, "zz", Some((0, 0)), 999), Count::default());
        assert_eq!(count(&g, "", None, 999), Count::default(), "an empty query matches nothing");
        // The place, from the newest: what find gives, Enter after Enter
        // (back) and then Down (on).
        let n = chars("n");
        let first = g.find(&n, (usize::MAX, 0), true).unwrap();
        assert_eq!(first, (4, 1), "the newest: end's n");
        assert_eq!(g.count(&n, Some(first), 999).place, Some(1));
        let second = g.find(&n, first, true).unwrap();
        assert_eq!(g.count(&n, Some(second), 999).place, Some(2), "thing's n, across the wrap");
        let third = g.find(&n, second, true).unwrap();
        assert_eq!(g.count(&n, Some(third), 999), Count { place: Some(3), total: 3, more: false }, "one's n, in the history");
        assert_eq!(g.find(&n, third, true), None, "no more back");
        let on = g.find(&n, third, false).unwrap();
        assert_eq!((on, g.count(&n, Some(on), 999).place), (second, Some(2)), "Down: on again");
        // Not a match's place: none.
        assert_eq!(count(&g, "n", Some((0, 0)), 999).place, None);
        // The cap: at most that many counted, and more said; a place past
        // it unknown.
        assert_eq!(count(&g, "aa", Some((1, 6)), 3), Count { place: Some(1), total: 3, more: true });
        assert_eq!(count(&g, "aa", Some((1, 0)), 3), Count { place: None, total: 3, more: true });
        assert_eq!(count(&g, "aa", Some((1, 0)), 7), Count { place: Some(7), total: 7, more: false }, "exactly the cap: no more");
        assert_eq!(count(&g, "aa", None, 0), Count { place: None, total: 0, more: true });
        // A long history: the cap stops the count, the newest counted.
        let mut h = grid(20, 4);
        for n in 0..500 {
            write(&mut h, &format!("x{n}\n"));
        }
        let x = chars("x");
        let last = h.find(&x, (usize::MAX, 0), true).unwrap();
        assert_eq!(h.count(&x, Some(last), 100), Count { place: Some(1), total: 100, more: true });
        // Uncapped: every line kept that starts with x, one each.
        let lines = (0..h.lines()).filter(|&line| h.line_at(line, 0) == 'x').count();
        assert!(lines > 100);
        assert_eq!(h.count(&x, Some(last), usize::MAX), Count { place: Some(1), total: lines, more: false });
    }

    #[test]
    fn the_view_of_a_line_shows_it() {
        let mut g = grid(10, 4);
        for n in 0..20 {
            write(&mut g, &format!("line {n}\n"));
        }
        let history = g.history_len();
        for line in [0, 3, history - 1, history, g.lines() - 1] {
            let (back, row) = g.view_of(line);
            assert!(back <= history && row < 4, "line {line}: back {back} row {row}");
            // The row shows the line.
            let shown: String = (0..10).map(|c| g.shown_at(back, c, row)).collect();
            let wanted: String = (0..10).map(|c| g.line_at(line, c)).collect();
            assert_eq!(shown, wanted, "line {line}");
        }
    }

    #[test]
    fn the_font_has_every_printable_character() {
        // A few glyphs whose shape is easy to state.
        assert_eq!(font::glyph(b' '), &[0; 8], "space is empty");
        assert_eq!(font::glyph(b'|'), &[0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0]);
        assert_eq!(font::glyph(b'-')[3], 0b11111);
        assert_eq!(font::glyph(b'_')[7], 0b11111, "underscore on the bottom row");
        assert!(font::pixel(b'L', 0, 0) && font::pixel(b'L', 4, 6) && !font::pixel(b'L', 4, 0));
        // Every other glyph has some ink, and no two are the same.
        let glyphs: Vec<_> = (0x21..=0x7Eu8).map(font::glyph).collect();
        assert!(glyphs.iter().all(|g| g.iter().any(|&row| row != 0)));
        for (i, a) in glyphs.iter().enumerate() {
            for (j, b) in glyphs.iter().enumerate().skip(i + 1) {
                assert_ne!(a, b, "{:?} and {:?} look the same", (0x21 + i) as u8 as char, (0x21 + j) as u8 as char);
            }
        }
        assert_eq!(font::glyph(0x7F), font::glyph(b'?'), "unprintable shows as ?");
    }

    #[test]
    fn text_flows_and_wraps() {
        let mut g = grid(5, 3);
        let damage = write(&mut g, "ab");
        assert_eq!(
            damage,
            vec![
                Damage::Cell { column: 0, row: 0, character: 'a' },
                Damage::Cell { column: 1, row: 0, character: 'b' }
            ]
        );
        write(&mut g, "cdefg");
        assert_eq!(row_text(&g, 0), "abcde");
        assert_eq!(row_text(&g, 1), "fg", "wrapped at the right edge");
        assert_eq!(g.cursor(), (2, 1));
    }

    #[test]
    fn newline_at_the_bottom_scrolls() {
        let mut g = grid(10, 2);
        write(&mut g, "one\ntwo");
        let damage = write(&mut g, "\nthree");
        assert_eq!(damage[0], Damage::Scrolled);
        assert_eq!(row_text(&g, 0), "two");
        assert_eq!(row_text(&g, 1), "three");
    }

    #[test]
    fn whole_screen_scrolls_are_counted_and_a_region_s_are_not() {
        let mut g = grid(10, 3);
        let start = g.scrolls();
        write(&mut g, "a\nb\nc\nd\ne");
        assert_eq!(g.scrolls().wrapping_sub(start), 2, "two newlines at the bottom");
        // A scrolling region of rows 1-2 (DECSTBM), a newline at its
        // bottom: the screen's top row stays, so not counted.
        write(&mut g, "\x1b[2;3r\x1b[3;1H\n");
        assert_eq!(g.scrolls().wrapping_sub(start), 2);
        // The whole screen again, and CSI S (scroll up) by 2.
        write(&mut g, "\x1b[r\x1b[2S");
        assert_eq!(g.scrolls().wrapping_sub(start), 4);
    }

    #[test]
    fn backspace_moves_and_space_erases() {
        let mut g = grid(10, 2);
        write(&mut g, "abc\x08 \x08");
        assert_eq!(row_text(&g, 0), "ab");
        assert_eq!(g.cursor(), (2, 0));
        write(&mut g, "\x08\x08\x08\x08");
        assert_eq!(g.cursor(), (0, 0), "not past the start of the line");
        write(&mut g, "xy\rZ");
        assert_eq!(row_text(&g, 0), "Zy", "carriage return goes back to column 0");
    }

    #[test]
    fn form_feed_clears() {
        let mut g = grid(10, 3);
        write(&mut g, "one\ntwo");
        assert_eq!(write(&mut g, "\x0c"), vec![Damage::Scrolled]);
        assert_eq!((row_text(&g, 0), row_text(&g, 1), g.cursor()), (String::new(), String::new(), (0, 0)));
    }

    #[test]
    fn tabs_move_over_text_and_back_without_wiping_it() {
        // term-25: a tab moves the cursor, it writes nothing.
        let mut g = grid(20, 2);
        write(&mut g, "abcdefghijklmnop\r\tX");
        assert_eq!(row_text(&g, 0), "abcdefghXjklmnop", "only the X written, at the stop");
        assert_eq!(g.cursor(), (9, 0));
        // Never past the last column; one about to wrap stays so.
        write(&mut g, "\t\t\t");
        assert_eq!(g.cursor(), (19, 0));
        let mut g = grid(8, 2);
        write(&mut g, "abcdefgh\t");
        assert_eq!(g.cursor(), (8, 0), "still about to wrap");
        write(&mut g, "i");
        assert_eq!((row_text(&g, 0), row_text(&g, 1)), ("abcdefgh".into(), "i".into()));
        // CHT: n stops forward; CBT: n stops back, stopping at 0.
        let mut g = grid(40, 2);
        write(&mut g, "\x1b[2I");
        assert_eq!(g.cursor(), (16, 0));
        write(&mut g, "\x1b[99I");
        assert_eq!(g.cursor(), (39, 0));
        write(&mut g, "\x1b[Z");
        assert_eq!(g.cursor(), (32, 0));
        write(&mut g, "\x1b[3G\x1b[Z");
        assert_eq!(g.cursor(), (0, 0), "from inside the first stop: to 0");
        write(&mut g, "\x1b[20G\x1b[2Z");
        assert_eq!(g.cursor(), (8, 0));
        write(&mut g, "\x1b[9999Z");
        assert_eq!(g.cursor(), (0, 0));
    }

    #[test]
    fn tab_stops_are_set_cleared_and_reset() {
        // term-26 (K269): HTS sets, TBC clears, a full reset restores.
        let mut g = grid(40, 2);
        // A stop at column 3 (ESC H there), the one at 8 cleared.
        write(&mut g, "\x1b[4G\x1bH\x1b[9G\x1b[g\r\t");
        assert_eq!(g.cursor(), (3, 0), "the stop set at column 3");
        write(&mut g, "\t");
        assert_eq!(g.cursor(), (16, 0), "8 cleared: on to 16");
        write(&mut g, "\x1b[Z");
        assert_eq!(g.cursor(), (3, 0), "back to the stop set");
        write(&mut g, "\x1b[0g\x1b[Z");
        assert_eq!(g.cursor(), (0, 0), "3 cleared too (CSI 0 g): back to the first column");
        // Every stop cleared: a tab goes to the last column.
        write(&mut g, "\x1b[3g\t");
        assert_eq!(g.cursor(), (39, 0));
        // Other TBC numbers clear nothing.
        let mut h = grid(40, 2);
        write(&mut h, "\x1b[9G\x1b[2g\r\t");
        assert_eq!(h.cursor(), (8, 0));
        // A full reset: every 8 again.
        write(&mut g, "\x1bc\t\t");
        assert_eq!(g.cursor(), (16, 0));
        // A wider screen: its new columns get the stops a reset gives; a
        // stop set before stays.
        let mut w = grid(20, 2);
        write(&mut w, "\x1b[3g\x1b[6G\x1bH");
        w.resize(40, 2);
        write(&mut w, "\r\t");
        assert_eq!(w.cursor(), (5, 0), "the stop set before the resize");
        write(&mut w, "\t");
        assert_eq!(w.cursor(), (24, 0), "20's columns had none; 24 came with the width");
        // ESC H past the last column (about to wrap): at the last.
        let mut e = grid(10, 2);
        write(&mut e, "\x1b[3g0123456789\x1bH\r\t");
        assert_eq!(e.cursor(), (9, 0));
    }

    #[test]
    fn the_soft_reset_sets_modes_back_and_keeps_the_rest() {
        // term-26 (K269): DECSTR, CSI ! p.
        let mut g = grid(20, 6);
        write(&mut g, "hello\x1b[3g\x1b[5G\x1bH\x1b[4h\x1b[?25l\x1b[2;4r\x1b[1m");
        assert!(!g.cursor_shown());
        write(&mut g, "\x1b[!p");
        assert!(g.cursor_shown(), "the cursor shown again");
        assert_eq!(row_text(&g, 0), "hello", "the screen kept");
        // Insert mode off: written over, not pushed right.
        write(&mut g, "\x1b[1;1HJ");
        assert_eq!(row_text(&g, 0), "Jello");
        // The stops kept: from 0, the one set at column 4.
        write(&mut g, "\r\t");
        assert_eq!(g.cursor(), (4, 0));
        // The scrolling region the whole screen: a line feed on the last
        // row scrolls the whole screen (row 0 goes).
        write(&mut g, "\x1b[6;1H\n");
        assert_eq!(row_text(&g, 0), "", "the whole screen scrolled");
        // The pen plain.
        write(&mut g, "\x1b[1;1Hz");
        assert_eq!(g.attr(0, 0), g.attr(5, 3), "z written plain");
        // The cursor's shape (CSI n SP q, term-27): nothing written, the
        // cursor not moved.
        let mut c = grid(10, 2);
        write(&mut c, "ab\x1b[2 qcd");
        assert_eq!((row_text(&c, 0), c.cursor()), ("abcd".into(), (4, 0)));
    }

    #[test]
    fn the_cursors_shape_is_kept_and_reset() {
        // term-27 (K269): DECSCUSR, CSI Ps SP q, as xterm's numbers.
        let mut g = grid(10, 2);
        assert_eq!(g.cursor_style(), (CursorShape::Default, false), "the terminal's own at first");
        for (sent, style) in [
            ("1", (CursorShape::Block, true)),
            ("2", (CursorShape::Block, false)),
            ("3", (CursorShape::Underline, true)),
            ("4", (CursorShape::Underline, false)),
            ("5", (CursorShape::Bar, true)),
            ("6", (CursorShape::Bar, false)),
            ("0", (CursorShape::Default, false)),
        ] {
            write(&mut g, "\x1b[4 q");
            write(&mut g, &format!("\x1b[{sent} q"));
            assert_eq!(g.cursor_style(), style, "CSI {sent} SP q");
        }
        // No number is 0; a number past 6 is ignored.
        write(&mut g, "\x1b[6 q\x1b[ q");
        assert_eq!(g.cursor_style().0, CursorShape::Default);
        write(&mut g, "\x1b[6 q\x1b[7 q\x1b[99 q");
        assert_eq!(g.cursor_style(), (CursorShape::Bar, false), "7 and 99 change nothing");
        // Another final byte, a private marker, another intermediate: not it.
        write(&mut g, "\x1b[2 p\x1b[?2 q\x1b[2!q");
        assert_eq!(g.cursor_style(), (CursorShape::Bar, false));
        // The soft reset and the full reset: the terminal's own again.
        write(&mut g, "\x1b[!p");
        assert_eq!(g.cursor_style().0, CursorShape::Default, "DECSTR");
        write(&mut g, "\x1b[3 q\x1bc");
        assert_eq!(g.cursor_style().0, CursorShape::Default, "RIS");
        // Kept by a grid a new terminal adopts: in the modes, no new layout.
        write(&mut g, "\x1b[4 q");
        assert!(g.adopt(10, 2));
        assert_eq!(g.cursor_style(), (CursorShape::Underline, false));
        // Whatever the three bits hold, a shape.
        g.modes |= SHAPE;
        assert_eq!(g.cursor_style(), (CursorShape::Default, false));
    }

    #[test]
    fn origin_mode_counts_rows_from_the_region() {
        // term-27 (K269): DECOM, CSI ? 6 h / l. vttest's origin-mode
        // case (menu 1, its last screen): a region of the last two rows,
        // origin mode, CUP 1;1 - the text on the screen's second-last
        // row; origin mode off, CUP 1;1 - the screen's first.
        let mut g = grid(80, 24);
        write(&mut g, "\x1b[2J\x1b[23;24r\x1b[?6h\x1b[1;1HOrigin mode test.");
        assert_eq!(row_text(&g, 22), "Origin mode test.");
        assert!(g.origin_mode());
        write(&mut g, "\x1b[?6l\x1b[1;1Htop");
        assert_eq!((row_text(&g, 0), g.origin_mode()), ("top".into(), false));
        // Kept inside the region: CUP and VPA past its bottom stop there,
        // HVP (f) the same; columns are not changed by it.
        let mut g = grid(20, 12);
        write(&mut g, "\x1b[5;10r\x1b[?6h");
        write(&mut g, "\x1b[99;3H");
        assert_eq!(g.cursor(), (2, 9));
        write(&mut g, "\x1b[3d");
        assert_eq!(g.cursor(), (2, 6), "VPA 3: the region's third row");
        write(&mut g, "\x1b[2;7f");
        assert_eq!(g.cursor(), (6, 5));
        write(&mut g, "\x1b[H");
        assert_eq!(g.cursor(), (0, 4), "home: the region's top-left");
        // The cursor's place is reported from the region's top, so what
        // a program reads back is what CUP takes.
        write(&mut g, "\x1b[3;5H\x1b[6n");
        assert_eq!(replies(&mut g), b"\x1b[3;5R");
        // Setting or resetting it homes the cursor.
        write(&mut g, "\x1b[7;9H\x1b[?6h");
        assert_eq!(g.cursor(), (0, 4));
        write(&mut g, "\x1b[7;9H\x1b[?6l");
        assert_eq!(g.cursor(), (0, 0));
        write(&mut g, "\x1b[7;9H\x1b[6n");
        assert_eq!(replies(&mut g), b"\x1b[7;9R", "off: from the screen's top");
        // A new region in origin mode homes to its top.
        write(&mut g, "\x1b[?6h\x1b[3;6r");
        assert_eq!(g.cursor(), (0, 2));
        // A line feed at the region's bottom scrolls the region, the
        // cursor stays in it.
        write(&mut g, "\x1b[4;1Hlast\n");
        assert_eq!((row_text(&g, 4), g.cursor().1), ("last".into(), 5));
        // The soft reset ends it (the region too); the full reset as well.
        write(&mut g, "\x1b[!p\x1b[1;1H");
        assert_eq!((g.origin_mode(), g.cursor()), (false, (0, 0)));
        write(&mut g, "\x1b[3;6r\x1b[?6h\x1bc");
        assert!(!g.origin_mode(), "RIS");
    }

    #[test]
    fn the_saved_cursor_keeps_origin_mode() {
        // term-27: DECSC saves origin mode, DECRC sets it back (xterm's,
        // and vttest's "save/restore cursor" with DECOM).
        let mut g = grid(20, 12);
        write(&mut g, "\x1b[5;10r\x1b[?6h\x1b[2;3H\x1b7");
        write(&mut g, "\x1b[?6l\x1b[1;1H");
        assert!(!g.origin_mode());
        write(&mut g, "\x1b8");
        assert_eq!((g.origin_mode(), g.cursor()), (true, (2, 5)), "back on, and where it was");
        write(&mut g, "\x1b[1;1H");
        assert_eq!(g.cursor(), (0, 4), "counting from the region again");
        // Saved off, restored off: CSI s / u are the same pair.
        write(&mut g, "\x1b[?6l\x1b[s\x1b[?6h\x1b[u");
        assert!(!g.origin_mode());
        // The soft reset's saved cursor is home, without origin mode.
        write(&mut g, "\x1b[?6h\x1b7\x1b[!p\x1b[?6h\x1b8");
        assert_eq!((g.origin_mode(), g.cursor()), (false, (0, 0)));
    }

    #[test]
    fn a_program_may_ask_a_setting_decrqss() {
        // k269-reports-1: DECRQSS (DCS $ q Pt ST) for the cursor's shape,
        // the pen and the scrolling region, as xterm answers: "1 $ r"
        // and the setting; "0 $ r" and nothing for one not known.
        let mut g = grid(80, 24);
        let ask = |g: &mut Grid, question: &str| {
            write(g, question);
            String::from_utf8(replies(g)).unwrap()
        };
        assert_eq!(ask(&mut g, "\x1bP$q q\x1b\\"), "\x1bP1$r0 q\x1b\\", "the terminal's own shape");
        write(&mut g, "\x1b[5 q");
        assert_eq!(ask(&mut g, "\x1bP$q q\x1b\\"), "\x1bP1$r5 q\x1b\\", "a blinking bar");
        assert_eq!(ask(&mut g, "\x1bP$qm\x1b\\"), "\x1bP1$r0m\x1b\\", "the plain pen");
        write(&mut g, "\x1b[1;4;38;5;208;48;2;1;2;3m");
        assert_eq!(ask(&mut g, "\x1bP$qm\x1b\\"), "\x1bP1$r0;1;4;38;5;208;48;2;1;2;3m\x1b\\");
        assert_eq!(ask(&mut g, "\x1bP$qr\x1b\\"), "\x1bP1$r1;24r\x1b\\", "the whole screen");
        write(&mut g, "\x1b[5;10r");
        assert_eq!(ask(&mut g, "\x1bP$qr\x07"), "\x1bP1$r5;10r\x1b\\", "ended by BEL too");
        // Not known: "0 $ r", the question never echoed.
        assert_eq!(ask(&mut g, "\x1bP$q\"p\x1b\\"), "\x1bP0$r\x1b\\");
        assert_eq!(ask(&mut g, "\x1bP$qevil\x1b\\"), "\x1bP0$r\x1b\\");
        // Too long to be a question, cancelled, or another DCS: nothing.
        assert_eq!(ask(&mut g, &format!("\x1bP$q{}\x1b\\", "m".repeat(64))), "");
        assert_eq!(ask(&mut g, "\x1bP$qm\x18"), "");
        assert_eq!(ask(&mut g, "x\x1b\\"), "", "cancelled: the x is text, the ST no string's end");
        assert_eq!(ask(&mut g, "\x1bP+q544e\x1b\\"), "", "XTGETTCAP: not answered");
        assert_eq!(ask(&mut g, "\x1bP\x1b\\"), "");
        // Split anywhere, as a pipe may.
        for piece in ["\x1bP", "$", "q", "r", "\x1b", "\\"] {
            write(&mut g, piece);
        }
        assert_eq!(String::from_utf8(replies(&mut g)).unwrap(), "\x1bP1$r5;10r\x1b\\");
        // Nothing of a DCS is shown, and text goes on after it.
        let mut g = grid(20, 2);
        write(&mut g, "a\x1bP$qm\x1b\\b\x1bPanything at all\x07c");
        assert_eq!((g.at(0, 0), g.at(1, 0), g.at(2, 0), g.at(3, 0)), ('a', 'b', 'c', ' '));
        assert_eq!(replies(&mut g), b"\x1bP1$r0m\x1b\\", "the first one answered");
        // An ESC that is not ST ends the string and starts a sequence.
        write(&mut g, "\x1bP$qm\x1b[31md");
        assert_eq!((replies(&mut g), g.at(3, 0)), (Vec::new(), 'd'));
        assert!(matches!(g.foreground(g.attr(3, 0)), Colour::Index(1)));
    }

    #[test]
    fn a_program_may_ask_a_modes_state_decrqm() {
        // k269-decrqm-1: DECRQM (CSI ? Ps $ p, CSI Ps $ p), answered
        // DECRPM (CSI ? Ps ; Pm $ y): 1 set, 2 reset, 3 and 4 for good,
        // 0 not known - as tmux, vim and notcurses ask before they use a
        // mode.
        let mut g = grid(80, 24);
        let ask = |g: &mut Grid, mode: &str| {
            write(g, &format!("\x1b[{mode}$p"));
            String::from_utf8(replies(g)).unwrap()
        };
        let state = |g: &mut Grid, mode: u32| {
            let answer = ask(g, &format!("?{mode}"));
            let prefix = format!("\x1b[?{mode};");
            assert!(answer.starts_with(&prefix) && answer.ends_with("$y") && answer.len() == prefix.len() + 3, "{answer:?}");
            answer.as_bytes()[prefix.len()] - b'0'
        };
        // At power-on: wrapping and the cursor shown are set, the rest
        // reset.
        let private = [1, 6, 7, 25, 47, 69, 1000, 1002, 1003, 1004, 1006, 1047, 1048, 1049, 2004];
        let start: Vec<u8> = private.iter().map(|&m| state(&mut g, m)).collect();
        assert_eq!(start, [2, 2, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2]);
        // Each one set, then reset, follows (1048 is an action: always 2).
        for &mode in private.iter().filter(|&&m| m != 1048) {
            write(&mut g, &format!("\x1b[?{mode}h"));
            assert_eq!(state(&mut g, mode), 1, "{mode} set");
            write(&mut g, &format!("\x1b[?{mode}l"));
            assert_eq!(state(&mut g, mode), 2, "{mode} reset");
        }
        // The alternate screen: all three names answer alike.
        write(&mut g, "\x1b[?1049h");
        assert_eq!([47, 1047, 1049].map(|m| state(&mut g, m)), [1, 1, 1]);
        write(&mut g, "\x1b[?1049l");
        // One mouse tracking mode at a time: setting 1002 replaces 1000.
        write(&mut g, "\x1b[?1000h");
        assert_eq!([1000, 1002, 1003].map(|m| state(&mut g, m)), [1, 2, 2]);
        write(&mut g, "\x1b[?1002h");
        assert_eq!([1000, 1002, 1003].map(|m| state(&mut g, m)), [2, 1, 2]);
        write(&mut g, "\x1b[?1003h");
        assert_eq!([1000, 1002, 1003].map(|m| state(&mut g, m)), [2, 2, 1]);
        write(&mut g, "\x1b[?1003l");
        // Not known: 0 (2026, synchronized output, which tmux asks
        // about; 5, reverse video; 0 and a huge number).
        assert_eq!(ask(&mut g, "?2026"), "\x1b[?2026;0$y");
        assert_eq!(ask(&mut g, "?5"), "\x1b[?5;0$y");
        assert_eq!(ask(&mut g, "?"), "\x1b[?0;0$y");
        assert_eq!(ask(&mut g, "?4294967295"), "\x1b[?65535;0$y", "numbers stop at 65535");
        // ANSI modes: insert (4) follows; keyboard lock (2) and new line
        // (20) are reset for good, send/receive (12) set for good; other
        // numbers not known.
        assert_eq!(ask(&mut g, "4"), "\x1b[4;2$y");
        write(&mut g, "\x1b[4h");
        assert_eq!(ask(&mut g, "4"), "\x1b[4;1$y");
        write(&mut g, "\x1b[4l");
        assert_eq!(ask(&mut g, "4"), "\x1b[4;2$y");
        assert_eq!((ask(&mut g, "2"), ask(&mut g, "12"), ask(&mut g, "20")), ("\x1b[2;4$y".into(), "\x1b[12;3$y".into(), "\x1b[20;4$y".into()));
        assert_eq!(ask(&mut g, "7"), "\x1b[7;0$y", "7 is a private mode, not an ANSI one");
        // Only the first number is answered; another marker, another
        // intermediate, or another final byte asks nothing.
        write(&mut g, "\x1b[?25h\x1b[?7l");
        assert_eq!(ask(&mut g, "?25;7"), "\x1b[?25;1$y");
        for other in ["\x1b[>25$p", "\x1b[?25!p", "\x1b[?25$q", "\x1b[?25p", "\x1b[?25$\x18p"] {
            write(&mut g, other);
            assert_eq!(replies(&mut g), b"", "{other:?}");
        }
        // Split anywhere, as a pipe may; nothing shown, the text goes on.
        let mut g = grid(20, 2);
        for piece in ["a", "\x1b", "[", "?", "2", "5", "$", "p", "b"] {
            write(&mut g, piece);
        }
        assert_eq!(replies(&mut g), b"\x1b[?25;1$y");
        assert_eq!((g.at(0, 0), g.at(1, 0), g.at(2, 0)), ('a', 'b', ' '));
    }

    #[test]
    fn the_tab_stops_are_reported_and_set_every_8_again() {
        // k269-reports-1: DECTABSR (CSI 2 $ w, answered DCS 2 $ u ...)
        // and DECST8C (CSI ? 5 W).
        let mut g = grid(40, 2);
        write(&mut g, "\x1b[2$w");
        assert_eq!(String::from_utf8(replies(&mut g)).unwrap(), "\x1bP2$u1/9/17/25/33\x1b\\");
        // Cleared, then two set (HTS), reported; then every 8 again.
        write(&mut g, "\x1b[3g\x1b[1;4H\x1bH\x1b[1;30H\x1bH\x1b[2$w");
        assert_eq!(String::from_utf8(replies(&mut g)).unwrap(), "\x1bP2$u4/30\x1b\\");
        write(&mut g, "\x1b[?5W\x1b[2$w");
        assert_eq!(String::from_utf8(replies(&mut g)).unwrap(), "\x1bP2$u1/9/17/25/33\x1b\\");
        write(&mut g, "\x1b[1;1H\tx");
        assert_eq!(g.at(8, 0), 'x');
        // None set: an empty list - and only 5 sets every 8 again.
        write(&mut g, "\x1b[3g\x1b[?6W\x1b[?5;1W\x1b[2$w");
        assert_eq!(String::from_utf8(replies(&mut g)).unwrap(), "\x1bP2$u\x1b\\");
        // Other numbers, markers or finals: nothing.
        write(&mut g, "\x1b[1$w\x1b[2;1$w\x1b[?2$w\x1b[2w\x1b[?6W");
        assert_eq!(replies(&mut g), Vec::<u8>::new());
        // Too many for the replies' room: not answered, rather than cut.
        let mut g = grid(MAX_COLUMNS, 2);
        write(&mut g, "\x1b[2$w");
        assert_eq!(replies(&mut g), Vec::<u8>::new());
    }

    #[test]
    fn the_alternate_screen_keeps_the_main_screens_origin_mode() {
        // k269-reports-1: 1049 saves the main screen's cursor as DECSC
        // does, origin mode with it (xterm's); leaving puts it back.
        let mut g = grid(20, 12);
        write(&mut g, "\x1b[?6h\x1b[?1049h");
        write(&mut g, "\x1b[?6l");
        assert!(!g.origin_mode());
        write(&mut g, "\x1b[?1049l");
        assert!(g.origin_mode(), "on again with the main screen");
        write(&mut g, "\x1b[?6l\x1b[?1049h\x1b[?6h\x1b[?1049l");
        assert!(!g.origin_mode(), "off again too");
        // A reset forgets it.
        write(&mut g, "\x1b[?6h\x1b[?1049h\x1bc");
        assert!(!g.origin_mode() && !g.alternate());
    }

    #[test]
    fn rep_repeats_only_the_character_just_put() {
        // term-25: xterm-256color's `rep`, as curses sends it.
        let mut g = grid(20, 2);
        write(&mut g, "a-\x1b[5b|");
        assert_eq!(row_text(&g, 0), "a------|");
        // Twice in a row: the character is still the one before.
        write(&mut g, "\r=\x1b[2b\x1b[2b");
        assert_eq!(row_text(&g, 0), "=====--|");
        // Wide, and on past the edge: wrapped as written ones are.
        let mut g = grid(6, 3);
        write(&mut g, "\u{4e2d}\x1b[3b");
        assert_eq!((row_text(&g, 0), row_text(&g, 1)), ("\u{4e2d} \u{4e2d} \u{4e2d}".into(), "\u{4e2d}".into()));
        // After a control code, or another sequence, nothing is repeated.
        let mut g = grid(20, 2);
        write(&mut g, "x\r\x1b[3b");
        assert_eq!((row_text(&g, 0), g.cursor()), ("x".into(), (0, 0)));
        write(&mut g, "y\x1b[1m\x1b[3b");
        assert_eq!((row_text(&g, 0), g.cursor()), ("y".into(), (1, 0)));
        // Nothing put yet; a huge count costs at most the screen.
        let mut g = grid(20, 2);
        write(&mut g, "\x1b[b");
        assert_eq!(g.cursor(), (0, 0));
        write(&mut g, "z\x1b[4294967295b");
        let put = 1 + MAX_COLUMNS.max(MAX_ROWS);
        assert_eq!(g.history_len(), (put - 1) / 20 - 1, "the count capped at the screen's most");
        assert_eq!(row_text(&g, 0), "z".repeat(20));
    }

    #[test]
    fn insert_mode_moves_the_row_right() {
        // term-25: IRM (CSI 4 h / 4 l), xterm-256color's smir and rmir.
        let mut g = grid(10, 2);
        write(&mut g, "abcdefghij\x1b[1;3H\x1b[4h");
        let damage = write(&mut g, "XY");
        assert_eq!(row_text(&g, 0), "abXYcdefgh", "i and j off the edge");
        assert!(damage.contains(&Damage::Cell { column: 9, row: 0, character: 'h' }), "moved cells redrawn");
        // A wide character takes two cells' room.
        write(&mut g, "\u{4e2d}");
        assert_eq!(row_text(&g, 0), "abXY\u{4e2d} cdef");
        // Off again: written over.
        write(&mut g, "\x1b[4l!");
        assert_eq!(row_text(&g, 0), "abXY\u{4e2d} !def");
        // A private 4 (?4, smooth scroll) is not insert; a full reset
        // ends it; a kept grid keeps it.
        let mut g = grid(10, 2);
        write(&mut g, "abc\x1b[?4h\r!");
        assert_eq!(row_text(&g, 0), "!bc");
        write(&mut g, "\x1b[2;4h\r?");
        assert_eq!(row_text(&g, 0), "?!bc", "4 found among other modes");
        assert!(g.adopt(10, 2));
        write(&mut g, "\r+");
        assert_eq!(row_text(&g, 0), "+?!bc");
        write(&mut g, "\x1bc+-");
        assert_eq!(row_text(&g, 0), "+-");
        write(&mut g, "\r=");
        assert_eq!(row_text(&g, 0), "=-");
    }

    #[test]
    fn tabs_and_unicode_and_control_codes() {
        let mut g = grid(20, 2);
        write(&mut g, "a\tb");
        assert_eq!(g.at(8, 0), 'b');
        let mut g = grid(20, 2);
        let damage = write(&mut g, "é€😀!\x07\x1b");
        // The emoji is wide: its second cell reads as a space.
        assert_eq!(row_text(&g, 0), "é€😀 !", "a cell each, the emoji two; bell and escape ignored");
        assert_eq!(damage[1], Damage::Cell { column: 1, row: 0, character: '€' }, "drawn when whole");
        // Broken: cut short, a lone continuation, an overlong form, a
        // surrogate, a byte UTF-8 never has - each one U+FFFD, and the
        // byte that cut a character short taken afresh.
        let mut g = grid(20, 2);
        g.write_all(b"\xE2\x82a\x80\xC0\xAF\xED\xA0\x80\xFFz", &mut |_| {});
        assert_eq!(row_text(&g, 0), "\u{FFFD}a\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}z");
    }

    #[test]
    fn wide_characters_take_two_cells() {
        let mut g = grid(5, 3);
        write(&mut g, "a中b");
        assert_eq!(g.cell(1, 0), Cell::Char { c: '中', marks: [' '; MARKS_EACH], count: 0 });
        assert_eq!(g.cell(2, 0), Cell::WideTail);
        assert_eq!((g.at(3, 0), g.cursor()), ('b', (4, 0)));
        // One that would not fit in the last cell goes to the next line,
        // the cell it leaves blank.
        write(&mut g, "文");
        assert_eq!((g.at(4, 0), g.at(0, 1), g.cell(1, 1)), (' ', '文', Cell::WideTail));
        // Writing over half of one blanks the other half.
        write(&mut g, "\r\nx中\r");
        write(&mut g, "\x08");
        let mut g = grid(6, 2);
        write(&mut g, "中文\rx");
        assert_eq!((g.at(0, 0), g.cell(1, 0)), ('x', Cell::Char { c: ' ', marks: [' '; MARKS_EACH], count: 0 }));
        write(&mut g, "\x08\x08\x08y");
        let mut g = grid(6, 2);
        write(&mut g, "中文\r");
        g.write_all(b" ", &mut |_| {});
        write(&mut g, "z");
        assert_eq!((g.at(1, 0), g.at(2, 0), g.cell(3, 0)), ('z', '文', Cell::WideTail), "the tail of 中 written over: its head blank");
        assert!(!g.row_is_plain(0));
    }

    #[test]
    fn marks_go_with_the_character_before_them() {
        let mut g = grid(10, 2);
        // e and a combining acute: one cell. क्ष: ka with its virama, then ssa.
        write(&mut g, "e\u{301}xक्ष");
        let chars = |g: &Grid, column: usize| g.cell(column, 0).chars().collect::<String>();
        assert_eq!((chars(&g, 0), chars(&g, 1), chars(&g, 2), chars(&g, 3)), ("e\u{301}".into(), "x".into(), "क\u{94D}".into(), "ष".into()));
        assert_eq!(g.cursor(), (4, 0));
        // At most MARKS_EACH; the rest dropped.
        write(&mut g, "\ra\u{300}\u{301}\u{302}\u{303}");
        assert_eq!(chars(&g, 0), "a\u{300}\u{301}\u{302}");
        // Written over: the entry is free again.
        let used = |g: &Grid| g.marks.iter().filter(|e| e[0] != 0).count();
        let before = used(&g);
        write(&mut g, "\rq");
        assert_eq!((used(&g), chars(&g, 0)), (before - 1, "q".into()));
        // A mark with nothing before it (after a control code): its own cell.
        write(&mut g, "\n\u{301}");
        assert_eq!((g.cell(0, 1).chars().collect::<String>(), g.cursor()), ("\u{301}".into(), (1, 1)));
        // Scrolled away: freed.
        let mut g = grid(4, 1);
        write(&mut g, "e\u{301}");
        assert_eq!(used(&g), 1);
        write(&mut g, "\nz");
        assert_eq!(used(&g), 0);
    }

    #[test]
    #[cfg_attr(miri, ignore)] // 19200 characters written: too slow there
    fn the_marks_are_never_used_up() {
        // Far more marked characters than entries (19200, 4096): the ones
        // scrolled away are freed, so a mark always has room.
        let mut g = grid(MAX_COLUMNS, MAX_ROWS);
        for _ in 0..MAX_ROWS {
            for _ in 0..MAX_COLUMNS / 2 {
                write(&mut g, "क\u{94D}");
            }
            write(&mut g, "\n");
        }
        write(&mut g, "e\u{301}");
        assert_eq!(g.cell(0, MAX_ROWS - 1).chars().count(), 2);
    }

    #[test]
    fn a_kept_grid_with_marks_is_checked() {
        let mut g = grid(20, 4);
        write(&mut g, "e\u{301}中");
        assert!(g.adopt(20, 4));
        assert_eq!((g.cell(0, 0).chars().count(), g.cell(2, 0)), (2, Cell::WideTail));
        // A cell pointing past the table, or at a free entry: a space.
        let mut g = grid(20, 4);
        write(&mut g, "e\u{301}");
        g.cells[1][0] = MARKED | MARK_ENTRIES as u32;
        g.cells[1][1] = MARKED | 7;
        g.marks[0][2] = 0xD800; // a surrogate for a mark
        assert!(g.adopt(20, 4));
        assert_eq!((g.at(0, 1), g.at(1, 1)), (' ', ' '));
        assert_eq!(g.cell(0, 0).chars().collect::<String>(), "e\u{301}");
        let mut g = grid(20, 4);
        g.next_entry = MARK_ENTRIES as u32;
        assert!(!g.adopt(20, 4));
        let mut g = grid(20, 4);
        g.last = (20, 0);
        assert!(!g.adopt(20, 4));
    }

    #[test]
    fn silly_sizes_are_clamped() {
        assert_eq!(grid(0, 0).size(), (1, 1));
        assert_eq!(grid(10_000, 10_000).size(), (MAX_COLUMNS, MAX_ROWS));
        let mut g = grid(1, 1);
        write(&mut g, "abc"); // wraps and scrolls every character
        assert_eq!(row_text(&g, 0), "c");
    }

    // The control sequences (K269).

    fn screen(g: &Grid) -> Vec<String> {
        let (_, rows) = g.size();
        (0..rows).map(|r| row_text(g, r)).collect()
    }

    #[test]
    fn the_cursor_is_moved_and_kept_inside() {
        let mut g = grid(10, 5);
        write(&mut g, "\x1b[3;4H");
        assert_eq!(g.cursor(), (3, 2), "CUP counts from 1");
        write(&mut g, "\x1b[A\x1b[2C");
        assert_eq!(g.cursor(), (5, 1));
        write(&mut g, "\x1b[99B\x1b[99D");
        assert_eq!(g.cursor(), (0, 4), "clamped to the grid");
        write(&mut g, "\x1b[99;99f");
        assert_eq!(g.cursor(), (9, 4));
        write(&mut g, "\x1b[H");
        assert_eq!(g.cursor(), (0, 0), "no numbers: home");
        write(&mut g, "\x1b[5G\x1b[3d");
        assert_eq!(g.cursor(), (4, 2), "column, then row, absolute");
        write(&mut g, "\x1b[2E");
        assert_eq!(g.cursor(), (0, 4));
        write(&mut g, "\x1b[F");
        assert_eq!(g.cursor(), (0, 3));
        // Past the last column (about to wrap), a move starts from it.
        write(&mut g, "\x1b[1;1H0123456789\x1b[D");
        assert_eq!(g.cursor(), (8, 0));
        // A count of 0 is 1; a huge one is the edge, not a long loop.
        write(&mut g, "\x1b[0C\x1b[4294967295C");
        assert_eq!(g.cursor(), (9, 0));
    }

    #[test]
    fn erasing_parts_of_the_screen_and_the_line() {
        let fill = || {
            let mut g = grid(5, 3);
            write(&mut g, "abcde\nfghij\nklmno\x1b[2;3H");
            g
        };
        let mut g = fill();
        write(&mut g, "\x1b[K");
        assert_eq!(screen(&g), ["abcde", "fg", "klmno"]);
        let mut g = fill();
        write(&mut g, "\x1b[1K");
        assert_eq!(screen(&g), ["abcde", "   ij", "klmno"]);
        let mut g = fill();
        write(&mut g, "\x1b[2K");
        assert_eq!(screen(&g), ["abcde", "", "klmno"]);
        let mut g = fill();
        write(&mut g, "\x1b[J");
        assert_eq!(screen(&g), ["abcde", "fg", ""]);
        let mut g = fill();
        write(&mut g, "\x1b[1J");
        assert_eq!(screen(&g), ["", "   ij", "klmno"]);
        let mut g = fill();
        write(&mut g, "\x1b[2J");
        assert_eq!(screen(&g), ["", "", ""]);
        assert_eq!(g.cursor(), (2, 1), "ED does not move the cursor");
        let mut g = fill();
        write(&mut g, "\x1b[2X");
        assert_eq!(screen(&g), ["abcde", "fg  j", "klmno"]);
    }

    #[test]
    fn characters_in_and_out_of_a_line() {
        let mut g = grid(6, 2);
        write(&mut g, "abcdef\x1b[1;2H\x1b[2@");
        assert_eq!(row_text(&g, 0), "a  bcd", "inserted, the end pushed off");
        write(&mut g, "\x1b[3P");
        assert_eq!(row_text(&g, 0), "acd", "deleted, blanks in at the right");
        // A wide character cut by a move loses both halves.
        let mut g = grid(6, 2);
        write(&mut g, "a中b\x1b[1;3H\x1b[P");
        assert_eq!((g.at(1, 0), g.cell(2, 0)), (' ', Cell::Char { c: 'b', marks: [' '; MARKS_EACH], count: 0 }));
    }

    #[test]
    fn a_scrolling_region_scrolls_alone() {
        let mut g = grid(5, 5);
        write(&mut g, "top\n1\n2\n3\nbot\x1b[2;4r");
        assert_eq!(g.cursor(), (0, 0), "DECSTBM homes the cursor");
        // At the region's bottom, a line's end scrolls only the region.
        write(&mut g, "\x1b[4;1H\nnew");
        assert_eq!(screen(&g), ["top", "2", "3", "new", "bot"]);
        assert_eq!(g.history_len(), 0, "a region's lines are not kept");
        // At its top, a reverse index scrolls it down.
        write(&mut g, "\x1b[2;1H\x1bM");
        assert_eq!(screen(&g), ["top", "", "2", "3", "bot"]);
        // Lines in and out at the cursor, inside the region.
        write(&mut g, "\x1b[3;1H\x1b[L");
        assert_eq!(screen(&g), ["top", "", "", "2", "bot"]);
        write(&mut g, "\x1b[2M");
        assert_eq!(screen(&g), ["top", "", "", "", "bot"]);
        // Up and down stop at its edges from inside it.
        write(&mut g, "\x1b[3;1H\x1b[9A");
        assert_eq!(g.cursor(), (0, 1));
        write(&mut g, "\x1b[9B");
        assert_eq!(g.cursor(), (0, 3));
        // SU and SD.
        write(&mut g, "\x1b[2;1Hx\x1b[S");
        assert_eq!(screen(&g), ["top", "", "", "", "bot"]);
        write(&mut g, "\x1b[2;1Hy\x1b[T");
        assert_eq!(screen(&g), ["top", "", "y", "", "bot"]);
        // A region of one row, or upside down: refused.
        write(&mut g, "\x1b[3;3r\x1b[4;2r\x1b[r");
        write(&mut g, "\x1b[5;1H\nz");
        assert_eq!(screen(&g), ["", "y", "", "bot", "z"], "the whole screen again");
    }

    #[test]
    fn the_cursor_is_saved_and_restored() {
        let mut g = grid(10, 4);
        write(&mut g, "\x1b[2;3H\x1b[31m\x1b7\x1b[H\x1b[0mx\x1b8y");
        assert_eq!((g.cursor(), g.at(2, 1)), ((3, 1), 'y'));
        assert_eq!(g.foreground(g.attr(2, 1)), Colour::Index(1), "the pen too");
        assert_eq!(g.attr(0, 0), Attr(0));
        write(&mut g, "\x1b[4;5H\x1b[s\x1b[H\x1b[u");
        assert_eq!(g.cursor(), (4, 3));
    }

    #[test]
    fn the_alternate_screen_leaves_the_main_one_as_it_was() {
        let mut g = grid(10, 3);
        write(&mut g, "one\ntwo\x1b[31m");
        write(&mut g, "\x1b[?1049h");
        assert!(g.alternate());
        assert_eq!(screen(&g), ["", "", ""]);
        write(&mut g, "\x1b[Hfull\nscreen\nprogram\nscrolls");
        assert_eq!(g.history_len(), 0, "none shown while it is up");
        write(&mut g, "\x1b[?1049l");
        assert_eq!(g.history_len(), 0, "and none kept from it");
        assert_eq!((screen(&g), g.cursor()), (vec!["one".to_string(), "two".into(), String::new()], (3, 1)));
        assert!(!g.alternate());
        assert_eq!(g.foreground(Attr(g.pen)), Colour::Index(1));
        // Leaving twice, or entering twice, changes nothing more.
        write(&mut g, "\x1b[?1049l\x1b[?1049h\x1b[?1049hx\x1b[?1049l");
        assert_eq!(screen(&g), ["one", "two", ""]);
        // Marks on the main screen are not freed while it is aside: not
        // by a clear (which collects), nor by a grid taken over.
        let mut g = grid(10, 2);
        write(&mut g, "e\u{301}\x1b[?1049ha\u{302}\x0c");
        assert!(g.adopt(10, 2));
        write(&mut g, "\x1b[?1049l");
        assert_eq!(g.cell(0, 0).chars().collect::<String>(), "e\u{301}");
    }

    #[test]
    fn the_cursor_is_hidden_and_shown() {
        let mut g = grid(10, 2);
        assert!(g.cursor_shown());
        write(&mut g, "\x1b[?25l");
        assert!(!g.cursor_shown());
        write(&mut g, "\x1b[?25h");
        assert!(g.cursor_shown());
    }

    #[test]
    fn no_wrapping_writes_over_the_last_column() {
        let mut g = grid(4, 2);
        write(&mut g, "\x1b[?7labcdef");
        assert_eq!(screen(&g), ["abcf", ""]);
        write(&mut g, "\x1b[?7h\rabcdef");
        assert_eq!(screen(&g), ["abcd", "ef"]);
    }

    /// Every line of `g` as read back: its cells, their looks' colours
    /// and styles, and whether it goes on; the empty lines at the bottom
    /// left out (as `kept_text` leaves them).
    #[allow(clippy::type_complexity)]
    fn read_back(g: &Grid) -> Vec<(Vec<Cell>, Vec<(Colour, Colour, bool, bool, bool, bool)>, Option<usize>)> {
        let history = g.history_len();
        let mut out: Vec<_> = (0..g.lines())
            .map(|line| {
                let cells = (0..g.columns).map(|column| g.shown(history, column, line).0).collect();
                let looks = (0..g.columns)
                    .map(|column| {
                        let a = g.shown(history, column, line).1;
                        (g.foreground(a), g.background(a), a.bold(), a.italic(), a.underline(), a.inverse())
                    })
                    .collect();
                (cells, looks, g.goes_on(line))
            })
            .collect();
        while out.last().is_some_and(|(_, looks, _): &(Vec<Cell>, Vec<_>, _)| looks.iter().all(|l| *l == (Colour::Default, Colour::Default, false, false, false, false))) && out.last().is_some_and(|(cells, _, _)| cells.iter().all(|c| matches!(c, Cell::Char { c: ' ', count: 0, .. }))) {
            out.pop();
        }
        out
    }

    #[test]
    fn a_grid_kept_as_text_shows_the_same_cells_and_looks_again() {
        // term-28 (K271): a pane's text through a terminal's crash. Its
        // colours (16, 256, 24-bit; text and background), styles, a wide
        // character, a mark, a wrapped line, a coloured background past
        // the text, and lines scrolled into the history.
        let mut a = grid(12, 4);
        write(&mut a, "plain\r\n\x1b[31mred\x1b[0m and \x1b[1;3;4;7mall\x1b[m\r\n");
        write(&mut a, "\x1b[38;5;196;48;2;1;2;3mx\x1b[38;2;255;128;0my\x1b[m\u{4e2d}z e\u{301}\r\n");
        write(&mut a, "\x1b[44mbg\x1b[K\x1b[m\r\n");
        write(&mut a, "a line long enough to wrap twice here\r\n");
        write(&mut a, "\x1b[32mlast\x1b[m");
        assert!(a.history_len() > 0, "some lines scrolled into the history");
        let mut kept = vec![0u8; 4096];
        let n = a.kept_text(&mut kept);
        let mut b = grid(12, 4);
        b.write_all(&kept[..n], &mut |_| {});
        assert_eq!(read_back(&b), read_back(&a));
        // A wide character's second cell is not written as a space.
        let text = core::str::from_utf8(&kept[..n]).unwrap();
        assert!(text.contains("\u{4e2d}z"), "{text:?}");
        // Each line starts and ends plain, so the newest that fit stand
        // alone: kept in less room, the oldest lines go, whole.
        let mut small = vec![0u8; 80];
        let m = a.kept_text(&mut small);
        assert!(m <= 80 && m > 0);
        let mut c = grid(12, 4);
        c.write_all(&small[..m], &mut |_| {});
        let (all, newest) = (read_back(&a), read_back(&c));
        assert!(newest.len() < all.len());
        assert_eq!(newest[..], all[all.len() - newest.len()..]);
        // Nothing for an empty grid.
        assert_eq!(grid(12, 4).kept_text(&mut kept), 0);
    }

    /// small-term-1: a room written now (`kept_rows`) and a slot written
    /// later (`kept_slot`, `slot_max` bytes of text at most), put together.
    fn joined(room: &[u8], slot: &[u8]) -> (String, usize) {
        let mut text = Vec::new();
        let (size, used) = join_kept(room, slot, |b| text.extend_from_slice(b));
        assert_eq!(size, text.len());
        (String::from_utf8_lossy(&text).into_owned(), used)
    }

    /// The number after a room's newest row, and a slot's first line's.
    fn room_end(room: &[u8]) -> u64 {
        u64::from_le_bytes(room[8..16].try_into().unwrap()) + u64::from(u32::from_le_bytes(room[16..20].try_into().unwrap()))
    }

    fn slot_first(slot: &[u8]) -> u64 {
        u64::from_le_bytes(slot[4..12].try_into().unwrap())
    }

    fn slot_of(g: &Grid, text_max: usize) -> Vec<u8> {
        let mut slot = vec![0u8; KEPT_SLOT_HEADER + text_max];
        let n = g.kept_slot(&mut slot);
        slot.truncate(n);
        slot
    }

    fn room_of(g: &Grid, size: usize) -> Vec<u8> {
        let mut room = vec![0u8; size];
        g.kept_rows(&mut room);
        room
    }

    /// Everything the grid shows, as `kept_text` writes it.
    fn all_of(g: &Grid) -> String {
        let mut out = vec![0u8; 1 << 22];
        let n = g.kept_text(&mut out);
        String::from_utf8(out[..n].to_vec()).unwrap()
    }

    #[test]
    fn a_room_and_a_later_slot_make_the_whole_text_once() {
        // A prompt that changes between the two, a coloured line half
        // written at the cursor, more output: the room holds only rows
        // gone into the history, so none of that is in it twice.
        let mut g = grid(20, 4);
        for n in 0..30 {
            write(&mut g, &format!("L{n}\r\n"));
        }
        write(&mut g, "$ ma\x1b[31mred par");
        let room = room_of(&g, 1 << 16);
        write(&mut g, "tial\x1b[m\r\nL30\r\n$ make\r\n");
        for n in 31..40 {
            write(&mut g, &format!("L{n}\r\n"));
        }
        write(&mut g, "$ ");
        let slot = slot_of(&g, 160);
        assert!(slot_first(&slot) <= room_end(&room), "the slot reaches back to the room");
        let (text, used) = joined(&room, &slot);
        assert!(used > 10, "{used} rows of the room");
        assert_eq!(text, all_of(&g));
        assert_eq!(text.matches("red partial").count(), 1);
        // The prompt as it was when it scrolled off, and the later one.
        assert_eq!(text.matches("$ ma").count(), 2, "{text:?}");
        assert!(text.ends_with("L39\r\n$"), "the prompt now, once");
        // Written at the same moment: the same, the room's rows the
        // slot has not left out.
        let (same, _) = joined(&room_of(&g, 1 << 16), &slot_of(&g, 40));
        assert_eq!(same, all_of(&g));
        // The slot alone big enough for everything: the room adds nothing.
        let (alone, used) = joined(&room, &slot_of(&g, 1 << 16));
        assert_eq!((alone, used), (all_of(&g), 0));
        // A slot that does not reach back to the room (it was written too
        // long before): the rows between are lost, never glued together.
        let slot = slot_of(&g, 40);
        assert!(slot_first(&slot) > room_end(&room));
        let (text, _) = joined(&room, &slot);
        assert!(text.contains("L26\r\nL33\r\n"), "{text:?}");
    }

    #[test]
    fn a_slot_starting_in_a_wrapped_line_goes_on_from_the_room() {
        let mut g = grid(10, 3);
        for n in 0..5 {
            write(&mut g, &format!("L{n}\r\n"));
        }
        // 35 characters: four rows, wrapped.
        write(&mut g, "abcdefghijklmnopqrstuvwxyz012345678\r\n");
        let room = room_of(&g, 1 << 16);
        for n in 5..12 {
            write(&mut g, &format!("L{n}\r\n"));
        }
        let all = all_of(&g);
        // Slots of every size: each starts at another row, some inside
        // the wrapped line; the whole comes back each time, once - every
        // slot that reaches back to the room.
        let mut inside = 0;
        for max in 8..all.len() + 4 {
            let slot = slot_of(&g, max);
            if slot_first(&slot) <= room_end(&room) {
                assert_eq!(joined(&room, &slot).0, all, "a slot of {max} bytes");
                let text = &slot[KEPT_SLOT_HEADER..];
                inside += usize::from(text.starts_with(b"klmnopqrst") || text.starts_with(b"uvwxyz") || text.starts_with(b"45678"));
            }
        }
        assert!(inside >= 3, "slots starting in the wrapped line: {inside}");
        // The room's last row went on into one the slot does not start
        // with (a gap): a line's end between them, not glued.
        let mut g = grid(10, 3);
        write(&mut g, "L0\r\nabcdefghijklmnopqrstuvwxy");
        write(&mut g, "z\r\n");
        let room = room_of(&g, 1 << 16);
        for n in 1..40 {
            write(&mut g, &format!("L{n}\r\n"));
        }
        let (text, _) = joined(&room, &slot_of(&g, 12));
        assert!(text.starts_with("L0\r\nabcdefghij\r\nL"), "{text:?}");
    }

    #[test]
    fn a_room_of_another_epoch_is_not_used() {
        let fill = |g: &mut Grid| {
            for n in 0..20 {
                write(g, &format!("L{n}\r\n"));
            }
        };
        // Cleared (CSI 3 J): the slot alone - the cleared rows not back.
        let mut g = grid(20, 4);
        fill(&mut g);
        let room = room_of(&g, 1 << 16);
        write(&mut g, "\x1b[3Jafter\r\n");
        let slot = slot_of(&g, 1 << 16);
        assert_eq!(joined(&room, &slot), (all_of(&g), 0));
        assert!(!joined(&room, &slot).0.contains("L3\r\n"));
        // The screen cleared (CSI 2 J ends the history's newest row).
        let mut g = grid(20, 4);
        fill(&mut g);
        let room = room_of(&g, 1 << 16);
        write(&mut g, "\x1b[2Jx");
        assert_eq!(joined(&room, &slot_of(&g, 8)).1, 0);
        // Wrapped again at a new width.
        let mut g = grid(20, 4);
        fill(&mut g);
        let room = room_of(&g, 1 << 16);
        g.resize(12, 4);
        let slot = slot_of(&g, 10);
        assert_eq!(joined(&room, &slot).1, 0);
        // A reset.
        let mut g = grid(20, 4);
        fill(&mut g);
        let room = room_of(&g, 1 << 16);
        g.reset(20, 4);
        write(&mut g, "new");
        assert_eq!(joined(&room, &slot_of(&g, 64)), (String::from("new"), 0));
        // A smaller scrollback (the terminal's own history cut): another
        // epoch; the same one again changes nothing.
        let mut d = deeper(80, 3, DEEP_BUDGET);
        for i in 0..40_000 {
            write(&mut d.g, &format!("{i} of them\r\n"));
        }
        let room = room_of(&d.g, 1 << 16);
        d.g.set_scrollback(64 * 1024);
        assert_eq!(joined(&room, &slot_of(&d.g, 64)).1, 0);
        let room = room_of(&d.g, 1 << 16);
        d.g.set_scrollback(64 * 1024);
        assert!(joined(&room, &slot_of(&d.g, 64)).1 > 0);
        assert_eq!(joined(&room, &slot_of(&d.g, 64)).0, joined(&room_of(&d.g, 1 << 16), &slot_of(&d.g, 64)).0);
    }

    #[test]
    #[cfg_attr(miri, ignore)] // many lines: too slow there
    fn a_row_lost_from_the_middle_is_another_epoch() {
        // A row bigger than the terminal's whole budget cannot be taken
        // there (`Deep::take` false) while it still holds older rows:
        // gone from the middle, the older rows' numbers move - the room
        // is not used, the slot comes back alone.
        let fill = |g: &mut Grid, from: usize, to: usize| {
            for i in from..to {
                write(g, &format!("{i}\r\n"));
            }
        };
        let big: String = (0..80).map(|k| format!("\x1b[38;2;{k};{};7mx", 255 - k)).collect::<String>() + "\x1b[m\r\n";
        for with_big in [false, true] {
            let mut d = deeper(80, 3, 512);
            fill(&mut d.g, 0, 21_000);
            assert!(!d.g.deep().unwrap().is_empty(), "the terminal's history holds rows");
            let room = room_of(&d.g, 1 << 16);
            let epoch = d.g.history_numbers().0;
            if with_big {
                write(&mut d.g, &big);
            }
            fill(&mut d.g, 21_000, 42_000);
            assert!(!d.g.deep().unwrap().is_empty());
            let (_, used) = joined(&room, &slot_of(&d.g, 64));
            if with_big {
                assert_ne!(d.g.history_numbers().0, epoch, "the big row was lost: a new epoch");
                assert_eq!(used, 0);
            } else {
                assert_eq!(d.g.history_numbers().0, epoch);
                assert!(used > 0, "the same epoch: the room's rows used");
            }
        }
    }

    #[test]
    fn empty_or_damaged_rooms_and_slots() {
        let mut g = grid(20, 4);
        for n in 0..10 {
            write(&mut g, &format!("L{n}\r\n"));
        }
        let slot = slot_of(&g, 1 << 10);
        let room = room_of(&g, 1 << 10);
        // No room: the slot.
        assert_eq!(joined(&[], &slot).0, all_of(&g));
        assert_eq!(joined(&[0u8; 64], &slot).0, all_of(&g));
        // No slot: nothing, not the room (no number to put it before).
        assert_eq!(joined(&room, &[]), (String::new(), 0));
        // An empty history: a room of no rows.
        let empty = grid(20, 4);
        let none = room_of(&empty, 1 << 10);
        assert_eq!(joined(&none, &slot_of(&empty, 64)), (String::new(), 0));
        // A room too small for one row: its header alone, no row.
        assert_eq!(joined(&room_of(&g, KEPT_ROWS_HEADER + 2), &slot).0, all_of(&g));
        assert_eq!(g.kept_rows(&mut [0u8; 4]), 0);
        // Every cut and every flipped byte of a room: an answer, no panic,
        // and never more than the room's rows and the slot.
        let small = slot_of(&g, 9);
        for cut in 0..room.len().min(200) {
            let _ = joined(&room[..cut], &small);
        }
        for k in 0..room.len().min(200) {
            let mut bad = room.clone();
            bad[k] ^= 0xA5;
            let _ = joined(&bad, &small);
            let mut bad = small.clone();
            if k < bad.len() {
                bad[k] ^= 0x5A;
                let _ = joined(&room, &bad);
            }
        }
        // A crash while the room was written: its mark cleared, unused.
        let mut half = room.clone();
        half[..4].fill(0);
        assert_eq!(joined(&half, &small).1, 0);
        // The alternate screen: the room is left as it was; the slot's
        // lines come after all of the room's rows.
        write(&mut g, "\x1b[?1049hfull screen");
        let mut kept = room.clone();
        assert_eq!(g.kept_rows(&mut kept), 0);
        assert_eq!(kept, room);
        let (text, used) = joined(&room, &slot_of(&g, 64));
        assert!(used > 0 && text.ends_with("full screen") && text.contains("L5\r\n"), "{text:?}");
    }

    #[test]
    fn the_rows_keep_their_numbers_as_a_full_history_drops_its_oldest() {
        let mut g = grid(20, 4);
        let line = |n: usize| format!("L{n}\r\n");
        let mut n = 0;
        while g.history_numbers().1 == 0 && n < 100_000 {
            write(&mut g, &line(n));
            n += 1;
        }
        assert!(g.history_numbers().1 > 0, "the history dropped its oldest");
        let room = room_of(&g, 1 << 12);
        for _ in 0..50 {
            write(&mut g, &line(n));
            n += 1;
        }
        let (text, used) = joined(&room, &slot_of(&g, 1000));
        assert!(used > 10);
        let numbers: Vec<usize> = text.split("\r\n").filter_map(|l| l.strip_prefix('L')?.parse().ok()).collect();
        assert!(numbers.windows(2).all(|w| w[1] == w[0] + 1), "each line once, in order: {numbers:?}");
        assert_eq!(*numbers.last().unwrap(), n - 1);
    }

    #[test]
    #[ignore] // a measure, not a check: cargo test -- --ignored --nocapture
    fn what_writing_a_full_history_down_costs() {
        // small-term-1 (K270): the terminal writes a pane's history room
        // (`kept_text` into 1 MiB) at most every half second while that
        // pane has output. Its cost with a full grid history.
        let mut g = grid(80, 24);
        for n in 0..30_000 {
            write(&mut g, &format!("line {n} of a build's output, plain text as most of it is, {}\r\n", n % 8));
        }
        let mut out = vec![0u8; 1 << 20];
        let started = std::time::Instant::now();
        let rounds = 20;
        let mut length = 0;
        for _ in 0..rounds {
            length = g.kept_text(&mut out);
        }
        std::println!("{} lines of history; {length} bytes written down in {:?} each", g.history_len(), started.elapsed() / rounds);
    }

    #[test]
    fn a_grid_kept_as_text_keeps_its_links() {
        // m8-small-1 (K271's "links' addresses through a crash"): links on
        // the screen and in the history, one wrapped over two lines, one
        // underlined by its own pen too, two beside each other, come back
        // with their addresses; one whose address was changed comes back
        // as text in its look, never a link that reads as whole.
        let mut a = grid(12, 4);
        write(&mut a, "\x1b]8;;https://a.example/1\x1b\\one\x1b]8;;\x1b\\ plain\r\n");
        write(&mut a, "\x1b[32m\x1b]8;id=x;file:///etc/motd\x1b\\a long linked text\x1b]8;;\x1b\\\x1b[m\r\n");
        write(&mut a, "\x1b[4m\x1b]8;;https://u.example\x1b\\u\x1b]8;;\x1b\\\x1b[m\x1b]8;;https://b.example\x1b\\b\x1b]8;;https://c.example\x1b\\c\x1b]8;;\x1b\\\r\n");
        write(&mut a, "\x1b]8;;https://evil\u{202e}.example\x1b\\cut\x1b]8;;\x1b\\\r\n");
        write(&mut a, "last");
        assert!(a.history_len() > 0, "some lines scrolled into the history");
        let mut kept = vec![0u8; 4096];
        let n = a.kept_text(&mut kept);
        let mut b = grid(12, 4);
        b.write_all(&kept[..n], &mut |_| {});
        assert_eq!(read_back(&b), read_back(&a), "the same cells and looks");
        let links = |g: &Grid| -> Vec<Option<(String, bool)>> {
            let history = g.history_len();
            let at = |column: usize, line: usize| -> Option<(String, bool)> {
                let raw = match g.view(history, line) {
                    Err(row) => g.attrs[row][column],
                    Ok(back) => g.history_cell(back, column).1,
                };
                (raw & LINK != 0).then(|| {
                    let entry = &g.links[(raw & COLOUR_MASK) as usize % LINKS];
                    (String::from(core::str::from_utf8(entry.address()).unwrap()), entry.flags & LINK_ALTERED == 0)
                })
            };
            (0..g.lines()).flat_map(|line| (0..g.columns).map(move |column| (column, line))).map(|(column, line)| at(column, line)).collect()
        };
        let (before, after) = (links(&a), links(&b));
        assert_eq!(before.len(), after.len());
        for (k, (x, y)) in before.iter().zip(&after).enumerate() {
            match x {
                Some((address, true)) => assert_eq!(y.as_ref(), Some(&(address.clone(), true)), "cell {k}"),
                // The changed address: plain text now, never whole.
                Some((_, false)) | None => assert_eq!(*y, None, "cell {k}"),
            }
        }
        let whole: std::collections::BTreeSet<_> = after.iter().flatten().map(|(a, _)| a.as_str()).collect();
        assert_eq!(whole.into_iter().collect::<Vec<_>>(), ["file:///etc/motd", "https://a.example/1", "https://b.example", "https://c.example", "https://u.example"]);
        let text = core::str::from_utf8(&kept[..n]).unwrap();
        assert!(!text.contains("evil"), "{text:?}");
        // Each line opens and closes its own links: the newest lines
        // that fit stand alone, as for the looks.
        assert!(text.split("\r\n").all(|line| line.matches("\x1b]8;;").count() % 2 == 0), "{text:?}");
    }

    #[test]
    fn colours_and_styles() {
        let mut g = grid(30, 2);
        write(&mut g, "\x1b[1;3;4;7ma\x1b[22;23;24;27mb\x1b[0m");
        let a = g.attr(0, 0);
        assert!(a.bold() && a.italic() && a.underline() && a.inverse());
        assert_eq!(g.attr(1, 0), Attr(0), "each style off again");
        // The 16 colours, the 256, 24 bits (kept to 4 bits a channel).
        write(&mut g, "\x1b[31;42mc\x1b[91;104md\x1b[38;5;196;48;5;232me\x1b[38;2;255;128;0;48;2;1;2;3mf\x1b[39;49mg");
        let colours = |column: usize| (g.foreground(g.attr(column, 0)), g.background(g.attr(column, 0)));
        assert_eq!(colours(2), (Colour::Index(1), Colour::Index(2)));
        assert_eq!(colours(3), (Colour::Index(9), Colour::Index(12)));
        assert_eq!(colours(4), (Colour::Index(196), Colour::Index(232)));
        // 24-bit colours whole (term-7), not 4 bits a channel.
        assert_eq!(colours(5), (Colour::Rgb(255, 128, 0), Colour::Rgb(1, 2, 3)));
        assert_eq!(colours(6), (Colour::Default, Colour::Default));
        // Numbers missing or out of range make no colour, and are used
        // up: what follows them is not read as a style.
        write(&mut g, "\x1b[0;38;5;300;1mh\x1b[0;38;2;1mi\x1b[0;48;9;4mj\x1b[0;38m");
        assert_eq!((g.foreground(g.attr(7, 0)), g.attr(7, 0).bold()), (Colour::Default, true));
        assert_eq!(g.attr(8, 0), Attr(0));
        assert_eq!(g.attr(9, 0), Attr(0), "an unknown kind of colour ends the SGR");
        // ESC [ m alone resets.
        write(&mut g, "\x1b[1m\x1b[mk");
        assert_eq!(g.attr(10, 0), Attr(0));
        // Erasing uses the background colour (bce), not the style.
        write(&mut g, "\x1b[44;1m\x1b[2K");
        assert_eq!(g.background(g.attr(0, 0)), Colour::Index(4));
        assert!(!g.attr(0, 0).bold());
        // The palette's corners.
        assert_eq!((palette(1), palette(16), palette(231), palette(232), palette(255)), ((205, 0, 0), (0, 0, 0), (255, 255, 255), (8, 8, 8), (238, 238, 238)));
        assert_eq!(Colour::Default.rgb((1, 2, 3)), (1, 2, 3));
    }

    #[test]
    fn strings_and_unknown_sequences_are_swallowed() {
        let mut g = grid(30, 2);
        // A window's title (OSC), ended by BEL and by ST; DCS; a
        // character set; sequences no one knows; a private one.
        write(&mut g, "a\x1b]0;title\x07b\x1b]2;x\x1b\\c\x1bPq#0;1\x1b\\d\x1b(Be\x1b[>1;2zf\x1b[?1000hg\x1b[1 qh\x1b=i");
        assert_eq!(row_text(&g, 0), "abcdefghi");
        // Split anywhere across writes.
        let mut g = grid(30, 2);
        for piece in ["x\x1b", "[3", "1mred\x1b]0", ";t", "itle\x1b", "\\y"] {
            write(&mut g, piece);
        }
        assert_eq!(row_text(&g, 0), "xredy");
        assert_eq!(g.foreground(g.attr(1, 0)), Colour::Index(1));
        // Cancelled by CAN; a control code inside is still done.
        let mut g = grid(30, 2);
        write(&mut g, "a\x1b[3\x18b\x1b[\r3Cc");
        assert_eq!(row_text(&g, 0), "ab c");
        // ESC ESC: the first dropped.
        write(&mut g, "\x1b\x1b[Hz");
        assert_eq!(g.at(0, 0), 'z');
        // Too many numbers: the sequence ignored, up to its end.
        let mut g = grid(30, 2);
        write(&mut g, &format!("\x1b[{}1mq", "1;".repeat(40)));
        assert_eq!((row_text(&g, 0), g.attr(0, 0)), ("q".into(), Attr(0)));
        // A full reset: blank, home, pen and region as new.
        write(&mut g, "\x1b[31m\x1b[1;1r\x1bc");
        assert_eq!((row_text(&g, 0), g.cursor(), g.pen), (String::new(), (0, 0), 0));
    }

    /// A small random number generator (xorshift), the same numbers each run.
    fn random(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    fn sound(g: &Grid) {
        let (columns, rows) = g.size();
        let (column, row) = g.cursor();
        assert!(column <= columns && row < rows, "cursor ({column}, {row}) in {columns}x{rows}");
        assert!(g.top < g.bottom || g.top == 0, "region {}..{}", g.top, g.bottom);
        assert!((g.bottom as usize) < rows);
        assert!(g.escape <= DCS_ESCAPE);
        for back in [0, 1, g.history_len() + 3] {
            for r in 0..rows {
                let _ = g.shown_row_is_plain(back, r);
                for c in 0..columns {
                    let _ = g.shown(back, c, r);
                }
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore)] // a million bytes: too slow there
    fn no_bytes_make_it_panic() {
        // Bytes at random, and bytes made of the pieces sequences are
        // made of - so that many are sequences, half right.
        const PIECES: [&[u8]; 24] = [
            b"\x1b", b"[", b"]", b"?", b";", b":", b"1", b"0", b"9", b"99999999", b"38;5;", b"48;2;", b"m", b"H", b"J", b"K", b"r", b"L", b"M",
            b"@", b"P", b"\x07", b"\n", "中é\u{301}".as_bytes(),
        ];
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut g = grid(13, 7);
        for round in 0..4000 {
            let mut bytes = Vec::new();
            for _ in 0..64 {
                if random(&mut seed).is_multiple_of(2) {
                    bytes.push(random(&mut seed) as u8);
                } else {
                    bytes.extend_from_slice(PIECES[(random(&mut seed) % PIECES.len() as u64) as usize]);
                }
            }
            for &b in &bytes {
                g.write(b, &mut |_| {});
            }
            sound(&g);
            match round % 97 {
                0 => g.resize(1 + (random(&mut seed) % 20) as usize, 1 + (random(&mut seed) % 9) as usize),
                1 => {
                    let (columns, rows) = g.size();
                    assert!(g.adopt(columns, rows));
                }
                _ => {}
            }
            sound(&g);
        }
        // And a grid whose memory is random throughout, adopted or not:
        // carried on with if it is taken, never read outside itself.
        for _ in 0..4 {
            let mut g = grid(13, 7);
            // SAFETY: every field of Grid is a plain integer; any bytes
            // are a value.
            let bytes = unsafe { core::slice::from_raw_parts_mut(&mut *g as *mut Grid as *mut u8, core::mem::size_of::<Grid>()) };
            for b in bytes.iter_mut() {
                *b = random(&mut seed) as u8;
            }
            (g.columns, g.rows, g.column, g.row, g.continuation, g.next_entry, g.last) = (13, 7, 0, 0, 0, 0, (NOWHERE, NOWHERE));
            g.layout = LAYOUT;
            assert!(g.adopt(13, 7));
            sound(&g);
            write(&mut g, "\x1b[2Jafter\n");
            sound(&g);
        }
    }

    // The history (K270).

    #[test]
    fn lines_scrolled_off_the_top_are_kept() {
        let mut g = grid(10, 3);
        write(&mut g, "\x1b[32mgreen\x1b[0m\ntwo\nthree\nfour\nfive");
        assert_eq!(g.history_len(), 2);
        assert_eq!(screen(&g), ["three", "four", "five"]);
        // One line up: the newest kept line at the top.
        let view = |g: &Grid, back: usize| (0..3).map(|r| (0..10).map(|c| g.shown_at(back, c, r)).collect::<String>().trim_end().to_string()).collect::<Vec<_>>();
        assert_eq!(view(&g, 1), ["two", "three", "four"]);
        assert_eq!(view(&g, 2), ["green", "two", "three"]);
        assert_eq!(view(&g, 99), view(&g, 2), "no further than there is");
        assert_eq!(g.foreground(g.shown(2, 0, 0).1), Colour::Index(2), "the looks kept too");
        assert_eq!(g.shown(2, 5, 0).1, Attr(0));
        assert!(g.shown_row_is_plain(2, 0));
        // Marks are kept (k270-more-2; dropped before), and a wide
        // character.
        let mut g = grid(10, 1);
        write(&mut g, "e\u{301}中\nx");
        assert_eq!((g.shown(1, 0, 0).0.chars().collect::<String>(), g.shown(1, 1, 0).0, g.shown(1, 2, 0).0), ("e\u{301}".into(), Cell::Char { c: '中', marks: [' '; MARKS_EACH], count: 0 }, Cell::WideTail));
        assert!(!g.shown_row_is_plain(1, 0));
        // CSI 3 J forgets it.
        write(&mut g, "\x1b[3J");
        assert_eq!(g.history_len(), 0);
    }

    #[test]
    #[cfg_attr(miri, ignore)] // thousands of lines: too slow there
    fn the_history_is_bounded() {
        // By lines: short lines, more than HISTORY_LINES of them.
        let mut g = grid(20, 2);
        for n in 0..HISTORY_LINES + 50 {
            write(&mut g, &format!("{n}\n"));
        }
        assert_eq!(g.history_len(), HISTORY_LINES);
        // HISTORY_LINES + 50 lines written, the last still on the
        // screen: HISTORY_LINES + 49 went up, the last HISTORY_LINES of
        // them kept - from 49.
        let oldest = HISTORY_LINES + 50 - 1 - HISTORY_LINES;
        assert_eq!(g.shown_at(HISTORY_LINES, 0, 0).to_string() + &g.shown_at(HISTORY_LINES, 1, 0).to_string(), oldest.to_string());
        // By words: lines filled to the edge of the widest grid.
        let mut g = grid(MAX_COLUMNS, 2);
        let full = "x".repeat(MAX_COLUMNS);
        for _ in 0..HISTORY_BYTES / MAX_COLUMNS + 20 {
            write(&mut g, &full);
            write(&mut g, "\n");
        }
        let fits = HISTORY_BYTES / row_bytes(MAX_COLUMNS, 0, 0);
        assert!(g.history_len() <= fits && g.history_len() >= fits - 1, "{} lines of {fits}", g.history_len());
        assert_eq!(g.shown_at(g.history_len(), MAX_COLUMNS - 1, 0), 'x', "the oldest kept is whole");
    }

    /// Line `line` (`lines`) cell by cell: its characters and looks, as
    /// the view that shows it reads them.
    fn line_cells(g: &Grid, line: usize, columns: usize) -> Vec<(Cell, u32)> {
        let (back, row) = g.view_of(line);
        (0..columns).map(|column| {
            let (cell, attr) = g.shown(back, column, row);
            (cell, attr.0)
        }).collect()
    }

    /// Text in many looks (k270-scrollback-1's oracle): colours of each
    /// kind, styles, wide characters, lines longer than the width and
    /// short ones, a look changing at every cell, at a row's edge and not
    /// - the same every run (a fixed generator).
    fn many_looks(lines: usize, seed: u64) -> String {
        looks_of(lines, seed, true)
    }

    /// `many_looks`, with 24-bit colours or without (`direct`): a row the
    /// terminal's own history takes keeps its 24-bit colours only as the
    /// nearest of the 256 (k270-more-1, `settled`).
    fn looks_of(lines: usize, seed: u64, direct: bool) -> String {
        let mut state = seed;
        let mut next = move |n: u64| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) % n
        };
        let mut out = String::new();
        for _ in 0..lines {
            let words = next(12);
            for _ in 0..words {
                match next(9) {
                    0 => out.push_str("\x1b[0m"),
                    1 => out.push_str(&format!("\x1b[{}m", 31 + next(7))),
                    2 => out.push_str(&format!("\x1b[38;5;{}m", next(256))),
                    // Foreground only: a scroll fills the new row with the
                    // pen's background (xterm's), which the tall screen,
                    // never scrolled, has not.
                    3 if direct => out.push_str(&format!("\x1b[38;2;{};{};{}m", next(256), next(256), next(256))),
                    4 => out.push_str(&format!("\x1b[{}m", [1, 3, 4, 7, 22, 23, 24, 27][next(8) as usize])),
                    5 => out.push('中'),
                    // Latin-1, a byte in the history; Cyrillic and
                    // Devanagari, a byte and a word (k270-budget-1).
                    7 => out.push(['é', 'ж', 'क'][next(3) as usize]),
                    6 => {
                        // A look a cell, for a few cells.
                        for k in 0..next(8) {
                            out.push_str(&format!("\x1b[{}m{}", 31 + (k % 7), char::from(b'a' + k as u8)));
                        }
                    }
                    _ => {}
                }
                for _ in 0..next(9) {
                    out.push(char::from(b'a' + next(26) as u8));
                }
                out.push(' ');
            }
            // No styled blank at a line's end: the screen's re-wrap and
            // the history's trim one differently (found by this test,
            // the same before k270-scrollback-1; its journal's "What is
            // still missing").
            if out.ends_with(' ') {
                out.pop();
            }
            out.push_str("\r\n");
        }
        out
    }

    #[test]
    fn the_history_keeps_every_look_as_the_screen_had_it() {
        // k270-scrollback-1: a look is kept a change at a time, not a
        // cell at a time. The same text on a screen tall enough to hold
        // it all and on one of three rows, whose history holds the rest:
        // every line the same, character and look, in each - and again
        // after the width changes both ways (the history wrapped again in
        // place, the tall screen by the screen's own reflow).
        for seed in 1..=12 {
            let text = many_looks(100, seed);
            let (mut tall, mut short) = (grid(37, MAX_ROWS), grid(37, 3));
            write(&mut tall, &text);
            write(&mut short, &text);
            for (columns, rows_tall) in [(37, MAX_ROWS), (23, MAX_ROWS), (61, MAX_ROWS), (9, MAX_ROWS), (37, MAX_ROWS)] {
                if (columns, rows_tall) != (37, MAX_ROWS) || tall.size().0 != 37 {
                    tall.resize(columns, rows_tall);
                    short.resize(columns, 3);
                }
                assert!(short.history.sound());
                // Lines up to the cursor's: below it the tall screen has
                // blank rows the short one has not.
                let (tall_lines, short_lines) = (tall.history_len() + tall.cursor().1, short.history_len() + short.cursor().1);
                assert_eq!(tall_lines, short_lines, "seed {seed} at {columns}: the same lines");
                for line in 0..tall_lines {
                    let (kept, shown) = (line_cells(&short, line, columns), line_cells(&tall, line, columns));
                    // Not compared: the blank a wide character leaves at
                    // a row's edge when it wraps to the next. The history
                    // keeps a wrapped row's text only, never that blank
                    // (so a re-wrap does not make it text), and so not its
                    // look - before k270-scrollback-1 as after.
                    let padding = |k: usize| k + 1 == columns && kept[k] == (Cell::Char { c: ' ', marks: [' '; MARKS_EACH], count: 0 }, 0) && matches!(tall.line_at(line + 1, 0), '中');
                    let differs = (0..columns).find(|&k| kept[k] != shown[k] && !padding(k));
                    assert!(differs.is_none(), "seed {seed} at {columns}, line {line}, column {differs:?}: {:?} kept, {:?} shown", differs.map(|k| kept[k]), differs.map(|k| shown[k]));
                }
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore)] // thousands of lines: too slow there
    fn thousands_of_lines_are_kept() {
        // K270's "thousands of lines": a build's output - lines of 36
        // characters with a coloured word in each - HISTORY_LINES of them
        // kept, the oldest whole, in the words the history had for 1000
        // lines of two words a cell.
        let mut g = grid(80, 24);
        for n in 0..HISTORY_LINES + 100 {
            write(&mut g, &format!("\x1b[32mok\x1b[0m line {n:05} of the build's output\r\n"));
        }
        assert_eq!(g.history_len(), HISTORY_LINES);
        let oldest: String = (0..35).map(|column| g.line_at(0, column)).collect();
        let first = HISTORY_LINES + 100 - 23 - HISTORY_LINES;
        assert_eq!(oldest, format!("ok line {first:05} of the build's output"));
        assert_eq!(g.shown(HISTORY_LINES, 0, 0).1, g.shown(1, 0, 0).1, "the coloured word kept its look");
        assert_ne!(g.shown(HISTORY_LINES, 0, 0).1, g.shown(HISTORY_LINES, 3, 0).1);
        // A look at every cell is the worst: fewer rows, but bounded and
        // whole.
        let mut g = grid(MAX_COLUMNS, 2);
        let striped: String = (0..MAX_COLUMNS).map(|k| format!("\x1b[{}mx", 31 + k % 2)).collect();
        for _ in 0..HISTORY_BYTES / MAX_COLUMNS {
            write(&mut g, &striped);
            write(&mut g, "\x1b[0m\r\n");
        }
        let fits = HISTORY_BYTES / row_bytes(MAX_COLUMNS, 0, MAX_COLUMNS - 1);
        assert!(g.history_len() <= fits && g.history_len() + 1 >= fits, "{} rows of {fits}", g.history_len());
        assert!(g.history.sound());
        let row = line_cells(&g, 0, MAX_COLUMNS);
        assert!(row.windows(2).all(|w| w[0].1 != w[1].1), "the oldest kept row keeps a look a cell");
    }

    #[test]
    #[cfg_attr(miri, ignore)] // thousands of rows: too slow there
    fn a_line_whose_start_was_dropped_is_wrapped_again_whole() {
        // k270-scrollback-1: the oldest row of a full history is often
        // the middle of a line whose start was dropped. Its first cell's
        // change of look (against the row dropped) is kept, so that the
        // line's words stay what a re-wrap counts - without it, that line
        // shrank while the others grew, and the whole history was thrown
        // away at the next change of width.
        let mut g = grid(10, 2);
        let line: String = (0..20).map(|k| format!("\x1b[3{}m{}", 1 + k % 7, "abcdefghij")).collect();
        for _ in 0..HISTORY_LINES / 20 + 10 {
            write(&mut g, &line);
            write(&mut g, "\x1b[0m\r\n");
        }
        assert_eq!(g.history_len(), HISTORY_LINES);
        assert!(g.history.row_leads(0), "the oldest row is a line's middle, keeping its change");
        let newest = |g: &Grid| (g.lines() - 200..g.lines()).map(|l| line_cells(g, l, 10)).collect::<Vec<_>>();
        let before = newest(&g);
        g.resize(5, 2);
        assert!(g.history.sound());
        assert!(g.history_len() > HISTORY_LINES / 2, "narrowed: kept, not thrown away ({} rows)", g.history_len());
        g.resize(10, 2);
        assert!(g.history_len() > HISTORY_LINES / 3, "widened again: kept ({} rows)", g.history_len());
        assert_eq!(newest(&g), before, "the newest lines' text and looks as they were");
        assert!(g.history.sound());
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the ring filled many times: too slow there
    fn a_ring_full_of_rows_that_go_on_never_runs_into_its_oldest() {
        // k270-scrollback-1: rows that go on from another keep a change
        // at their first cell; the room a row is given must count it, or
        // the newest row's end runs into the oldest's start. Rows of
        // every length, each a look a cell or one look, the ring filled
        // by words over and over: after every line, the oldest row is
        // whole - its cells the letters written, its looks as written.
        let mut g = grid(MAX_COLUMNS, 2);
        let mut state = 3u64;
        for _ in 0..3000 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let len = 1 + (state >> 33) as usize % (3 * MAX_COLUMNS);
            let striped = (state >> 40) & 1 == 0;
            let line: String = (0..len).map(|k| if striped { format!("\x1b[{}m{}", 31 + k % 2, char::from(b'a' + (k % 26) as u8)) } else { char::from(b'a' + (k % 26) as u8).to_string() }).collect();
            write(&mut g, &format!("\x1b[0m{line}\x1b[0m\r\n"));
            assert!(g.history.sound());
            let oldest = g.history_len();
            let n = g.history.line_len(oldest);
            for column in 0..n {
                let (c, _) = g.history.cell(oldest, column);
                assert!((u32::from(b'a')..=u32::from(b'z')).contains(&c), "oldest row, cell {column} of {n}: {c:#x}");
            }
            let used = (g.history.end as usize + HISTORY_BYTES - g.history.starts[g.history.first as usize] as usize) % HISTORY_BYTES;
            let rows: usize = (1..=oldest).map(|back| {
                let start = g.history.start_back(back);
                let (n, escapes, changes, _) = g.history.shape_at(start);
                row_bytes(n, escapes, changes)
            }).sum();
            assert_eq!(used, rows, "the ring's bytes are its rows'");
        }
    }

    #[test]
    fn a_history_row_read_from_any_words_stays_inside() {
        // A history found after a crash may hold anything (K115): headers
        // that claim more cells or changes than there can be, changes out
        // of order. Every read stays in the ring and in a row's bounds.
        let mut g = grid(20, 2);
        write(&mut g, "\x1b[31ma\x1b[32mb\x1b[0mc\r\nd\r\ne\r\n");
        let mut state = 7u64;
        for round in 0..200 {
            let mut h = unsafe { Box::<Grid>::new_zeroed().assume_init() };
            h.reset(20, 2);
            write(&mut h, "\x1b[31ma\x1b[32mb\x1b[0mc\r\nd\r\ne\r\n");
            for byte in &mut h.history.bytes[..256] {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(round);
                *byte = (state >> 16) as u8;
            }
            for back in 0..=h.history_len() + 1 {
                for column in 0..MAX_COLUMNS + 2 {
                    let _ = h.history.cell(back, column);
                }
                h.history.looks(back, |_| {});
            }
            if h.history.sound() {
                h.resize(7, 2);
                h.resize(20, 2);
            }
        }
        assert_eq!(g.history_len(), 2);
    }

    #[test]
    fn every_character_is_kept_as_it_was_put_and_latin_costs_a_byte() {
        // k270-budget-1: ASCII and Latin-1 a byte a cell; a wide
        // character's tail a byte. k270-bmp-1: any other character of the
        // BMP a byte and a UTF-16 unit (two), one past it a byte and a
        // surrogate pair (four). Read back exactly as put, a look a cell
        // or not, at every edge of the forms: U+00FF and U+0100, U+FFFF and
        // U+10000, either side of the surrogates, U+10FFFF. What is not a
        // character (a surrogate's code point, past U+10FFFF, a marked
        // cell whose entry is gone: only memory after a crash) is kept
        // as U+FFFD, one unit - never written as a surrogate.
        let mut g = grid(30, 2);
        let used = |g: &Grid| (g.history.end as usize + HISTORY_BYTES - g.history.starts[g.history.first as usize] as usize) % HISTORY_BYTES;
        let row: [u32; 20] = [
            u32::from(b'a'), 0x7F, 0xA0, 0xE9, 0xFF, 0x100, 0x80, 0x9F, 0x301, 0x436, 0x4E2D, WIDE, 0xD7FF, 0xE000, 0xFFFF, 0x1_0000, 0x1F600, WIDE, 0x10_FFFF, 0xFFFD,
        ];
        // a, DEL, NBSP, é, ÿ, WIDE twice: a byte each. Ā, 0x80, 0x9F, the
        // lone combining acute, ж, 中, U+D7FF, U+E000, U+FFFF, U+FFFD: a
        // unit. U+10000, 😀, U+10FFFF: two.
        let units = 10 + 2 * 3;
        assert_eq!(row.iter().map(|&c| units_of(c)).sum::<usize>(), units);
        for striped in [false, true] {
            g.history.clear();
            let look = |k: usize| if striped { 31 + k as u32 % 3 } else { 7 };
            g.history.push(row.len(), |k| (row[k], look(k)));
            for (k, &c) in row.iter().enumerate() {
                assert_eq!(g.history.cell(1, k), (c, look(k)), "cell {k}, striped {striped}");
            }
            let changes = if striped { row.len() - 1 } else { 0 };
            assert_eq!(used(&g), row_bytes(row.len(), units, changes));
            let mut whole = Vec::new();
            g.history.row_into(g.history.start_back(1), |column, cell, _| whole.push((column, cell)));
            assert_eq!(whole, (0..row.len()).map(|k| (k, (row[k], look(k)))).collect::<Vec<_>>(), "read whole, the same");
            // The changes found past the units (`changes_at`: the colours
            // in use, `map_attrs`).
            let mut seen = Vec::new();
            g.history.looks(1, |l| seen.push(l));
            assert_eq!(seen, if striped { (0..row.len()).map(look).collect() } else { vec![7] });
        }
        // The BMP without a pair in the row: each escaped cell's unit found
        // by its count alone (`cell_at`'s quick way), at every column.
        let bmp: Vec<u32> = (0..MAX_COLUMNS as u32).map(|k| if k % 3 == 0 { u32::from(b'a') + k % 26 } else { 0x100 + k * 199 % 0xD700 }).collect();
        g.history.clear();
        g.history.push(bmp.len(), |k| (bmp[k], 0));
        assert!((0..bmp.len()).all(|k| g.history.cell(1, k).0 == bmp[k]));
        assert_eq!(get32(&g.history.bytes, g.history.start_back(1)) & PAIRS, 0, "no pair: no walk");
        assert_eq!(used(&g), row_bytes(bmp.len(), bmp.len() - bmp.len().div_ceil(3), 0));
        // A row across the ring's end, its cells on both sides of it: the
        // escaped cells before each counted in both slices (`Store::count`).
        for cut in [1, 5, 9, 12, 13, 30] {
            g.history.clear();
            g.history.end = (HISTORY_BYTES - cut) as u32;
            let mixed: Vec<u32> = (0..24u32).map(|k| if k % 4 == 1 { u32::from(b'a') + k } else { 0x430 + k }).collect();
            g.history.push(mixed.len(), |k| (mixed[k], 0));
            let mut whole = Vec::new();
            g.history.row_into(g.history.start_back(1), |_, (c, _), _| whole.push(c));
            assert_eq!(((0..mixed.len()).map(|k| g.history.cell(1, k).0).collect::<Vec<_>>(), whole), (mixed.clone(), mixed.clone()), "{cut} bytes before the end");
        }
        // Not characters: U+FFFD, a unit each, read either way.
        let bad = [0xD800, 0xDBFF, 0xDC00, 0xDFFF, 0x11_0000, 0x1F_FFFF, 0x8000_0005, u32::from(b'x')];
        g.history.clear();
        g.history.push(bad.len(), |k| (bad[k], 0));
        let mut whole = Vec::new();
        g.history.row_into(g.history.start_back(1), |_, (c, _), _| whole.push(c));
        let kept = [REPLACEMENT; 7].into_iter().chain([u32::from(b'x')]).collect::<Vec<_>>();
        assert_eq!(((0..bad.len()).map(|k| g.history.cell(1, k).0).collect::<Vec<_>>(), whole), (kept.clone(), kept));
        assert_eq!(used(&g), row_bytes(bad.len(), 7, 0), "never written as a surrogate (or two units)");
        // A byte no character is written as (memory after a crash): U+FFFD,
        // read either way.
        g.history.clear();
        g.history.push(2, |k| ([u32::from(b'y'), u32::from(b'x')][k], 0));
        let start = g.history.start_back(1);
        g.history.bytes[start + 9] = 0x85;
        let mut whole = Vec::new();
        g.history.row_into(start, |_, (c, _), _| whole.push(c));
        assert_eq!((g.history.cell(1, 1).0, whole[1]), (REPLACEMENT, REPLACEMENT));
        // A plain line of a build's output: eight bytes and its characters.
        g.history.clear();
        write(&mut g, "plain text\r\n\r\n");
        assert_eq!(used(&g), row_bytes(10, 0, 0));
        assert_eq!(row_bytes(10, 0, 0), 18);
        // Through the screen: a marked cell kept with its mark - its base
        // and mark in the list, PAIRS set (k270-more-2; its marks were
        // dropped before) - a lone mark its own cell, a wide character's
        // tail.
        let mut g = grid(30, 2);
        write(&mut g, "e\u{301}\r\n\u{301}中😀ж\r\n\r\n");
        assert_eq!(g.history_len(), 2);
        let line = |back: usize| (0..g.history.line_len(back)).map(|k| g.history.cell(back, k).0).collect::<Vec<_>>();
        assert_eq!((line(2), line(1)), (vec![u32::from(b'e') | MARKED], vec![0x301, 0x4E2D, WIDE, 0x1F600, WIDE, 0x436]));
        assert_eq!(g.history.marks(2, 0), [0x301, 0, 0]);
        assert_eq!(used(&g), row_bytes(1, 2, 0) + row_bytes(6, 5, 0));
    }

    #[test]
    fn a_rows_escaped_characters_read_from_any_units_stay_inside() {
        // k270-bmp-1: the list of a row's escaped characters holds no
        // columns, and memory after a crash may hold anything in it: a
        // surrogate without its other half, a pair where the header counts
        // one unit, fewer units than escaped cells. Each such cell reads
        // as U+FFFD or as a character of the row's own list; `cell_at`
        // and `row_into` agree on the rows this code wrote; nothing is read
        // past the list's units.
        let mut g = grid(20, 2);
        let row = [0x436u32, 0x1F600, WIDE, 0x4E2D, WIDE, u32::from(b'z'), 0x10_FFFF];
        g.history.push(row.len(), |k| (row[k], 0));
        let start = g.history.start_back(1);
        let at = start + 8 + row.len();
        let read = |g: &Grid| {
            let mut whole = Vec::new();
            g.history.row_into(start, |_, (c, _), _| whole.push(c));
            ((0..row.len()).map(|k| g.history.cell(1, k).0).collect::<Vec<_>>(), whole)
        };
        assert_eq!(read(&g), (row.to_vec(), row.to_vec()), "a pair in the row: the list walked");
        // The header's PAIRS lost: each escaped cell's place taken as the
        // count before it - a unit of the row's own list (中 one late, the
        // low half where 中 was read as U+FFFD), nothing from outside it.
        let header = get32(&g.history.bytes, start);
        put32(&mut g.history.bytes, start, header & !PAIRS);
        assert_eq!(read(&g).0, [0x436, 0x1F600, WIDE, REPLACEMENT, WIDE, u32::from(b'z'), 0x4E2D]);
        put32(&mut g.history.bytes, start, header);
        // The units as they are: ж, 😀's two halves, 中, U+10FFFF's two.
        let units = |g: &Grid| (0..7).map(|i| get16(&g.history.bytes, at + 2 * i)).collect::<Vec<_>>();
        assert_eq!(units(&g)[..6], [0x436, 0xD83D, 0xDE00, 0x4E2D, 0xDBFF, 0xDFFF]);
        let fresh = |g: &mut Grid| {
            g.history.clear();
            g.history.push(row.len(), |k| (row[k], 0));
            assert_eq!(g.history.start_back(1), start);
        };
        let both = |g: &Grid| {
            let (one, whole) = read(g);
            assert_eq!(one, whole, "cell_at and row_into read the same");
            one
        };
        let (z, a) = (u32::from(b'z'), u32::from(b'A'));
        // 😀's high half alone (its low half made a letter): U+FFFD, and
        // the letter is the next escaped cell's - the rest move along by
        // one unit.
        put16(&mut g.history.bytes, at + 4, 0x41);
        assert_eq!(both(&g), [0x436, REPLACEMENT, WIDE, a, WIDE, z, 0x4E2D]);
        // A low half alone, first: U+FFFD, one unit (the next cell reads
        // the next unit).
        fresh(&mut g);
        put16(&mut g.history.bytes, at + 2, 0xDC00);
        assert_eq!(both(&g), [0x436, REPLACEMENT, WIDE, REPLACEMENT, WIDE, z, 0x4E2D]);
        // The header's units cut short: escaped cells past the list's end
        // read U+FFFD, never the units after it (here the rest of the row's
        // own list, in memory after a crash the changes or the next row) -
        // nor half a pair whose other half is past it.
        let header = get32(&g.history.bytes, start);
        assert!(header & PAIRS != 0);
        let cut = |g: &mut Grid, to: u32| put32(&mut g.history.bytes, start, header & !(UNITS << UNITS_SHIFT) | to << UNITS_SHIFT);
        fresh(&mut g);
        cut(&mut g, 3);
        assert_eq!(both(&g), [0x436, 0x1F600, WIDE, REPLACEMENT, WIDE, z, REPLACEMENT], "中 just past the end");
        cut(&mut g, 2);
        assert_eq!(both(&g), [0x436, REPLACEMENT, WIDE, REPLACEMENT, WIDE, z, REPLACEMENT], "😀's low half past the end");
        // A header whose units say more than a cell can take (its base
        // and its marks, UNITS_EACH since k270-more-2): no more are read.
        put32(&mut g.history.bytes, start, header | UNITS << UNITS_SHIFT);
        assert_eq!(g.history.shape_at(start).1, UNITS_EACH * row.len());
    }

    #[test]
    fn clearing_the_screen_ends_the_line_the_history_had_going_on() {
        // term-19: a long line's first row scrolled into the history goes
        // on onto the screen; `CSI 2 J` clears the screen, and the
        // history's last row no longer goes on (k270-budget-1 rewrote how
        // the header's mark is cleared). A re-wrap then leaves it alone.
        let mut g = grid(10, 2);
        write(&mut g, "first\r\n0123456789abcdefghijklm");
        assert!(g.history.continues(1), "the long line's first row goes on");
        write(&mut g, "\x1b[2J");
        assert!(!g.history.continues(1), "cleared: it ends there");
        assert_eq!(g.history.line_len(1), 10);
        g.resize(20, 2);
        assert_eq!((g.history.line_len(1), g.line_at(g.history_len() - 1, 0)), (10, '0'), "not joined with the cleared screen");
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the ring filled: too slow there
    fn a_full_history_in_every_script_is_wrapped_again_whole() {
        // k270-budget-1: a character in a word costs the same in any row,
        // so a line's bytes still move with its rows when it is cut again.
        // Were it otherwise (a row's characters kept a byte or a word each
        // by the row), narrowing would shrink some lines' bytes while
        // their rows grew, and the history - full here, its oldest line
        // cut - would be thrown away (rewrap's refusal).
        let mut g = grid(80, 4);
        let scripts = ["abc", "éñü", "жзи", "कखग", "中文", "😀"];
        let mut n = 0;
        while n < 4 * HISTORY_LINES / 3 {
            let mut line = String::new();
            for k in 0..(n * 7) % 150 {
                line.push_str(scripts[(n + k) % scripts.len()]);
                if k % 5 == 0 {
                    line.push_str(&format!("\x1b[3{}m", k % 8));
                }
            }
            write(&mut g, &format!("{line}\x1b[0m\r\n"));
            n += 1;
        }
        let used = (g.history.end as usize + HISTORY_BYTES - g.history.starts[g.history.first as usize] as usize) % HISTORY_BYTES;
        assert!(used + 2 * row_bytes(MAX_COLUMNS, MAX_COLUMNS, MAX_COLUMNS) > HISTORY_BYTES, "full: the oldest rows dropped ({used} bytes used)");
        let rows = g.history_len();
        let newest = |g: &Grid, columns: usize| (g.lines() - 300..g.lines()).map(|l| line_cells(g, l, columns)).collect::<Vec<_>>();
        let before = newest(&g, 80);
        // Fewer rows only where the oldest lines no longer fit (at 7
        // columns 20,000 rows hold less than 4131 did at 80, and stay
        // fewer when widened again); never none, a refusal.
        for columns in [33, 7, 120, 80] {
            g.resize(columns, 4);
            assert!(g.history.sound());
            assert!(g.history_len() > rows / 4, "at {columns}: kept, not thrown away ({} rows; {rows} at 80 before)", g.history_len());
        }
        assert_eq!(newest(&g, 80), before, "the newest lines' text and looks as they were");
    }

    #[test]
    fn a_kept_grid_with_sequences_is_put_right() {
        let mut g = grid(20, 4);
        write(&mut g, "a\nb\nc\nd\ne\x1b[2;3r\x1b[31");
        // Half a sequence, a region and saved cursor out of the grid, a
        // history that cannot be read.
        (g.top, g.bottom, g.saved, g.main_cursor) = (3, 2, [99, 99, 0], [500, 500, 0]);
        g.history.first = HISTORY_LINES as u32;
        assert!(g.adopt(20, 4));
        assert_eq!((g.escape, g.top, g.bottom, g.history_len()), (GROUND, 0, 3, 0));
        write(&mut g, "x\x1b8y");
        assert_eq!(g.cursor(), (20, 3), "the saved cursor was put in the corner");
        // A history that can be read is kept.
        let mut g = grid(20, 2);
        write(&mut g, "kept\nb\nc");
        assert!(g.adopt(20, 2));
        assert_eq!((g.history_len(), g.shown_at(1, 0, 0)), (1, 'k'));
    }

    #[test]
    fn titles_are_kept_cleaned_and_never_shown() {
        // term-17: OSC 0 and 2, ended by BEL or ST, split anywhere.
        let mut g = Grid::new(20, 3);
        write(&mut g, "a\x1b]0;my build\x07b");
        assert_eq!(g.take_title(), Some("my build"));
        assert_eq!(g.take_title(), None, "once");
        for (k, byte) in "\x1b]2;two parts\x1b\\".bytes().enumerate() {
            g.write(byte, &mut |_| {});
            if k == 3 {
                assert_eq!(g.take_title(), None);
            }
        }
        assert_eq!(g.take_title(), Some("two parts"));
        // Nothing of it on the screen: "a" and "b" only.
        assert_eq!(row_text(&g, 0).trim_end(), "ab");
        // Controls and bidi controls out - a title cannot turn itself
        // round ("\u{202E}gpj.exe" would show as "exe.jpg").
        write(&mut g, "\x1b]0;x\u{202E}gpj.exe\u{2066}\u{2069}\u{200F}\u{85}\x08y\x07");
        assert_eq!(g.take_title(), Some("xgpj.exey"));
        let mut out = [0u8; TITLE_BYTES];
        let n = clean_title(b"ok\xff\xfe!", &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]), Ok("ok\u{FFFD}\u{FFFD}!"), "each byte that is not UTF-8");
        let n = clean_title("\u{202A}\u{202B}\u{202C}\u{202D}\u{2067}\u{2068}\u{200E}\u{61C}z".as_bytes(), &mut out);
        assert_eq!(&out[..n], b"z");
        // At most TITLE_CHARS; a string too long for the grid is cut.
        let long = std::format!("\x1b]2;{}\x07", "\u{4E2D}".repeat(5000));
        write(&mut g, &long);
        assert_eq!(g.take_title().map(|t| t.chars().count()), Some(TITLE_CHARS));
        // Cancelled (CAN), or another kind: nothing.
        write(&mut g, "\x1b]0;no\x18\x1b]1;icon\x07\x1b]4;1;rgb:00/00/00\x07");
        assert_eq!(g.take_title(), None);
        // An ESC that is not ST drops the string and starts its sequence.
        write(&mut g, "\x1b]0;lost\x1b[2J");
        assert_eq!(g.take_title(), None);
    }

    #[test]
    fn a_clipboard_request_is_kept_for_the_terminal_to_decide() {
        // term-17: OSC 52, base64. The grid only reads it; the terminal
        // decides (a setting, off unless allowed).
        let mut g = Grid::new(20, 3);
        write(&mut g, "\x1b]52;c;aGVsbG8gd29ybGQ=\x07");
        assert_eq!(g.take_clipboard(), Some(ClipboardRequest::Set(b"hello world")));
        assert_eq!(g.take_clipboard(), None);
        write(&mut g, "\x1b]52;;bmV3bGluZQpybSAtcmYgfg==\x1b\\");
        assert_eq!(g.take_clipboard(), Some(ClipboardRequest::Set(b"newline\nrm -rf ~")), "the bytes as they are: pasting is bracketed");
        write(&mut g, "\x1b]52;c;?\x07");
        assert_eq!(g.take_clipboard(), Some(ClipboardRequest::Query));
        for bad in ["@@@@", "aGVsbG9", "aGVsbG8=x", "a===", "aGV=bG8=", "YQ=", "Y"] {
            write(&mut g, &std::format!("\x1b]52;c;{bad}\x07"));
            assert_eq!(g.take_clipboard(), Some(ClipboardRequest::Bad), "{bad:?}");
        }
        // Unpadded is taken.
        write(&mut g, "\x1b]52;c;YWI\x07");
        assert_eq!(g.take_clipboard(), Some(ClipboardRequest::Set(b"ab")));
        // Too long: refused whole, never cut.
        let big = std::format!("\x1b]52;c;{}\x07", "QUFB".repeat(OSC_MAX));
        write(&mut g, &big);
        assert_eq!(g.take_clipboard(), Some(ClipboardRequest::TooLong));
        let just = std::format!("\x1b]52;c;{}\x07", "QUFB".repeat(OSC_CLIPBOARD_MAX / 3 + 1));
        write(&mut g, &just);
        assert_eq!(g.take_clipboard(), Some(ClipboardRequest::TooLong));
        // A request left from a crashed program is not the new shell's.
        write(&mut g, "\x1b]52;c;YQ==\x07");
        g.reset(20, 3);
        assert_eq!(g.take_clipboard(), None);
    }
    #[test]
    fn the_left_and_right_margins_bound_text_and_its_wraps() {
        // k269-margins-1 (K269): DECLRMM (CSI ? 69 h) and DECSLRM (CSI
        // Pl ; Pr s), as xterm. Text put inside the margins wraps at the
        // right one to the left one of the next row, and the row is no
        // line that goes on (reflow must not join a column of text).
        let mut g = grid(10, 5);
        write(&mut g, "\x1b[?69h\x1b[3;6s");
        assert_eq!((g.margins(), g.cursor()), ((2, 5), (0, 0)), "set, and the cursor home");
        write(&mut g, "\x1b[1;3Habcdefg");
        assert_eq!((row_text(&g, 0), row_text(&g, 1)), ("  abcd".into(), "  efg".into()));
        assert_eq!((g.wrapped[0], g.wrapped[1]), (0, 0));
        // A colour between two characters keeps the wrap that is due.
        write(&mut g, "\x1b[3;3Hwxyz\x1b[1mQ");
        assert_eq!((row_text(&g, 2), row_text(&g, 3)), ("  wxyz".into(), "  Q".into()));
        // Any move ends it: CR, then the next character at the left margin.
        write(&mut g, "\x1b[5;3Hwxyz\rR");
        assert_eq!(row_text(&g, 4), "  Rxyz");
        // Backspace stops at the left margin; from the wrap due, it goes
        // back from the margin's column.
        write(&mut g, "\x1b[1;3H\x08\x08");
        assert_eq!(g.cursor(), (2, 0));
        write(&mut g, "\x1b[1;3Habcd");
        assert_eq!(g.cursor(), (5, 0), "the wrap due: shown on the margin's column");
        write(&mut g, "\x08");
        assert_eq!(g.cursor(), (4, 0));
        // Right of the right margin: text goes to the screen's edge.
        write(&mut g, "\x1b[2;8HAB");
        assert_eq!(row_text(&g, 1), "  efg  AB");
        // Fewer than two columns, or the left past the right: nothing.
        write(&mut g, "\x1b[5;5s");
        assert_eq!(g.margins(), (2, 5));
        write(&mut g, "\x1b[7;3s");
        assert_eq!(g.margins(), (2, 5));
        // CSI s alone, DECLRMM on: the whole width.
        write(&mut g, "\x1b[s");
        assert_eq!(g.margins(), (0, 9));
        // Setting them homes the cursor: the left margin's column in
        // origin mode.
        write(&mut g, "\x1b[3;5H\x1b[4;8s");
        assert_eq!(g.cursor(), (0, 0));
        write(&mut g, "\x1b[2;4r\x1b[?6h\x1b[3;5H\x1b[3;6s");
        assert_eq!(g.cursor(), (2, 1));
    }

    #[test]
    fn without_declrmm_csi_s_saves_the_cursor() {
        // k269-margins-1: DECSLRM only while DECLRMM is on; else CSI s is
        // SCOSC as before, and the margins are the screen's edges.
        let mut g = grid(10, 5);
        write(&mut g, "\x1b[2;3H\x1b[3;6s\x1b[5;5H\x1b[u");
        assert_eq!((g.cursor(), g.margins()), ((2, 1), (0, 9)), "CSI 3;6 s saved the cursor");
        // Margins set, then DECLRMM reset: the edges again, and they stay
        // so when it is set again.
        write(&mut g, "\x1b[?69h\x1b[3;6s\x1b[?69l");
        assert_eq!(g.margins(), (0, 9));
        write(&mut g, "\x1b[?69h");
        assert_eq!(g.margins(), (0, 9));
        // The soft reset, the full reset and a resize: the edges.
        write(&mut g, "\x1b[3;6s\x1b[!p");
        assert_eq!(g.margins(), (0, 9));
        write(&mut g, "\x1b[3;6s\x1bc\x1b[?69h");
        assert_eq!(g.margins(), (0, 9));
        write(&mut g, "\x1b[3;6s");
        g.resize(12, 5);
        assert_eq!(g.margins(), (0, 11), "a new width");
        write(&mut g, "\x1b[3;6s");
        g.resize(12, 6);
        assert_eq!(g.margins(), (0, 11), "new rows only");
        // A grid from memory with margins that make no sense: the edges.
        for (left, right) in [(7, 3), (3, 3), (2, 12), (2, 99)] {
            (g.left, g.right) = (left, right);
            assert_eq!(g.margins(), (0, 11), "{left}..{right}");
        }
        // Sound ones while DECLRMM is off: the edges too.
        (g.left, g.right) = (2, 5);
        write(&mut g, "\x1b[?69l");
        (g.left, g.right) = (2, 5);
        assert_eq!(g.margins(), (0, 11), "DECLRMM off");
    }

    /// The rows of a grid as text, for the margins' tests.
    fn cells_text(g: &Grid) -> Vec<String> {
        (0..g.size().1).map(|r| (0..g.size().0).map(|c| g.at(c, r)).collect()).collect()
    }

    fn lettered(columns: usize, rows: usize) -> Box<Grid> {
        let mut g = grid(columns, rows);
        let text: Vec<String> = (0..rows).map(|r| (0..columns).map(|c| char::from(b'A' + ((r * columns + c) % 26) as u8)).collect()).collect();
        write(&mut g, &text.join("\r\n"));
        g
    }

    #[test]
    fn the_margins_scroll_only_what_is_between_them() {
        // k269-margins-1: a line feed at the region's bottom, SU, SD and
        // RI move the rows' cells between the margins only; none goes to
        // the history.
        let mut g = lettered(6, 3);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[3;2H\n");
        assert_eq!(cells_text(&g), ["AHIJEF", "GNOPKL", "M   QR"]);
        assert_eq!((g.history_len(), g.cursor()), (0, (1, 2)));
        // Outside the margins at the bottom: no scroll, the cursor stays.
        write(&mut g, "\x1b[3;6H\x1bD");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("AHIJEF", (5, 2)));
        // RI at the top, inside: down.
        write(&mut g, "\x1b[1;3H\x1bM");
        assert_eq!(cells_text(&g), ["A   EF", "GHIJKL", "MNOPQR"]);
        // SU and SD.
        write(&mut g, "\x1b[S");
        assert_eq!(cells_text(&g), ["AHIJEF", "GNOPKL", "M   QR"]);
        write(&mut g, "\x1b[2T");
        assert_eq!(cells_text(&g), ["A   EF", "G   KL", "MHIJQR"]);
        // With a region too: only its rows.
        let mut g = lettered(6, 4);
        write(&mut g, "\x1b[2;3r\x1b[?69h\x1b[2;4s\x1b[S");
        assert_eq!(cells_text(&g), ["ABCDEF", "GNOPKL", "M   QR", "STUVWX"]);
    }

    #[test]
    fn lines_and_characters_go_in_and_out_between_the_margins() {
        // k269-margins-1: IL and DL from inside the margins move their
        // columns only, the cursor to the left margin; from outside,
        // nothing. ICH and DCH stop at the right margin from inside.
        let mut g = lettered(6, 3);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[1;3H\x1b[L");
        assert_eq!((cells_text(&g), g.cursor()), (vec!["A   EF".to_string(), "GBCDKL".into(), "MHIJQR".into()], (1, 0)));
        write(&mut g, "\x1b[M");
        assert_eq!(cells_text(&g), ["ABCDEF", "GHIJKL", "M   QR"]);
        write(&mut g, "\x1b[1;6H\x1b[L");
        assert_eq!(cells_text(&g), ["ABCDEF", "GHIJKL", "M   QR"], "outside the margins: nothing");
        write(&mut g, "\x1b[1;1H\x1b[M");
        assert_eq!(cells_text(&g), ["ABCDEF", "GHIJKL", "M   QR"], "nor left of them");
        write(&mut g, "\x1b[1;2H\x1b[@");
        assert_eq!(cells_text(&g)[0], "A BCEF");
        write(&mut g, "\x1b[2;2H\x1b[P");
        assert_eq!(cells_text(&g)[1], "GIJ KL");
        // Outside them, to the screen's edge, as before.
        write(&mut g, "\x1b[3;5H\x1b[P");
        assert_eq!(cells_text(&g)[2], "M   R ");
        // Insert mode: the row moves right up to the margin only.
        let mut g = lettered(6, 1);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[4h\x1b[1;2Hx");
        assert_eq!(cells_text(&g)[0], "AxBCEF");
        // No wrapping (DECAWM off): the margin's column written over.
        let mut g = grid(6, 2);
        write(&mut g, "\x1b[?7l\x1b[?69h\x1b[1;4s\x1b[1;1Habcdef");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor().1), ("abcf  ", 0));
    }

    #[test]
    fn columns_go_in_and_out_decic_decdc() {
        // k269-columns-1: DECIC (CSI Pn ' }) and DECDC (CSI Pn ' ~), as
        // xterm's xtermColScroll: columns in or out at the cursor's, in
        // every row of the scrolling region, up to the right margin; the
        // cursor stays. 0 or none is 1.
        let mut g = lettered(6, 3);
        write(&mut g, "\x1b[1;3H\x1b['}");
        assert_eq!((cells_text(&g), g.cursor()), (vec!["AB CDE".to_string(), "GH IJK".into(), "MN OPQ".into()], (2, 0)));
        let mut g = lettered(6, 3);
        write(&mut g, "\x1b[2;3H\x1b[0'~");
        assert_eq!((cells_text(&g), g.cursor()), (vec!["ABDEF ".to_string(), "GHJKL ".into(), "MNPQR ".into()], (2, 1)));
        write(&mut g, "\x1b[2'}");
        assert_eq!(cells_text(&g), ["AB  DE", "GH  JK", "MN  PQ"]);
        // A huge count: the rest of each row, no more.
        let mut g = lettered(6, 2);
        write(&mut g, "\x1b[1;5H\x1b[4294967295'}");
        assert_eq!(cells_text(&g), ["ABCD  ", "GHIJ  "]);
        let mut g = lettered(6, 2);
        write(&mut g, "\x1b[1;2H\x1b[99999'~");
        assert_eq!(cells_text(&g), ["A     ", "G     "]);
        // At the last column.
        let mut g = lettered(6, 1);
        write(&mut g, "\x1b[1;6H\x1b['~");
        assert_eq!(cells_text(&g), ["ABCDE "]);
        // Between the margins: their columns only, up to the right one.
        let mut g = lettered(6, 3);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[1;3H\x1b['}");
        assert_eq!((cells_text(&g), g.cursor()), (vec!["AB CEF".to_string(), "GH IKL".into(), "MN OQR".into()], (2, 0)));
        write(&mut g, "\x1b[2'~");
        assert_eq!(cells_text(&g), ["AB  EF", "GH  KL", "MN  QR"]);
        let mut g = lettered(6, 1);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[1;2H\x1b['~");
        assert_eq!(cells_text(&g), ["ACD EF"], "at the left margin");
        let mut g = lettered(6, 1);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[1;4H\x1b['}");
        assert_eq!(cells_text(&g), ["ABC EF"], "at the right margin");
        // Outside the margins, right or left of them: nothing (xterm
        // ignores it), the cursor where it was.
        for at in ["\x1b[1;5H", "\x1b[1;1H", "\x1b[1;6H"] {
            for code in ["\x1b['}", "\x1b['~"] {
                let mut g = lettered(6, 2);
                write(&mut g, "\x1b[?69h\x1b[2;4s");
                write(&mut g, at);
                let cursor = g.cursor();
                write(&mut g, code);
                assert_eq!((cells_text(&g), g.cursor()), (vec!["ABCDEF".to_string(), "GHIJKL".into()], cursor), "{at:?} {code:?}");
            }
        }
        // The scrolling region's rows only; from outside it, nothing.
        let mut g = lettered(6, 4);
        write(&mut g, "\x1b[2;3r\x1b[3;2H\x1b['}");
        assert_eq!(cells_text(&g), ["ABCDEF", "G HIJK", "M NOPQ", "STUVWX"]);
        write(&mut g, "\x1b[4;2H\x1b['~\x1b[1;2H\x1b['~");
        assert_eq!(cells_text(&g), ["ABCDEF", "G HIJK", "M NOPQ", "STUVWX"], "from outside the region");
        // A wrap due at the screen's edge: at the last column, as xterm.
        let mut g = grid(4, 2);
        write(&mut g, "abcd\x1b['~");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("abc ", (3, 0)));
        write(&mut g, "x");
        assert_eq!(cells_text(&g), ["abcx", "    "], "the wrap ended: written over, not on the next row");
        // A wrap due at the right margin: at the margin's column, which is
        // inside them.
        let mut g = grid(6, 2);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[1;2Habc\x1b['}");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), (" ab   ", (3, 0)));
        // Ignored: a wrap due stays due.
        let mut g = grid(4, 3);
        write(&mut g, "\x1b[2;3r\x1b[1;1Habcd\x1b['}x");
        assert_eq!(cells_text(&g), ["abcd", "x   ", "    "]);
        // Wide characters move whole, and one the move would cut is blank;
        // marks stay with their character.
        let mut g = grid(5, 1);
        write(&mut g, "\u{4e2d}e\u{301}\x1b[1;1H\x1b['}");
        assert_eq!((g.at(1, 0), g.at(3, 0)), ('\u{4e2d}', 'e'));
        assert_eq!(g.cell(3, 0).chars().collect::<String>(), "e\u{301}");
        write(&mut g, "\x1b[2'}");
        assert_eq!(cells_text(&g), ["   \u{4e2d} "], "its tail pushed off: blank");
        let mut g = grid(5, 1);
        write(&mut g, "a\u{4e2d}bc\x1b[1;3H\x1b['~");
        assert_eq!(cells_text(&g)[0], "a bc ", "cut at its tail: both halves blank");
        // A row that went on into the next no longer does.
        let mut g = grid(4, 2);
        write(&mut g, "abcdef\x1b[1;2H\x1b['}");
        assert_eq!((cells_text(&g), g.wrapped[0]), (vec!["a bc".to_string(), "e f ".into()], 0));
        // What moved is redrawn; nothing, when ignored.
        let mut g = lettered(6, 2);
        assert_eq!(write(&mut g, "\x1b[1;2H\x1b['}"), [Damage::Scrolled]);
        assert_eq!(write(&mut g, "\x1b['~"), [Damage::Scrolled]);
        assert_eq!(write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[1;6H\x1b['}\x1b['~"), []);
        // Near misses: another final, another intermediate, a marker.
        for code in ["\x1b['|", "\x1b[\"}", "\x1b[?'}", "\x1b[>'~", "\x1b[$~"] {
            let mut g = lettered(6, 1);
            write(&mut g, "\x1b[1;3H");
            write(&mut g, code);
            assert_eq!(cells_text(&g)[0], "ABCDEF", "{code:?}");
        }
        // Cancelled (CAN): the final byte is text.
        let mut g = lettered(6, 1);
        write(&mut g, "\x1b[1;3H\x1b['\x18}");
        assert_eq!(cells_text(&g)[0], "AB}DEF");
        // Written a byte at a time: the same.
        let mut g = lettered(6, 1);
        write(&mut g, "\x1b[1;3H");
        for b in "\x1b[2'}".bytes() {
            g.write(b, &mut |_| {});
        }
        assert_eq!(cells_text(&g)[0], "AB  CD");
    }

    #[test]
    fn back_and_forward_index_decbi_decfi() {
        // k269-columns-1: DECBI (ESC 6) and DECFI (ESC 9), as xterm's
        // xtermColIndex: a column left or right; at the left (right)
        // margin the columns between the margins move right (left) by
        // one, in the region's rows, and the cursor stays.
        let mut g = lettered(6, 2);
        write(&mut g, "\x1b[1;4H\x1b6");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("ABCDEF", (2, 0)));
        write(&mut g, "\x1b9\x1b9");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("ABCDEF", (4, 0)));
        // At the screen's edges (the margins while none are set): scrolls.
        write(&mut g, "\x1b[1;1H\x1b6");
        assert_eq!((cells_text(&g), g.cursor()), (vec![" ABCDE".to_string(), " GHIJK".into()], (0, 0)));
        write(&mut g, "\x1b[2;6H\x1b9\x1b9");
        assert_eq!((cells_text(&g), g.cursor()), (vec!["BCDE  ".to_string(), "HIJK  ".into()], (5, 1)));
        // A wrap due at the edge: the cursor is on the last column, so
        // DECFI scrolls, and the wrap is no longer due.
        let mut g = grid(4, 2);
        write(&mut g, "abcd\x1b9");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("bcd ", (3, 0)));
        write(&mut g, "x");
        assert_eq!(cells_text(&g), ["bcdx", "    "]);
        // DECBI with a wrap due: from the last column.
        let mut g = grid(4, 2);
        write(&mut g, "abcd\x1b6");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("abcd", (2, 0)));
        // With margins (columns 2 to 4): scrolls between them only.
        let mut g = lettered(6, 2);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[1;2H\x1b6");
        assert_eq!((cells_text(&g), g.cursor()), (vec!["A BCEF".to_string(), "G HIKL".into()], (1, 0)));
        let mut g = lettered(6, 2);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[2;4H\x1b9");
        assert_eq!((cells_text(&g), g.cursor()), (vec!["ACD EF".to_string(), "GIJ KL".into()], (3, 1)));
        // Inside them, away from the margin: a move.
        write(&mut g, "\x1b[1;3H\x1b9");
        assert_eq!(g.cursor(), (3, 0));
        write(&mut g, "\x1b6\x1b6");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("ACD EF", (1, 0)));
        // A wrap due at the right margin: on its column, so DECFI scrolls.
        let mut g = grid(6, 1);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[1;2Habc\x1b9");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), (" bc   ", (3, 0)));
        // Outside the margins: moves, up to the screen's edge, never a
        // scroll (xterm compares the column with the margin exactly).
        let mut g = lettered(6, 1);
        write(&mut g, "\x1b[?69h\x1b[2;4s\x1b[1;1H\x1b6");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("ABCDEF", (0, 0)), "left of the left margin, at the edge");
        write(&mut g, "\x1b9");
        assert_eq!(g.cursor(), (1, 0), "into the margins");
        write(&mut g, "\x1b[1;6H\x1b9");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("ABCDEF", (5, 0)), "right of the right margin, at the edge");
        write(&mut g, "\x1b6\x1b6");
        assert_eq!((cells_text(&g)[0].as_str(), g.cursor()), ("ABCDEF", (3, 0)), "back into the margins, no scroll");
        // The scrolling region's rows only; at the margin from a row
        // outside the region, nothing at all.
        let mut g = lettered(6, 4);
        write(&mut g, "\x1b[2;3r\x1b[2;1H\x1b6");
        assert_eq!(cells_text(&g), ["ABCDEF", " GHIJK", " MNOPQ", "STUVWX"]);
        write(&mut g, "\x1b[3;6H\x1b9");
        assert_eq!(cells_text(&g), ["ABCDEF", "GHIJK ", "MNOPQ ", "STUVWX"]);
        write(&mut g, "\x1b[4;1H\x1b6\x1b[1;6H\x1b9");
        assert_eq!((cells_text(&g), g.cursor()), (vec!["ABCDEF".to_string(), "GHIJK ".into(), "MNOPQ ".into(), "STUVWX".into()], (5, 0)));
        // What moved is redrawn; a move alone, or nothing, is not a scroll.
        let mut g = lettered(6, 3);
        assert_eq!(write(&mut g, "\x1b[1;1H\x1b6"), [Damage::Scrolled]);
        assert_eq!(write(&mut g, "\x1b[1;6H\x1b9"), [Damage::Scrolled]);
        assert_eq!(write(&mut g, "\x1b6"), []);
        assert_eq!(write(&mut g, "\x1b[2;3r\x1b[1;1H\x1b6"), []);
        // Erased columns take the pen's background (bce), as ICH's.
        let mut g = lettered(3, 1);
        write(&mut g, "\x1b[44m\x1b[1;1H\x1b6");
        assert_eq!((g.background(g.attr(0, 0)), g.background(g.attr(1, 0))), (Colour::Index(4), Colour::Default));
    }

    #[test]
    fn origin_mode_counts_columns_from_the_left_margin() {
        // k269-margins-1: CUP, HVP and CHA name columns from the left
        // margin in origin mode, kept inside the margins; the place is
        // reported so. CUF, CUB and tabs stop at the margins from inside.
        let mut g = grid(10, 5);
        write(&mut g, "\x1b[?69h\x1b[3;6s\x1b[?6h");
        assert_eq!(g.cursor(), (2, 0), "home: the left margin");
        write(&mut g, "\x1b[1;99H");
        assert_eq!(g.cursor(), (5, 0));
        write(&mut g, "\x1b[6n");
        assert_eq!(replies(&mut g), b"\x1b[1;4R");
        write(&mut g, "\x1b[2G");
        assert_eq!(g.cursor(), (3, 0));
        write(&mut g, "\x1b[?6l\x1b[1;4H\x1b[99C");
        assert_eq!(g.cursor(), (5, 0), "CUF: to the right margin");
        write(&mut g, "\x1b[99D");
        assert_eq!(g.cursor(), (2, 0), "CUB: to the left margin");
        write(&mut g, "\x1b[1;9H\x1b[99C");
        assert_eq!(g.cursor(), (9, 0), "from outside: to the edge");
        write(&mut g, "\x1b[1;3H\t");
        assert_eq!(g.cursor(), (5, 0), "a tab: not past the right margin");
        write(&mut g, "\x1b[1;6H\x1b[Z");
        assert_eq!(g.cursor(), (2, 0), "CBT: not past the left margin");
    }

    #[test]
    fn decrqss_reports_the_margins() {
        // k269-margins-1: DCS $ q s ST.
        let mut g = grid(10, 5);
        write(&mut g, "\x1bP$qs\x1b\\");
        assert_eq!(replies(&mut g), b"\x1bP1$r1;10s\x1b\\", "DECLRMM off: the edges");
        write(&mut g, "\x1b[?69h\x1b[3;6s\x1bP$qs\x1b\\");
        assert_eq!(replies(&mut g), b"\x1bP1$r3;6s\x1b\\");
    }

    #[test]
    fn wide_characters_and_marks_at_the_margins() {
        // k269-margins-1: a wide character that does not fit before the
        // right margin goes to the left one on the next row; one cut by
        // a margin as the rows scroll is blank, both halves.
        let mut g = grid(6, 3);
        write(&mut g, "\x1b[?69h\x1b[1;4s\x1b[1;4H中");
        assert_eq!((g.at(3, 0), g.at(0, 1), g.cell(1, 1)), (' ', '中', Cell::WideTail));
        let mut g = grid(6, 2);
        write(&mut g, "\x1b[2;3H中\x1b[?69h\x1b[1;3s\x1b[2;1H\x1b[S");
        assert_eq!((g.at(2, 0), g.at(2, 1), g.at(3, 1)), (' ', ' ', ' '), "中 across the right margin: cut, blank");
        // A character with marks moved right by ICH keeps them (Bugs 1).
        let mut g = grid(6, 1);
        write(&mut g, "e\u{301}x\x1b[1G\x1b[@");
        let chars = |g: &Grid, column: usize| g.cell(column, 0).chars().collect::<String>();
        assert_eq!((chars(&g, 0), chars(&g, 1), chars(&g, 2)), (" ".into(), "e\u{301}".into(), "x".into()));
        // A wide character pushed half off by ICH: blank, both halves.
        let mut g = grid(4, 1);
        write(&mut g, "ab中\x1b[1G\x1b[@");
        assert_eq!(cells_text(&g)[0], " ab ");
        // ICH at a wide character's head moves it whole (Bugs 1).
        let mut g = grid(4, 1);
        write(&mut g, "中b\x1b[1G\x1b[@");
        assert_eq!((g.at(1, 0), g.cell(2, 0), g.at(3, 0)), ('中', Cell::WideTail, 'b'));
    }

    /// A grid with the terminal's own history past the kept one
    /// (k270-more-1), `budget` bytes: the `Deep` freed with it.
    struct Deeper {
        g: Box<Grid>,
        deep: *mut Deep,
    }

    impl Drop for Deeper {
        fn drop(&mut self) {
            self.g.detach();
            // SAFETY: made by `Box::into_raw` in `deeper`, and no longer
            // reached by the grid.
            drop(unsafe { Box::from_raw(self.deep) });
        }
    }

    fn deeper(columns: usize, rows: usize, budget: usize) -> Deeper {
        let mut g = grid(columns, rows);
        let deep = Box::into_raw(Box::new(Deep::new(budget)));
        // SAFETY: `deep` lives until `Deeper` drops it, after detaching.
        unsafe { g.attach(deep) };
        Deeper { g, deep }
    }

    /// Every logical line there is to read - the history's, both parts,
    /// then the screen's - as (character, look) cells, a wide character's
    /// tail '\0'; trailing blank lines left out.
    fn logical(g: &Grid) -> Vec<Vec<(char, u32)>> {
        let mut out = Vec::new();
        let mut line_now = Vec::new();
        for line in 0..g.lines() {
            let (back, row) = g.view_of(line);
            let cell = |column: usize| {
                let (cell, attr) = g.shown(back, column, row);
                (match cell { Cell::Char { c, .. } => c, Cell::WideTail => '\0' }, attr.0)
            };
            match g.goes_on(line) {
                Some(n) => line_now.extend((0..n).map(cell)),
                None => {
                    let mut row: Vec<_> = (0..g.size().0).map(cell).collect();
                    while row.last() == Some(&(' ', 0)) {
                        row.pop();
                    }
                    line_now.extend(row);
                    out.push(core::mem::take(&mut line_now));
                }
            }
        }
        while out.last().is_some_and(|l: &Vec<(char, u32)>| l.is_empty()) {
            out.pop();
        }
        out
    }

    /// The text of logical lines, as a string each.
    fn texts(lines: &[Vec<(char, u32)>]) -> Vec<String> {
        lines.iter().map(|l| l.iter().map(|&(c, _)| c).filter(|&c| c != '\0').collect()).collect()
    }

    #[test]
    #[cfg_attr(miri, ignore)] // 50,000 lines: too slow there
    fn the_history_past_the_kept_one_reads_as_one() {
        // k270-more-1: rows leaving the kept history go to the terminal's
        // own; scrolling and search (`lines`, `line_at`, `goes_on`) see one
        // history, oldest first, with no gap or repeat at the border.
        let mut d = deeper(80, 4, DEEP_BUDGET);
        let total = 50_000;
        for i in 0..total {
            write(&mut d.g, &format!("\x1b[3{}mline {i}\x1b[0m of the history\r\n", i % 8));
        }
        let kept = d.g.history.len();
        assert_eq!(kept, HISTORY_LINES, "the kept history full");
        assert!(!d.g.deep().unwrap().is_empty());
        assert_eq!(d.g.history_len(), total - 3, "every line that scrolled off: none lost");
        let lines = texts(&logical(&d.g));
        assert_eq!(lines.len(), total);
        for (i, line) in lines.iter().enumerate() {
            assert_eq!(line, &format!("line {i} of the history"));
        }
        // The border itself: the newest of the terminal's own history and
        // the oldest kept row, next to each other.
        let border = d.g.history_len() - kept;
        assert_eq!((&lines[border - 1], &lines[border]), (&format!("line {} of the history", border - 1), &format!("line {border} of the history")));
        // Looks kept: the colour each line was written in.
        let (back, row) = d.g.view_of(0);
        assert_eq!(d.g.foreground(d.g.shown(back, 0, row).1), Colour::Index(0));
        let (back, row) = d.g.view_of(7);
        assert_eq!(d.g.foreground(d.g.shown(back, 0, row).1), Colour::Index(7));
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the kept history filled: too slow there
    fn lines_across_the_border_are_wrapped_again_whole() {
        // k270-more-1: a resize wraps both histories again - the kept one
        // in place, the terminal's own by cutting its lines again - and a
        // line that goes on from one into the other (one in four here is
        // longer than the width) is moved whole to the terminal's own
        // first, so no line is cut at the border. Every logical line's
        // text and looks are what they were, at every width, wide
        // characters, Latin-1, Cyrillic, Devanagari and all.
        let mut d = deeper(80, 6, DEEP_BUDGET);
        let text = looks_of(30_000, 11, false);
        write(&mut d.g, &text);
        assert!(d.g.deep().unwrap().len() > 1000, "the terminal's own history used");
        let before = logical(&d.g);
        assert!(before.len() > 13_000);
        for (columns, rows) in [(33, 6), (7, 3), (120, 10), (80, 6), (MAX_COLUMNS, 30)] {
            d.g.resize(columns, rows);
            assert!(d.g.history.sound());
            let after = logical(&d.g);
            assert_eq!(after.len(), before.len(), "{columns} columns: the same lines");
            for (i, (a, b)) in after.iter().zip(&before).enumerate() {
                assert_eq!(a, b, "{columns} columns: logical line {i}");
            }
            rows_cut_at(&d.g, columns);
        }
    }

    /// Both histories' rows are the width's, cut as `row_end` cuts:
    /// none wider; a row that goes on is full, or one short where a wide
    /// character would have crossed the edge; no row starts with a wide
    /// character's tail. (A line cut where the two histories meet would
    /// leave a short row that goes on; so would a line the kept history
    /// took back cut wrong, k270-more-2.)
    fn rows_cut_at(g: &Grid, columns: usize) {
        let all = g.history_len();
        for back in 1..=all {
            let n = g.history_line_len(back);
            assert!(n <= columns, "{columns} columns, row {back} up: {n} cells");
            assert!(n == 0 || g.history_cell(back, 0).0 != WIDE, "{columns} columns, row {back} up: starts with a tail");
            if g.history_continues(back) && back > 1 {
                let wide_next = g.history_cell(back - 1, 1).0 == WIDE;
                assert!(n == columns || (n + 1 == columns && wide_next), "{columns} columns, row {back} up of {all} ({} kept): {n} cells, and it goes on", g.history.len());
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore)] // many lines: too slow there
    fn the_terminal_history_keeps_to_its_budget() {
        // k270-more-1: the oldest lines are dropped to stay within the
        // budget - rows, lines and rows list counted - and what is left is
        // the newest, whole, in order.
        for budget in [0, 4096, 64 * 1024, 300 * 1024] {
            let mut d = deeper(80, 3, budget);
            let mut filled = false;
            for i in 0..30_000 {
                write(&mut d.g, &format!("{i} {}\r\n", "x".repeat(i % 120)));
                let used = d.g.deep().unwrap().used();
                assert!(used <= budget, "budget {budget}, line {i}");
                // Once filled, full: the oldest line goes as a new one
                // comes, not the whole history (a line is 180 bytes at
                // most).
                filled |= budget >= 4096 && used > budget / 2;
                assert!(!filled || used > budget / 2, "budget {budget}, line {i}: {used}");
            }
            // The oldest line may have lost its first rows (the kept
            // history drops rows, not lines, when nothing takes them).
            let mut lines = texts(&logical(&d.g));
            let line = |i: usize| format!("{i} {}", "x".repeat(i % 120)).trim_end().to_string();
            let first: usize = lines[1].split(' ').next().unwrap().parse::<usize>().unwrap() - 1;
            assert!(line(first).ends_with(&lines[0]), "budget {budget}: the oldest line's end");
            lines[0] = line(first);
            for (k, text) in lines.iter().enumerate() {
                assert_eq!(text, &line(first + k), "budget {budget}");
            }
            assert_eq!(first + lines.len(), 30_000);
            let deep = d.g.deep().unwrap();
            // Its budget used, not left empty: a line here is 180 bytes at
            // most (eight, its cells, 16 a line, two rows).
            assert!(deep.len() >= budget / 180 / 2, "budget {budget}: {} rows", deep.len());
            // The text and the lines counted, not the rows (k270-more-2).
            assert_eq!(deep.used(), deep.live_bytes() + 16 * deep.live_lines());
            if budget == 0 {
                assert_eq!(d.g.history_len(), d.g.history.len(), "no budget: the kept history alone");
            }
            let all = logical(&d.g);
            // Narrower (k270-more-2): more rows, not counted against the
            // budget - none of its lines go. Past the rows list's cap the
            // oldest rows are hidden, not dropped: what is read is the
            // newest, as it was, in order.
            d.g.resize(7, 3);
            let deep = d.g.deep().unwrap();
            assert!(deep.used() <= budget + HISTORY_BYTES + 16 * HISTORY_LINES, "budget {budget}, 7 columns");
            assert!(budget > 0 || deep.used() == 0, "no budget: nothing lent either");
            assert!(deep.len() <= deep.row_cap() && deep.len() <= (budget / 4 / 8).max(1), "budget {budget}, 7 columns: {} rows", deep.len());
            assert!(deep.capacity() <= budget + budget / 4 + 64 * 16 + 2 * (HISTORY_BYTES + 16 * HISTORY_LINES), "budget {budget}: {} taken", deep.capacity());
            let narrow = texts(&logical(&d.g));
            let tail = &lines[lines.len() - narrow.len() + 1..];
            assert_eq!(&narrow[1..], tail, "budget {budget}, 7 columns: the newest lines");
            // Wider again: every line back, as it was before the
            // narrowing, looks and all; and the budget kept again (what
            // the kept history lent, taken back).
            d.g.resize(80, 3);
            // (With no budget there is no history past the kept one, and
            // what the kept history drops as it narrows is lost.)
            let wide = logical(&d.g);
            let differ = wide.iter().zip(&all).position(|(a, b)| a != b);
            assert!(budget == 0 || wide == all, "budget {budget}: wider again, every line back: {} lines, were {}; first different {differ:?}: {:?}", wide.len(), all.len(), differ.map(|i| (texts(&wide[i..i + 1]), texts(&all[i..i + 1]))));
            // Within what it may hold: the budget, and what is still lent
            // (lines given up at 7 columns that the kept history has no
            // room for again are kept as they came, in rows of 7 - eight
            // bytes more a row).
            let deep = d.g.deep().unwrap();
            assert!(deep.used() <= deep.limit(), "budget {budget}, 80 columns again: {}", deep.used());
        }
    }

    #[test]
    #[cfg_attr(miri, ignore)] // many lines: too slow there
    fn no_memory_drops_the_oldest_lines_not_the_terminal() {
        // k270-more-1: the allocator saying no (the tests' `refuse_above`,
        // as `try_reserve` would), or the terminal's guard (its memory
        // limit), makes the history drop its oldest lines - or, with none
        // to drop, lose the row, as before it was there. Never a panic.
        for refuse in [0, 1, 20_000, 200_000] {
            let mut d = deeper(80, 3, DEEP_BUDGET);
            Grid::deep_mut(d.g.deep).unwrap().refuse_above = Some(refuse);
            for i in 0..40_000 {
                write(&mut d.g, &format!("{i} {}\r\n", "y".repeat(i % 50)));
            }
            let deep = d.g.deep().unwrap();
            assert!(deep.capacity() <= refuse, "refuse {refuse}: {} taken", deep.capacity());
            let lines = texts(&logical(&d.g));
            let first: usize = lines[0].split(' ').next().unwrap().parse().unwrap();
            assert_eq!(first + lines.len(), 40_000, "refuse {refuse}: the newest kept, in order");
            for (k, line) in lines.iter().enumerate() {
                assert_eq!(line, &format!("{} {}", first + k, "y".repeat((first + k) % 50)).trim_end());
            }
            if refuse < 1000 {
                assert_eq!(d.g.history_len(), d.g.history.len(), "refuse {refuse}: nothing could be had");
            } else {
                assert!(d.g.history_len() > d.g.history.len(), "refuse {refuse}: some kept past the kept history");
            }
        }
        // The guard: a terminal at its memory limit.
        let mut d = deeper(80, 3, DEEP_BUDGET);
        Grid::deep_mut(d.g.deep).unwrap().set_guard(|_| false);
        for i in 0..25_000 {
            write(&mut d.g, &format!("{i}\r\n"));
        }
        assert_eq!((d.g.deep().unwrap().capacity(), d.g.history_len()), (0, HISTORY_LINES), "guarded: nothing taken");
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the kept history filled: too slow there
    fn a_crash_keeps_the_kept_history_only() {
        // k270-more-1: the grid is in the memory init keeps; the terminal's
        // own history is in its heap, gone with it. A new terminal adopts
        // the grid: the link to the old history is forgotten, never
        // followed, and the kept history is all there is.
        let mut d = deeper(80, 3, DEEP_BUDGET);
        for i in 0..30_000 {
            write(&mut d.g, &format!("{i}\r\n"));
        }
        assert!(d.g.history_len() > HISTORY_LINES);
        let mut after = grid(1, 1);
        // SAFETY: Grid is plain numbers and a link; copied as init's
        // memory keeps it.
        unsafe { core::ptr::copy_nonoverlapping(&*d.g as *const Grid, &mut *after as *mut Grid, 1) };
        assert!(!after.deep.0.is_null(), "the dead terminal's link, in the kept memory");
        assert!(after.adopt(80, 3));
        assert!(after.deep.0.is_null() && after.deep().is_none());
        assert_eq!(after.history_len(), HISTORY_LINES);
        assert_eq!(texts(&logical(&after))[0], format!("{}", 30_000 - 2 - HISTORY_LINES));
        // A grid that is not carried on with is reset: forgotten too.
        unsafe { core::ptr::copy_nonoverlapping(&*d.g as *const Grid, &mut *after as *mut Grid, 1) };
        assert!(!after.adopt(81, 3));
        after.reset(81, 3);
        assert!(after.deep().is_none());
    }

    #[test]
    #[cfg_attr(miri, ignore)] // many rows: too slow there
    fn a_line_longer_than_the_budget_keeps_its_newest_part() {
        // k270-more-1: a line of more than the budget (output with no
        // newline) is dropped from its oldest rows, not whole: the
        // history keeps its newest part, and the budget holds.
        let budget = 64 * 1024;
        let mut d = deeper(80, 3, budget);
        let alphabet = "abcdefghijklmnopqrstuvwxyz";
        let mut filled = false;
        for _ in 0..60_000 {
            write(&mut d.g, alphabet);
            let used = d.g.deep().unwrap().used();
            assert!(used <= budget);
            // Once filled, never much emptier: its oldest chunks go a
            // quarter of the budget at a time, not all but the last.
            filled |= used > budget / 2;
            assert!(!filled || used > budget / 2, "{used} of {budget}");
        }
        assert!(d.g.deep().unwrap().len() > 100, "a part kept");
        let lines = logical(&d.g);
        assert_eq!(lines.len(), 1, "one line");
        let text: String = lines[0].iter().map(|&(c, _)| c).collect();
        assert!(alphabet.repeat(2).contains(&text[..26]), "whole cells from its middle");
        assert!(text.ends_with(alphabet));
        // A resize keeps it one line: the kept history's part of it moved
        // over is lent, past the budget, none of it dropped (k270-more-2;
        // before, its oldest part went to make room, and more for the
        // rows). What is read is its newest rows, as many as the rows
        // list's cap - more than the budget's worth of cells.
        for columns in [33, 80, 7, 200] {
            d.g.resize(columns, 3);
            let after = texts(&logical(&d.g));
            assert_eq!(after.len(), 1);
            let deep = d.g.deep().unwrap();
            assert!(after[0].len() >= ((deep.row_cap() - 1) * columns).min(text.len()) && text.ends_with(&after[0]), "{columns} columns: {} of {}", after[0].len(), text.len());
            assert!(deep.used() <= budget + HISTORY_BYTES + 16 * HISTORY_LINES);
            assert!(deep.len() <= deep.row_cap());
            // Its text is all there, read or hidden: the kept history's
            // part moved over, and the newest of it on the screen.
            assert!(deep.live_bytes() + d.g.history.bytes_of(0, d.g.history.len()) > HISTORY_BYTES, "{columns} columns: {}", deep.live_bytes());
        }
    }

    #[test]
    #[cfg_attr(miri, ignore)] // a long line: too slow there
    fn a_kept_history_that_cannot_be_wrapped_again_is_moved_not_lost() {
        // k270-more-1: a line longer than the scratch (38,400 cells) is
        // not wrapped again in place (`rewrap` refuses); the kept history
        // was emptied then. Now it is moved, whole, to the terminal's own
        // history, which cuts it at the new width.
        let mut d = deeper(80, 3, DEEP_BUDGET);
        let long = "0123456789".repeat(4_100);
        write(&mut d.g, &format!("before\r\n{long}\r\nafter\r\n"));
        assert!(d.g.deep().unwrap().is_empty() && d.g.history_len() > 400);
        d.g.resize(81, 3);
        assert_eq!(d.g.history.len(), 0, "the kept history moved");
        assert_eq!(texts(&logical(&d.g)), vec![String::from("before"), long, String::from("after")]);
    }

    #[test]
    fn a_budget_of_about_a_row_never_panics() {
        // k270-more-1, found in review: a line that goes on, one row of it
        // taken, and a budget too small for two - making room drops the
        // line itself; the next row then starts a line, not goes on in
        // one that is gone. Every budget from one row to a few.
        let mut g = grid(80, 3);
        for k in 0..200 {
            write(&mut g, &"abcdefghij".repeat(1 + k % 17));
            if k % 5 == 0 {
                write(&mut g, "\r\n");
            }
        }
        let rows = g.history.len();
        for budget in (100..400).step_by(7) {
            let mut deep = Deep::new(budget);
            deep.set_width(80);
            for i in 0..rows {
                let start = g.history.start_back(rows - i);
                deep.take(&g.history.bytes, start, |l| l, false);
                assert!(deep.used() <= budget, "budget {budget}");
                for back in 1..=deep.len() {
                    let n = deep.line_len(back);
                    assert!(n <= 80 && (0..n).all(|k| deep.cell(back, k).0 >= u32::from(b'a')));
                }
            }
            // Narrower: more rows, the budget kept at once.
            deep.set_width(7);
            assert!(deep.used() <= budget, "budget {budget}, 7 columns");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the kept history filled: too slow there
    fn a_line_where_the_two_histories_meet_is_moved_whole() {
        // k270-more-1: a line whose first rows have left the kept history
        // and whose others have not. At a resize it is moved whole to the
        // terminal's own history and cut there; cut in two, its part in
        // the terminal's own would end in a short row that goes on.
        let mut d = deeper(10, 2, DEEP_BUDGET);
        for i in 0..HISTORY_LINES {
            write(&mut d.g, &format!("{}\r\n", i % 10));
        }
        write(&mut d.g, &format!("{}\r\n", "abcdefghij".repeat(5)));
        while !Grid::deep_mut(d.g.deep).unwrap().open() {
            write(&mut d.g, "x\r\n");
        }
        let kept_rows = d.g.history.len();
        // Wider: the kept history needs fewer rows and drops none, so
        // only the hand-over moves the line (narrower, the kept history's
        // overflow would carry it too).
        d.g.resize(13, 2);
        assert!(d.g.history.len() < kept_rows + 10, "moved, not kept: {} rows", d.g.history.len());
        let lines = texts(&logical(&d.g));
        let long = lines.iter().position(|l| l.starts_with("abcdefghij")).unwrap();
        assert_eq!(lines[long], "abcdefghij".repeat(5));
        // Its rows: 13, 13, ... and the last; every one that goes on full.
        let all = d.g.history_len();
        for back in 1..=all {
            if d.g.history_continues(back) {
                assert_eq!(d.g.history_line_len(back), 13, "row {back} up goes on");
            }
        }
    }

    #[test]
    fn clearing_the_history_clears_both_and_ends_the_line() {
        // k270-more-1: `CSI 3 J` drops the terminal's own history too;
        // `CSI 2 J` ends the line it has going on when the kept history
        // has no row of it.
        let mut d = deeper(10, 2, DEEP_BUDGET);
        write(&mut d.g, "first\r\n0123456789abcdefghijklm");
        // Moved to the terminal's own: every kept row (as a re-wrap that
        // hands over a line that goes on would).
        let link = d.g.deep;
        while d.g.history.len() > 0 {
            let start = d.g.history.start_back(d.g.history.len());
            Grid::deep_mut(link).unwrap().take(&d.g.history.bytes, start, |l| l, false);
            d.g.history.drop_oldest();
        }
        assert!(Grid::deep_mut(link).unwrap().open(), "its newest line goes on");
        assert!(d.g.history_continues(1), "the long line goes on from the terminal's own history");
        write(&mut d.g, "\x1b[2J");
        assert!(!Grid::deep_mut(link).unwrap().open() && !d.g.history_continues(1), "cleared: it ends there");
        write(&mut d.g, "\x1b[3J");
        assert_eq!((d.g.history_len(), d.g.deep().unwrap().len(), d.g.deep().unwrap().used()), (0, 0, 0));
    }

    #[test]
    fn a_row_leaving_the_kept_history_keeps_its_looks_settled() {
        // k270-more-1: the 24-bit colours and links a row names are the
        // grid's slots; in the terminal's own history the colour is the
        // nearest of the 256 and the link plain text in its colour.
        let mut d = deeper(20, 1, DEEP_BUDGET);
        write(&mut d.g, "\x1b[38;2;250;0;0mred\x1b[0m \x1b]8;;http://x/\x1b\\\x1b[34mlink\x1b]8;;\x1b\\\x1b[0m\r\n");
        let (_, look) = d.g.history.cell(1, 0);
        assert!(Attr(look).foreground_bits() & DIRECT != 0, "kept: the slot");
        let (_, link) = d.g.history.cell(1, 4);
        assert!(link & LINK != 0);
        // Its row handed over, as when it leaves for room.
        let link_to = d.g.deep;
        let start = d.g.history.start_back(1);
        Grid::deep_mut(link_to).unwrap().take(&d.g.history.bytes, start, |l| settled(l, &d.g.direct, &d.g.links), false);
        d.g.history.drop_oldest();
        let red = d.g.history_cell(1, 0).1;
        assert_eq!(d.g.foreground(Attr(red)), Colour::Index(nearest(250, 0, 0)));
        let link = d.g.history_cell(1, 4).1;
        assert_eq!((link & LINK, d.g.foreground(Attr(link))), (0, Colour::Index(4)), "plain, in its colour");
        assert!(d.g.shown_link(1, 4, 0).is_none());
        assert_eq!(texts(&logical(&d.g))[0], "red link");
    }

    // k270-more-2.

    /// Every logical line there is to read, as `logical`, but as text
    /// with each cell's marks after it (`Cell::chars`).
    fn logical_marked(g: &Grid) -> Vec<String> {
        let mut out = Vec::new();
        let mut now = String::new();
        for line in 0..g.lines() {
            let (back, row) = g.view_of(line);
            let cell = |column: usize| g.shown(back, column, row).0;
            let cells: Vec<Cell> = match g.goes_on(line) {
                Some(n) => (0..n).map(cell).collect(),
                None => {
                    let mut row: Vec<Cell> = (0..g.size().0).map(cell).collect();
                    while row.last() == Some(&Cell::Char { c: ' ', marks: [' '; MARKS_EACH], count: 0 }) {
                        row.pop();
                    }
                    row
                }
            };
            for c in &cells {
                now.extend(c.chars());
            }
            if g.goes_on(line).is_none() {
                out.push(core::mem::take(&mut now));
            }
        }
        while out.last().is_some_and(|l: &String| l.is_empty()) {
            out.pop();
        }
        out
    }

    /// Line `i` of the marks tests: a cell with one mark, one with three,
    /// a wide one with a mark, Cyrillic with one, a mark on its own; one
    /// line in seven longer than 40 columns.
    fn marked_line(i: usize) -> String {
        let pieces = ["e\u{301}", "a\u{300}\u{302}\u{303}", "\u{4E2D}\u{301}", "\u{436}\u{308}", " \u{301}"];
        let (piece, other) = (pieces[i % 5], pieces[(i + 2) % 5]);
        let mut line = format!("{i} {piece} x{other}{piece}");
        if i.is_multiple_of(7) {
            line.push_str(&format!(" {}", "o\u{302}k ".repeat(12)));
        }
        line.trim_end().to_string()
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the kept history filled: too slow there
    fn a_cells_marks_are_kept_in_both_histories_and_through_every_rewrap() {
        // k270-more-2: a cell's marks go into the history with it (they
        // were dropped as the row scrolled off), into the terminal's own
        // history as the kept one's oldest rows leave, through re-wraps
        // narrower and wider (the scratch's end holds them,
        // `scratch_mark`), back into the kept history after a widening
        // (`refill`), onto the screen when the history's last line goes
        // on there (`marks_to_entries`), and into the text kept through
        // a crash (`kept_text`).
        let mut d = deeper(40, 4, DEEP_BUDGET);
        let total = 24_000;
        for i in 0..total {
            write(&mut d.g, &format!("{}\r\n", marked_line(i)));
        }
        assert!(!d.g.deep().unwrap().is_empty(), "the terminal's own history used");
        let expected: Vec<String> = (0..total).map(marked_line).collect();
        assert_eq!(logical_marked(&d.g), expected);
        for (columns, rows) in [(17, 4), (7, 3), (40, 4), (120, 10), (33, 4), (40, 4)] {
            d.g.resize(columns, rows);
            assert!(d.g.history.sound());
            rows_cut_at(&d.g, columns);
            let now = logical_marked(&d.g);
            assert_eq!(now.len(), expected.len(), "{columns} columns");
            for (i, (a, b)) in now.iter().zip(&expected).enumerate() {
                assert_eq!(a, b, "{columns} columns: line {i}");
            }
        }
        // A line that goes on from the history onto the screen: wrapped
        // with the screen's text, its marks given the grid's entries.
        let mut g = grid(10, 2);
        let long = "e\u{301}a\u{300}\u{302}x".repeat(10);
        write(&mut g, &format!("top\r\n{long}"));
        assert!(g.history_continues(1), "the line goes on from the history onto the screen");
        g.resize(25, 2);
        g.resize(9, 3);
        g.resize(40, 2);
        assert_eq!(logical_marked(&g), ["top".to_string(), long.clone()]);
        let mut kept = [0u8; 4096];
        let n = g.kept_text(&mut kept);
        assert!(core::str::from_utf8(&kept[..n]).unwrap().contains(&long), "the kept text has the marks");
    }

    #[test]
    fn a_rows_marks_cost_their_units_and_are_read_inside_its_list() {
        // k270-more-2: a marked cell is its byte (MARKED_CELL + marks - 1)
        // and its base and marks in the row's list, a unit each (two for
        // a base past the BMP) - its cost its own, whatever row it is in.
        // Marks past the BMP are not kept. A row of the most a cell can
        // take, 320 of them, fits the header.
        let mut g = grid(10, 2);
        let resolve = |v: u32| match v & !MARKED {
            0 => (u32::from(b'e'), [0x301, 0, 0]),
            1 => (0x1F600, [0x300, 0x302, 0x303]),
            2 => (0x4E2D, [0x308, 0, 0]),
            // A mark past the BMP only: none kept, its base alone.
            _ => (u32::from(b'q'), [0, 0, 0]),
        };
        let row = [MARKED, MARKED | 1, WIDE, MARKED | 2, WIDE, u32::from(b'z'), MARKED | 3];
        g.history.clear();
        g.history.push_spilling(row.len(), |k| (row[k], 0), |_, _| {}, &resolve);
        let start = g.history.start_back(1);
        assert_eq!(g.history.shape_at(start).1, 2 + 5 + 2, "units: e and its mark, the pair and three, 中 and one");
        assert!(get32(&g.history.bytes, start) & PAIRS != 0);
        let used = (g.history.end as usize + HISTORY_BYTES - start) % HISTORY_BYTES;
        assert_eq!(used, row_bytes(7, 9, 0));
        let cells: Vec<u32> = (0..7).map(|k| g.history.cell(1, k).0).collect();
        assert_eq!(cells, [u32::from(b'e') | MARKED, 0x1F600 | MARKED, WIDE, 0x4E2D | MARKED, WIDE, u32::from(b'z'), u32::from(b'q')]);
        let marks: Vec<[u16; 3]> = (0..7).map(|k| g.history.marks(1, k)).collect();
        assert_eq!(marks, [[0x301, 0, 0], [0x300, 0x302, 0x303], [0; 3], [0x308, 0, 0], [0; 3], [0; 3], [0; 3]]);
        let mut whole = Vec::new();
        g.history.row_into(start, |_, (c, _), m| whole.push((c, m)));
        assert_eq!(whole, [(u32::from(b'e'), [0x301, 0, 0]), (0x1F600, [0x300, 0x302, 0x303]), (WIDE, [0; 3]), (0x4E2D, [0x308, 0, 0]), (WIDE, [0; 3]), (u32::from(b'z'), [0; 3]), (u32::from(b'q'), [0; 3])]);
        // The kept marks of an entry: a mark past the BMP left out.
        assert_eq!(kept_marks(&[0x1D165, 0x301, 0]), ([0x301, 0, 0], 1));
        // The most: 320 cells, each a pair and three marks.
        let most = |_: usize| (MARKED | 1, 0);
        g.history.clear();
        g.history.push_spilling(MAX_COLUMNS, most, |_, _| {}, &resolve);
        let start = g.history.start_back(1);
        assert_eq!(g.history.shape_at(start).1, UNITS_EACH * MAX_COLUMNS);
        assert!((0..MAX_COLUMNS).all(|k| g.history.cell(1, k).0 == 0x1F600 | MARKED && g.history.marks(1, k) == [0x300, 0x302, 0x303]));
        // Memory after a crash: the units cut short - a mark past the
        // list's end reads as none, a base past it U+FFFD; a mark that is
        // a surrogate none. Never a read outside the row's list.
        g.history.clear();
        g.history.push_spilling(row.len(), |k| (row[k], 0), |_, _| {}, &resolve);
        let start = g.history.start_back(1);
        let header = get32(&g.history.bytes, start);
        put32(&mut g.history.bytes, start, header & !(UNITS << UNITS_SHIFT) | 5 << UNITS_SHIFT);
        assert_eq!(g.history.marks(1, 1), [0x300, 0, 0], "two of its three marks past the end");
        assert_eq!(g.history.cell(1, 3).0, REPLACEMENT | MARKED, "a base past the end");
        assert_eq!(g.history.marks(1, 3), [0; 3]);
        put32(&mut g.history.bytes, start, header);
        // The unit after e's: its mark.
        put16(&mut g.history.bytes, start + 8 + 7 + 2, 0xDC00);
        assert_eq!(g.history.marks(1, 0), [0; 3], "a surrogate is no mark");
        // PAIRS lost: the places counted, as for a row of the BMP - other
        // units of the same list, nothing from outside it.
        put32(&mut g.history.bytes, start, header & !PAIRS);
        for k in 0..7 {
            let _ = (g.history.cell(1, k), g.history.marks(1, k));
        }
        // Bytes 0x85-0x9F are still U+FFFD.
        g.history.bytes[(start + 8 + 5) % HISTORY_BYTES] = 0x85;
        assert_eq!(g.history.cell(1, 5).0, REPLACEMENT);
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the kept history filled: too slow there
    fn the_kept_history_is_filled_again_after_a_widening() {
        // k270-more-2: a narrower window wraps the kept history into more
        // rows, and its oldest lines go to the terminal's own history.
        // Wider again, they come back: the kept history is filled from
        // the newest lines there, so a crash keeps as much as it did.
        let mut d = deeper(80, 4, DEEP_BUDGET);
        let total = 30_000;
        // One line in ten two rows long, its colour changing at the
        // second row's first cell: a row that goes on keeps that change.
        // Another of ten with 50 wide characters after an odd or even
        // start: at times one does not fit a row's last cell.
        for i in 0..total {
            let long = match i % 10 {
                0 => format!("{}\x1b[35m{}", "-".repeat(80 - 6 - i.to_string().len()), "y".repeat(20)),
                // "line NNNNN " and an odd count of x: a z every other
                // time for the odd start.
                5 => format!("{}{}", "z".repeat(i / 10 % 2), "\u{4E2D}".repeat(50)),
                _ => String::new(),
            };
            write(&mut d.g, &format!("\x1b[3{}mline {i}\x1b[0m {}{long}\x1b[0m\r\n", i % 8, "x".repeat(i % 60)));
        }
        let all = logical(&d.g);
        let kept = d.g.history.len();
        let ring_used = |g: &Grid| g.history.bytes_of(0, g.history.len());
        let full = ring_used(&d.g);
        assert!(full + 200 > HISTORY_BYTES, "the kept history full: {full}");
        let deep_lines = d.g.deep().unwrap().live_lines();
        d.g.resize(20, 4);
        assert!(d.g.deep().unwrap().live_lines() > deep_lines + kept / 4, "narrower: the kept history's oldest lines moved over");
        d.g.resize(80, 4);
        assert_eq!(logical(&d.g), all, "every line, in order, as it was");
        assert!(d.g.history.sound());
        // As full as it was, to a line: the next does not fit the bytes
        // left (a line of wide characters, 2-3 rows, costs about 200).
        assert!(d.g.history.len() + 8 >= kept, "the kept history as full as it was: {} rows, {kept} before", d.g.history.len());
        assert!(d.g.history.wrapped_at(80), "its rows as a re-wrap at 80 would make them, looks and all");
        rows_cut_at(&d.g, 80);
        // What the kept history lent as it narrowed, given back as it
        // took its lines back: at most a line or two's worth left.
        assert!(d.g.deep().unwrap().lent() < 1024, "{} still lent", d.g.deep().unwrap().lent());
        assert!(ring_used(&d.g) + 400 > HISTORY_BYTES, "{} bytes of the kept history used", ring_used(&d.g));
        // Through a crash: the newest of them, as many as before.
        let mut after = grid(1, 1);
        // SAFETY: Grid is plain numbers and a link, copied as init keeps it.
        unsafe { core::ptr::copy_nonoverlapping(&*d.g as *const Grid, &mut *after as *mut Grid, 1) };
        assert!(after.adopt(80, 4));
        let crashed = logical(&after);
        assert!(after.history.len() + 8 >= kept, "{} rows through the crash, {kept} before", after.history.len());
        assert_eq!(&crashed[..], &all[all.len() - crashed.len()..]);
    }

    #[test]
    fn the_quick_look_finds_what_match_at_finds() {
        // k270-more-2: `find` passes over the columns of a history line
        // where `Quick` says the needle cannot start; it must never say so
        // where `match_at` finds it. Both histories, every column, many
        // needles: cases and folds (K, the Kelvin sign, long s, sharp s),
        // marks (a match reads a cell's base), wide characters, blanks, a
        // line that goes on (a match across the wrap), C1 and U+FFFD.
        let mut d = deeper(12, 3, DEEP_BUDGET);
        let lines = [
            "Kelvin \u{212A}k K", "\u{17F}t st ST \u{DF}\u{1E9E}", "e\u{301}e e\u{301}x", "\u{4E2D}\u{6587}q \u{4E2D}x\u{4E2D}", "  two  blanks",
            "a long line that goes on past twelve columns, KK", "ж\u{308}ЖжZz", "tab\there", "\u{FFFD} end", "",
            "x\u{4E2D}\u{4E2D}\u{4E2D}\u{4E2D}\u{4E2D}\u{4E2D}y", "qz qzq",
        ];
        for round in 0..3 {
            for line in lines {
                write(&mut d.g, &format!("{round}{line}\r\n"));
            }
        }
        // Half the kept rows handed to the terminal's own history.
        let deep = d.g.deep;
        for _ in 0..d.g.history.len() / 2 {
            let start = d.g.history.row_start(0);
            Grid::deep_mut(deep).unwrap().take(&d.g.history.bytes, start, |l| l, false);
            d.g.history.drop_oldest();
        }
        assert!(d.g.deep().unwrap().len() > 10 && d.g.history.len() > 10);
        // A row with control characters in it (only memory after a crash
        // holds one): read as blanks by a search, as on the screen.
        d.g.history.push(4, |k| ([1, u32::from(b'a'), 0x7F, u32::from(b'b')][k], 0));
        let needles = [" a", " b", "a b", "k", "K", "\u{212A}", "kk", "s", "\u{17F}t", "ST", "\u{DF}", "ss", "tss", "\u{1E9E}x", "e\u{301}", "e\u{301}e", "\u{416}\u{308}", "e", "e ", "\u{301}", "\u{4E2D}", "\u{4E2D}q", "\u{4E2D}\u{4E2D}y", " ", "  ", "nk", "goes on", "es on past", "s, KK", "ЖЖ", "жz", "\u{FFFD}", "qz", "zq", "zz", "1", "x\u{4E2D}"];
        for needle in needles {
            let needle: Vec<char> = needle.chars().collect();
            let mut every = Vec::new();
            for line in 0..d.g.lines() {
                for column in 0..d.g.starts(line) {
                    if d.g.matches_at(&needle, line, column) {
                        every.push((line, column));
                    }
                }
            }
            let mut older = Vec::new();
            let mut from = (usize::MAX, 0);
            while let Some(found) = d.g.find(&needle, from, true) {
                older.push(found);
                from = found;
            }
            older.reverse();
            assert_eq!(older, every, "{needle:?}, towards the oldest");
            let mut newer = Vec::new();
            let mut from = (0, usize::MAX);
            while let Some(found) = d.g.find(&needle, from, false) {
                newer.push(found);
                from = found;
            }
            assert_eq!(newer, every, "{needle:?}, towards the newest");
            assert_eq!(d.g.count(&needle, None, usize::MAX).total, every.len());
        }
    }

    #[test]
    #[cfg_attr(miri, ignore)] // many lines: too slow there
    fn a_new_budget_is_taken_at_once() {
        // k270-more-2: `terminal.scrollback` changed while the terminal
        // runs (`Grid::set_scrollback`): a smaller budget drops the oldest
        // lines now, the newest kept as they were; none drops them all;
        // a bigger one keeps more from then on.
        let mut d = deeper(80, 3, DEEP_BUDGET);
        for i in 0..40_000 {
            write(&mut d.g, &format!("{i} of them\r\n"));
        }
        let all = texts(&logical(&d.g));
        assert_eq!(all.len(), 40_000);
        d.g.set_scrollback(64 * 1024);
        let deep = d.g.deep().unwrap();
        assert!(deep.used() <= 64 * 1024 && deep.used() > 32 * 1024);
        assert_eq!(deep.budget(), 64 * 1024);
        let now = texts(&logical(&d.g));
        assert!(now.len() < all.len() && now.len() > HISTORY_LINES);
        assert_eq!(&now[..], &all[all.len() - now.len()..], "the newest, as they were");
        // Narrower, its rows past the smaller budget's cap are hidden; a
        // bigger budget shows them again at once.
        d.g.resize(7, 3);
        let hidden = d.g.deep().unwrap().len();
        assert!(d.g.deep().unwrap().hides() && hidden == d.g.deep().unwrap().row_cap());
        d.g.set_scrollback(DEEP_BUDGET);
        assert!(d.g.deep().unwrap().len() > hidden && !d.g.deep().unwrap().hides());
        d.g.resize(80, 3);
        d.g.set_scrollback(0);
        assert!(d.g.deep().unwrap().is_empty());
        assert_eq!(d.g.history_len(), d.g.history.len());
        d.g.set_scrollback(DEEP_BUDGET);
        for i in 40_000..50_000 {
            write(&mut d.g, &format!("{i} of them\r\n"));
        }
        assert!(d.g.deep().unwrap().len() >= 9_990, "kept again past the kept history: {}", d.g.deep().unwrap().len());
    }

    #[test]
    #[cfg_attr(miri, ignore)] // a long line: too slow there
    fn a_line_whose_marks_do_not_fit_the_scratch_is_moved_not_lost() {
        // k270-more-2: a re-wrap copies a line's cells to the scratch and
        // its marked cells' marks to the scratch's end; a line of 12,000
        // marked cells needs 48,000 words of its 38,400. It is not wrapped
        // in place (as a line longer than the scratch): the kept history
        // goes, whole, to the terminal's own, marks and all.
        let mut d = deeper(80, 3, DEEP_BUDGET);
        let long = "e\u{301}".repeat(12_000);
        write(&mut d.g, &format!("before\r\n{long}\r\nafter\r\n"));
        assert!(d.g.deep().unwrap().is_empty());
        let expected = ["before".to_string(), long.clone(), "after".to_string()];
        assert_eq!(logical_marked(&d.g), expected);
        d.g.resize(81, 3);
        assert_eq!(logical_marked(&d.g), expected);
        assert!(!d.g.deep().unwrap().is_empty(), "moved to the terminal's own history");
        d.g.resize(30, 3);
        assert_eq!(logical_marked(&d.g), expected);
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the kept history filled: too slow there
    fn the_rows_list_hides_its_oldest_rows_and_says_so() {
        // k270-more-2: past the rows list's cap the oldest rows are hidden
        // (`hides`), and read again when the budget lets more be read.
        let mut d = deeper(80, 3, 4096);
        for i in 0..20_000 + 100 {
            write(&mut d.g, &format!("{i:05}\r\n"));
        }
        let deep = d.g.deep().unwrap();
        assert!(deep.len() < deep.row_cap() && !deep.hides(), "{} rows, all read", deep.len());
        for i in 0..2000 {
            write(&mut d.g, &format!("{i:05}\r\n"));
        }
        let deep = d.g.deep().unwrap();
        assert_eq!(deep.len(), deep.row_cap());
        assert!(deep.hides(), "its oldest rows hidden");
        d.g.set_scrollback(64 * 1024);
        assert!(!d.g.deep().unwrap().hides());
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the kept history filled: too slow there
    fn a_refill_leaves_the_kept_history_a_byte_to_spare() {
        // k270-more-2: the kept history takes a line back only if a byte
        // stays free after it (`push`'s rule: an end that caught up with
        // the oldest row's start would make full look empty). Rows of 96
        // bytes (88 cells) in its 960 KiB, a multiple of 96: full, 96
        // bytes are free, and a line of 96 does not fit.
        let mut d = deeper(88, 3, DEEP_BUDGET);
        for i in 0..12_000 {
            write(&mut d.g, &format!("{i:08}{}\r\n", "x".repeat(80)));
        }
        let free = |g: &Grid| HISTORY_BYTES - g.history.bytes_of(0, g.history.len());
        let ring = |g: &Grid| (g.history.end as usize + HISTORY_BYTES - g.history.row_start(0)) % HISTORY_BYTES;
        assert_eq!(free(&d.g), 96);
        let all = logical(&d.g);
        d.g.resize(100, 3);
        assert_eq!(free(&d.g), 96, "nothing taken back");
        assert_eq!(ring(&d.g), HISTORY_BYTES - 96);
        write(&mut d.g, "one more\r\n");
        assert_eq!(&logical(&d.g)[..all.len()], &all[..]);
    }

    #[test]
    fn a_line_cut_elsewhere_with_as_many_rows_is_cut_again() {
        // k270-more-2: 47 cells are two rows at 33 columns (33 and 14) and
        // at 40 (40 and 7). A re-wrap whose every line kept its count of
        // rows and bytes left the history as it was: a row of 33 going on
        // at 40 (found by the marks test's row check).
        let mut g = grid(33, 3);
        write(&mut g, &format!("{}\r\n", "y".repeat(47)));
        for i in 0..5 {
            write(&mut g, &format!("line {i}\r\n"));
        }
        g.resize(40, 3);
        let rows: Vec<(usize, bool)> = (1..=g.history.len()).rev().map(|back| (g.history.line_len(back), g.history.continues(back))).collect();
        assert_eq!(rows[..2], [(40, true), (7, false)]);
        rows_cut_at(&g, 40);
    }
}
