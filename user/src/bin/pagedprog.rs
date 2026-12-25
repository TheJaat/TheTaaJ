//! pagedprog: the program `pagedcheck` starts from a file paged in
//! (J29 part 2). Its constants are 6 MiB - far past one MAP, so the file
//! service answers its start with a paged object, and each page of them
//! is read from the file only when first touched. It reads a few of them,
//! each word checked, and says which version of its file it is: a word
//! three quarters into the table, "PGDVER:" and a digit, which
//! `pagedcheck` changes in the file while this one runs. It is inside a
//! whole page, far from what is touched before the change - so the
//! kernel leaves it to be read from the file when touched, never copies
//! it at the start (the table's last page, shared with what follows it,
//! would be copied).
//!
//!   pagedprog now    read them at once; exit code 10 + the digit
//!   pagedprog wait   touch two pages, send "ready" on its output, wait
//!                    for a message on its input, then read them
//!
//! What it read goes on its output as one line. Started with its output
//! the screen it says the line there.

#![no_std]
#![no_main]
#![allow(long_running_const_eval)]

extern crate alloc;

use taaj::println;

taaj::program!(main);

/// The table's words: 6 MiB.
const WORDS: usize = 6 << 17;
/// Every how many pages a page is read: few, far apart - most pages are
/// never read, and so never asked of the file service.
const STRIDE: usize = 37;
/// The marker's word: 8000 bytes into the 64 KiB three quarters into the
/// table - inside a whole page at 4, 16 and 64 KiB pages.
const MARKER_AT: usize = WORDS / 4 * 3 + 1000;

/// Word `n` of the table (but at MARKER_AT, the marker).
const fn word(n: usize) -> u64 {
    0x5041_4745_0000_0000 | n as u64
}

static TABLE: [u64; WORDS] = {
    let mut table = [0u64; WORDS];
    let mut n = 0;
    while n < WORDS {
        table[n] = word(n);
        n += 1;
    }
    table[MARKER_AT] = u64::from_le_bytes(*b"PGDVER:1");
    table
};

fn at(n: usize) -> u64 {
    // SAFETY: inside the table; read through memory, so each read is a
    // touch of its page and never a constant.
    unsafe { core::ptr::read_volatile(&TABLE[n]) }
}

/// Reads every STRIDE-th page of the table, each word of it checked:
/// how many pages, how many words wrong, and the marker's digit.
fn read() -> (usize, usize, u8) {
    let per_page = taaj::page_size() as usize / 8;
    let pages = WORDS / per_page;
    let (mut read, mut wrong) = (0, 0);
    let mut page = 0;
    while page < pages {
        for n in page * per_page..((page + 1) * per_page).min(WORDS) {
            if n != MARKER_AT && at(n) != word(n) {
                wrong += 1;
            }
        }
        read += 1;
        page += STRIDE;
    }
    let marker = at(MARKER_AT).to_le_bytes();
    let digit = if marker[..7] == *b"PGDVER:" { marker[7].wrapping_sub(b'0') } else { 0 };
    (read + 1, wrong, digit)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let wait = match arguments.first().map(|a| a.as_str()) {
        Some("now") => false,
        Some("wait") => true,
        _ => {
            println!("usage: pagedprog now|wait");
            return 2;
        }
    };
    let output = taaj::stdout();
    if wait {
        let (Some(input), Some(output)) = (taaj::stdin(), output) else {
            println!("pagedprog: wait needs a channel in and out");
            return 2;
        };
        let _ = at(0) ^ at(WORDS / 2);
        if taaj::send(output, b"ready", &[]).is_err() {
            return 3;
        }
        let mut message = [0u8; 16];
        if taaj::receive(input, &mut message, &mut []).is_err() {
            return 3;
        }
    }
    let (read, wrong, digit) = read();
    let pages = WORDS * 8 / taaj::page_size() as usize;
    let line = alloc::format!("pagedprog: marker {digit}, {read} of its {pages} table pages read, {wrong} words wrong\n");
    match output.filter(|_| wait) {
        Some(output) => {
            let _ = taaj::send(output, line.as_bytes(), &[]);
        }
        None => taaj::print!("{line}"),
    }
    if wrong > 0 {
        return 1;
    }
    10 + i64::from(digit)
}
