//! Which card the sound goes to (K240, k240-switch-1): the audio
//! service's (`mixer`) choice among the cards init gave it - the built-in
//! one (`hda`, or `virtio-sound`), a USB speaker's (`usbaudio`), a
//! Bluetooth headset's (`bluetooth.audio`) - kept here, without I/O, so
//! that it is tested on the host. The mixer tells it what happened (a
//! card given, a card there or gone, a card that refused, the user's
//! choice) and moves what is playing when `current` changes.
//!
//! The rules:
//! - The sound goes to the chosen card while it is there; else to the
//!   first card there, in the order they were given (init gives the
//!   built-in card first). No choice (`auto`): the first card there.
//! - A card that goes (unplugged, or it refused the sound) gives the
//!   sound to the next by the same rule - the chosen card if it is
//!   still there, else the first card there.
//! - A card that comes takes the sound only if it is the chosen one, or
//!   `follow` is set (a card plugged in later takes over), or nothing
//!   was playing anywhere. So plugging a speaker in does not take the
//!   sound from the one the user is listening to, unless asked.
//! - A card whose driver does not answer PRESENT (one from before it)
//!   is `Unknown`: listed, and used when it is the chosen one - never by
//!   itself, since nothing says when it comes. If it then refuses, it is
//!   not tried again until it is chosen again.
//! - A card that refused (`failed`) is not used until it is chosen
//!   again, or (a removable one) it is seen gone and back - a speaker
//!   plugged in again. A built-in card is the last resort even so: with
//!   no other card there, it is asked again (the mixer ends what was
//!   playing when the card it refused on is the one it would go to).

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// The most cards kept: as many as a CARDS answer lists
/// (abi::audio::CARDS_MAX, which this crate does not depend on).
pub const CARDS_MAX: usize = 8;

/// Whether a card's device is there, as its driver last said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Present,
    Absent,
    /// Its driver does not say (it answered PRESENT with BAD_REQUEST).
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    /// It can come and go: asked PRESENT. A built-in card is there from
    /// the start and is not asked (asking would wake an idle HD Audio
    /// card from D3hot each time).
    pub removable: bool,
    pub presence: Presence,
    /// It refused the sound (START or SAMPLES answered DEVICE, or its
    /// channel closed): not used until chosen again, or seen gone and
    /// back.
    pub failed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Outputs {
    cards: Vec<Card>,
    /// The chosen card's name: None is automatic.
    chosen: Option<String>,
    /// A card that comes takes the sound.
    follow: bool,
    current: Option<usize>,
}

impl Outputs {
    pub fn new() -> Outputs {
        Outputs::default()
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    /// The card the sound goes to: its index in `cards`.
    pub fn current(&self) -> Option<usize> {
        self.current
    }

    pub fn chosen(&self) -> Option<&str> {
        self.chosen.as_deref()
    }

    pub fn follow(&self) -> bool {
        self.follow
    }

    /// The card named `name`.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.cards.iter().position(|c| c.name == name)
    }

    /// Is the card `index` one the sound may go to?
    fn usable(&self, index: usize) -> bool {
        let card = &self.cards[index];
        let chosen = self.chosen.as_deref() == Some(card.name.as_str());
        !card.failed && (card.presence == Presence::Present || (card.presence == Presence::Unknown && chosen))
    }

    /// Where the sound goes by the rules: the chosen card if usable, else
    /// the first usable one - else, as a last resort, the first built-in
    /// card even if it refused (a card that is always there may have
    /// refused one sound and take the next; before K240 the one card was
    /// always asked again).
    fn pick(&self) -> Option<usize> {
        let chosen = self.chosen.as_deref().and_then(|name| self.find(name)).filter(|&i| self.usable(i));
        chosen.or_else(|| (0..self.cards.len()).find(|&i| self.usable(i))).or_else(|| self.cards.iter().position(|c| !c.removable && c.presence == Presence::Present))
    }

    /// A card given by init: built in (there at once) or removable
    /// (absent until its driver says). Its index; None if one of that
    /// name was given already, or there are CARDS_MAX.
    pub fn add(&mut self, name: &str, removable: bool) -> Option<usize> {
        if self.find(name).is_some() || self.cards.len() >= CARDS_MAX {
            return None;
        }
        let presence = if removable { Presence::Absent } else { Presence::Present };
        self.cards.push(Card { name: String::from(name), removable, presence, failed: false });
        let index = self.cards.len() - 1;
        self.came(index);
        Some(index)
    }

    /// The card `index` came, or may now be used: it takes the sound if
    /// it is the chosen one, or `follow` is set, or nothing plays.
    fn came(&mut self, index: usize) {
        if !self.usable(index) {
            return;
        }
        let chosen = self.chosen.as_deref() == Some(self.cards[index].name.as_str());
        if chosen || self.current.is_none() || (self.follow && self.cards[index].removable) {
            self.current = Some(index);
        }
    }

