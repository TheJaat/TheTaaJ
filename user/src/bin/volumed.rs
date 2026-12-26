//! volumed (K237, volume-kept-1): the whole sound's volume kept across
//! boots - settingsd's `audio.volume`, put on the audio service (`mixer`)
//! at the start and whenever it changes.
//!
//! The mixer owns the volume (`abi::audio::VOLUME`), but cannot keep it:
//! init starts it before the services, with only the card and its
//! requests, and an audio service must never wait - a lookup in the
//! registry, which starts later, would hold it until then (entry 869
//! planned making the mixer a service; this keeps it as it is and the
//! policy here, in a program of its own that may wait). So this service
//! (`volumed.service`: `when audio`, `uses settings audio`) watches the
//! setting and tells the mixer; `volume LEVEL | mute | unmute` writes the
//! setting as well as telling the mixer, and the volume keys (K237's
//! next step) need only change the setting.
//!
//! The value: `LEVEL` (0 to 100), or `LEVEL muted`. Read untrusted - the
//! settings file is anyone's who may change settings: anything else is
//! said (once for each such value, not on every change that repeats it)
//! and left alone.
//!
//! If the audio service goes after the volume was put on it, what was
//! put is put again once it is back (volume-kept-2, TheJat-WSL's review
//! in mail 230): a mixer started again would start at 100%. Its stream
//! is waited on with the setting; a closed peer is the sign.
//!
//! The card the sound goes to too (K240, k240-switch-1): settingsd's
//! `audio.output` - `auto` or a card's name, and ` follow` if a card
//! plugged in takes over (abi::audio::parse_kept_output) - put on the
//! mixer (CHOOSE) the same way: at the start, at each change, and again
//! if the mixer comes back. The mixer itself never waits on settingsd,
//! for the reason above; written by `sound`.
//!
//! Startup handles: 0, its names (the registry).

#![no_std]
#![no_main]

use alloc::vec::Vec;
use taaj::audio::{parse_kept_output, parse_kept_volume, Audio, KEPT_OUTPUT, KEPT_VOLUME};
use taaj::services::Services;
use taaj::settings::{Event, Watched};
use taaj::{println, Handle};

extern crate alloc;

taaj::program!(main);

/// How long the mixer is waited for before asking again, in ticks: on a
/// machine with a sound card it is there before any service; a USB
/// speaker's comes when usb hands it over.
const MIXER_AGAIN: u64 = 2 * abi::TICKS_PER_SECOND;

