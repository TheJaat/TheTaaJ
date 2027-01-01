//! The terminal's parser and its text (console::Grid, K269-K274): any
//! program may write any bytes to its terminal - a `cat` of a file from
//! the network is enough - and the grid keeps what scrolls off in its
//! history (K270), wraps it again when the window's width changes
//! (term-19) and is adopted again after a crash from whatever memory
//! holds (K115). Each step's first byte says what it is and how long;
//! the rest is its bytes. What must hold: no panic, the cursor and the
//! size within the grid's bounds, the history within its own, every
//! line readable, the answers to reports within REPLIES_MAX.
#![no_main]
use console::{Grid, HISTORY_LINES, MAX_COLUMNS, MAX_ROWS, REPLIES_MAX};

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&size, mut rest)) = data.split_first() else { return 0 };
    // SAFETY: every field of Grid is a plain integer: all zeros is a
    // value (`Grid::zeroed`), made a grid by `reset`. On the heap: it is
    // over a megabyte.
    let mut grid = unsafe { Box::<Grid>::new_zeroed().assume_init() };
    grid.reset(1 + usize::from(size & 0x3F), 1 + usize::from(size >> 6) * 7);
    while let Some((&step, after)) = rest.split_first() {
        let length = usize::from(step >> 3).min(after.len());
        let (bytes, after) = after.split_at(length);
        rest = after;
        match step & 7 {
            0..=3 => grid.write_all(bytes, &mut |_| {}),
            4 => {
                // A new size, as the window's (any, brought within the
                // grid's bounds by `resize`).
                let columns = bytes.first().map_or(80, |&b| usize::from(b) * 2);
                let rows = bytes.get(1).map_or(24, |&b| usize::from(b));
                grid.resize(columns, rows);
            }
            5 => {
                // A search (K274) for the bytes as text, from the newest
                // line back and from the oldest forwards, and its count.
                let needle: Vec<char> = String::from_utf8_lossy(bytes).chars().take(64).collect();
                let _ = grid.find(&needle, (grid.lines(), 0), true);
                let _ = grid.find(&needle, (0, 0), false);
                let _ = grid.count(&needle, None, 10_000);
            }
            6 => {
                // The text kept through a crash (term-28), and the grid
                // adopted again as a restarted terminal does.
                let mut out = vec![0u8; 64 * 1024];
                let n = grid.kept_text(&mut out);
                assert!(n <= out.len());
                let (columns, rows) = grid.size();
                let _ = grid.adopt(columns, rows);
            }
            _ => {
                // Words of the grid's memory changed, as a crash may leave
                // them (K115), then adopted: whatever they hold, it is
                // put right or emptied, never read outside itself.
                let words = core::mem::size_of::<Grid>() / 4;
                // SAFETY: Grid is #[repr(C)] plain u32s and smaller
                // integers; any bytes are a Grid (`Grid::zeroed`).
                let memory = unsafe { core::slice::from_raw_parts_mut((&mut *grid as *mut Grid).cast::<u32>(), words) };
                for change in bytes.chunks_exact(5) {
                    let at = u32::from_le_bytes([change[0], change[1], change[2], 0]) as usize % words;
                    memory[at] = u32::from(change[3]) << 24 | u32::from(change[4]).wrapping_mul(0x0101_01);
                }
                let (columns, rows) = (1 + usize::from(size & 0x3F), 1 + usize::from(size >> 6) * 7);
                if !grid.adopt(columns, rows) {
                    grid.reset(columns, rows);
                }
            }
        }
        let (columns, rows) = grid.size();
        assert!((1..=MAX_COLUMNS).contains(&columns) && (1..=MAX_ROWS).contains(&rows));
        let (column, row) = grid.cursor();
        assert!(column <= columns && row < rows, "cursor {column},{row} in {columns}x{rows}");
        assert!(grid.history_len() <= HISTORY_LINES);
        assert_eq!(grid.lines(), grid.history_len() + rows);
        // Every line's every cell readable: the oldest, the newest kept,
        // and the screen's, as the view shows them.
        for line in [0, grid.history_len().saturating_sub(1), grid.lines() - 1] {
            for column in 0..columns {
                let _ = grid.line_at(line, column);
            }
            let (back, row) = grid.view_of(line);
            for column in 0..columns {
                let _ = grid.shown(back, column, row);
                let _ = grid.shown_link(back, column, row);
            }
        }
        let mut replies = [0u8; REPLIES_MAX];
        assert!(grid.take_replies(&mut replies) <= REPLIES_MAX);
        let _ = grid.take_title();
        let _ = grid.take_directory();
        let _ = grid.take_clipboard();
    }
});
