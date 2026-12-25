//! The history past what init keeps (K270, k270-more-1).
//!
//! The kept history (`History`, 960 KiB in the grid) lives in the memory
//! init keeps for the terminal, so it outlives a crash of the terminal;
//! init's 2 MiB hold nothing more (k270-budget-1). The user's decision
//! (2026-12-24): a second, bigger history in the terminal's own memory,
//! its heap, lost in a crash - the newest text kept, the oldest not.
//!
//! A row leaving the kept ring (the oldest, when a new one needs room)
//! is copied here as it is: the same bytes, the same form (`put_row`'s),
//! with only its looks settled (`Grid::settled`: a 24-bit colour made the
//! nearest of the 256, a link plain text in its colour), since the slots
//! they name are the grid's and may hold another colour or address
//! later. Nothing else is converted.
//!
//! Rows are kept by logical line: a line is the rows it scrolled off as,
//! one after another (chunks), however wide they were. What the reader
//! sees are rows at the width the kept ring was last wrapped at
//! (`set_width`): each line is cut again, greedily as `reflow::rows_of`
//! cuts (a wide character never parts), into `rows`. A new width costs
//! no copying: a plain line's rows are counted, a line with wide
//! characters walked by its cell bytes. So a resize stays as fast as the
//! kept ring's re-wrap, with eight times its history here.
//!
//! The memory is bounded by `budget` - the rows' bytes, and what the
//! lines and rows lists take - and the oldest lines are dropped to stay
//! within it. When memory cannot be had (the allocator says no, or
//! `guard`, which the terminal sets to its memory limit, does), the
//! oldest lines are dropped too, and if that is not enough the row is
//! lost, as before this history was there: never a failure, never a
//! crash.

use alloc::vec::Vec;

use crate::{cell_in, get32, row_bytes, row_shape, BLANK, CHANGES_SHIFT, CONTINUES, HISTORY_BYTES, PAIRS, UNITS_SHIFT, WIDE_BYTE};

/// The budget a pane's history here starts with: 8 MiB, about 95,000
/// plain rows of 80 (11,300 in the kept ring), 30,000 of 60 Cyrillic
/// letters. A terminal's usual scrollback is a few thousand lines to a
/// hundred thousand; this keeps a long build's whole output, and four
/// panes take at most 32 MiB.
pub const DEEP_BUDGET: usize = 8 << 20;

/// A logical line: its chunks (rows as the kept ring had them) from
/// `start` in `bytes`, `bytes` long, `cells` cells in all.
#[derive(Clone, Copy, Debug)]
struct Line {
    start: u32,
    bytes: u32,
    cells: u32,
    flags: u32,
}

/// The line's last chunk goes on: the line goes on into the kept ring.
const OPEN: u32 = 1;
/// The line has a wide character (a WIDE_BYTE cell): its rows are found
/// by walking its cells, not counted.
const HAS_WIDE: u32 = 2;

/// A row at the current width: its line and its first cell.
#[derive(Clone, Copy, Debug)]
struct Row {
    line: u32,
    from: u32,
}

/// The cell bytes of `line` from cell `from`, chunk by chunk.
fn cell_bytes(bytes: &[u8], line: Line, from: usize) -> impl Iterator<Item = u8> + '_ {
    let (mut at, end) = (line.start as usize, (line.start + line.bytes) as usize);
    let mut skip = from;
    core::iter::from_fn(move || {
        if at >= end {
            return None;
        }
        let (n, units, changes, _) = row_shape(get32(bytes, at));
        let chunk = &bytes[at + 8..at + 8 + n];
        at += row_bytes(n, units, changes);
        let taken = skip.min(n);
        skip -= taken;
        Some(chunk[taken..].iter().copied())
    })
    .flatten()
}

