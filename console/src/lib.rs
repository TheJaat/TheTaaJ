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

#[repr(C)]
pub struct Grid {
    /// Each cell a character (K43), as its number: a plain integer, so
    /// whatever bytes a grid found in memory holds are a value - whether
    /// a character is `at`'s question.
    cells: [[u32; MAX_COLUMNS]; MAX_ROWS],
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
}

impl Grid {
    /// An empty grid, clamped to the maximum size.
    pub const fn new(columns: usize, rows: usize) -> Grid {
        let columns = if columns > MAX_COLUMNS { MAX_COLUMNS } else if columns == 0 { 1 } else { columns };
        let rows = if rows > MAX_ROWS { MAX_ROWS } else if rows == 0 { 1 } else { rows };
        Grid {
            cells: [[BLANK; MAX_COLUMNS]; MAX_ROWS],
            columns,
            rows,
            column: 0,
            row: 0,
            continuation: 0,
            partial: 0,
            last: (NOWHERE, NOWHERE),
            marks: [[0; 1 + MARKS_EACH]; MARK_ENTRIES],
            next_entry: 0,
        }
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
    pub fn adopt(&mut self, columns: usize, rows: usize) -> bool {
        let sound = self.columns == columns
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
            for cell in self.cells.iter_mut().flatten() {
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
        }
        sound
    }

    /// A new size (K40: the terminal's window resized), clamped as `new`
    /// clamps. The text stays where it is, from the top left: what no
    /// longer fits across is hidden, not wrapped again; rows lost at the
    /// bottom take the text up with them, so that the cursor's line is
    /// still the last one shown, as a terminal does. Cells that come into
    /// view are blank.
    pub fn resize(&mut self, columns: usize, rows: usize) {
        let columns = columns.clamp(1, MAX_COLUMNS);
        let rows = rows.clamp(1, MAX_ROWS);
        if self.row >= rows {
            let up = self.row + 1 - rows;
            for row in 0..up {
                self.free_row(row);
            }
            self.cells.copy_within(up..self.rows, 0);
            for row in &mut self.cells[self.rows - up..self.rows] {
                *row = [BLANK; MAX_COLUMNS];
            }
            self.row -= up;
        }
        if columns > self.columns {
            for row in &mut self.cells[..rows.max(self.rows)] {
                row[self.columns..columns].fill(BLANK);
            }
        }
        if rows > self.rows {
            for row in &mut self.cells[self.rows..rows] {
                *row = [BLANK; MAX_COLUMNS];
            }
        }
        self.column = self.column.min(columns);
        (self.columns, self.rows) = (columns, rows);
        self.last = (NOWHERE, NOWHERE);
    }

    /// How many rows hold any text.
    pub fn rows_used(&self) -> usize {
        self.cells[..self.rows].iter().filter(|row| row[..self.columns].iter().any(|&c| c != BLANK)).count()
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.column, self.row)
    }

