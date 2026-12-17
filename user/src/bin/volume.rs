//! `volume [LEVEL | mute | unmute]`: the whole sound's volume (K237),
//! in the audio service (`mixer`) - every program's sound, added, is
//! made this loud before it goes to the card.
//!
//!     volume          says it: "volume: 70%" (", muted" if it is)
//!     volume 50       0 to 100; a level of 50 is a quarter of the
//!                     power of 100 (hda::mix::gain), clearly quieter
//!     volume mute     silent, the level kept for unmute
//!     volume unmute
//!
//! A program's own stream has a volume of its own too
//! (`Audio::set_volume(false, ...)`); this command sets the whole. It
//! is kept across boots (K237, volume-kept-1): written to settingsd's
//! `audio.volume` too, which `volumed` puts on the mixer at the next
//! start. Told to the mixer first, so the change is heard at once; the
//! setting not written is said, the volume still changed.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::audio::{kept_volume, Audio, KEPT_VOLUME};
use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let arguments = taaj::arguments();
    let card = match Audio::find() {
        Ok(card) => card,
        Err(why) => {
            eprintln!("volume: {}", why.describe());
            return 1;
        }
    };
    let now = match card.volume() {
        Ok((all, _)) => all,
        Err(why) => {
            eprintln!("volume: {}", why.describe());
            return 1;
        }
    };
    let wanted = match arguments.first().map(|a| a.as_str()) {
        None => None,
        Some("mute") => Some((now.0, true)),
        Some("unmute") => Some((now.0, false)),
        Some(level) => match level.parse::<u8>() {
            Ok(level) if level <= 100 => Some((level, now.1)),
            _ => {
                eprintln!("usage: volume [0-100 | mute | unmute]");
                return 2;
            }
        },
    };
    if let Some((level, muted)) = wanted {
        if let Err(why) = card.set_volume(true, level, muted) {
            eprintln!("volume: {}", why.describe());
            return 1;
        }
        if !keep(level, muted) {
            eprintln!("volume: not kept for the next start (no settings service, or it refused)");
        }
    }
    let (level, muted) = wanted.unwrap_or(now);
    println!("volume: {level}%{}", if muted { ", muted" } else { "" });
    0
}

/// Writes `audio.volume` (K237), as `setting set` does: waited for (5 s
/// at most), so that a `volume 30` typed just before switching off is on
/// the disk - settingsd answers once the file is written. False if there
/// is no settings service, no answer, or it refused.
fn keep(level: u8, muted: bool) -> bool {
    let Some(settings) = taaj::services().and_then(|services| services.lookup("settings").ok()) else { return false };
    let mut value = [0u8; 10];
    let mut request = alloc::vec![abi::settings::SET];
    request.extend_from_slice(KEPT_VOLUME.as_bytes());
    request.push(b'=');
    request.extend_from_slice(kept_volume(level, muted, &mut value).as_bytes());
    let Ok((answer, theirs)) = taaj::channel_create() else { return false };
    let kept = if taaj::send(settings, &request, &[theirs]).is_ok() {
        let mut reply = [0u8; 8];
        matches!(taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 500), Ok((1.., _)) if reply[0] == abi::settings::OK)
    } else {
        let _ = taaj::close(theirs);
        false
    };
    let _ = taaj::close(answer);
    let _ = taaj::close(settings);
    kept
}
