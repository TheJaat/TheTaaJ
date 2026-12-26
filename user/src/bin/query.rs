//! query: the files whose attributes match (J112) - as Haiku's `query`
//! asks BFS. A program on the disk.
//!
//!   query [-d DIR] QUERY...
//!   query -l [-n COUNT] [-d DIR] QUERY...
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
//!
//! With -l the query stays open (J113, a live query): the files that
//! match are printed, then `+ PATH` for each file that starts matching
//! and `- PATH` for each that stops - or is gone - and `> OLD -> NEW`
//! for a match renamed in DIR that still matches, as it happens, until
//! COUNT of them (-n) or the query ends (its directory gone, its index
//! dropped). Events lost on a full channel are made up by asking the
//! whole query again.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use alloc::collections::BTreeSet;

use taaj::files::{FileError, Files, LiveEvent, Status};
use taaj::{eprintln, println};
use taajfs::query::Query;

taaj::program!(main);

fn usage() -> i64 {
    eprintln!("usage: query [-l [-n COUNT]] [-d DIR] QUERY...");
    2
}

/// A path as printed: from DIR if one was given.
fn shown(dir: Option<&str>, path: &str) -> String {
    match dir {
        Some(dir) => alloc::format!("{}/{path}", dir.trim_end_matches('/')),
        None => String::from(path),
    }
}

/// A live query (-l): the matches, then what changes, until `count`
/// changes (None: forever) or it ends.
fn live(files: &Files, dir: Option<&str>, text: &str, count: Option<u64>) -> Result<i64, FileError> {
    let live = files.live_query_moves(dir.unwrap_or("."), text)?;
    let mut matches: BTreeSet<String> = BTreeSet::new();
    let mut current = false;
    let mut told = 0u64;
    while count.is_none_or(|count| told < count) {
        let Some(event) = live.next(u64::MAX / 2) else { continue };
        match event {
            LiveEvent::Entered(path) if !current => {
                println!("{}", shown(dir, &path));
                matches.insert(path);
            }
            LiveEvent::Current => {
                current = true;
                println!("-- {} now; changes follow", matches.len());
            }
            LiveEvent::Entered(path) => {
                if matches.insert(path.clone()) {
                    println!("+ {}", shown(dir, &path));
                    told += 1;
                }
            }
            LiveEvent::Left(path) => {
                if matches.remove(&path) {
                    println!("- {}", shown(dir, &path));
                    told += 1;
                }
            }
            // A match renamed (live-links-1): one line, not two.
            LiveEvent::Moved(from, to) => {
                if matches.remove(&from) {
                    println!("> {} -> {}", shown(dir, &from), shown(dir, &to));
                    told += 1;
                }
                matches.insert(to);
            }
            // Lost events: the whole answer again, and the difference.
            LiveEvent::Overflowed => {
                let now: BTreeSet<String> = files.query(dir.unwrap_or("."), text)?.into_iter().collect();
                for path in matches.difference(&now) {
                    println!("- {}", shown(dir, path));
                    told += 1;
                }
                for path in now.difference(&matches) {
                    println!("+ {}", shown(dir, path));
                    told += 1;
                }
                matches = now;
            }
            LiveEvent::Ended => {
                eprintln!("query: the query has ended: its directory or its index is gone");
                return Ok(1);
            }
        }
    }
    Ok(0)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("query: started without the file service");
        return 2;
    };
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let (live_count, words) = match words.as_slice() {
        ["-l", "-n", count, rest @ ..] => match count.parse::<u64>() {
            Ok(count) => (Some(Some(count)), rest),
            Err(_) => return usage(),
        },
        ["-l", rest @ ..] => (Some(None), rest),
        rest => (None, rest),
    };
    let (dir, words) = match words {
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
    let answered = match live_count {
        Some(count) => live(&files, dir, &text, count),
        None => files.query(dir.unwrap_or("."), &text).map(|found| {
            for path in found {
                println!("{}", shown(dir, &path));
            }
            0
        }),
    };
    match answered {
        Ok(code) => code,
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
