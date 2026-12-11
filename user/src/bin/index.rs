//! index: the attributes indexed on a volume (J112), which `query`
//! finds files by. A program on the disk.
//!
//!   index [-d PATH]                          each index: attribute, type
//!   index [-d PATH] make [-t TYPE] NAME...   NAME indexed
//!   index [-d PATH] rm NAME...               its index dropped
//!
//! PATH says which volume: the one it is on (the root's if none). TYPE
//! is string (the default), int32, int64, double, bool or time - as
//! `attr set` takes them; raw has no order, and is not indexed. An
//! index holds the files whose attribute of that name is of its type:
//! making one finds those there already, and from then on each change
//! to one is in it. `name`, `size` and `modified` are each file's own
//! (its names, bytes, and the time it changed, in seconds): indexed as
//! string, int64 and time, the type given for them or not, they hold
//! every regular file, numbered for it.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use taaj::{eprintln, println};
use taajfs::format::attribute_type as types;

taaj::program!(main);

fn usage() -> i64 {
    eprintln!("usage: index [-d PATH] | index [-d PATH] make [-t TYPE] NAME... | index [-d PATH] rm NAME...");
    2
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("index: started without the file service");
        return 2;
    };
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let (path, words) = match words.as_slice() {
        ["-d", path, rest @ ..] => (*path, rest),
        rest => ("/", rest),
    };
    match words {
        [] => match files.indexes(path) {
            Ok(list) => {
                for (name, kind) in list {
                    println!("{name}  {}", types::name_of(kind));
                }
                0
            }
            Err(error) => {
                eprintln!("index: {path}: {}", error.describe());
                1
            }
        },
        ["make", rest @ ..] => {
            let (given, names) = match rest {
                ["-t", name, rest @ ..] => match types::named(name) {
                    Some(kind) => (Some(kind), rest),
                    None => {
                        eprintln!("index: {name}: not a type (string, int32, int64, double, bool, time)");
                        return 2;
                    }
                },
                rest => (None, rest),
            };
            let kind = given.unwrap_or(types::STRING);
            if names.is_empty() {
                return usage();
            }
            if kind == types::RAW {
                eprintln!("index: raw: bytes have no order - not a type an index holds");
                return 2;
            }
            let mut failed = false;
            for name in names {
                // A file's own field has one type: the one it is given
                // when none is.
                let kind = given.or(taajfs::query::built_in_kind(name)).unwrap_or(kind);
                if let Err(error) = files.make_index(path, name, kind) {
                    eprintln!("index: {name}: {}", error.describe());
                    failed = true;
                }
            }
            i64::from(failed)
        }
        ["rm", names @ ..] if !names.is_empty() => {
            let mut failed = false;
            for name in names {
                if let Err(error) = files.remove_index(path, name) {
                    eprintln!("index: {name}: {}", error.describe());
                    failed = true;
                }
            }
            i64::from(failed)
        }
        _ => usage(),
    }
}
