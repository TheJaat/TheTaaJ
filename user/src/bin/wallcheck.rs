//! wallcheck - the display's wallpaper checks' program (desktop-basics-1
//! round 2; kernel/kernel64/scripts/gui-test.sh). It has no files (its
//! manifest: windows only).
//!
//! The display draws a wallpaper from the giver's memory for as long as
//! it is shown, so it takes only sealed memory - nobody may change the
//! pixels under it. This gives it a DESK_PICTURE whose memory is not and
//! cannot be sealed - still mapped writable here, so MEMORY_SEAL is
//! refused, though the handle given has WRITE - then a sealed one, taken,
//! and none (the drawn wallpaper again). A window's Wallpaper goes the
//! same way in the display (`take_wall`); no window is opened here, so
//! that the windows the test opens after it are where it expects them.
//! The display's log says each (`wallpaper: its wallpaper's memory is
//! not sealed, refused`, `wallpaper 2x2 (fill), from wallpaper`,
//! `wallpaper: none, from wallpaper`); this says `[wallcheck] done` at
//! the end.

#![no_std]
#![no_main]

extern crate alloc;

use abi::rights::{DUPLICATE, READ, TRANSFER, WRITE};
use gui::protocol::DeskPicture;
use gui::wallpaper::Fit;
use core::fmt::Write;

taaj::program!(main);

/// A line in the debug log, where the test reads it.
macro_rules! println {
    ($($arg:tt)*) => {{
        let mut line = taaj::Buffer::<120>::new();
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// A memory object of `pixels` pixels, mapped writable - and the mapping
/// left in place, so that nobody can seal it.
fn unsealed(pixels: usize) -> Option<taaj::Handle> {
    let memory = taaj::memory_create((pixels as u64 * 4).next_multiple_of(taaj::page_size())).ok()?;
    let base = taaj::memory_map(memory, true).ok()?;
    // SAFETY: a fresh mapping of at least `pixels` x 4 bytes.
    unsafe { core::ptr::write_bytes(base.cast::<u32>(), 0x40, pixels) };
    Some(memory)
}

/// A handle to `memory` for the display: with WRITE when `write`, so the
/// display could seal it if nobody mapped it writable.
fn given(memory: taaj::Handle, write: bool) -> Option<taaj::Handle> {
    taaj::duplicate(memory, READ | DUPLICATE | TRANSFER | if write { WRITE } else { 0 }).ok()
}

fn desk_picture(width: u32, height: u32, memory: Option<taaj::Handle>) -> bool {
    let Some(windows) = taaj::services().and_then(|services| services.lookup("windows").ok()) else { return false };
    let mut message = [0u8; DeskPicture::LENGTH];
    let sent = DeskPicture { width, height, fit: Fit::Fill }.encode(&mut message).is_some_and(|n| match memory {
        Some(memory) => taaj::send(windows, &message[..n], &[memory]).is_ok(),
        None => false,
    });
    let _ = taaj::close(windows);
    sent
}

fn main() -> i64 {
    // 1. A DESK_PICTURE whose memory is mapped writable here - given
    //    with WRITE, so only the mapping stops the display sealing it.
    let Some(open) = unsealed(4) else {
        println!("[wallcheck] no memory");
        return 1;
    };
    if !desk_picture(2, 2, given(open, true)) {
        println!("[wallcheck] the desk picture was not sent");
        return 1;
    }
    println!("[wallcheck] an unsealed desk picture sent");
    // A moment for it to be refused before the sealed one is sent.
    taaj::sleep(abi::TICKS_PER_SECOND / 2);
    // 2. Sealed: taken. Then none.
    let Ok(sealed) = taaj::memory_create(taaj::page_size()) else { return 1 };
    if taaj::memory_seal(sealed).is_err() || !desk_picture(2, 2, given(sealed, false)) {
        println!("[wallcheck] the sealed desk picture was not sent");
        return 1;
    }
    taaj::sleep(abi::TICKS_PER_SECOND / 2);
    if !desk_picture(0, 0, given(sealed, false)) {
        println!("[wallcheck] none was not sent");
        return 1;
    }
    taaj::sleep(abi::TICKS_PER_SECOND / 2);
    println!("[wallcheck] done");
    0
}
