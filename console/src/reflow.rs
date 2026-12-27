//! Text wrapped again when the terminal's width changes (term-19).
//!
//! A row that a long line filled to the right edge is marked as going on
//! in the next one (`Grid::wrapped` on the screen; `CONTINUES` in the
//! header of a line of the history). The rows of one such line are a
//! *logical line*. When the width changes, every logical line - in the
//! history and on the screen - is cut into rows of the new width again,
//! so a narrower terminal wraps what it would have cut off, and a wider
//! one joins what it had wrapped.
//!
//! No memory is taken (the kernel's console uses this crate too). While
//! the main screen is shown, the alternate screen's copy of it
//! (`main_cells`, `main_attrs`) is unused, and a logical line is copied
//! there while it is written again. The cost is bounded by the grid's
//! fixed sizes: the history is walked a few times (HISTORY_BYTES at
//! most), the screen once.
//!
//! What a re-wrap keeps in place: the cursor, on the same character (or
//! as far past the line's end as it was), and - through `spot` and
//! `place` - any other point the terminal holds, such as a selection's
//! ends.

use crate::{cell_units, entry_marks, get16, put_row, row_bytes, Grid, History, BLANK, HISTORY_BYTES, HISTORY_LINES, MARKED, MARKS_EACH, MARK_ENTRIES, MAX_COLUMNS, MAX_ROWS, REPLACEMENT, WIDE};
/// How many cells the scratch space holds: the alternate screen's copy
/// of the main one, flattened.
const SCRATCH: usize = MAX_COLUMNS * MAX_ROWS;
/// In the scratch's cells, while the screen is being wrapped again: a
/// logical line ends here. Not a character, WIDE or a marked cell.
const END: u32 = 0x7FFF_FFFE;

/// The words a marked cell of a history line takes at the scratch's end
/// while the line is wrapped again (k270-more-2): its base, its first two
/// marks, its third. The cell itself holds MARKED and its place there
/// (`scratch_mark`), so a line's cells and its marks share the scratch.
const MARK_WORDS: usize = 3;
const _: () = assert!(MARKS_EACH == 3);

/// A marked cell of a line in the scratch (`History::copy_line`): its
/// base and marks, read from the scratch's end. A place past it (never,
/// for what `copy_line` wrote) is U+FFFD with none.
pub(crate) fn scratch_mark(scratch: &[u32], v: u32) -> (u32, [u16; MARKS_EACH]) {
    let k = (v & !MARKED) as usize;
    match scratch.len().checked_sub(MARK_WORDS * (k + 1)) {
        Some(at) => {
            let w = &scratch[at..at + MARK_WORDS];
            (w[0], [w[1] as u16, (w[1] >> 16) as u16, w[2] as u16])
        }
        None => (REPLACEMENT, [0; MARKS_EACH]),
    }
}

/// A point in the text that a re-wrap keeps (term-19, `Grid::spot`): its
/// logical line counted from the cursor's (negative above it), and the
/// cell in that line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Spot {
    pub from_cursor: isize,
    pub offset: usize,
}

/// Where the row that starts at cell `start` of a line `len` long ends,
/// cut at `width`: a wide character (a head, then WIDE) never parts -
/// one that would cross the edge starts the next row. A row holds one
/// cell at least, whatever the width.
fn row_end(cells: &mut impl FnMut(usize) -> u32, len: usize, width: usize, start: usize) -> usize {
    let mut column = 0;
    let mut i = start;
    while i < len {
        let w = if i + 1 < len && cells(i + 1) == WIDE && cells(i) != WIDE { 2 } else { 1 };
        if column + w > width && column > 0 {
            return i;
        }
        column += w;
        i += w;
    }
    len
}

/// The rows a line `len` long makes at `width`: for each, the cells
/// `from..to` and whether the line goes on in the next. An empty line is
/// one row.
fn rows_of(mut cells: impl FnMut(usize) -> u32, len: usize, width: usize, mut row: impl FnMut(usize, usize, bool)) {
    let mut start = 0;
    loop {
        let end = row_end(&mut cells, len, width, start);
        row(start, end, end < len);
        if end >= len {
            return;
        }
        start = end;
    }
}

/// How many rows `rows_of` makes.
fn count_rows(cells: impl FnMut(usize) -> u32, len: usize, width: usize) -> usize {
    let mut n = 0;
    rows_of(cells, len, width, |_, _, _| n += 1);
    n
}

/// The rows and the history's bytes a logical line of `len` cells in
/// the scratch makes at `width` (k270-scrollback-1): each row's bytes as
/// `put_row` writes them - a change of look at a row's first cell counted
/// as within the line, so a line's changes are the same however it is
/// cut, and its bytes grow and shrink with its rows. A character kept in
/// the row's list costs the same in any row (k270-budget-1; two bytes a
/// UTF-16 unit since k270-bmp-1, `units_of`). `lead`: the line's
/// first row keeps a change at its first cell (the line went on from a
/// row since dropped).
///
/// `cells` is the whole scratch: a marked cell's marks are at its end
/// (`scratch_mark`, k270-more-2) and cost their units.
fn layout(cells: &[u32], looks: &[u32], len: usize, width: usize, lead: bool) -> (usize, usize) {
    let resolve = |v: u32| scratch_mark(cells, v);
    let (mut rows, mut bytes) = (0, 0);
    rows_of(|k| cells[k], len, width, |from, to, _| {
        let at_first = if from == 0 { usize::from(lead && to > 0) } else { usize::from(from < to && looks[from] != looks[from - 1]) };
        let changes = at_first + (from + 1..to).filter(|&k| looks[k] != looks[k - 1]).count();
        let units = (from..to).map(|k| cell_units(cells[k], &resolve)).sum();
        rows += 1;
        bytes += row_bytes(to - from, units, changes);
    });
    (rows, bytes)
}

/// A row being cut from a line of the terminal's own history as the kept
/// history takes it back (k270-more-2, `Grid::refill`): its cells'
/// characters (a marked one's base), looks and marks.
#[cfg(any(test, feature = "deep"))]
struct RowCut {
    chars: [u32; MAX_COLUMNS + 1],
    looks: [u32; MAX_COLUMNS + 1],
    marks: [[u16; MARKS_EACH]; MAX_COLUMNS + 1],
    n: usize,
}

#[cfg(any(test, feature = "deep"))]
impl RowCut {
    /// Cell `k`, as `put_row` takes it: MARKED and `k` for a marked one,
    /// whose base and marks `resolve` reads back.
    fn cell(&self, k: usize) -> (u32, u32) {
        (if self.marks[k][0] != 0 { MARKED | k as u32 } else { self.chars[k] }, self.looks[k])
    }

    fn resolve(&self, v: u32) -> (u32, [u16; MARKS_EACH]) {
        let k = ((v & !MARKED) as usize).min(MAX_COLUMNS);
        (self.chars[k], self.marks[k])
    }

    /// The bytes `put` writes.
    fn bytes(&self, lead: Option<u32>) -> usize {
        let resolve = |v| self.resolve(v);
        let (units, changes) = crate::row_counts(self.n, &|k| self.cell(k), lead, &resolve);
        row_bytes(self.n, units, changes)
    }

