//! ls: lists what is in a directory - a program on the disk, not part
//! of the shell. `ls` lists the directory it was started in; `ls PATH...`
//! lists each directory named (and, for a file, shows its line).
//! `ls -l` adds when each file last changed, in UTC, on disks that keep
//! times (TaajFS version 6); a file changed before its disk began
//! keeping them shows "-". `ls --color` (K268) shows directories in
//! bold blue and links in cyan, as GNU's ls does - escape sequences, for
//! a terminal that reads them (`term`'s, K269). `--color=auto`
//! (colour-auto-1) colours only on the screen, never into a file or a
//! pipe, and not when NO_COLOR is set or TERM is dumb
//! (lineedit::colour). `--color=never` turns it off, so an alias
//! `ls='ls --color=auto'` can be overruled. With none of them, plain, as
//! before: the boot tests read ls's output.
//!
//! It can, because whoever starts it hands it a channel to the file
//! service (taaj::file_service). Without one it has no files to list:
//! there is no global file system a program can reach on its own.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use taaj::files::{Files, Kind};
use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let line = taaj::command_line();
    let arguments = line.arguments;
    let Some(files) = taaj::file_service() else {
        eprintln!("ls: started without the file service");
        return 2;
    };
    // The options, first, in any order: -l, --color[=WHEN]. A `--color=`
    // with a WHEN not known is refused, not taken for a path to list.
    let options = arguments.iter().take_while(|a| *a == "-l" || a.starts_with("--color")).count();
    let long = arguments[..options].iter().any(|a| a == "-l");
    let mut asked = lineedit::colour::When::Never;
    for option in arguments[..options].iter().filter(|a| a.starts_with("--color")) {
        // The last one wins, so an alias's choice can be overruled.
        match lineedit::colour::when_of(option) {
            Some(when) => asked = when,
            None => {
                eprintln!("ls: {option}: WHEN is always, never or auto");
                return 2;
            }
        }
    }
    let colour = lineedit::colour::wanted(asked, taaj::output_is_screen(), &line.environment);
    let paths = &arguments[options..];
    let several = paths.len() > 1;
    let mut failed = false;
    if paths.is_empty() {
        // "." and not "": if the directory is gone, the message has
        // something to name.
        failed = !show(&files, ".", several, long, colour);
    }
    for path in paths {
        failed |= !show(&files, path, several, long, colour);
    }
    i64::from(failed)
}

/// Lists the directory `path`, or shows the file it names. Whether it
/// could.
fn show(files: &Files, path: &str, headed: bool, long: bool, colour: bool) -> bool {
    // A name in its colour (K268), or as it is.
    let paint = |name: &str, sgr: &str| if colour { format!("\x1b[{sgr}m{name}\x1b[0m") } else { String::from(name) };
    match files.stat(path) {
        // (stat follows links: one still a link leads nowhere, and is
        // shown as the name it is.)
        Ok((Kind::File | Kind::Symlink | Kind::Socket, size)) => {
            if long {
                println!("{size:>8}  {}  {path}", when(files, path));
            } else {
                println!("{size:>8}  {path}");
            }
            return true;
        }
        Ok((Kind::Directory, _)) => {}
        Err(error) => {
            eprintln!("ls: {path}: {}", error.describe());
            return false;
        }
    }
    if headed {
        println!("{path}:");
    }
    let (mut directories, mut bytes) = (0, 0);
    let listed = files.list(path, |name, kind, size| match kind {
        Kind::Directory => {
            println!("     dir  {}", paint(&format!("{name}/"), "1;34"));
            directories += 1;
        }
        // A symbolic link (J77): where it points.
        Kind::Symlink => {
            let full = if path == "." { String::from(name) } else { format!("{path}/{name}") };
            let target = files.read_link(&full).unwrap_or_else(|_| String::from("?"));
            println!("    link  {} -> {target}", paint(name, "36"));
        }
        // A socket's name (unix-named-1): magenta, as GNU ls colours one.
        Kind::Socket => println!("  socket  {}", paint(name, "35")),
        Kind::File => {
            if long {
                let full = if path == "." { String::from(name) } else { format!("{path}/{name}") };
                println!("{size:>8}  {}  {name}", when(files, &full));
            } else {
                println!("{size:>8}  {name}");
            }
            bytes += size;
        }
    });
    let plural = |n: usize, one: &'static str, many: &'static str| if n == 1 { one } else { many };
    match listed {
        Ok(0) => println!("empty"),
        Ok(count) => {
            if directories > 0 {
                taaj::print!("{directories} director{}, ", plural(directories, "y", "ies"));
            }
            let count = count - directories;
            println!("{count} file{}, {bytes} bytes", plural(count, "", "s"));
        }
        Err(error) => {
            eprintln!("ls: {path}: {}", error.describe());
            return false;
        }
    }
    true
}

/// When the file at `path` last changed, as `YYYY-MM-DD HH:MM:SS` in
/// UTC - or "-", padded to the same width, if its disk has no time for
/// it.
fn when(files: &Files, path: &str) -> String {
    match files.stat_timed(path) {
        Ok((_, _, _, time)) if time != 0 => date(time / 1_000_000_000),
        _ => format!("{:<19}", "-"),
    }
}

/// `seconds` since 1970 as a UTC date and time. The days become a date
/// by Howard Hinnant's days-to-civil reckoning: count in 400-year eras
/// (each exactly 146 097 days), and start each year in March, so that
/// February - the month whose length varies - comes last.
fn date(seconds: u64) -> String {
    let days = seconds / 86_400;
    let second = seconds % 86_400;
    let z = days + 719_468; // days since 0000-03-01
    let era = z / 146_097;
    let of_era = z - era * 146_097; // 0..=146096
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153; // 0 = March
    let day = day_of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        second / 3600,
        second / 60 % 60,
        second % 60
    )
}
