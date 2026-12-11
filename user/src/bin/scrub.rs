//! scrub - reads every metadata block of the volume a path is on with
//! its copy, and writes the bad one of a pair again from the good one
//! (J116, copies-2). The file service does it, in steps between other
//! requests; this asks, waits, and says what it found.
//!
//! ```text
//! scrub [PATH]       PATH's volume ("/" if none)
//! ```
//!
//! Exit status: 0 if nothing was lost, 1 if a block and its copy were
//! both bad (or could not be told apart), 2 if it could not be asked.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::{eprintln, println};

taaj::program!(main);

/// How long it waits for the answer, in ticks (10 ms each): ten minutes.
const PATIENCE: u64 = 60_000;

fn main() -> i64 {
    let arguments = taaj::arguments();
    let path = match arguments.as_slice() {
        [] => "/",
        [path] => path.as_str(),
        _ => {
            eprintln!("usage: scrub [PATH]");
            return 2;
        }
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("scrub: started without the file service");
        return 2;
    };
    match files.scrub(path, PATIENCE) {
        Ok([pairs, mended, lost, unknown]) => {
            println!("scrub: {pairs} metadata blocks read with their copies; {mended} mended, {lost} lost, {unknown} unknown");
            i64::from(lost + unknown > 0)
        }
        Err(error) => {
            eprintln!("scrub: {path}: {}", error.describe());
            2
        }
    }
}