    fn put(&self, ring: &mut [u8; HISTORY_BYTES], at: usize, lead: Option<u32>, more: bool) -> usize {
        let resolve = |v| self.resolve(v);
        put_row(ring, at, self.n, |k| self.cell(k), lead, more, &resolve)
    }
}

/// Line `index` of the terminal's own history cut into rows of `width`,
/// each to `row` with the look it goes on from (the last of the row
/// before; none for the first) and whether it goes on - as `rows_of`
/// cuts: a wide character (a head, then WIDE) never parts, a row holds
/// one cell at least. Its cells are read once, in order, a row at a
/// time; a head is moved to the next row when its tail comes and the
/// two would cross the edge.
#[cfg(any(test, feature = "deep"))]
fn cut_line(deep: &crate::Deep, index: usize, width: usize, row: &mut dyn FnMut(&RowCut, Option<u32>, bool)) {
    let mut cut = RowCut { chars: [BLANK; MAX_COLUMNS + 1], looks: [0; MAX_COLUMNS + 1], marks: [[0; MARKS_EACH]; MAX_COLUMNS + 1], n: 0 };
    let mut lead = None;
    let width = width.clamp(1, MAX_COLUMNS);
    let open = deep.newest().is_some_and(|(newest, _, open)| newest == index && open);
    deep.line_cells(index, |(c, look), marks| {
        let n = cut.n;
        if c == WIDE && n > 0 && cut.chars[n - 1] != WIDE {
            // The head before it, at column n - 1: to the next row with
            // it if the two cross the edge.
            if n + 1 > width && n > 1 {
                cut.n = n - 1;
                row(&cut, lead, true);
                lead = Some(cut.looks[n - 2]);
                (cut.chars[0], cut.looks[0], cut.marks[0]) = (cut.chars[n - 1], cut.looks[n - 1], cut.marks[n - 1]);
                cut.n = 1;
            }
        } else if n + 1 > width && n > 0 {
            row(&cut, lead, true);
            lead = Some(cut.looks[n - 1]);
            cut.n = 0;
        }
        let k = cut.n.min(MAX_COLUMNS);
        (cut.chars[k], cut.looks[k], cut.marks[k]) = (c, look, marks);
        cut.n = k + 1;
    });
    row(&cut, lead, open);
}

impl History {
    /// Row `i` of the history, counted from the oldest: its slot in
    /// `starts`.
    fn slot(&self, i: usize) -> usize {
        (self.first as usize + i) % HISTORY_LINES
    }

    pub(crate) fn row_start(&self, i: usize) -> usize {
        self.starts[self.slot(i)] as usize % HISTORY_BYTES
    }

    /// Row `i`'s cells, and whether it goes on in the next.
    pub(crate) fn row_header(&self, i: usize) -> (usize, bool) {
        let (n, _, _, more) = self.shape_at(self.row_start(i));
        (n, more)
    }

    /// Cell `k` of row `i` (`k` < its length): the tests' (a re-wrap
    /// reads rows whole, `row_into`).
    #[cfg(test)]
    fn row_cell(&self, i: usize, k: usize) -> (u32, u32) {
        self.cell_at(self.row_start(i), k)
    }

    /// The bytes the history's rows `first..first + rows` take, as their
    /// headers say.
    pub(crate) fn bytes_of(&self, first: usize, rows: usize) -> usize {
        (first..first + rows).map(|i| {
            let (n, units, changes, _) = self.shape_at(self.row_start(i));
            row_bytes(n, units, changes)
        }).sum()
    }

    /// Whether row `i` keeps a change of look at its first cell: a line
    /// whose start was dropped from the history keeps it, so that the
    /// line's bytes are the same when it is cut again.
    pub(crate) fn row_leads(&self, i: usize) -> bool {
        let start = self.row_start(i);
        let (_, _, changes, _) = self.shape_at(start);
        changes > 0 && get16(&self.bytes, self.changes_at(start)) == 0
    }

    /// The logical line whose first row is `first`: its rows, and its cells.
    fn line_at(&self, first: usize) -> (usize, usize) {
        let (mut rows, mut cells) = (0, 0);
        while first + rows < self.len() {
            let (n, more) = self.row_header(first + rows);
            rows += 1;
            cells += n;
            if !more {
                break;
            }
        }
        (rows, cells)
    }

    /// Whether every logical line's rows and bytes are what a re-wrap at
    /// `width` would make of them (k270-more-2's tests: lines written
    /// back by `Grid::refill` as `write_line` would write them - else
    /// the next re-wrap finds a line that grows and shrinks, and moves
    /// the kept history away).
    #[cfg(test)]
    pub(crate) fn wrapped_at(&self, width: usize) -> bool {
        let (mut scratch, mut attrs) = (std::vec![0u32; SCRATCH], std::vec![0u32; SCRATCH]);
        let mut first = 0;
        while first < self.len() {
            let (r, c) = self.line_at(first);
            let Some(lead) = self.copy_line(first, c, &mut scratch, &mut attrs, true) else { return false };
            if layout(&scratch, &attrs, c, width, lead) != (r, self.bytes_of(first, r)) {
                return false;
            }
            first += r;
        }
        true
    }

    /// The newest row marked as going on (into the screen): no longer.
    pub(crate) fn end_newest(&mut self) {
        self.set_newest_goes_on(false);
    }

    /// The oldest row gone (k270-more-1: handed to the terminal's own
    /// history first).
    #[cfg(any(test, feature = "deep"))]
    pub(crate) fn drop_oldest(&mut self) {
        if self.len() > 0 {
            self.first = ((self.first as usize + 1) % HISTORY_LINES) as u32;
            self.count = (self.len() - 1) as u32;
        }
    }