    /// What the card `index`'s driver says (PRESENT's answer).
    pub fn presence(&mut self, index: usize, presence: Presence) {
        let Some(card) = self.cards.get_mut(index) else { return };
        let before = card.presence;
        if before == presence {
            return;
        }
        card.presence = presence;
        // Seen gone and back: plugged in again - a refusal forgotten.
        if before == Presence::Absent && presence == Presence::Present {
            card.failed = false;
        }
        if self.current == Some(index) && !self.usable(index) {
            self.current = self.pick();
        } else if presence == Presence::Present {
            self.came(index);
        } else if self.current.is_none() {
            self.current = self.pick();
        }
    }

    /// The card `index` refused the sound: the next one takes it.
    pub fn failed(&mut self, index: usize) {
        let Some(card) = self.cards.get_mut(index) else { return };
        card.failed = true;
        if self.current == Some(index) {
            self.current = self.pick();
        }
    }

    /// The user's choice (CHOOSE): a card's name, or None for automatic;
    /// and `follow`. A chosen card that refused is tried again. The
    /// chosen card takes the sound if it may; with automatic, the sound
    /// stays where it is if it can.
    pub fn choose(&mut self, name: Option<&str>, follow: bool) {
        self.chosen = name.map(String::from);
        self.follow = follow;
        if let Some(index) = name.and_then(|name| self.find(name)) {
            self.cards[index].failed = false;
            if self.usable(index) {
                self.current = Some(index);
                return;
            }
        }
        if self.current.is_none_or(|index| !self.usable(index)) {
            self.current = self.pick();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Presence::*;

    /// The test machine's: an HD Audio card, a USB speaker's, a headset's.
    fn three() -> Outputs {
        let mut o = Outputs::new();
        assert_eq!(o.add("hda", false), Some(0));
        assert_eq!(o.add("usbaudio", true), Some(1));
        assert_eq!(o.add("bluetooth.audio", true), Some(2));
        o
    }

    fn on(o: &Outputs) -> Option<&str> {
        o.current().map(|i| o.cards()[i].name.as_str())
    }

    #[test]
    fn the_built_in_card_plays_and_a_new_one_does_not_take_over() {
        let mut o = three();
        assert_eq!(on(&o), Some("hda"));
        o.presence(1, Present);
        assert_eq!(on(&o), Some("hda"), "a speaker plugged in does not take the sound");
        o.presence(2, Present);
        assert_eq!(on(&o), Some("hda"));
    }

    #[test]
    fn with_follow_a_card_plugged_in_takes_over() {
        let mut o = three();
        o.choose(None, true);
        assert_eq!(on(&o), Some("hda"));
        o.presence(1, Present);
        assert_eq!(on(&o), Some("usbaudio"));
        o.presence(1, Absent);
        assert_eq!(on(&o), Some("hda"), "unplugged: back to the first card there");
        o.presence(1, Present);
        assert_eq!(on(&o), Some("usbaudio"), "plugged in again: takes over again");
    }

    #[test]
    fn a_chosen_card_plays_comes_back_and_is_left_when_it_goes() {
        let mut o = three();
        o.presence(1, Present);
        o.choose(Some("usbaudio"), false);
        assert_eq!(on(&o), Some("usbaudio"));
        o.presence(1, Absent);
        assert_eq!(on(&o), Some("hda"));
        assert_eq!(o.chosen(), Some("usbaudio"), "still chosen");
        o.presence(2, Present);
        assert_eq!(on(&o), Some("hda"), "another card is not the chosen one");
        o.presence(1, Present);
        assert_eq!(on(&o), Some("usbaudio"), "the chosen card plugged in again takes the sound back");
    }

    #[test]
    fn a_chosen_card_not_there_is_kept_until_it_comes() {
        let mut o = three();
        o.choose(Some("usbaudio"), false);
        assert_eq!(on(&o), Some("hda"));
        o.presence(1, Present);
        assert_eq!(on(&o), Some("usbaudio"));
        // A name no card has yet: kept, the sound where it is.
        o.choose(Some("hdmi"), false);
        assert_eq!(on(&o), Some("usbaudio"), "nothing better: stays");
        assert_eq!(o.chosen(), Some("hdmi"));
    }

    #[test]
    fn going_back_to_automatic_keeps_the_sound_where_it_is() {
        let mut o = three();
        o.presence(1, Present);
        o.choose(Some("usbaudio"), false);
        o.choose(None, false);
        assert_eq!(on(&o), Some("usbaudio"));
        o.presence(1, Absent);
        assert_eq!(on(&o), Some("hda"));
    }

    #[test]
    fn a_card_that_refuses_gives_the_sound_to_the_next() {
        let mut o = three();
        o.presence(1, Present);
        o.presence(2, Present);
        o.choose(Some("usbaudio"), false);
        o.failed(1);
        assert_eq!(on(&o), Some("hda"));
        // Still there, still chosen, but refused: not taken again by
        // its next PRESENT answer.
        o.presence(1, Present);
        assert_eq!(on(&o), Some("hda"));
        // Gone and back (plugged in again): tried again.
        o.presence(1, Absent);
        o.presence(1, Present);
        assert_eq!(on(&o), Some("usbaudio"));
        // The built-in card refusing: the next there, the headset.
        o.choose(Some("hda"), false);
        o.failed(0);
        assert_eq!(on(&o), Some("usbaudio"), "the first card there, in order");
        o.choose(Some("hda"), false);
        assert_eq!(on(&o), Some("hda"), "chosen again: tried again");
    }

    #[test]
    fn with_no_card_there_nothing_plays_until_one_comes() {
        let mut o = Outputs::new();
        assert_eq!(o.current(), None);
        o.add("usbaudio", true);
        assert_eq!(o.current(), None, "a USB speaker's driver, no speaker");
        o.presence(0, Present);
        assert_eq!(on(&o), Some("usbaudio"), "nothing played: the first card to come takes it");
        o.presence(0, Absent);
        assert_eq!(o.current(), None);
        o.failed(0);
        o.presence(0, Present);
        assert_eq!(on(&o), Some("usbaudio"), "gone and back forgets a refusal");
        let mut only = Outputs::new();
        only.add("hda", false);
        only.failed(0);
        assert_eq!(on(&only), Some("hda"), "the built-in card, the last resort, asked again");
        only.add("usbaudio", true);
        only.presence(1, Present);
        assert_eq!(on(&only), Some("hda"), "a card plugged in does not take over");
        only.failed(0);
        assert_eq!(on(&only), Some("usbaudio"), "refused again, with another there: the other");
        only.presence(1, Absent);
        assert_eq!(on(&only), Some("hda"), "the other gone: the last resort");
        // A removable card is never a last resort.
        let mut usb = Outputs::new();
        usb.add("usbaudio", true);
        usb.presence(0, Present);
        usb.failed(0);
        assert_eq!(usb.current(), None);
    }

    #[test]
    fn a_card_that_does_not_say_is_used_only_when_chosen() {
        let mut o = three();
        o.presence(2, Unknown);
        o.choose(None, true);
        assert_eq!(on(&o), Some("hda"), "follow does not take a card nothing says came");
        o.choose(Some("bluetooth.audio"), false);
        assert_eq!(on(&o), Some("bluetooth.audio"));
        o.failed(2);
        assert_eq!(on(&o), Some("hda"));
        o.presence(2, Unknown);
        assert_eq!(on(&o), Some("hda"), "not tried again by itself");
        o.choose(Some("bluetooth.audio"), false);
        assert_eq!(on(&o), Some("bluetooth.audio"), "chosen again: tried again");
        // Its driver says after all: gone.
        o.presence(2, Absent);
        assert_eq!(on(&o), Some("hda"));
    }

    #[test]
    fn cards_are_named_once_and_at_most_cards_max() {
        let mut o = three();
        assert_eq!(o.add("hda", true), None);
        for n in 3..CARDS_MAX {
            assert_eq!(o.add(&alloc::format!("c{n}"), true), Some(n));
        }
        assert_eq!(o.add("one-more", true), None);
        assert_eq!(o.find("c3"), Some(3));
        o.presence(99, Present);
        o.failed(99);
        assert_eq!(on(&o), Some("hda"), "an index past the cards: nothing");
    }

    #[test]
    fn follow_is_for_cards_plugged_in_not_built_in_ones_given_later() {
        let mut o = Outputs::new();
        o.add("usbaudio", true);
        o.presence(0, Present);
        o.choose(None, true);
        o.add("hda", false);
        assert_eq!(on(&o), Some("usbaudio"), "a built-in card is not plugged in");
    }

    #[test]
    fn a_card_that_does_not_say_is_not_a_fallback() {
        let mut o = Outputs::new();
        o.add("hda", false);
        o.add("bluetooth.audio", true);
        o.presence(1, Unknown);
        o.failed(0);
        assert_eq!(on(&o), Some("hda"), "the built-in card again, not a card nothing says is there");
    }

    #[test]
    fn when_the_card_playing_goes_the_chosen_one_comes_before_the_first() {
        let mut o = three();
        o.presence(1, Present);
        o.choose(Some("usbaudio"), true);
        o.presence(2, Present);
        assert_eq!(on(&o), Some("bluetooth.audio"), "follow: the headset took over");
        o.presence(2, Absent);
        assert_eq!(on(&o), Some("usbaudio"), "the chosen card, not the first there");
    }

    #[test]
    fn a_removed_card_that_was_not_playing_moves_nothing() {
        let mut o = three();
        o.presence(1, Present);
        o.presence(1, Absent);
        assert_eq!(on(&o), Some("hda"));
        o.presence(1, Absent);
        assert_eq!(on(&o), Some("hda"));
    }
}
