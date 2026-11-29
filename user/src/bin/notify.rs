//! notify TEXT... - a notification (K126): the words, joined by spaces,
//! shown by the window server for a few seconds at the screen's top
//! right, over the windows. Given "windows" by the shell, as programs
//! that open windows are; it needs none of its own.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use taaj::eprintln;

taaj::program!(main);

fn main() -> i64 {
    let arguments = taaj::arguments();
    if arguments.is_empty() {
        eprintln!("usage: notify TEXT...");
        return 1;
    }
    let mut text = String::new();
    for (n, word) in arguments.iter().enumerate() {
        if n > 0 {
            text.push(' ');
        }
        text.push_str(word);
    }
    // At most a notification's length, cut at a character's start.
    let mut end = text.len().min(gui::protocol::NOTICE_MAX);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    match taaj::window::notify(&text[..end]) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("notify: {}", error.describe());
            2
        }
    }
}
