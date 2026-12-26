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
//! The memory is bounded by `budget` - the text's bytes and the lines
//! list - and the oldest lines are dropped to stay within it. The rows
//! list, which depends on the width, is not counted (k270-more-2): a
//! narrower window would count more rows against the budget, and the
//! oldest lines would go for good. It is held to a quarter of the budget
//! instead (`row_cap`); past that the oldest rows are hidden - still kept,
//! read again when the window widens (`recut`) - not dropped. Rows the
//! kept ring gives up as it is wrapped again narrower are lent
//! (`take`'s `lent`): kept past the budget, by at most the ring's size,
//! and given back as the ring takes lines back after a widening
//! (`Grid::refill`). When memory cannot be had (the allocator says no, or
//! `guard`, which the terminal sets to its memory limit, does), the
//! oldest lines are dropped too, and if that is not enough the row is
//! lost, as before this history was there: never a failure, never a
//! crash.

use alloc::vec::Vec;

use crate::{cell_in, get32, marks_in, row_bytes, row_in, row_shape, BLANK, CHANGES_SHIFT, CONTINUES, HISTORY_BYTES, MARKS_EACH, PAIRS, UNITS_SHIFT, WIDE_BYTE};

/// The budget a pane's history here starts with: 8 MiB, about 95,000
/// plain rows of 80 (11,300 in the kept ring), 30,000 of 60 Cyrillic
/// letters. A terminal's usual scrollback is a few thousand lines to a
/// hundred thousand; this keeps a long build's whole output, and four
/// panes take at most 32 MiB.
pub const DEEP_BUDGET: usize = 8 << 20;

/// The most the kept ring can lend (k270-more-2): all it holds, as
/// `take` counts it - its rows' bytes, and a line's cost a row.
const LENT_MAX: usize = HISTORY_BYTES + LINE_COST * crate::HISTORY_LINES;