fn main() -> i64 {
    let Some(names) = taaj::startup_handle(0) else {
        println!("[volumed] no names channel: nothing to keep the volume with");
        return 1;
    };
    let services = Services::new(names);
    let settings: Handle = match services.lookup("settings") {
        Ok(handle) => handle,
        Err(why) => {
            println!("[volumed] no settings service ({}): the volume is not kept", why.describe());
            return 1;
        }
    };
    let mut watched = Watched::start(settings, KEPT_VOLUME, KEPT_VOLUME);
    // The output's setting (K240), watched beside it.
    let mut watched_output = Watched::start(settings, KEPT_OUTPUT, KEPT_OUTPUT);
    // As `wanted`, `applied` and `refused`, for the output: the card's
    // name (None: automatic) and `follow`.
    let mut output_wanted: Option<(Option<alloc::string::String>, bool)> = None;
    let mut output_applied: Option<(Option<alloc::string::String>, bool)> = None;
    let mut output_refused: Option<alloc::string::String> = None;
    let mut card: Option<Audio> = None;
    // The last value read, to put on the mixer once it is reached.
    let mut wanted: Option<(u8, bool)> = None;
    // The last value the mixer took: put again if the mixer goes and
    // comes back.
    let mut applied: Option<(u8, bool)> = None;
    // The last value refused as not a volume: said once.
    let mut refused: Option<alloc::string::String> = None;
    let mut mixer_again: Option<u64> = None;
    loop {
        if wanted.is_some() || output_wanted.is_some() {
            if card.is_none() && mixer_again.is_none_or(|at| taaj::ticks() >= at) {
                card = Audio::find_in(&services).ok();
                if card.is_none() {
                    mixer_again = Some(taaj::ticks() + MIXER_AGAIN);
                }
            }
        }
        if let Some((choice, follow)) = output_wanted.clone() {
            if let Some(audio) = &card {
                match audio.choose(choice.as_deref(), follow) {
                    Ok(()) => {
                        println!("[volumed] the sound goes to {}{} (kept)", choice.as_deref().unwrap_or("the first card there"), if follow { ", a card plugged in takes over" } else { "" });
                        output_applied = Some((choice, follow));
                        output_wanted = None;
                    }
                    // A mixer from before CHOOSE, or a name it does not
                    // take: said, not asked again.
                    Err(why @ taaj::audio::AudioError::Refused(_)) => {
                        println!("[volumed] the audio service refused the card chosen ({}): left as it is", why.describe());
                        output_wanted = None;
                    }
                    // The mixer went: found again, and told again.
                    Err(why) => {
                        println!("[volumed] the audio service did not take the card chosen ({}): asking again", why.describe());
                        card = None;
                        mixer_again = Some(taaj::ticks() + MIXER_AGAIN);
                    }
                }
            }
        }
        if let Some(level) = wanted {
            if let Some(audio) = &card {
                match audio.set_volume(true, level.0, level.1) {
                    Ok(()) => {
                        println!("[volumed] the volume is {}%{} (kept)", level.0, if level.1 { ", muted" } else { "" });
                        applied = Some(level);
                        wanted = None;
                    }
                    // The mixer went: found again, and told again.
                    Err(why) => {
                        println!("[volumed] the audio service did not take the volume ({}): asking again", why.describe());
                        card = None;
                        mixer_again = Some(taaj::ticks() + MIXER_AGAIN);
                    }
                }
            }
        }
        // The setting's channels, then the mixer's stream: ready only
        // when the mixer went.
        let mut waits: Vec<Handle> = watched.waits().collect();
        let volume_waits = waits.len();
        waits.extend(watched_output.waits());
        let settings_waits = waits.len();
        if let Some(audio) = &card {
            waits.push(audio.channel());
        }
        let pending = wanted.is_some() || output_wanted.is_some();
        let due = [watched.retry_at(), watched_output.retry_at(), mixer_again.filter(|_| pending)].into_iter().flatten().min();
        let ready = match due {
            Some(at) if waits.is_empty() => {
                taaj::sleep(at.saturating_sub(taaj::ticks()).max(1));
                None
            }
            Some(at) => taaj::object_wait_until(&waits, at).ok().flatten(),
            None if waits.is_empty() => {
                // Nothing to wait on and nothing due: cannot happen (a
                // lost settingsd sets a look again); never spin.
                taaj::sleep(MIXER_AGAIN);
                None
            }
            None => taaj::object_wait(&waits).ok(),
        };
        if ready.is_some_and(|index| index >= settings_waits) {
            // The mixer went: let go of its stream, and put the volume
            // back once a mixer is reachable again. Looked for at once,
            // then every MIXER_AGAIN.
            println!("[volumed] the audio service went: the volume is put back when it is here again");
            card = None;
            mixer_again = None;
            if wanted.is_none() {
                wanted = applied;
            }
            if output_wanted.is_none() {
                output_wanted = output_applied.clone();
            }
        } else if let Some(index) = ready.filter(|&index| index >= volume_waits) {
            // The output's setting (K240).
            if let Some(text) = setting_text(watched_output.event(waits[index]), &watched_output) {
                match parse_kept_output(&text) {
                    Some((choice, follow)) => {
                        output_wanted = Some((choice.map(alloc::string::String::from), follow));
                        output_refused = None;
                    }
                    None if output_refused.as_deref() == Some(text.as_str()) => {}
                    None => {
                        println!("[volumed] \"{KEPT_OUTPUT}={text}\" is not a card (auto or a name, then follow or nothing): left as it is");
                        output_refused = Some(text);
                    }
                }
            }
        } else if let Some(index) = ready {
            let text = match watched.event(waits[index]) {
                Event::Value(Some(text)) => Some(text),
                // A change: `name=value`.
                Event::Changed(change) => change.split_once('=').map(|(_, value)| value.into()),
                Event::Value(None) | Event::Nothing => None,
                Event::Gone => {
                    println!("[volumed] settingsd went: looking again in {} s", watched.retry_gap() / abi::TICKS_PER_SECOND);
                    None
                }
            };
            if let Some(text) = text {
                match parse_kept_volume(&text) {
                    Some(level) => {
                        wanted = Some(level);
                        refused = None;
                    }
                    None if refused.as_deref() == Some(text.as_str()) => {}
                    None => {
                        println!("[volumed] \"{KEPT_VOLUME}={text}\" is not a volume (LEVEL or LEVEL muted): left as it is");
                        refused = Some(text);
                    }
                }
            }
        }
        watched.retry(taaj::ticks());
        watched_output.retry(taaj::ticks());
    }
}

/// A watched setting's event as its value's text, if it carries one.
fn setting_text(event: Event, watched: &Watched) -> Option<alloc::string::String> {
    match event {
        Event::Value(Some(text)) => Some(text),
        // A change: `name=value`.
        Event::Changed(change) => change.split_once('=').map(|(_, value)| value.into()),
        Event::Value(None) | Event::Nothing => None,
        Event::Gone => {
            println!("[volumed] settingsd went: looking again in {} s", watched.retry_gap() / abi::TICKS_PER_SECOND);
            None
        }
    }
}