/// The rows `line` makes at `width` from cell `from` (a row's start),
/// each row's first cell to `push`. As `reflow::row_end`: a wide
/// character (a head, then its WIDE_BYTE tail) is two cells that never
/// part; a row ends where the next would cross the edge, with one cell
/// at least.
fn wide_cuts(bytes: &[u8], line: Line, from: usize, width: usize, push: &mut dyn FnMut(usize)) {
    push(from);
    let mut cells = cell_bytes(bytes, line, from).peekable();
    let (mut i, mut column) = (from, 0);
    while let Some(b) = cells.next() {
        let w = if b != WIDE_BYTE && cells.peek() == Some(&WIDE_BYTE) { 2 } else { 1 };
        if column + w > width && column > 0 {
            push(i);
            column = 0;
        }
        column += w;
        i += w;
        if w == 2 {
            cells.next();
        }
    }
}

const LINE_COST: usize = core::mem::size_of::<Line>();
const ROW_COST: usize = core::mem::size_of::<Row>();

/// The history past the kept ring, in the terminal's heap. Made by the
/// terminal for each pane and lent to its grid (`Grid::attach`).
pub struct Deep {
    budget: usize,
    width: usize,
    bytes: Vec<u8>,
    lines: Vec<Line>,
    rows: Vec<Row>,
    /// The first live line, row and byte: those before were dropped,
    /// and are given back when the lists are next compacted.
    line0: usize,
    row0: usize,
    byte0: usize,
    /// Asked before the history grows by that many bytes: false and it
    /// does not (the terminal's memory limit; `set_guard`).
    guard: Option<fn(usize) -> bool>,
    /// The tests' allocator: growing past this many bytes of capacity in
    /// all fails, as `try_reserve` would.
    #[cfg(test)]
    pub(crate) refuse_above: Option<usize>,
}