/// The rows list's share of the budget (k270-more-2): a quarter, 262,144
/// rows of 8 MiB - every plain line of 80 the budget holds, at any width
/// down to 27 columns. Past it the oldest rows are hidden, not dropped.
const ROWS_SHARE: usize = 4;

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
/// No chunk read last (`Deep::hint`).
const NO_HINT: (usize, usize, usize) = (usize::MAX, 0, 0);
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
    /// and are given back when the lists are next compacted. The rows
    /// before `row0` may also be rows of live lines hidden for the rows
    /// list's cap (`row_cap`, k270-more-2).
    line0: usize,
    row0: usize,
    byte0: usize,
    /// The bytes the kept ring gave up as it was wrapped again
    /// (k270-more-2, `take`'s `lent`): kept past the budget - at most
    /// LENT_MAX - until the ring takes them back (`pop_newest`).
    lent: usize,
    /// The chunk the last cell was read from (k270-more-2, `chunk_of`):
    /// its line, its first cell in the line, where it starts. A row's
    /// cells are read left to right, and rows top to bottom: each read
    /// goes on from the last, not from the line's start - a line of a
    /// million cells is 15,000 chunks, and reading its rows a cell at a
    /// time from the start took seconds. Forgotten by every change.
    hint: core::cell::Cell<(usize, usize, usize)>,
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
            lent: 0,
            hint: core::cell::Cell::new(NO_HINT),
            guard: None,
            #[cfg(test)]
            refuse_above: None,
        }
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    /// A new budget: the oldest lines dropped until what is kept fits,
    /// and the rows cut again - the rows list's cap goes with the budget
    /// (k270-more-2: a change of `terminal.scrollback` while the terminal
    /// runs).
    pub fn set_budget(&mut self, budget: usize) {
        self.hint.set(NO_HINT);
        self.budget = budget;
        // None: nothing kept here, not even what the kept ring lent.
        if budget == 0 {
            self.clear();
        }
        while self.used() > self.limit() && self.live_lines() > 0 {
            self.drop_oldest();
        }
        self.compact();
        self.recut();
    }

    /// What it may hold: the budget, and what the kept ring lent.
    #[cfg(test)]
    pub(crate) fn lent(&self) -> usize {
        self.lent
    }

    pub(crate) fn limit(&self) -> usize {
        self.budget.saturating_add(self.lent)
    }

    /// The most rows the rows list keeps readable (k270-more-2).
    pub(crate) fn row_cap(&self) -> usize {
        (self.budget / ROWS_SHARE / ROW_COST).max(1)
    }

    /// `guard(bytes)` is asked before the history takes that many bytes
    /// more; false, and it makes room by dropping its oldest lines
    /// instead (the terminal: under its memory limit).
    pub fn set_guard(&mut self, guard: fn(usize) -> bool) {
        self.guard = Some(guard);
    }

    /// The bytes it holds - the rows' text and the lines list - as
    /// counted against the budget: the same at any width (k270-more-2;
    /// the rows list counted too before, so a narrower window dropped
    /// lines).
    pub fn used(&self) -> usize {
        (self.bytes.len() - self.byte0) + LINE_COST * self.live_lines()
    }

    /// Rows to read, at the current width.
    pub fn len(&self) -> usize {
        self.rows.len() - self.row0
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn live_lines(&self) -> usize {
        self.lines.len() - self.line0
    }

    /// Everything dropped (`CSI 3 J`, a reset).
    pub fn clear(&mut self) {
        self.hint.set(NO_HINT);
        self.bytes.clear();
        self.lines.clear();
        self.rows.clear();
        (self.line0, self.row0, self.byte0, self.lent) = (0, 0, 0, 0);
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
    ///
    /// `lent` (k270-more-2): the ring gives it up as it is wrapped again,
    /// not as new text comes - kept past the budget, as long as the ring
    /// does not take it back, so a narrower window drops none of the
    /// oldest lines here for it.
    pub(crate) fn take(&mut self, ring: &[u8; HISTORY_BYTES], start: usize, settle: impl Fn(u32) -> u32, lent: bool) -> bool {
        self.hint.set(NO_HINT);
        let header = get32(ring, start);
        let (n, units, changes, more) = row_shape(header);
        let length = row_bytes(n, units, changes);
        let need = length + LINE_COST;
        // No budget, no history here at all (`terminal.scrollback` 0):
        // nothing lent either.
        if self.budget == 0 {
            return false;
        }
        // Lent before room is made for it, so nothing is dropped for it;
        // as much as `used` grows by (a line's cost only for a new line),
        // so that what `pop_newest` gives back is the same.
        let lent_before = self.lent;
        if lent {
            self.lent = (self.lent + need).min(LENT_MAX);
        }
        if need > self.limit() {
            self.lent = lent_before;
            return false;
        }
        while self.used() + need > self.limit() && self.live_lines() > 0 {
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
                self.lent = lent_before;
                return false;
            }
            self.drop_oldest();
            self.compact();
        };
        if lent && extends {
            self.lent = self.lent.saturating_sub(LINE_COST);
        }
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
    ///
    /// At most `row_cap` rows are readable (k270-more-2): the oldest are
    /// hidden first - rows of older lines, then this line's own first
    /// rows when it alone has more - never dropped.
    fn cut(&mut self, index: usize, from: usize) -> bool {
        let line = self.lines[index];
        let (cells, width) = (line.cells as usize, self.width.max(1));
        let wide = line.flags & HAS_WIDE != 0;
        // Walked twice when it has wide characters - counted, then kept -
        // so that the list grows once (`wide_cuts`).
        let count = if !wide {
            if cells > from { (cells - from).div_ceil(width) } else { 1 }
        } else {
            let mut count = 0;
            wide_cuts(&self.bytes, line, from, width, &mut |_| count += 1);
            count
        };
        let keep = count.min(self.row_cap());
        self.hide_for(keep);
        if !self.reserve_rows(keep) {
            return false;
        }
        let (start, skip) = (self.rows.len(), count - keep);
        if !wide {
            for k in skip..count {
                self.rows.push(Row { line: index as u32, from: (from + k * width) as u32 });
            }
        } else {
            let mut cuts = Vec::new();
            core::mem::swap(&mut cuts, &mut self.rows);
            let mut seen = 0;
            wide_cuts(&self.bytes, line, from, width, &mut |at| {
                if seen >= skip {
                    cuts.push(Row { line: index as u32, from: at as u32 });
                }
                seen += 1;
            });
            core::mem::swap(&mut cuts, &mut self.rows);
        }
        debug_assert_eq!(self.rows.len(), start + keep);
        true
    }

    /// The oldest readable rows hidden until `more` more fit under the
    /// cap (k270-more-2). They stay in the list - `row0` past them -
    /// until it is compacted: a quarter of the cap at a time, so that a
    /// row taken costs no move of the whole list.
    fn hide_for(&mut self, more: usize) {
        let cap = self.row_cap();
        let over = (self.len() + more).saturating_sub(cap).min(self.len());
        if over == 0 {
            return;
        }
        // Rows of a line cut all at once (`set_width`): taken from the
        // newest; the lines before them stay, hidden.
        self.row0 += over;
        if self.row0 * ROWS_SHARE >= cap {
            self.compact_rows();
        }
    }

    /// Whether rows of its lines are hidden (`row_cap`): its first
    /// readable row is not its oldest line's first.
    pub(crate) fn hides(&self) -> bool {
        match self.rows.get(self.row0) {
            Some(row) => row.line as usize != self.line0 || row.from != 0,
            None => self.live_lines() > 0,
        }
    }

    /// The rows before `row0` given back (the lines stay where they are).
    fn compact_rows(&mut self) {
        self.rows.drain(..self.row0);
        self.row0 = 0;
    }

    /// Every line cut again at `width` (the kept ring was wrapped again
    /// at it). If the rows list cannot grow, the oldest lines go.
    pub(crate) fn set_width(&mut self, width: usize) {
        let width = width.max(1);
        if width == self.width && !self.rows.is_empty() {
            return;
        }
        self.width = width;
        self.recut();
    }

    /// Every line cut again at the width: the newest `row_cap` rows
    /// readable, those of older lines hidden (k270-more-2) - and read
    /// again here when the width or the budget lets more fit.
    pub(crate) fn recut(&mut self) {
        self.hint.set(NO_HINT);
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
        while self.used() > self.limit() && self.live_lines() > 0 {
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

    /// The newest line dropped (its rows had no room; or the kept ring
    /// took it back, `pop_newest`): its rows too, hidden ones as well.
    fn drop_newest_line(&mut self) {
        let Some(line) = self.lines.pop() else { return };
        let index = self.lines.len() as u32;
        while self.rows.last().is_some_and(|r| r.line >= index) {
            self.rows.pop();
        }
        self.row0 = self.row0.min(self.rows.len());
        self.bytes.truncate(line.start as usize);
        if self.lines.len() <= self.line0 {
            self.clear();
        }
    }

    /// The newest line, if there is one: its index (for `line_cells`), its
    /// cells, and whether it goes on into the kept ring.
    pub(crate) fn newest(&self) -> Option<(usize, usize, bool)> {
        if self.live_lines() == 0 {
            return None;
        }
        let index = self.lines.len() - 1;
        let line = self.lines[index];
        Some((index, line.cells as usize, line.flags & OPEN != 0))
    }

    /// Every cell of line `index`, in order (k270-more-2, the kept ring
    /// taking it back): (character, look) and marks, as `row_in` reads a
    /// row - a marked cell's base without MARKED.
    pub(crate) fn line_cells(&self, index: usize, mut cell: impl FnMut((u32, u32), [u16; MARKS_EACH])) {
        let line = self.lines[index];
        let (mut at, end) = (line.start as usize, (line.start + line.bytes) as usize);
        while at < end {
            let (n, units, changes, _) = row_shape(get32(&self.bytes[..], at));
            row_in(&self.bytes[..], at, |_, c, marks| cell(c, marks));
            at += row_bytes(n, units, changes);
        }
    }

    /// The newest line taken back by the kept ring (k270-more-2,
    /// `Grid::refill`): gone from here, and what it lent given back.
    pub(crate) fn pop_newest(&mut self) {
        self.hint.set(NO_HINT);
        if let Some(line) = self.lines.last().filter(|_| self.live_lines() > 0) {
            self.lent = self.lent.saturating_sub(line.bytes as usize + LINE_COST);
            self.drop_newest_line();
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
        // The hidden rows given back before the list grows (`cut` takes
        // its start after this).
        if self.rows.len() + extra > self.rows.capacity() && self.row0 > 0 {
            self.compact_rows();
        }
        let (total, refuse, guard) = (self.capacity(), self.refuse(), self.guard);
        let cap = self.row_cap();
        Self::room(&mut self.rows, extra, cap + cap / ROWS_SHARE, guard, total, refuse)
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

    /// The chunk holding cell `k` of line `index`: where it starts, and
    /// the cell's column in it.
    /// From the chunk read last when the cell is in it or past it in the
    /// same line (`hint`), else from the line's start.
    fn chunk_of(&self, index: usize, k: usize) -> Option<(usize, usize)> {
        let line = self.lines[index];
        let (mut at, end) = (line.start as usize, (line.start + line.bytes) as usize);
        let mut first = 0;
        let (hinted, hint_first, hint_at) = self.hint.get();
        if hinted == index && hint_first <= k {
            (at, first) = (hint_at, hint_first);
        }
        while at < end {
            let (n, units, changes, _) = row_shape(get32(&self.bytes[..], at));
            if k < first + n {
                self.hint.set((index, first, at));
                return Some((at, k - first));
            }
            first += n;
            at += row_bytes(n, units, changes);
        }
        None
    }

    /// Cell `k` of line `index` (< its cells): (character, look).
    fn line_cell(&self, index: usize, k: usize) -> (u32, u32) {
        self.chunk_of(index, k).map_or((BLANK, 0), |(at, column)| cell_in(&self.bytes[..], at, column))
    }

    /// The marks of a cell of row `back` (k270-more-2): 0 where none.
    pub(crate) fn marks(&self, back: usize, column: usize) -> [u16; MARKS_EACH] {
        match self.row(back) {
            Some((line, from, to)) if from + column < to => self.chunk_of(line, from + column).map_or([0; MARKS_EACH], |(at, k)| marks_in(&self.bytes[..], at, k)),
            _ => [0; MARKS_EACH],
        }
    }

    /// Every cell's character of row `back`, in order, to `cell`
    /// (column, character): a marked cell's base (k270-more-2: the
    /// search's quick look, `Grid::find`). A row read through its line's
    /// chunks, each walked once, not a chunk found for each cell.
    pub(crate) fn row_chars(&self, back: usize, mut cell: impl FnMut(usize, u32)) {
        let Some((index, from, to)) = self.row(back) else { return };
        let line = self.lines[index];
        let end = (line.start + line.bytes) as usize;
        // From the chunk that holds its first cell.
        let Some((mut at, column)) = self.chunk_of(index, from) else { return };
        let mut k0 = from - column;
        while at < end && k0 < to {
            let (n, units, changes, _) = row_shape(get32(&self.bytes[..], at));
            if k0 + n > from {
                row_in(&self.bytes[..], at, |column, (c, _), _| {
                    let k = k0 + column;
                    if (from..to).contains(&k) {
                        cell(k - from, c);
                    }
                });
            }
            k0 += n;
            at += row_bytes(n, units, changes);
        }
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