    /// The history's rows wrapped again at `width` (`Grid::resize`), in
    /// place: a wider width forwards from the oldest line, a narrower one
    /// backwards from the newest, so nothing is written over before it
    /// has been read; each logical line copied to `scratch` first. The
    /// oldest lines are dropped if the new rows do not fit. False if it
    /// cannot be done safely - a line longer than the scratch, or one
    /// that would grow while others shrink (rows a wide character's
    /// padding left short) - and then the caller empties the history.
    ///
    /// A line grows or shrinks by its rows and by its bytes alike
    /// (k270-scrollback-1): `layout` counts a change of look at a row's
    /// first cell as the line's, and a cell's byte and its UTF-16 units
    /// cost the same in any row (k270-budget-1, k270-bmp-1), so a line's
    /// bytes are eight a row more or less, never the other way. A history
    /// that says otherwise (memory found after a crash) is a line that
    /// both grows and shrinks, and is refused, not written over.
    ///
    /// The oldest lines dropped go to `spill` first, row by row, oldest
    /// first (k270-more-1: the terminal's own history past this one).
    fn rewrap(&mut self, width: usize, scratch: &mut [u32], scratch_attrs: &mut [u32], spill: &mut impl FnMut(&[u8; HISTORY_BYTES], usize)) -> bool {
        let rows = self.len();
        if rows == 0 {
            return true;
        }
        // Pass 1: each logical line's rows and bytes, old and new.
        let (mut new_bytes, mut new_rows) = (0usize, 0usize);
        let (mut grows, mut shrinks) = (false, false);
        // A line whose rows are as many, and as long in bytes, but cut
        // elsewhere (k270-more-2: 47 cells at 33 columns, 33 and 14, are
        // two rows at 40 too, 40 and 7). Before, a history whose every
        // line kept its count of rows was left as it was - rows of 33
        // going on at 40.
        let mut moves = false;
        let mut first = 0;
        while first < rows {
            let (r, c) = self.line_at(first);
            if c > SCRATCH {
                return false;
            }
            // A line whose cells and marks do not fit the scratch
            // together (k270-more-2): as one too long for it.
            let Some(lead) = self.copy_line(first, c, scratch, scratch_attrs, true) else { return false };
            let (n, bytes) = layout(scratch, scratch_attrs, c, width, lead);
            let old = self.bytes_of(first, r);
            grows |= n > r || bytes > old;
            shrinks |= n < r || bytes < old;
            if n == r && r > 1 && !moves {
                let mut j = 0;
                rows_of(|k| scratch[k], c, width, |from, to, _| {
                    moves |= self.row_header(first + j).0 != to - from;
                    j += 1;
                });
            }
            new_bytes += bytes;
            new_rows += n;
            first += r;
        }
        if grows && shrinks {
            return false;
        }
        if !grows && !shrinks && !moves {
            // The same rows: nothing to move. Only the oldest dropped if
            // need be - never needed, as nothing grew.
            return true;
        }
        // The oldest lines dropped until the rest fits: rows in `starts`,
        // bytes in the ring with one to spare (`push`'s rule).
        let (mut kept_first, mut kept_new_bytes, mut kept_new_rows) = (0, new_bytes, new_rows);
        while kept_new_rows > HISTORY_LINES || kept_new_bytes + 1 > HISTORY_BYTES {
            let (r, c) = self.line_at(kept_first);
            // Copied in pass 1 already: it fits.
            let lead = self.copy_line(kept_first, c, scratch, scratch_attrs, true).unwrap_or(false);
            let (n, bytes) = layout(scratch, scratch_attrs, c, width, lead);
            kept_new_bytes -= bytes;
            kept_new_rows -= n;
            kept_first += r;
        }
        for i in 0..kept_first {
            spill(&self.bytes, self.row_start(i));
        }
        if kept_first >= rows {
            self.clear();
            return true;
        }
        let base = self.row_start(kept_first);
        // Pass 2. Positions unrolled (from `base`), each taken % the ring.
        if shrinks {
            // Wider: forwards, each line written no further than it was.
            let (mut word, mut row) = (base, kept_first);
            let mut first = kept_first;
            while first < rows {
                let (r, c) = self.line_at(first);
                let goes_on = self.row_header(first + r - 1).1;
                let lead = self.copy_line(first, c, scratch, scratch_attrs, true).unwrap_or(false);
                self.write_line(&mut word, &mut row, c, width, goes_on, lead, scratch, scratch_attrs);
                first += r;
            }
            (self.count, self.end) = ((row - kept_first) as u32, (word % HISTORY_BYTES) as u32);
            self.first = ((self.first as usize + kept_first) % HISTORY_LINES) as u32;
        } else {
            // Narrower: backwards, the kept lines ending where they now
            // need to; each line's start no earlier than it was.
            let end = base + kept_new_bytes;
            let (mut word_end, mut row_end) = (end, kept_first + kept_new_rows);
            // The lines' first rows, newest first: found by walking back.
            let mut last = rows;
            while last > kept_first {
                let mut first = last - 1;
                while first > kept_first && self.row_header(first - 1).1 {
                    first -= 1;
                }
                let (r, c) = self.line_at(first);
                let goes_on = self.row_header(first + r - 1).1;
                let lead = self.copy_line(first, c, scratch, scratch_attrs, true).unwrap_or(false);
                let (n, bytes) = layout(scratch, scratch_attrs, c, width, lead);
                let (mut word, mut row) = (word_end - bytes, row_end - n);
                (word_end, row_end) = (word, row);
                self.write_line(&mut word, &mut row, c, width, goes_on, lead, scratch, scratch_attrs);
                last = first;
            }
            self.first = ((self.first as usize + kept_first) % HISTORY_LINES) as u32;
            (self.count, self.end) = (kept_new_rows as u32, (end % HISTORY_BYTES) as u32);
        }
        true
    }

    /// The logical line at `first`, `c` cells, into the scratch: whether
    /// its first row keeps a change at its first cell (`row_leads`).
    /// Each row read whole, in order (`row_into`), not a cell at a time:
    /// a re-wrap copies every line twice or more, and a full history is
    /// 20,000 rows since k270-budget-1.
    ///
    /// With `marks` (k270-more-2), a marked cell is MARKED and its place
    /// at the scratch's end, where its base and marks go (`scratch_mark`):
    /// None if they would reach the line's cells. Without, its base alone
    /// (never None).
    fn copy_line(&self, first: usize, c: usize, scratch: &mut [u32], scratch_attrs: &mut [u32], marks: bool) -> Option<bool> {
        let (mut k, mut row) = (0, first);
        let mut marked = 0;
        let mut fits = true;
        let total = scratch.len();
        while k < c && row < self.len() {
            let start = self.row_start(row);
            let n = self.shape_at(start).0.min(c - k);
            self.row_into(start, |column, (ch, look), m| {
                if column >= n {
                    return;
                }
                let mut v = ch;
                if marks && m[0] != 0 {
                    match total.checked_sub(MARK_WORDS * (marked + 1)).filter(|&at| at >= c) {
                        Some(at) => {
                            scratch[at..at + MARK_WORDS].copy_from_slice(&[ch, u32::from(m[0]) | u32::from(m[1]) << 16, u32::from(m[2])]);
                            v = MARKED | marked as u32;
                            marked += 1;
                        }
                        None => fits = false,
                    }
                }
                (scratch[k + column], scratch_attrs[k + column]) = (v, look);
            });
            k += n;
            row += 1;
        }
        fits.then(|| self.row_leads(first))
    }

    /// The `c` cells in the scratch written as rows of `width`, from word
    /// `word` and row `row` (counted from the old oldest), which it moves
    /// on: as many bytes as `layout` says.
    /// `goes_on`: the line's last row still goes on, onto the screen.
    /// `lead`: its first row keeps a change at its first cell.
    #[allow(clippy::too_many_arguments)]
    fn write_line(&mut self, word: &mut usize, row: &mut usize, c: usize, width: usize, goes_on: bool, lead: bool, scratch: &[u32], scratch_attrs: &[u32]) {
        let (bytes, starts, first) = (&mut self.bytes, &mut self.starts, self.first as usize);
        let resolve = |v: u32| scratch_mark(scratch, v);
        rows_of(|k| scratch[k], c, width, |from, to, more| {
            let more = more || (to >= c && goes_on);
            let start = *word % HISTORY_BYTES;
            starts[(first + *row) % HISTORY_LINES] = start as u32;
            // The look the row goes on from: the cell before it in the
            // line; for a first row that keeps its change, one that is
            // never its own.
            let before = if from > 0 {
                Some(scratch_attrs[from - 1])
            } else if lead && to > 0 {
                Some(!scratch_attrs[0])
            } else {
                None
            };
            *word += put_row(bytes, start, to - from, |k| (scratch[from + k], scratch_attrs[from + k]), before, more, &resolve);
            *row += 1;
        });
    }
}

