//! attr: a file's attributes (J111) - small named, typed values kept
//! with it on TaajFS, as Haiku's BFS keeps them (`MAIL:from`,
//! `Audio:artist`, `rating`). A program on the disk.
//!
//!   attr FILE...                      each attribute: name, type, value
//!   attr get FILE NAME                the value alone
//!   attr set [-t TYPE] FILE NAME VALUE
//!   attr rm FILE NAME...
//!
//! TYPE is string (the default), int32, int64, double, bool (true or
//! false), time (seconds since 1970) or raw (the value's bytes as they
//! are typed). A value is shown as its type says; raw bytes and types
//! this does not know, in hex. A file's attributes take at most one
//! block, 4 KiB, all together. Directories have none; nor do files on
//! a store that keeps none (/dev, /proc), and FAT refuses them.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use taaj::files::{FileError, Files};
use taaj::{eprintln, println};
use taajfs::format::attribute_type as types;

taaj::program!(main);

/// The names `-t` takes, and the types they are.
const TYPES: [(&str, u32); 7] = [
    ("string", types::STRING),
    ("int32", types::INT32),
    ("int64", types::INT64),
    ("double", types::DOUBLE),
    ("bool", types::BOOL),
    ("time", types::TIME),
    ("raw", types::RAW),
];

/// A type's name: ours, or its four letters if it is another's.
fn type_name(kind: u32) -> String {
    match TYPES.iter().find(|(_, k)| *k == kind) {
        Some((name, _)) => String::from(*name),
        None => kind.to_be_bytes().iter().map(|&b| if b.is_ascii_graphic() { b as char } else { '?' }).collect(),
    }
}

/// A value as its type says it.
fn shown(kind: u32, value: &[u8]) -> String {
    let fixed = |n: usize| value.get(..n).filter(|_| value.len() == n);
    match kind {
        types::STRING => String::from_utf8_lossy(value).into_owned(),
        types::INT32 => match fixed(4) {
            Some(b) => format!("{}", i32::from_le_bytes(b.try_into().expect("4 bytes"))),
            None => hex(value),
        },
        types::INT64 | types::TIME => match fixed(8) {
            Some(b) => format!("{}", i64::from_le_bytes(b.try_into().expect("8 bytes"))),
            None => hex(value),
        },
        types::DOUBLE => match fixed(8) {
            Some(b) => format!("{}", f64::from_le_bytes(b.try_into().expect("8 bytes"))),
            None => hex(value),
        },
        types::BOOL => match value {
            [0] => String::from("false"),
            [1] => String::from("true"),
            _ => hex(value),
        },
        _ => hex(value),
    }
}

fn hex(value: &[u8]) -> String {
    let mut text: String = value.iter().take(32).map(|b| format!("{b:02x}")).collect();
    if value.len() > 32 {
        text.push_str(&format!("... ({} bytes)", value.len()));
    }
    text
}

/// A typed value's bytes, or why it is not one.
fn parse(kind: u32, text: &str) -> Result<Vec<u8>, &'static str> {
    const NUMBER: &str = "not a number";
    Ok(match kind {
        types::INT32 => text.parse::<i32>().map_err(|_| NUMBER)?.to_le_bytes().to_vec(),
        types::INT64 | types::TIME => text.parse::<i64>().map_err(|_| NUMBER)?.to_le_bytes().to_vec(),
        types::DOUBLE => text.parse::<f64>().map_err(|_| NUMBER)?.to_le_bytes().to_vec(),
        types::BOOL => match text {
            "true" | "1" => alloc::vec![1],
            "false" | "0" => alloc::vec![0],
            _ => return Err("not true or false"),
        },
        _ => text.as_bytes().to_vec(),
    })
}

fn list(files: &Files, file: &str, several: bool) -> Result<(), FileError> {
    let infos = files.attributes(file)?;
    if several {
        println!("{file}:");
    }
    for info in infos {
        let (kind, value) = files.read_attribute(file, &info.name)?;
        println!("{}  {}  {}", info.name, type_name(kind), shown(kind, &value));
    }
    Ok(())
}

fn usage() -> i64 {
    eprintln!("usage: attr FILE... | attr get FILE NAME | attr set [-t TYPE] FILE NAME VALUE | attr rm FILE NAME...");
    2
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("attr: started without the file service");
        return 2;
    };
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] => usage(),
        ["get", file, name] => match files.read_attribute(file, name) {
            Ok((kind, value)) => {
                println!("{}", shown(kind, &value));
                0
            }
            Err(error) => {
                eprintln!("attr: {file}: {name}: {}", error.describe());
                1
            }
        },
        ["set", rest @ ..] => {
            let (kind, rest) = match rest {
                ["-t", name, rest @ ..] => match TYPES.iter().find(|(n, _)| n == name) {
                    Some((_, kind)) => (*kind, rest),
                    None => {
                        eprintln!("attr: {name}: not a type (string, int32, int64, double, bool, time, raw)");
                        return 2;
                    }
                },
                rest => (types::STRING, rest),
            };
            let [file, name, value] = rest else { return usage() };
            let bytes = match parse(kind, value) {
                Ok(bytes) => bytes,
                Err(why) => {
                    eprintln!("attr: {value}: {why}");
                    return 2;
                }
            };
            match files.write_attribute(file, name, kind, &bytes) {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("attr: {file}: {name}: {}", error.describe());
                    1
                }
            }
        }
        ["rm", file, names @ ..] if !names.is_empty() => {
            let mut failed = false;
            for name in names {
                if let Err(error) = files.remove_attribute(file, name) {
                    eprintln!("attr: {file}: {name}: {}", error.describe());
                    failed = true;
                }
            }
            i64::from(failed)
        }
        ["get" | "rm", ..] => usage(),
        filenames => {
            let mut failed = false;
            for file in filenames {
                if let Err(error) = list(&files, file, filenames.len() > 1) {
                    eprintln!("attr: {file}: {}", error.describe());
                    failed = true;
                }
            }
            i64::from(failed)
        }
    }
}
