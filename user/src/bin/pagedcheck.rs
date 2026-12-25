//! pagedcheck: a test of J29 part 2 - a program started from a file
//! paged in, and that file written while it runs.
//!
//!   with programs pagedcheck
//!
//! It copies /bin/pagedprog (6 MiB of constants, one word of them the
//! marker "PGDVER:1") to /pagedrun and starts it waiting: the file
//! service answers the start with a paged object, so each page of it is
//! read from the file only when first touched. Once it says it is ready,
//! the marker in /pagedrun is written over ("PGDVER:2") - which must
//! succeed, never ETXTBSY - and 8 MiB written and removed, so that the
//! blocks the old bytes were in would be given out again if nothing kept
//! them. Then it is told to go on: it reads pages it never touched
//! before, the marker among them, and must see every word as it was -
//! marker 1, its file as it was when started (a snapshot). A second start
//! of /pagedrun gets the new file: marker 2.
//!
//! The file service says, when each paged object goes, how many of its
//! pages were asked for: the boot test checks that is fewer than all
//! (scripts/paged-test.sh).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::files::{open, Files};
use taaj::{print, println, Handle};

taaj::program!(main);

const MARKER: &[u8; 8] = b"PGDVER:1";
/// How long the program may take to say it is ready, or to end: a
/// minute, in ticks.
const PATIENCE: u64 = 6000;

/// Waits for a message on `channel`, at most PATIENCE: its bytes.
fn next(channel: Handle) -> Option<Vec<u8>> {
    if !matches!(taaj::object_wait_until(&[channel], taaj::ticks() + PATIENCE), Ok(Some(_))) {
        return None;
    }
    let mut message = alloc::vec![0u8; 4096];
    let (n, _) = taaj::receive(channel, &mut message, &mut []).ok()?;
    message.truncate(n);
    Some(message)
}

fn run(files: &Files) -> Result<(), alloc::string::String> {
    let mut program = Vec::new();
    files.read("bin/pagedprog", |bytes| program.extend_from_slice(bytes)).map_err(|e| alloc::format!("no /bin/pagedprog: {e:?}"))?;
    let found: Vec<usize> = program.windows(MARKER.len()).enumerate().filter(|(_, w)| *w == MARKER).map(|(at, _)| at).collect();
    let [marker] = found[..] else {
        return Err(alloc::format!("/bin/pagedprog has its marker {} times, not once", found.len()));
    };
    files.write("pagedrun", &program).map_err(|e| alloc::format!("/pagedrun not written: {e:?}"))?;
    let size = program.len();
    drop(program);

    // Started from the file, waiting.
    let (Ok((to_it, its_input)), Ok((its_output, from_it))) = (taaj::channel_create(), taaj::channel_create()) else {
        return Err("no channels".into());
    };
    let given = taaj::start::Given { input: Some(its_input), output: Some(its_output), ..Default::default() };
    let first = taaj::start::start("pagedrun", &["wait"], given).map_err(|why| alloc::format!("/pagedrun not started: {why}"))?;
    if next(from_it).as_deref() != Some(b"ready") {
        return Err("/pagedrun did not say it was ready".into());
    }
    // Its file written while it runs: allowed.
    let file = files.open("pagedrun", open::READ | open::WRITE).map_err(|e| alloc::format!("/pagedrun not opened to write while it runs: {e:?}"))?;
    file.write_at(marker as u64, b"PGDVER:2").map_err(|e| alloc::format!("/pagedrun not written while it runs: {e:?}"))?;
    drop(file);
    files.write("pagedchurn", &alloc::vec![0x5a; 8 << 20]).map_err(|e| alloc::format!("/pagedchurn not written: {e:?}"))?;
    let _ = files.remove("pagedchurn");
    println!("pagedcheck: /pagedrun ({size} bytes) written while a program runs from it");
    taaj::send(to_it, b"go", &[]).map_err(|_| alloc::string::String::from("/pagedrun not told to go on"))?;
    let said = next(from_it).ok_or("/pagedrun said nothing")?;
    print!("{}", core::str::from_utf8(&said).unwrap_or("?\n"));
    let (_, code) = taaj::wait_any(&[first]).map_err(|e| alloc::format!("/pagedrun not waited for: {e:?}"))?;
    // Its paged object goes when the program ends, not when the last
    // handle to the ended process does (the boot test looks for the file
    // service's "let go" before this line).
    taaj::sleep(200);
    println!("pagedcheck: the first run ended, its process still held");
    let _ = taaj::close(first);
    close(&[to_it, from_it]);
    if code != 11 {
        return Err(alloc::format!("the program running while its file was written ended with {code}, not 11 (its old marker, every word right)"));
    }

    // A new start: the new file.
    let given = taaj::start::Given::inherited();
    let second = taaj::start::start("pagedrun", &["now"], given).map_err(|why| alloc::format!("/pagedrun not started again: {why}"))?;
    let (_, code) = taaj::wait_any(&[second]).map_err(|e| alloc::format!("/pagedrun not waited for: {e:?}"))?;
    let _ = taaj::close(second);
    if code != 12 {
        return Err(alloc::format!("/pagedrun started again ended with {code}, not 12 (the new marker, every word right)"));
    }
    let _ = files.remove("pagedrun");
    Ok(())
}

fn close(handles: &[Handle]) {
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        println!("pagedcheck: started without the file service");
        return 1;
    };
    let files = files.moved_to("/");
    match run(&files) {
        Ok(()) => {
            println!("pagedcheck: a program kept its file as it was when it started, though written over while it ran; the next start had the new file");
            0
        }
        Err(why) => {
            println!("pagedcheck: FAILED: {why}");
            1
        }
    }
}
