//! mode - the screen's modes (K217): `mode` lists them, the current
//! first; `mode 800x600` sets one. Asked of the display driver that
//! serves "screen.mode" (on QEMU's standard VGA, `bochs`; on Intel's
//! built-in graphics, `igfx`, k217-kms-1); the display and the terminal
//! then start again on the new screen.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let arguments = taaj::arguments();
    // (The arguments are what follows the name: the size is the first.)
    let asked = arguments.first().map(alloc::string::String::as_str).unwrap_or("");
    let Some(driver) = taaj::services().and_then(|services| services.lookup("screen.mode").ok()) else {
        eprintln!("mode: no screen here whose mode can be set (no \"screen.mode\")");
        return 1;
    };
    let Ok((answer, theirs)) = taaj::channel_create() else { return 1 };
    if taaj::send(driver, asked.as_bytes(), &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        eprintln!("mode: the display driver did not take the request");
        return 1;
    }
    // As big as the driver's answer can be (its `Text`): with the
    // monitor's modes the list is over 192 bytes (edid-1).
    let mut reply = [0u8; 512];
    match taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 500) {
        Ok((n, _)) => {
            let text = core::str::from_utf8(&reply[..n]).unwrap_or("?");
            if let Some(why) = text.strip_prefix("error: ") {
                eprintln!("mode: {why}");
                return 1;
            }
            println!("{text}");
            0
        }
        Err(_) => {
            eprintln!("mode: no answer from the display driver");
            1
        }
    }
}
