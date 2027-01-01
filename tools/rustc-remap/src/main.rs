//! rustc-remap - the rustc wrapper of TheTaaJ's build of itself
//! (selfbuild-7, J97/J25): `rustc-remap RUSTC ARGUMENT...` runs RUSTC
//! with the arguments and then the path mappings make's builds get from
//! tools/rustc-remap.sh (and the kernel's scripts/rustc-remap.sh, the
//! same rules), each `--remap-path-prefix=FROM=TO`.
//!
//! Why a program, and why a wrapper. make's user/, libc/ and kernel64
//! builds name tools/rustc-remap.sh as cargo's `build.rustc-wrapper`: a
//! shell script, which TheTaaJ runs as no program (selfbuild-1). The
//! mappings were given to TheTaaJ's build as rustflags instead - and
//! cargo hashes rustflags, remapping ones too, into every crate's file
//! name (`-C extra-filename`, its unit id; not into `-C metadata`, so
//! no program changed): libc.a's members, the objects of the Rust half,
//! are named by it, and TheTaaJ's libc.a was not make's (found by
//! self-build-plan-test: 58 members renamed). A wrapper cargo does not
//! hash at all. So TheTaaJ's build names this program in RUSTC_WRAPPER
//! (which overrides the crates' own `rustc-wrapper`), and the bytes are
//! make's.
//!
//! The mappings are the place's, not this program's: TAAJ_RUSTC_REMAP
//! names a file of them, a mapping (FROM=TO) a line, written by
//! tools/self-build-config.sh from tools/rustc-remap-flags.sh - which
//! reads the shell wrapper's rules, so the three cannot say different
//! things unseen (self-build-plan-test compares the products). Built for
//! TheTaaJ with its std (make disktools64), and for the host.

use std::process::{exit, Command};

fn fail(what: &str) -> ! {
    eprintln!("rustc-remap: {what}");
    exit(2);
}

fn main() {
    let mut arguments = std::env::args_os().skip(1);
    let Some(rustc) = arguments.next() else {
        fail("usage: rustc-remap RUSTC ARGUMENT... (cargo's rustc-wrapper; TAAJ_RUSTC_REMAP names the mappings)");
    };
    let Some(file) = std::env::var_os("TAAJ_RUSTC_REMAP") else {
        fail("TAAJ_RUSTC_REMAP is not set: the file of the place's path mappings (tools/self-build-config.sh)");
    };
    let text = std::fs::read_to_string(&file)
        .unwrap_or_else(|e| fail(&format!("{}: {e}", std::path::Path::new(&file).display())));
    let mut all: Vec<String> = Vec::new();
    for argument in arguments {
        let Some(argument) = argument.to_str() else { fail("an argument is not UTF-8") };
        // Cargo's own @FILE (it writes one when a command line is too
        // long - on TheTaaJ, for crates with many dependencies): read in
        // here, since rustc does not read an @FILE named inside another.
        if let Some(path) = argument.strip_prefix('@') {
            let given = std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
            all.extend(given.lines().map(String::from));
            continue;
        }
        all.push(argument.to_string());
    }
    for line in text.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        if !line.contains('=') {
            fail(&format!("not FROM=TO: {line}"));
        }
        all.push(format!("--remap-path-prefix={line}"));
    }
    // The arguments in a file, rustc's `@FILE` (one a line), not on the
    // command line: TheTaaJ's start message holds less than a crate with
    // many dependencies is given, and with the mappings the `user`
    // crate's did not fit ("the arguments are too long", m4-all-1's
    // night test, its first self-build). rustc reads the file in their
    // place, so what it makes is the same; cargo sees only this program.
    if all.iter().any(|argument| argument.contains('\n')) {
        fail("an argument has a line break: it cannot go in rustc's @FILE");
    }
    let list = std::env::temp_dir().join(format!("rustc-remap-{}.args", std::process::id()));
    let mut text = all.join("\n");
    text.push('\n');
    std::fs::write(&list, text).unwrap_or_else(|e| fail(&format!("{}: {e}", list.display())));
    let mut at = std::ffi::OsString::from("@");
    at.push(&list);
    let status = Command::new(&rustc).arg(at).status();
    let _ = std::fs::remove_file(&list);
    match status {
        Ok(status) => exit(status.code().unwrap_or(1)),
        Err(e) => fail(&format!("{}: {e}", std::path::Path::new(&rustc).display())),
    }
}