impl Grid {
    /// The scratch space: the alternate screen's copy of the main one,
    /// free while the main screen is shown.
    fn scratch(&mut self) -> (&mut History, &mut [u32], &mut [u32]) {
        (&mut self.history, self.main_cells.as_flattened_mut(), self.main_attrs.as_flattened_mut())
    }

    /// Everything wrapped again at `columns` (`resize`, term-19): the
    /// history, then the screen, `rows` tall. The main screen only: the
    /// alternate one is a program's to draw again.
    ///
    /// With the terminal's own history attached (k270-more-1): first the
    /// rest of its newest line, if it goes on into the kept history and
    /// ends there, is moved to it - so that no line is cut at the border
    /// of the two, each wrapped on its own; then the lines the kept
    /// history drops for room, or all of it if it cannot be wrapped
    /// safely, go there rather than away; then it is cut again at the new
    /// width (`Deep::set_width`: counted, not copied).
    pub(crate) fn reflow(&mut self, columns: usize, rows: usize) {
        self.hand_over_open_line();
        let mut spill = Grid::spill_to(self.deep, &self.direct, &self.links, true, None);
        let (history, scratch, scratch_attrs) = (&mut self.history, self.main_cells.as_flattened_mut(), self.main_attrs.as_flattened_mut());
        if !history.rewrap(columns, scratch, scratch_attrs, &mut spill) {
            for i in 0..history.len() {
                spill(&history.bytes, history.row_start(i));
            }
            history.clear();
        }
        drop(spill);
        #[cfg(any(test, feature = "deep"))]
        if let Some(deep) = Grid::deep_mut(self.deep) {
            deep.set_width(columns);
        }
        self.reflow_screen(columns, rows);
        #[cfg(any(test, feature = "deep"))]
        self.refill(columns);
    }

    /// The kept history filled again from the terminal's own after a
    /// re-wrap (k270-more-2): while the newest line there fits whole
    /// before the kept history's oldest row - in its bytes, with one to
    /// spare, and its rows - it is cut at `width` and written there, and
    /// leaves the terminal's history. After a widening the kept history
    /// has room again (its lines take fewer rows), and what is kept
    /// through a crash is as much as it can be, not what was left after
    /// the narrowest width. A line that goes on into the kept history
    /// (one longer than it) stays where it is.
    #[cfg(any(test, feature = "deep"))]
    fn refill(&mut self, width: usize) {
        let Some(deep) = Grid::deep_mut(self.deep) else { return };
        let width = width.max(1);
        let h = &mut self.history;
        let mut taken = false;
        while let Some((index, cells, open)) = deep.newest() {
            if open {
                break;
            }
            let oldest = if h.len() > 0 { h.row_start(0) } else { h.end as usize % HISTORY_BYTES };
            let used = if h.len() > 0 { (h.end as usize % HISTORY_BYTES + HISTORY_BYTES - oldest) % HISTORY_BYTES } else { 0 };
            // Its least: a byte a cell and a header a row. A line past
            // that is not cut to find out.
            if used + cells + 8 * cells.div_ceil(width).max(1) + 1 > HISTORY_BYTES {
                break;
            }
            let (mut rows, mut bytes) = (0, 0);
            cut_line(deep, index, width, &mut |row, lead, _| {
                rows += 1;
                bytes += row.bytes(lead);
            });
            if h.len() + rows > HISTORY_LINES || used + bytes + 1 > HISTORY_BYTES {
                break;
            }
            let first = (h.first as usize % HISTORY_LINES + HISTORY_LINES - rows) % HISTORY_LINES;
            let mut at = (oldest + HISTORY_BYTES - bytes) % HISTORY_BYTES;
            let mut i = 0;
            cut_line(deep, index, width, &mut |row, lead, more| {
                h.starts[(first + i) % HISTORY_LINES] = at as u32;
                at = (at + row.put(&mut h.bytes, at, lead, more)) % HISTORY_BYTES;
                i += 1;
            });
            debug_assert_eq!((at, i), (oldest, rows));
            if h.len() == 0 {
                h.end = oldest as u32;
            }
            h.first = first as u32;
            h.count = (h.len() + rows) as u32;
            deep.pop_newest();
            taken = true;
        }
        // Rows its cap hid (`Deep::row_cap`) may fit now that its newest
        // lines are gone: read again - only then (a second cut of every
        // line, for CJK about as long as the first).
        if taken && deep.hides() {
            deep.recut();
        }
    }

    /// The kept history's oldest rows, while they go on the terminal's
    /// own newest line, moved to it - through the first that ends the
    /// line, or all of them when none does (a line longer than the kept
    /// history: it then goes on from there onto the screen).
    fn hand_over_open_line(&mut self) {
        #[cfg(any(test, feature = "deep"))]
        if let Some(deep) = Grid::deep_mut(self.deep) {
            if !deep.open() {
                return;
            }
            let (direct, links) = (&self.direct, &self.links);
            while self.history.len() > 0 {
                let start = self.history.row_start(0);
                let more = self.history.shape_at(start).3;
                deep.take(&self.history.bytes, start, |look| crate::settled(look, direct, links), true);
                self.history.drop_oldest();
                if !more {
                    break;
                }
            }
        }
    }

    /// Whether the screen's text fits the scratch, with a mark after each
    /// line - not if every row of the biggest screen is full to its edge
    /// and none wrapped; then it is cut as before.
    pub(crate) fn reflow_fits(&self) -> bool {
        (0..self.rows).map(|r| self.row_cells(r, self.columns) + 1).sum::<usize>() <= SCRATCH
    }

