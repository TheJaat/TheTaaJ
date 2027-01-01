//! xkb-keymaps - every layout of input/src/lib.rs as an xkb keymap, with
//! its answer file (webkit-1; src/xkb.rs says how they are made).
//!
//!   usage: cargo run --features xkb --example xkb-keymaps DIR
//!
//! Writes DIR/NAME.xkb and DIR/NAME.answers for each layout's name, and
//! DIR/layouts (the names, one a line, in `Layout::ALL`'s order).
//! tools/build-libxkbcommon.sh runs it for the port's boot test.

use input::xkb;
use input::Layout;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 2 {
        eprintln!("usage: xkb-keymaps DIR");
        return ExitCode::from(2);
    }
    let dir = Path::new(&args[1]);
    let mut names = String::new();
    for layout in Layout::ALL {
        let name = layout.name();
        let written = fs::write(dir.join(format!("{name}.xkb")), xkb::keymap(layout))
            .and_then(|()| fs::write(dir.join(format!("{name}.answers")), xkb::answers(layout)));
        if let Err(error) = written {
            eprintln!("xkb-keymaps: cannot write {name}'s files in {}: {error}", dir.display());
            return ExitCode::FAILURE;
        }
        names.push_str(name);
        names.push('\n');
    }
    if let Err(error) = fs::write(dir.join("layouts"), names) {
        eprintln!("xkb-keymaps: cannot write {}/layouts: {error}", dir.display());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