    /// The character in a cell (without its marks); a space for the
    /// second cell of a wide character.
    pub fn at(&self, column: usize, row: usize) -> char {
        match self.cells[row][column] {
            v if v & MARKED != 0 => char::from_u32(self.marks[((v & !MARKED) as usize) % MARK_ENTRIES][0]).unwrap_or(' '),
            v => char::from_u32(v).unwrap_or(' '),
        }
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

    /// One byte of a terminal stream.
    pub fn write(&mut self, byte: u8, damage: &mut impl FnMut(Damage)) {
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
        if byte < 0x20 || byte == 0x7F {
            self.last = (NOWHERE, NOWHERE);
        }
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
            b'\t' => {
                let stop = ((self.column / 8 + 1) * 8).min(self.columns);
                while self.column < stop {
                    self.put(' ', damage);
                }
            }
            0x00..=0x1F | 0x7F => {} // other control codes: ignored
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
        // A wide character that would not fit: on the next line.
        if width == 2 && self.column + 1 >= self.columns && self.columns >= 2 {
            while self.column < self.columns {
                self.clear(self.column, self.row);
                self.cells[self.row][self.column] = BLANK;
                damage(Damage::Cell { column: self.column, row: self.row, character: ' ' });
                self.column += 1;
            }
        }
        if self.column == self.columns {
            self.newline(damage); // wrap
        }
        let (column, row) = (self.column, self.row);
        self.clear(column, row);
        self.cells[row][column] = c as u32;
        damage(Damage::Cell { column, row, character: c });
        self.column += 1;
        if width == 2 && self.column < self.columns {
            self.clear(self.column, row);
            self.cells[row][self.column] = WIDE;
            damage(Damage::Cell { column: self.column, row, character: ' ' });
            self.column += 1;
        }
        self.last = (column as u32, row as u32);
    }

    /// A cell about to be written over: its entry freed, and the other
    /// half of a wide character it was part of made blank.
    fn clear(&mut self, column: usize, row: usize) {
        let v = self.cells[row][column];
        if v & MARKED != 0 && v != WIDE {
            self.marks[((v & !MARKED) as usize) % MARK_ENTRIES] = [0; 1 + MARKS_EACH];
        }
        if v == WIDE && column > 0 {
            let head = self.cells[row][column - 1];
            if head != WIDE {
                if head & MARKED != 0 {
                    self.marks[((head & !MARKED) as usize) % MARK_ENTRIES] = [0; 1 + MARKS_EACH];
                }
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
    /// grid count: they come back if it widens).
    fn collect(&mut self) {
        let mut used = [false; MARK_ENTRIES];
        for &v in self.cells.iter().flatten() {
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
            let v = self.cells[row][column];
            if v & MARKED != 0 && v != WIDE {
                self.marks[((v & !MARKED) as usize) % MARK_ENTRIES] = [0; 1 + MARKS_EACH];
            }
        }
    }

    fn newline(&mut self, damage: &mut impl FnMut(Damage)) {
        self.column = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        // At the bottom: everything up one line, a blank line below.
        self.free_row(0);
        if self.last.1 != NOWHERE {
            self.last.1 = self.last.1.wrapping_sub(1);
        }
        self.cells.copy_within(1..self.rows, 0);
        self.cells[self.rows - 1] = [BLANK; MAX_COLUMNS];
        damage(Damage::Scrolled);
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
        let mut g = Grid::new(10, 4);
        write(&mut g, "one\ntwo\nthree\nfour");
        g.resize(3, 2);
        assert_eq!(g.size(), (3, 2));
        // The last two lines, cut to three columns; the cursor on the last.
        assert_eq!((row_text(&g, 0), row_text(&g, 1)), ("thr".into(), "fou".into()));
        assert_eq!(g.cursor(), (3, 1));
        // Writing goes on at the cursor, wrapping at the new width.
        write(&mut g, "x");
        assert_eq!(row_text(&g, 1), "x");
    }

    #[test]
    fn a_bigger_grid_shows_blanks_where_nothing_was() {
        let mut g = Grid::new(10, 2);
        write(&mut g, "abcdefghij");
        g.resize(4, 2);
        g.resize(10, 4);
        // What was hidden across is gone: blank, not the old letters.
        assert_eq!(row_text(&g, 0), "abcd");
        assert_eq!((row_text(&g, 2), row_text(&g, 3)), (String::new(), String::new()));
        assert_eq!(g.size(), (10, 4));
        // Clamped, as `new`.
        g.resize(0, 10_000);
        assert_eq!(g.size(), (1, MAX_ROWS));
    }

    #[test]
    fn a_grid_left_behind_is_carried_on_with() {
        let mut g = Grid::new(20, 4);
        write(&mut g, "one\ntwo\nthr");
        assert!(g.adopt(20, 4));
        assert_eq!((row_text(&g, 0), row_text(&g, 1), row_text(&g, 2)), ("one".into(), "two".into(), "thr".into()));
        assert_eq!(g.rows_used(), 3);
        // ... exactly where it was.
        write(&mut g, "ee");
        assert_eq!(row_text(&g, 2), "three");
        // A cursor past the last column is one about to wrap: still sound.
        let mut g = Grid::new(3, 2);
        write(&mut g, "abc");
        assert!(g.adopt(3, 2));
        write(&mut g, "d");
        assert_eq!(row_text(&g, 1), "d");
    }

    #[test]
    fn a_grid_that_cannot_be_trusted_is_refused() {
        let good = || {
            let mut g = Grid::new(20, 4);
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
            unsafe { core::ptr::write_bytes(&mut g as *mut Grid as *mut u8, fill, core::mem::size_of::<Grid>()) };
            assert!(!g.adopt(20, 4), "filled with {fill:#x}");
        }
    }

    #[test]
    fn cells_that_hold_no_character_become_spaces() {
        let mut g = Grid::new(20, 4);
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

    fn write(g: &mut Grid, s: &str) -> Vec<Damage> {
        let mut damage = Vec::new();
        g.write_all(s.as_bytes(), &mut |d| damage.push(d));
        damage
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
        let mut g = Grid::new(5, 3);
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
        let mut g = Grid::new(10, 2);
        write(&mut g, "one\ntwo");
        let damage = write(&mut g, "\nthree");
        assert_eq!(damage[0], Damage::Scrolled);
        assert_eq!(row_text(&g, 0), "two");
        assert_eq!(row_text(&g, 1), "three");
    }

    #[test]
    fn backspace_moves_and_space_erases() {
        let mut g = Grid::new(10, 2);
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
        let mut g = Grid::new(10, 3);
        write(&mut g, "one\ntwo");
        assert_eq!(write(&mut g, "\x0c"), vec![Damage::Scrolled]);
        assert_eq!((row_text(&g, 0), row_text(&g, 1), g.cursor()), (String::new(), String::new(), (0, 0)));
    }

    #[test]
    fn tabs_and_unicode_and_control_codes() {
        let mut g = Grid::new(20, 2);
        write(&mut g, "a\tb");
        assert_eq!(g.at(8, 0), 'b');
        let mut g = Grid::new(20, 2);
        let damage = write(&mut g, "é€😀!\x07\x1b");
        // The emoji is wide: its second cell reads as a space.
        assert_eq!(row_text(&g, 0), "é€😀 !", "a cell each, the emoji two; bell and escape ignored");
        assert_eq!(damage[1], Damage::Cell { column: 1, row: 0, character: '€' }, "drawn when whole");
        // Broken: cut short, a lone continuation, an overlong form, a
        // surrogate, a byte UTF-8 never has - each one U+FFFD, and the
        // byte that cut a character short taken afresh.
        let mut g = Grid::new(20, 2);
        g.write_all(b"\xE2\x82a\x80\xC0\xAF\xED\xA0\x80\xFFz", &mut |_| {});
        assert_eq!(row_text(&g, 0), "\u{FFFD}a\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}z");
    }

    #[test]
    fn wide_characters_take_two_cells() {
        let mut g = Grid::new(5, 3);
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
        let mut g = Grid::new(6, 2);
        write(&mut g, "中文\rx");
        assert_eq!((g.at(0, 0), g.cell(1, 0)), ('x', Cell::Char { c: ' ', marks: [' '; MARKS_EACH], count: 0 }));
        write(&mut g, "\x08\x08\x08y");
        let mut g = Grid::new(6, 2);
        write(&mut g, "中文\r\x1b");
        g.write_all(b" ", &mut |_| {});
        write(&mut g, "z");
        assert_eq!((g.at(1, 0), g.at(2, 0), g.cell(3, 0)), ('z', '文', Cell::WideTail), "the tail of 中 written over: its head blank");
        assert!(!g.row_is_plain(0));
    }

    #[test]
    fn marks_go_with_the_character_before_them() {
        let mut g = Grid::new(10, 2);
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
        let mut g = Grid::new(4, 1);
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
        let mut g = Grid::new(MAX_COLUMNS, MAX_ROWS);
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
        let mut g = Grid::new(20, 4);
        write(&mut g, "e\u{301}中");
        assert!(g.adopt(20, 4));
        assert_eq!((g.cell(0, 0).chars().count(), g.cell(2, 0)), (2, Cell::WideTail));
        // A cell pointing past the table, or at a free entry: a space.
        let mut g = Grid::new(20, 4);
        write(&mut g, "e\u{301}");
        g.cells[1][0] = MARKED | MARK_ENTRIES as u32;
        g.cells[1][1] = MARKED | 7;
        g.marks[0][2] = 0xD800; // a surrogate for a mark
        assert!(g.adopt(20, 4));
        assert_eq!((g.at(0, 1), g.at(1, 1)), (' ', ' '));
        assert_eq!(g.cell(0, 0).chars().collect::<String>(), "e\u{301}");
        let mut g = Grid::new(20, 4);
        g.next_entry = MARK_ENTRIES as u32;
        assert!(!g.adopt(20, 4));
        let mut g = Grid::new(20, 4);
        g.last = (20, 0);
        assert!(!g.adopt(20, 4));
    }

    #[test]
    fn silly_sizes_are_clamped() {
        assert_eq!(Grid::new(0, 0).size(), (1, 1));
        assert_eq!(Grid::new(10_000, 10_000).size(), (MAX_COLUMNS, MAX_ROWS));
        let mut g = Grid::new(1, 1);
        write(&mut g, "abc"); // wraps and scrolls every character
        assert_eq!(row_text(&g, 0), "c");
    }
}