    /// The screen wrapped again: its logical lines - with the history's
    /// last one, if it goes on onto the screen - into the scratch, then
    /// back as rows of `columns`, the cursor on the same character. Rows
    /// that no longer fit above the cursor go into the history; blank
    /// lines below the cursor are what gives way first.
    fn reflow_screen(&mut self, columns: usize, rows: usize) {
        let (old_columns, old_rows) = (self.columns, self.rows);
        // How much the screen puts in the scratch, at most.
        let screen_cells: usize = (0..old_rows).map(|r| self.row_cells(r, old_columns) + 1).sum();
        let mut n = 0;
        // The history's last logical line, if it goes on onto the screen
        // and fits: taken out of the history, to be wrapped with it.
        let history_rows = self.history.len();
        if history_rows > 0 && self.history.row_header(history_rows - 1).1 {
            let mut first = history_rows - 1;
            while first > 0 && self.history.row_header(first - 1).1 {
                first -= 1;
            }
            let (_, c) = self.history.line_at(first);
            if c + screen_cells <= SCRATCH {
                let (history, scratch, scratch_attrs) = self.scratch();
                // Its marks with it (k270-more-2), each given an entry of
                // the grid's own as it comes onto the screen; if they do
                // not fit the scratch beside it, its bases alone.
                if history.copy_line(first, c, scratch, scratch_attrs, true).is_none() {
                    history.copy_line(first, c, scratch, scratch_attrs, false);
                }
                let start = history.row_start(first);
                (history.count, history.end) = (first as u32, start as u32);
                self.marks_to_entries(c);
                n = c;
            } else {
                self.end_history_line();
            }
        }
        // The screen, row by row: a row that wrapped in full, any other
        // without its trailing blanks; the cursor's place in its line.
        let (mut line, mut cursor) = (0usize, (0usize, 0usize));
        let mut line_start = 0;
        let mut last_text_line = 0;
        let (cursor_column, cursor_row) = (self.column, self.row);
        for r in 0..old_rows {
            let count = self.row_cells(r, old_columns);
            if r == cursor_row {
                cursor = (line, n - line_start + cursor_column);
            }
            let wraps = self.wrapped[r] != 0 && r + 1 < old_rows;
            let (scratch, scratch_attrs) = (self.main_cells.as_flattened_mut(), self.main_attrs.as_flattened_mut());
            scratch[n..n + count].copy_from_slice(&self.cells[r][..count]);
            scratch_attrs[n..n + count].copy_from_slice(&self.attrs[r][..count]);
            n += count;
            if count > 0 {
                last_text_line = line;
            }
            if !wraps {
                scratch[n] = END;
                n += 1;
                line += 1;
                line_start = n;
            }
        }
        // The lines kept: through the cursor's, and any with text after it.
        let lines = last_text_line.max(cursor.0) + 1;
        // Where each row goes: counted first, so that the rows above the
        // cursor that do not fit are known before any is written.
        let scratch: &[u32] = self.main_cells.as_flattened();
        let mut total = 0;
        let mut cursor_at = (0, 0);
        let mut start = 0;
        for l in 0..lines {
            let mut len = 0;
            while scratch[start + len] != END {
                len += 1;
            }
            let row0 = total;
            total += count_rows(|k| scratch[start + k], len, columns);
            if l == cursor.0 {
                cursor_at = place_in_line(|k| scratch[start + k], len, columns, cursor.1);
                cursor_at.1 += row0;
                total = total.max(cursor_at.1 + 1);
            }
            start += len + 1;
        }
        let shift = if total > rows { (total - rows).min(cursor_at.1) } else { 0 };
        // Written: rows above `shift` into the history, the next `rows`
        // onto the screen, any further dropped.
        for row in 0..MAX_ROWS {
            self.cells[row] = [BLANK; MAX_COLUMNS];
            self.attrs[row] = [0; MAX_COLUMNS];
            self.wrapped[row] = 0;
        }
        let mut row = 0;
        let mut start = 0;
        for l in 0..lines {
            let mut len = 0;
            while self.main_cells.as_flattened()[start + len] != END {
                len += 1;
            }
            // The cursor past its line's text, on a row of its own below
            // it (blanks typed at a narrow width): the rows up to the
            // cursor's go on, full of blanks, so the line stays one.
            let line_row0 = row;
            let spill = if l == cursor.0 { cursor_at.1.saturating_sub(line_row0) } else { 0 };
            let mut from = 0;
            loop {
                let to = {
                    let scratch = self.main_cells.as_flattened();
                    row_end(&mut |k| scratch[start + k], len, columns, from)
                };
                let more = to < len || row - line_row0 < spill;
                let keep = if to >= len && more { columns } else { to - from };
                self.place_row(row, shift, rows, start + from, start + to, more, keep);
                row += 1;
                if to >= len {
                    break;
                }
                from = to;
            }
            while row - line_row0 <= spill && l == cursor.0 {
                let more = row - line_row0 < spill;
                self.place_row(row, shift, rows, start, start, more, if more { columns } else { 0 });
                row += 1;
            }
            start += len + 1;
        }
        self.column = cursor_at.0;
        self.row = cursor_at.1.saturating_sub(shift).min(rows - 1);
    }

    /// The first `c` cells of the scratch, a history line copied there
    /// with its marks (`copy_line`): each marked one given an entry of
    /// `marks` - those no cell on the screen holds freed first, once (the
    /// screen is still where it was: none of its entries is lost). An
    /// entry a cell takes here is held by the scratch alone until the
    /// cell is placed, so nothing frees entries again meanwhile
    /// (`free_entry` would: `collect` does not see the scratch). With no
    /// entry free, the cell keeps its base alone, as before k270-more-2.
    fn marks_to_entries(&mut self, c: usize) {
        let scratch = self.main_cells.as_flattened();
        if !scratch[..c].iter().any(|&v| v & MARKED != 0 && v != WIDE) {
            return;
        }
        self.collect();
        let mut next = self.next_entry as usize % MARK_ENTRIES;
        for k in 0..c {
            let v = self.main_cells.as_flattened()[k];
            if v & MARKED == 0 || v == WIDE {
                continue;
            }
            let (base, marks) = scratch_mark(self.main_cells.as_flattened(), v);
            let free = (0..MARK_ENTRIES).map(|d| (next + d) % MARK_ENTRIES).find(|&e| self.marks[e][0] == 0);
            self.main_cells.as_flattened_mut()[k] = match free {
                Some(entry) => {
                    self.marks[entry] = [base, u32::from(marks[0]), u32::from(marks[1]), u32::from(marks[2])];
                    next = (entry + 1) % MARK_ENTRIES;
                    MARKED | entry as u32
                }
                None => base,
            };
        }
        self.next_entry = next as u32;
    }

    /// Row `row` of the re-wrapped text, the scratch's cells `from..to`:
    /// into the history above `shift`, onto the screen below it, dropped
    /// past the screen's bottom.
    /// `keep`: the cells that are the line's - `to - from`, or a whole
    /// row (blanks after the text) when the line goes on past them.
    #[allow(clippy::too_many_arguments)]
    fn place_row(&mut self, row: usize, shift: usize, rows: usize, from: usize, to: usize, more: bool, keep: usize) {
        if row < shift {
            // Its marks kept (k270-more-2), read through the entries the
            // screen's cells name; freed below.
            let marks = &self.marks;
            let resolve = |v: u32| entry_marks(marks, v);
            let (cells, attrs) = (self.main_cells.as_flattened(), self.main_attrs.as_flattened());
            let spill = Grid::spill_to(self.deep, &self.direct, &self.links, true, None);
            self.history.push_spilling(keep.max(to - from), |k| if from + k < to { (cells[from + k], attrs[from + k]) } else { (BLANK, 0) }, spill, &resolve);
            if more {
                self.history.mark_newest();
            }
            for k in from..to {
                let v = self.main_cells.as_flattened()[k];
                self.free(v);
            }
        } else if row - shift < rows {
            let r = row - shift;
            let n = to - from;
            self.cells[r][..n].copy_from_slice(&self.main_cells.as_flattened()[from..to]);
            self.attrs[r][..n].copy_from_slice(&self.main_attrs.as_flattened()[from..to]);
            self.wrapped[r] = if more { keep.max(n) as u32 + 1 } else { 0 };
        } else {
            for k in from..to {
                let v = self.main_cells.as_flattened()[k];
                self.free(v);
            }
        }
    }

    /// The cells of screen row `r` that are text: all `columns` if it
    /// wrapped, else up to its last cell that is not a plain blank.
    fn row_cells(&self, r: usize, columns: usize) -> usize {
        if self.wrapped[r] != 0 {
            return (self.wrapped[r] as usize - 1).min(columns);
        }
        let mut n = columns;
        while n > 0 && self.cells[r][n - 1] == BLANK && self.attrs[r][n - 1] == 0 {
            n -= 1;
        }
        n
    }

