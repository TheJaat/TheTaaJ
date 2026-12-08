//! query: the files whose attributes match (J112) - as Haiku's `query`
//! asks BFS. A program on the disk.
//!
//!   query [-d DIR] QUERY...
//!
//! The words of QUERY are one query, joined by spaces:
//!
//!   query 'MAIL:from == "alice" && rating > 3'
//!   query -d /home/mail 'rating >= 4 || MAIL:subject == "lunch*"'
//!
//! Each file under DIR (the current directory if none) that matches is
//! printed, a line each, by its path from there - DIR first, if given.
//! The query is answered from the indexes of the volume DIR is on, not
//! by reading every file: it needs a term on an indexed attribute that
//! every match must have (`index` lists and makes them). Terms compare
//! with ==, !=, <, <=, > and >=; text goes in double quotes, and may
//! hold * and ? (== and != only); && binds before ||; ! and brackets
//! too. `name`, `size` and `modified` (seconds since 1970) are the
//! file's own, and may narrow a query that has an indexed term.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use taaj::files::{FileError, Status};
use taaj::{eprintln, println};
use taajfs::query::Query;

taaj::program!(main);

fn usage() -> i64 {
    eprintln!("usage: query [-d DIR] QUERY...");
    2
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("query: started without the file service");
        return 2;
    };
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let (dir, words) = match words.as_slice() {
        ["-d", dir, rest @ ..] => (Some(*dir), rest),
        rest => (None, rest),
    };
    if words.is_empty() {
        return usage();
    }
    let text = words.join(" ");
    // Said here, where it can say why: the service only says no.
    if let Err(why) = Query::parse(&text) {
        eprintln!("query: not a query: {why}");
        return 2;
    }
    match files.query(dir.unwrap_or("."), &text) {
        Ok(found) => {
            for path in found {
                match dir {
                    Some(dir) => println!("{}/{path}", dir.trim_end_matches('/')),
                    None => println!("{path}"),
                }
            }
            0
        }
        Err(FileError::Refused(Status::NotIndexed)) => {
            eprintln!("query: no index answers it: it needs a term on an indexed attribute that every match has (`index` lists them)");
            1
        }
        Err(FileError::Refused(Status::NotSupported)) => {
            eprintln!("query: {}: this file system keeps no indexes", dir.unwrap_or("."));
            1
        }
        Err(error) => {
            eprintln!("query: {}: {}", dir.unwrap_or("."), error.describe());
            1
        }
    }
}
