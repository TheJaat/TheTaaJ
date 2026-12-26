//! `sound [use CARD | auto | follow on | follow off]`: the sound cards,
//! and which one the sound goes to (K240, k240-switch-1).
//!
//!     sound              lists them: each card's name, whether it is
//!                        there and whether the sound goes to it; then
//!                        the choice
//!     sound use usbaudio the sound goes to the USB speaker - what plays
//!                        moves at once - and to it again whenever it is
//!                        plugged in; while it is not, to the first card
//!                        there (the built-in one)
//!     sound auto         no choice: the first card there
//!     sound follow on    a card plugged in later takes the sound over
//!     sound follow off   it does not, unless it is the one chosen
//!
//! The cards are the audio service's (`mixer`), as init gave them: `hda`
//! (or `virtio-sound`), `usbaudio`, `bluetooth.audio`. A choice is told
//! to the mixer first, so it is heard at once, and kept in settingsd's
//! `audio.output` (which `volumed` puts on the mixer at the next start);
//! one not kept is said, the choice still made. A name that is not one
//! of the cards is refused.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::audio::{keep_output, Audio, CardList, CARD_IS_REMOVABLE, CARD_PLAYING, CARD_PRESENT};
use taaj::{eprintln, println};

taaj::program!(main);

const USAGE: &str = "usage: sound [use CARD | auto | follow on | follow off]";

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|a| a.as_str()).collect();
    let card = match Audio::find() {
        Ok(card) => card,
        Err(why) => {
            eprintln!("sound: {}", why.describe());
            return 1;
        }
    };
    let list = match card.cards() {
        Ok(list) => list,
        Err(why) => {
            eprintln!("sound: the audio service does not list its cards ({})", why.describe());
            return 1;
        }
    };
    let wanted = match words[..] {
        [] => {
            show(&list);
            return 0;
        }
        ["use", name] if list.cards.iter().any(|(_, n)| n == name) => (Some(name), list.follow),
        ["use", name] => {
            eprintln!("sound: there is no card {name} (`sound` lists them)");
            return 2;
        }
        ["auto"] => (None, list.follow),
        ["follow", "on"] => (list.chosen.as_deref(), true),
        ["follow", "off"] => (list.chosen.as_deref(), false),
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    if let Err(why) = card.choose(wanted.0, wanted.1) {
        eprintln!("sound: {}", why.describe());
        return 1;
    }
    let kept = keep_output(wanted.0, wanted.1);
    match card.cards() {
        Ok(now) => show(&now),
        Err(why) => eprintln!("sound: {}", why.describe()),
    }
    if !kept {
        eprintln!("sound: not kept for the next start (no settings service, or it refused)");
    }
    0
}

/// The cards, a line each, then the choice:
///
/// ```text
/// hda: there, playing
/// usbaudio: there (removable)
/// chosen: usbaudio; a card plugged in does not take over
/// ```
fn show(list: &CardList) {
    if list.cards.is_empty() {
        println!("sound: no sound card");
    }
    for (flags, name) in &list.cards {
        let there = if flags & CARD_PRESENT != 0 { "there" } else { "not there" };
        let playing = if flags & CARD_PLAYING != 0 { ", playing" } else { "" };
        let removable = if flags & CARD_IS_REMOVABLE != 0 { " (removable)" } else { "" };
        println!("{name}: {there}{playing}{removable}");
    }
    println!(
        "chosen: {}; a card plugged in {}",
        list.chosen.as_deref().unwrap_or("auto (the first card there)"),
        if list.follow { "takes over" } else { "does not take over" }
    );
}