    /// Every row there is to read (`lines`, history then screen), each
    /// with its cells and whether it goes on in the next.
    fn row_info(&self, line: usize) -> (usize, bool) {
        let history = self.history_len();
        if line < history {
            self.history.row_header(line)
        } else {
            let r = line - history;
            let more = self.wrapped[r] != 0 && r + 1 < self.rows;
            (if more { self.row_cells(r, self.columns) } else { self.columns }, more)
        }
    }

    /// The logical line `line` (`lines`) is in, counted from the first,
    /// and the cells of it before `line`.
    fn logical(&self, line: usize) -> (usize, usize) {
        let (mut index, mut before) = (0, 0);
        for l in 0..line {
            let (n, more) = self.row_info(l);
            if more {
                before += n;
            } else {
                index += 1;
                before = 0;
            }
        }
        (index, before)
    }

    /// A point in the text (line `line` of `lines`, cell `column`) as a
    /// re-wrap keeps it (term-19): `place` finds it again after `resize`.
    pub fn spot(&self, line: usize, column: usize) -> Spot {
        let (index, before) = self.logical(line.min(self.lines().saturating_sub(1)));
        let (cursor, _) = self.logical(self.history_len() + self.row);
        Spot { from_cursor: index as isize - cursor as isize, offset: before + column }
    }

    /// Where `spot` is now: its line (`lines`) and cell - in the same
    /// logical line, at the same cell of it, clamped to the text there is.
    pub fn place(&self, spot: Spot) -> (usize, usize) {
        let (cursor, _) = self.logical(self.history_len() + self.row);
        let want = (cursor as isize + spot.from_cursor).max(0) as usize;
        let total = self.lines();
        let (mut index, mut line) = (0, 0);
        while index < want && line < total {
            if !self.row_info(line).1 {
                index += 1;
            }
            line += 1;
        }
        if line >= total {
            return (total.saturating_sub(1), 0);
        }
        let mut offset = spot.offset;
        loop {
            let (n, more) = self.row_info(line);
            if !more || offset < n || line + 1 >= total {
                return (line, offset.min(self.columns.saturating_sub(1)));
            }
            offset -= n;
            line += 1;
        }
    }
}