impl Deep {
    /// An empty history of at most `budget` bytes: nothing is taken
    /// until rows come.
    pub const fn new(budget: usize) -> Deep {
        Deep {
            budget,
            width: 80,
            bytes: Vec::new(),
            lines: Vec::new(),
            rows: Vec::new(),
            line0: 0,
            row0: 0,
            byte0: 0,
            guard: None,
            #[cfg(test)]
            refuse_above: None,
        }
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    /// A new budget: the oldest lines dropped until what is kept fits.
    pub fn set_budget(&mut self, budget: usize) {
        self.budget = budget;
        while self.used() > budget && self.live_lines() > 0 {
            self.drop_oldest();
        }
        self.compact();
    }

    /// `guard(bytes)` is asked before the history takes that many bytes
    /// more; false, and it makes room by dropping its oldest lines
    /// instead (the terminal: under its memory limit).
    pub fn set_guard(&mut self, guard: fn(usize) -> bool) {
        self.guard = Some(guard);
    }

    /// The bytes it holds - rows, lines and the rows list - as counted
    /// against the budget.
    pub fn used(&self) -> usize {
        (self.bytes.len() - self.byte0) + LINE_COST * self.live_lines() + ROW_COST * self.len()
    }

    /// Rows to read, at the current width.
    pub fn len(&self) -> usize {
        self.rows.len() - self.row0
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn live_lines(&self) -> usize {
        self.lines.len() - self.line0
    }

    /// Everything dropped (`CSI 3 J`, a reset).
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.lines.clear();
        self.rows.clear();
        (self.line0, self.row0, self.byte0) = (0, 0, 0);
    }

    /// Whether the newest line goes on into the kept ring.
    pub(crate) fn open(&self) -> bool {
        self.lines.last().is_some_and(|l| self.live_lines() > 0 && l.flags & OPEN != 0)
    }

    /// The newest line ends here: the kept ring's next row starts a line.
    pub(crate) fn close(&mut self) {
        if self.live_lines() > 0 {
            if let Some(line) = self.lines.last_mut() {
                line.flags &= !OPEN;
            }
        }
    }

    /// The row the kept ring holds at `start` (in `ring`), its oldest,
    /// taken here: copied whole, its header made what its shape says,
    /// each look settled by `settle`. False if it could not be (no
    /// memory, or a row bigger than the budget): then it is lost.
    pub(crate) fn take(&mut self, ring: &[u8; HISTORY_BYTES], start: usize, settle: impl Fn(u32) -> u32) -> bool {
        let header = get32(ring, start);
        let (n, units, changes, more) = row_shape(header);
        let length = row_bytes(n, units, changes);
        let need = length + ROW_COST * (n / self.width.max(1) + 1) + LINE_COST;
        if need > self.budget {
            return false;
        }
        while self.used() + need > self.budget && self.live_lines() > 0 {
            self.drop_oldest();
        }
        // Room for the bytes and a line, made by dropping the oldest
        // lines while memory is short; the rows are counted after. Whether
        // it goes on the newest line is asked after: dropping may have
        // taken that line.
        let extends = loop {
            let extends = self.open();
            if self.reserve_bytes(length) && (extends || self.reserve_lines(1)) {
                break extends;
            }
            if self.live_lines() == 0 {
                return false;
            }
            self.drop_oldest();
            self.compact();
        };
        let at = self.bytes.len();
        self.bytes.extend((0..length).map(|k| ring[(start + k) % HISTORY_BYTES]));
        let row = &mut self.bytes[at..];
        let header = n as u32 | (units as u32) << UNITS_SHIFT | (changes as u32) << CHANGES_SHIFT | header & PAIRS | if more { CONTINUES } else { 0 };
        row[..4].copy_from_slice(&header.to_le_bytes());
        let first = settle(get32(&row[..], 4));
        row[4..8].copy_from_slice(&first.to_le_bytes());
        let changes_at = 8 + n + 2 * units;
        for k in 0..changes {
            let at = changes_at + 6 * k + 2;
            let look = settle(get32(&row[..], at));
            row[at..at + 4].copy_from_slice(&look.to_le_bytes());
        }
        let wide = if row[8..8 + n].contains(&WIDE_BYTE) { HAS_WIDE } else { 0 };
        let flags = wide | if more { OPEN } else { 0 };
        let index = if extends {
            let index = self.lines.len() - 1;
            let line = &mut self.lines[index];
            (line.bytes, line.cells, line.flags) = (line.bytes + length as u32, line.cells + n as u32, (line.flags & HAS_WIDE) | flags);
            index
        } else {
            self.lines.push(Line { start: at as u32, bytes: length as u32, cells: n as u32, flags });
            self.lines.len() - 1
        };
        // The line's rows again from its last one's start (greedy: the
        // rows before do not change).
        let from = match self.rows.last() {
            Some(last) if extends && last.line as usize == index && !self.is_empty() => {
                let from = last.from as usize;
                self.rows.pop();
                from
            }
            _ => 0,
        };
        if !self.cut(index, from) {
            // No memory for its rows: the line goes, and with it this row.
            self.drop_newest_line();
            return false;
        }
        true
    }

    /// Cuts line `index` into rows of the current width from cell
    /// `from` (a row's start), appended to `rows`. False if the rows
    /// list could not grow.
    fn cut(&mut self, index: usize, from: usize) -> bool {
        let line = self.lines[index];
        let (cells, width) = (line.cells as usize, self.width.max(1));
        let start = self.rows.len();
        if line.flags & HAS_WIDE == 0 {
            let count = if cells > from { (cells - from).div_ceil(width) } else { 1 };
            if !self.reserve_rows(count) {
                return false;
            }
            for k in 0..count {
                self.rows.push(Row { line: index as u32, from: (from + k * width) as u32 });
            }
            return true;
        }
        // Walked twice - counted, then kept - so that the list grows
        // once (`wide_cuts`).
        let mut count = 0;
        wide_cuts(&self.bytes, line, from, width, &mut |_| count += 1);
        if !self.reserve_rows(count) {
            return false;
        }
        let mut cuts = Vec::new();
        core::mem::swap(&mut cuts, &mut self.rows);
        wide_cuts(&self.bytes, line, from, width, &mut |at| cuts.push(Row { line: index as u32, from: at as u32 }));
        core::mem::swap(&mut cuts, &mut self.rows);
        debug_assert_eq!(self.rows.len(), start + count);
        true
    }

    /// Every line cut again at `width` (the kept ring was wrapped again
    /// at it). If the rows list cannot grow, the oldest lines go.
    pub(crate) fn set_width(&mut self, width: usize) {
        let width = width.max(1);
        if width == self.width && !self.rows.is_empty() {
            return;
        }
        self.width = width;
        self.compact();
        self.rows.clear();
        self.row0 = 0;
        let mut index = self.line0;
        while index < self.lines.len() {
            if self.cut(index, 0) {
                index += 1;
                continue;
            }
            // No memory: the oldest line goes, and the cutting starts
            // again from the new oldest.
            self.rows.clear();
            self.drop_oldest();
            self.compact();
            self.rows.clear();
            self.row0 = 0;
            index = self.line0;
        }
        while self.used() > self.budget && self.live_lines() > 0 {
            self.drop_oldest();
        }
    }

    /// The oldest line dropped; when it is the only one, its oldest
    /// chunks instead - a quarter of the budget's worth, so that a line
    /// longer than the budget keeps its newest part.
    fn drop_oldest(&mut self) {
        if self.live_lines() > 1 {
            let next = self.line0 + 1;
            self.line0 = next;
            self.byte0 = self.lines[next].start as usize;
            while self.row0 < self.rows.len() && (self.rows[self.row0].line as usize) < next {
                self.row0 += 1;
            }
            return;
        }
        let Some(&line) = self.lines.get(self.line0) else { return };
        let (start, end) = (line.start as usize, (line.start + line.bytes) as usize);
        let (mut at, mut cells) = (start, 0);
        loop {
            let (n, units, changes, _) = row_shape(get32(&self.bytes[..], at));
            let next = at + row_bytes(n, units, changes);
            // Never the last chunk: the line keeps its newest part.
            if next >= end {
                break;
            }
            (at, cells) = (next, cells + n);
            if (at - start) * 4 >= self.budget {
                break;
            }
        }
        if at == start {
            // One chunk: the line goes whole.
            self.clear();
            return;
        }
        let line = &mut self.lines[self.line0];
        line.bytes -= (at - line.start as usize) as u32;
        line.cells -= cells as u32;
        line.start = at as u32;
        self.byte0 = at;
        // Its rows again, whole (it is the only line).
        self.rows.clear();
        self.row0 = 0;
        if !self.cut(self.line0, 0) {
            self.clear();
        }
    }

    /// The newest line dropped (its rows had no room).
    fn drop_newest_line(&mut self) {
        let Some(line) = self.lines.pop() else { return };
        let index = self.lines.len() as u32;
        while self.rows.last().is_some_and(|r| r.line >= index) && self.rows.len() > self.row0 {
            self.rows.pop();
        }
        self.bytes.truncate(line.start as usize);
        if self.lines.len() <= self.line0 {
            self.clear();
        }
    }

    /// What was dropped given back to the lists' fronts.
    fn compact(&mut self) {
        if self.line0 == 0 && self.row0 == 0 && self.byte0 == 0 {
            return;
        }
        let (line0, byte0) = (self.line0 as u32, self.byte0 as u32);
        self.bytes.copy_within(self.byte0.., 0);
        self.bytes.truncate(self.bytes.len() - self.byte0);
        self.lines.drain(..self.line0);
        for line in &mut self.lines {
            line.start -= byte0;
        }
        self.rows.drain(..self.row0);
        for row in &mut self.rows {
            row.line -= line0;
        }
        (self.line0, self.row0, self.byte0) = (0, 0, 0);
    }

    /// Room for `extra` more in `v` (whose first `dead` are dropped): the
    /// dropped given back first when they are half of it or more, then
    /// the capacity doubled (to at most `limit` items, or what is
    /// needed) - if the allocator, the guard and the budget allow.
    fn room<T>(v: &mut Vec<T>, extra: usize, limit: usize, guard: Option<fn(usize) -> bool>, #[allow(unused_variables)] total: usize, #[allow(unused_variables)] refuse: Option<usize>) -> bool {
        if v.len() + extra <= v.capacity() {
            return true;
        }
        let want = (v.capacity() * 2).min(limit).max(v.len() + extra).max(64);
        let more = (want - v.capacity()) * core::mem::size_of::<T>();
        if guard.is_some_and(|guard| !guard(more)) {
            return false;
        }
        #[cfg(test)]
        if refuse.is_some_and(|limit| total + more > limit) {
            return false;
        }
        v.try_reserve_exact(want - v.len()).is_ok()
    }

    /// The bytes all three lists have taken from the heap.
    /// The rows' bytes it holds (the tests' check of `used`).
    #[cfg(test)]
    pub(crate) fn live_bytes(&self) -> usize {
        self.bytes.len() - self.byte0
    }

    pub(crate) fn capacity(&self) -> usize {
        self.bytes.capacity() + LINE_COST * self.lines.capacity() + ROW_COST * self.rows.capacity()
    }

    #[cfg(test)]
    fn refuse(&self) -> Option<usize> {
        self.refuse_above
    }

    #[cfg(not(test))]
    fn refuse(&self) -> Option<usize> {
        None
    }

    fn reserve_bytes(&mut self, extra: usize) -> bool {
        if self.bytes.len() + extra > self.bytes.capacity() && self.byte0 > 0 && (self.byte0 * 2 >= self.bytes.len() || self.bytes.capacity() >= self.budget + self.budget / 4) {
            self.compact();
        }
        let (total, refuse, guard) = (self.capacity(), self.refuse(), self.guard);
        Self::room(&mut self.bytes, extra, self.budget + self.budget / 4, guard, total, refuse)
    }

    fn reserve_lines(&mut self, extra: usize) -> bool {
        if self.lines.len() + extra > self.lines.capacity() && self.line0 * 2 >= self.lines.len() && self.line0 > 0 {
            self.compact();
        }
        let (total, refuse, guard) = (self.capacity(), self.refuse(), self.guard);
        Self::room(&mut self.lines, extra, (self.budget / LINE_COST).max(1), guard, total, refuse)
    }

    fn reserve_rows(&mut self, extra: usize) -> bool {
        // Not compacted here: `cut` may be filling the list's end.
        let (total, refuse, guard) = (self.capacity(), self.refuse(), self.guard);
        Self::room(&mut self.rows, extra, (self.budget / ROW_COST).max(1), guard, total, refuse)
    }

    /// Row `back` from the newest (1 the newest; at most `len`): its
    /// line and its cells `from..to`.
    fn row(&self, back: usize) -> Option<(usize, usize, usize)> {
        if back == 0 || back > self.len() {
            return None;
        }
        let i = self.rows.len() - back;
        let row = self.rows[i];
        let line = row.line as usize;
        let to = match self.rows.get(i + 1) {
            Some(next) if next.line == row.line => next.from as usize,
            _ => self.lines[line].cells as usize,
        };
        Some((line, row.from as usize, to))
    }

    /// Cell `k` of line `index` (< its cells): (character, look).
    fn line_cell(&self, index: usize, mut k: usize) -> (u32, u32) {
        let line = self.lines[index];
        let (mut at, end) = (line.start as usize, (line.start + line.bytes) as usize);
        while at < end {
            let (n, units, changes, _) = row_shape(get32(&self.bytes[..], at));
            if k < n {
                return cell_in(&self.bytes[..], at, k);
            }
            k -= n;
            at += row_bytes(n, units, changes);
        }
        (BLANK, 0)
    }

    /// A cell of row `back` (1 the newest): a blank past its end.
    pub(crate) fn cell(&self, back: usize, column: usize) -> (u32, u32) {
        match self.row(back) {
            Some((line, from, to)) if from + column < to => self.line_cell(line, from + column),
            _ => (BLANK, 0),
        }
    }

    /// How many cells row `back` holds.
    pub(crate) fn line_len(&self, back: usize) -> usize {
        self.row(back).map_or(0, |(_, from, to)| to - from)
    }

    /// Whether row `back` goes on in the next: one of its line's rows
    /// but the last, or the last of a line that goes on into the kept
    /// ring.
    pub(crate) fn continues(&self, back: usize) -> bool {
        match self.row(back) {
            Some((line, _, to)) => to < self.lines[line].cells as usize || self.lines[line].flags & OPEN != 0,
            None => false,
        }
    }
}