/// Where cell `offset` of a line `len` long goes when it is cut at
/// `width`: (column, row in the line). Past the line's end, as many
/// blanks further on (the cursor after spaces it typed); at the right
/// edge, `width` itself - about to wrap, as the grid keeps it.
fn place_in_line(mut cells: impl FnMut(usize) -> u32, len: usize, width: usize, offset: usize) -> (usize, usize) {
    let width = width.max(1);
    let (mut start, mut row) = (0, 0);
    loop {
        let end = row_end(&mut cells, len, width, start);
        if offset < end {
            return (offset - start, row);
        }
        if end >= len {
            let past = offset - start;
            let (more, column) = (past / width, past % width);
            return if column == 0 && more > 0 { (width, row + more - 1) } else { (column, row + more) };
        }
        start = end;
        row += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::boxed::Box;
    use std::string::String;
    use std::vec::Vec;

    fn grid(columns: usize, rows: usize) -> Box<Grid> {
        // SAFETY: every field of Grid is a plain integer (`Grid::zeroed`).
        let mut g = unsafe { Box::<Grid>::new_zeroed().assume_init() };
        g.reset(columns, rows);
        g
    }

    fn write(g: &mut Grid, s: &str) {
        g.write_all(s.as_bytes(), &mut |_| {});
    }

    /// Every logical line there is - the history's and the screen's - as
    /// text, without the trailing blanks of each; trailing empty lines
    /// dropped.
    fn logical_lines(g: &Grid) -> Vec<String> {
        let mut out = Vec::new();
        let mut line = String::new();
        for l in 0..g.lines() {
            let (_, more) = g.row_info(l);
            let n = if l < g.history_len() { g.history.row_header(l).0 } else { g.size().0 };
            for column in 0..n {
                let c = g.line_at(l, column);
                // A wide character's tail is a blank to `line_at`: skipped.
                if l < g.history_len() && g.history.row_cell(l, column).0 == WIDE {
                    continue;
                }
                if l >= g.history_len() && g.cells[l - g.history_len()][column] == WIDE {
                    continue;
                }
                line.push(c);
            }
            if !more {
                out.push(String::from(line.trim_end()));
                line.clear();
            }
        }
        while out.last().is_some_and(|l| l.is_empty()) {
            out.pop();
        }
        out
    }

    fn text_lines() -> Vec<String> {
        (0..60).map(|n| {
            let mut s = std::format!("{n}: ");
            for k in 0..(n * 7) % 130 {
                s.push(char::from(b'a' + (k % 26) as u8));
            }
            s
        }).collect()
    }

    #[test]
    fn narrowing_and_widening_keep_every_line_whole() {
        let mut g = grid(80, 24);
        let lines = text_lines();
        for line in &lines {
            write(&mut g, line);
            write(&mut g, "\r\n");
        }
        write(&mut g, "prompt> ");
        let mut expected: Vec<String> = lines.iter().map(|l| String::from(l.trim_end())).collect();
        expected.push(String::from("prompt>"));
        assert_eq!(logical_lines(&g), expected);
        for (columns, rows) in [(33, 24), (7, 10), (120, 30), (12, 5), (80, 24), (79, 24), (81, 25)] {
            g.resize(columns, rows);
            assert_eq!(logical_lines(&g), expected, "at {columns}x{rows}");
            // The cursor still after "prompt> ".
            let (column, row) = g.cursor();
            assert!(row < rows && column <= columns);
            // Still 8 cells into the prompt's line: after "prompt> " -
            // at 7 columns, on the row below "prompt>", which goes on.
            assert_eq!(g.spot(g.history_len() + row, column).offset, 8, "at {columns}x{rows}");
        }
        // The cursor is after the prompt's blank: typing goes on there.
        write(&mut g, "ls");
        assert_eq!(logical_lines(&g).last().map(String::as_str), Some("prompt> ls"));
    }

    #[test]
    fn the_cursor_stays_on_its_character() {
        let mut g = grid(20, 5);
        // The cursor put on the second row of a wrapped line.
        write(&mut g, "first\r\nabcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ\x1b[3;4H");
        let under = |g: &Grid| {
            let (column, row) = g.cursor();
            g.at(column, row)
        };
        let before = under(&g);
        assert_eq!(before, 'x', "the line's second row, its fourth cell");
        for (columns, rows) in [(9, 5), (4, 3), (40, 5), (13, 2), (20, 5)] {
            g.resize(columns, rows);
            assert_eq!(under(&g), before, "at {columns}x{rows}: cursor {:?}", g.cursor());
        }
    }

    #[test]
    fn a_wide_character_never_parts_and_marks_stay() {
        let mut g = grid(10, 4);
        write(&mut g, "ab中文e\u{301}x");
        g.resize(3, 4);
        // "ab", then 中 (two cells, would cross the edge at column 2), 文,
        // then é with its accent and x.
        // "ab"; 中 would cross the edge at column 2: the next row; 文
        // likewise; é (with its accent) after it, then x.
        assert_eq!((g.at(0, 0), g.at(1, 0)), ('a', 'b'));
        assert_eq!(g.at(0, 1), '中');
        assert_eq!((g.at(0, 2), g.at(2, 2)), ('文', 'e'));
        assert!(matches!(g.cell(2, 2), crate::Cell::Char { count: 1, .. }), "the accent kept with its letter");
        assert_eq!(g.at(0, 3), 'x');
        g.resize(10, 4);
        assert_eq!((g.at(0, 0), g.at(2, 0), g.at(4, 0), g.at(6, 0), g.at(7, 0)), ('a', '中', '文', 'e', 'x'));
        assert!(matches!(g.cell(6, 0), crate::Cell::Char { count: 1, .. }));
    }

    #[test]
    fn a_selection_kept_by_spots_stays_on_its_characters() {
        let mut g = grid(30, 6);
        for n in 0..12 {
            write(&mut g, &std::format!("line {n} with some words to wrap\r\n"));
        }
        // Points on screen row 2 and in the history (line 3).
        let at = |g: &Grid, (line, column): (usize, usize)| g.line_at(line, column);
        let points = [(g.history_len() + 2, 5), (3, 8), (g.history_len() + 4, 0)];
        let chars: Vec<char> = points.iter().map(|&p| at(&g, p)).collect();
        let spots: Vec<Spot> = points.iter().map(|&(line, column)| g.spot(line, column)).collect();
        for (columns, rows) in [(11, 6), (50, 8), (7, 3), (30, 6)] {
            g.resize(columns, rows);
            for (k, spot) in spots.iter().enumerate() {
                let place = g.place(*spot);
                assert_eq!(at(&g, place), chars[k], "point {k} at {columns}x{rows}: {place:?}");
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore)] // the widest history filled and wrapped twice: too slow there
    fn a_full_history_narrowed_to_one_column_is_bounded_and_whole() {
        let mut g = grid(MAX_COLUMNS, 50);
        let long: String = (0..MAX_COLUMNS - 1).map(|k| char::from(b'a' + (k % 26) as u8)).collect();
        for _ in 0..(HISTORY_LINES + 200) {
            write(&mut g, &long);
            write(&mut g, "\r\n");
        }
        assert!(g.history_len() > 0);
        g.resize(1, 50);
        // The oldest lines dropped to fit: the newest kept, whole.
        assert!(g.history_len() <= HISTORY_LINES);
        assert!(g.history.sound());
        let lines = logical_lines(&g);
        assert!(lines.iter().all(|l| l.is_empty() || long.ends_with(l.as_str())), "every line kept is a tail of one written");
        g.resize(MAX_COLUMNS, 50);
        assert!(g.history.sound());
        let lines = logical_lines(&g);
        assert!(lines.iter().rfind(|l| !l.is_empty()).is_some_and(|l| *l == long), "the newest line whole again");
    }

    #[test]
    fn a_history_whose_words_disagree_with_its_rows_is_refused_not_written_over() {
        // k270-scrollback-1: memory found after a crash (K115) whose row
        // says it has fewer changes of look than its cells show. Wrapped
        // again, that line would need more words while its rows stay -
        // and the next line, which gets fewer rows, is read after it is
        // written: two of its words would be written over before being
        // read. The re-wrap counts words as well as rows and refuses.
        let mut g = grid(20, 2);
        write(&mut g, &format!("\x1b[31m{}\x1b[32m{}\x1b[0m\r\n", "a".repeat(20), "b".repeat(20)));
        for k in 0..3 {
            write(&mut g, &format!("{}\r\n", char::from(b'p' + k).to_string().repeat(21)));
        }
        write(&mut g, "x\r\ny");
        // The long line's second row starts green after red: its one
        // change, at its first cell. Forgotten, as a crash might.
        let start = g.history.row_start(1);
        assert_eq!((g.history.row_header(1), g.history.row_leads(1)), ((20, false), true));
        let header = crate::get32(&g.history.bytes, start);
        crate::put32(&mut g.history.bytes, start, header - (1 << crate::CHANGES_SHIFT));
        assert!(g.history.sound());
        g.resize(21, 2);
        assert_eq!(g.history_len(), 0, "refused: the history emptied rather than written over");
        // A history this code wrote is never refused so.
        let mut g = grid(20, 2);
        write(&mut g, &format!("\x1b[31m{}\x1b[32m{}\x1b[0m\r\n", "a".repeat(20), "b".repeat(20)));
        for k in 0..3 {
            write(&mut g, &format!("{}\r\n", char::from(b'p' + k).to_string().repeat(21)));
        }
        write(&mut g, "x\r\ny");
        g.resize(21, 2);
        assert!(g.history_len() > 0);
        let lines = logical_lines(&g);
        assert_eq!(lines[..4], [format!("{}{}", "a".repeat(20), "b".repeat(20)), "p".repeat(21), "q".repeat(21), "r".repeat(21)]);
    }

    #[test]
    fn the_main_screen_is_wrapped_again_when_it_comes_back() {
        // term-21: resized while a full-screen program has the alternate
        // screen, the main one is wrapped again when the program ends.
        let mut g = grid(20, 5);
        write(&mut g, "first line\r\nabcdefghijklmnopqrstuvwxyz0123\r\n$ ");
        let before = logical_lines(&g);
        write(&mut g, "\x1b[?1049h\x1b[Hfull screen");
        g.resize(8, 4);
        write(&mut g, "\x1b[Hredrawn");
        g.resize(11, 6);
        write(&mut g, "\x1b[?1049l");
        assert_eq!(g.size(), (11, 6));
        assert_eq!(logical_lines(&g), before, "every line whole, at 11 columns");
        assert_eq!((g.at(0, 1), g.at(0, 2), g.at(0, 3)), ('a', 'l', 'w'), "the long line wrapped at 11");
        // The cursor after the prompt, as it was.
        let (column, row) = g.cursor();
        assert_eq!((g.at(0, row), column), ('$', 2));
        write(&mut g, "ls");
        assert_eq!(logical_lines(&g).last().map(String::as_str), Some("$ ls"));
        // Widened again while aside: joined.
        write(&mut g, "\x1b[?1049h");
        g.resize(40, 6);
        write(&mut g, "\x1b[?1049l");
        assert_eq!(g.at(0, 1), 'a');
        assert_eq!(g.at(29, 1), '3', "the long line on one row at 40");
    }

    #[test]
    fn the_alternate_screen_is_cut_not_wrapped_and_erasing_ends_a_wrap() {
        let mut g = grid(10, 3);
        write(&mut g, "0123456789abc");
        assert_ne!(g.wrapped[0], 0);
        write(&mut g, "\x1b[?1049h\x1b[H");
        write(&mut g, "full screen program");
        g.resize(5, 3);
        assert_eq!(g.at(0, 0), 'f');
        assert_eq!(g.at(4, 0), ' ', "cut at the edge: the rest hidden, not wrapped");
        write(&mut g, "\x1b[?1049l");
        // Back on the main screen, its rows as they were (its own wrap
        // kept for the next change of width).
        assert_ne!(g.wrapped[0], 0);
        // An erase to the row's end breaks the wrap.
        write(&mut g, "\x1b[1;1H\x1b[K");
        assert_eq!(g.wrapped[0], 0);
    }
}

#[cfg(test)]
mod cost {
    use super::*;
    use std::boxed::Box;

    /// A full history of the widest lines of `text` (each cut at the
    /// last cell): the cost tests' grid.
    fn full_of(text: &str) -> Box<Grid> {
        let mut g = unsafe { Box::<Grid>::new_zeroed().assume_init() };
        g.reset(MAX_COLUMNS, MAX_ROWS);
        let mut long = std::string::String::new();
        let mut cells = 0;
        for c in text.chars().cycle() {
            let w = if c == '中' || c == '文' { 2 } else { 1 };
            if cells + w > MAX_COLUMNS - 1 {
                break;
            }
            long.push(c);
            cells += w;
        }
        for _ in 0..HISTORY_LINES {
            g.write_all(long.as_bytes(), &mut |_| {});
            g.write_all(b"\r\n", &mut |_| {});
        }
        g
    }

    /// The kinds of text the cost tests measure: Latin (a byte a cell),
    /// Cyrillic (a character outside Latin-1, narrow) and CJK (wide).
    const TEXTS: [(&str, &str); 3] = [("Latin", "abcdefghijklmnopqrstuvwxyz"), ("Cyrillic", "жзиклмнопрст"), ("CJK", "中文")];

    /// How long the worst re-wrap takes (term-19): a full history of
    /// the widest lines, narrowed and widened again - run by hand,
    /// `cargo test --release -- --ignored --nocapture reflow_cost`.
    #[test]
    #[ignore]
    fn reflow_cost() {
        for (name, text) in TEXTS {
            let mut g = full_of(text);
            for (columns, rows) in [(MAX_COLUMNS - 1, MAX_ROWS), (200, 60), (80, 24), (MAX_COLUMNS, MAX_ROWS)] {
                let started = std::time::Instant::now();
                g.resize(columns, rows);
                std::println!("{name} {columns}x{rows}: {:?}, {} history rows", started.elapsed(), g.history_len());
            }
        }
    }

    /// How long reading every cell of a full history takes, a cell at a
    /// time (`line_at`, what term's search does for each line) - run by
    /// hand, `cargo test --release -- --ignored --nocapture read_cost`.
    #[test]
    #[ignore]
    fn read_cost() {
        for (name, text) in TEXTS {
            let g = full_of(text);
            let started = std::time::Instant::now();
            let mut sum = 0u64;
            for line in 0..g.lines() {
                for column in 0..MAX_COLUMNS {
                    sum = sum.wrapping_add(u64::from(g.line_at(line, column)));
                }
            }
            std::println!("{name}: {:?} for {} lines ({sum:x})", started.elapsed(), g.lines());
        }
    }
}

#[cfg(test)]
mod deep_cost {
    use super::*;
    use crate::{Deep, DEEP_BUDGET};
    use std::boxed::Box;

    /// A grid `columns` wide with the terminal's own history (DEEP_BUDGET)
    /// filled with `line` until it holds no more (the history's length
    /// stops growing): the grid, and its `Deep` (leaked: a test's).
    pub(crate) fn filled(line: &str, columns: usize) -> Box<Grid> {
        let mut g = unsafe { Box::<Grid>::new_zeroed().assume_init() };
        g.reset(columns, 24);
        let deep = Box::into_raw(Box::new(Deep::new(DEEP_BUDGET)));
        // SAFETY: leaked, never freed; reached only through the grid.
        unsafe { g.attach(deep) };
        let mut last = 0;
        for _ in 0..4000 {
            for _ in 0..1000 {
                g.write_all(line.as_bytes(), &mut |_| {});
                g.write_all(b"\r\n", &mut |_| {});
            }
            if g.history_len() == last {
                break;
            }
            last = g.history_len();
        }
        g
    }

    /// The re-wrap of a full history, both parts, and reading every cell
    /// of it a cell at a time (as term's search does) - run by hand,
    /// `cargo test --release -- --ignored --nocapture deep_cost`.
    #[test]
    #[ignore]
    fn deep_cost() {
        for (name, line) in [("Latin 79", "x".repeat(79)), ("Cyrillic 79", "ж".repeat(79)), ("CJK 39", "中".repeat(39))] {
            let mut g = filled(&line, 80);
            let (kept, all) = (g.history.len(), g.history_len());
            for (columns, rows) in [(200, 60), (80, 24), (33, 24), (MAX_COLUMNS, MAX_ROWS), (80, 24)] {
                let started = std::time::Instant::now();
                g.resize(columns, rows);
                std::println!("{name} {columns}x{rows}: {:?}, {} kept rows, {} in all (were {kept} and {all})", started.elapsed(), g.history.len(), g.history_len());
            }
            let started = std::time::Instant::now();
            let mut sum = 0u64;
            for line in 0..g.lines() {
                for column in 0..80 {
                    sum = sum.wrapping_add(u64::from(g.line_at(line, column)));
                }
            }
            std::println!("{name}: read {:?} for {} lines ({sum:x})", started.elapsed(), g.lines());
            // A search that finds nothing: one pass over it all (term's
            // match count, `Grid::count`, as each key of a search is typed).
            // k270-more-2: also needles whose first character is
            // everywhere (a byte filter on the first character alone
            // would not help), and one whose first two are.
            let first = line.chars().next().unwrap_or('x');
            for needle in [std::vec!['q', 'z'], std::vec![first, 'q'], std::vec![first, first, 'q']] {
                let started = std::time::Instant::now();
                let count = g.count(&needle, None, 999);
                std::println!("{name}: a search for {:?} finding nothing {:?} ({} found)", needle.iter().collect::<std::string::String>(), started.elapsed(), count.total);
            }
        }
    }
}

#[cfg(test)]
mod capacity {
    use super::*;
    use std::boxed::Box;
    use std::string::String;

    /// How many rows the history keeps of each kind of text, and the
    /// grid's bytes (k270-budget-1's before and after) - run by hand,
    /// `cargo test --release -- --ignored --nocapture history_capacity`.
    #[test]
    #[ignore]
    fn history_capacity() {
        std::println!("Grid: {} bytes", core::mem::size_of::<Grid>());
        let kinds: [(&str, usize, String); 7] = [
            ("a build's lines (36 cells, a coloured word)", 80, String::from("\x1b[32mok\x1b[0m line 00000 of the build's output")),
            ("plain lines of 80", 80, "x".repeat(79)),
            ("plain lines of 320", MAX_COLUMNS, "x".repeat(MAX_COLUMNS - 1)),
            ("Cyrillic, 60 letters", 80, "ж".repeat(60)),
            ("Devanagari, 60 letters", 80, "क".repeat(60)),
            ("CJK, 39 wide characters", 80, "中".repeat(39)),
            ("a look a cell, 80", 80, (0..79).map(|k| std::format!("\x1b[{}mx", 31 + k % 2)).collect::<String>() + "\x1b[0m"),
        ];
        for (name, columns, line) in kinds {
            let mut g = unsafe { Box::<Grid>::new_zeroed().assume_init() };
            g.reset(columns, 24);
            for _ in 0..HISTORY_LINES * 4 {
                g.write_all(line.as_bytes(), &mut |_| {});
                g.write_all(b"\r\n", &mut |_| {});
            }
            std::println!("{name}: {} rows kept", g.history_len());
            let g = super::deep_cost::filled(&line, columns);
            std::println!("{name}, with the terminal's own history (8 MiB): {} rows in all", g.history_len());
        }
    }
}
