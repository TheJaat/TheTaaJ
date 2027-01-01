//! The confirmation that erases a disk (the design's "safety" 6 and 7).
//!
//! In the window: the person types `erase disk N`, N the disk chosen -
//! exactly, spaces at the ends aside. It names the disk, so what was typed
//! for disk 1 never confirms disk 2, and no run of Enter or Space gives
//! it. On the command line: `--erase-target` (with `--plain`), the
//! script's own.
//!
//! Either way the one proof is a `Confirmed`, which only `confirm` and
//! `by_command_line` make, and which carries the identity of the disk it
//! was given for. The engine takes nothing else, and checks that identity
//! against the disk again before its first write.

use alloc::string::String;

use crate::identity::Identity;

/// The phrase that confirms erasing disk `number`.
pub fn phrase(number: usize) -> String {
    alloc::format!("erase disk {number}")
}

/// Leave to erase one disk, as it was when chosen.
#[derive(Debug, PartialEq, Eq)]
pub struct Confirmed {
    identity: Identity,
}

impl Confirmed {
    /// The disk it confirms erasing.
    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// The command line's `--erase-target`: the flag is the confirmation
    /// (a script's and a test's; entry 257).
    pub fn by_command_line(identity: Identity) -> Confirmed {
        Confirmed { identity }
    }
}

/// Why what was typed does not confirm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    Empty,
    /// Not the phrase (a part of it, another disk's, another word).
    NotThePhrase,
}

impl Wrong {
    pub fn text(self, number: usize) -> String {
        match self {
            Wrong::Empty => alloc::format!("Type \"{}\" to erase this disk.", phrase(number)),
            Wrong::NotThePhrase => alloc::format!("That is not \"{}\": nothing was erased.", phrase(number)),
        }
    }
}

/// `typed` as a confirmation of erasing the disk `identity` names.
pub fn confirm(typed: &str, identity: &Identity) -> Result<Confirmed, Wrong> {
    let typed = typed.trim_matches(' ');
    if typed.is_empty() {
        return Err(Wrong::Empty);
    }
    if typed != phrase(identity.number) {
        return Err(Wrong::NotThePhrase);
    }
    Ok(Confirmed { identity: identity.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn disk(number: usize) -> Identity {
        Identity { number, sectors: 1 << 18, model: String::from("m"), digest: [7; 32] }
    }

    #[test]
    fn only_the_disk_s_own_phrase_confirms() {
        assert_eq!(phrase(1), "erase disk 1");
        assert_eq!(confirm("erase disk 1", &disk(1)).map(|c| c.identity().number), Ok(1));
        assert!(confirm("  erase disk 2 ", &disk(2)).is_ok());
        for wrong in ["erase disk 2", "erase disk", "erase disk 11", "Erase disk 1", "ERASE DISK 1", "erase  disk 1", "erase disk 1.", "erase disk 01", "erase\tdisk 1", "yes", "disk 1", "erase disk 1 erase disk 1", "erase disk 1\n", "\u{0435}rase disk 1"] {
            assert_eq!(confirm(wrong, &disk(1)).err(), Some(Wrong::NotThePhrase), "{wrong:?}");
        }
        assert_eq!(confirm("", &disk(1)).err(), Some(Wrong::Empty));
        assert_eq!(confirm("   ", &disk(1)).err(), Some(Wrong::Empty));
    }

    #[test]
    fn a_confirmation_carries_the_disk_it_was_given_for() {
        let confirmed = confirm("erase disk 3", &disk(3)).unwrap();
        assert_eq!(confirmed.identity(), &disk(3));
        assert!(!confirmed.identity().same(&disk(2)));
    }

    #[test]
    fn typing_at_random_never_confirms() {
        // Fuzzed: strings of the phrase's own characters, Enter and space.
        let alphabet: Vec<char> = "erasdk 123\n\r\t".chars().collect();
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        let target = disk(1);
        for _ in 0..200_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let length = (seed % 16) as usize;
            let typed: String = (0..length).map(|n| alphabet[((seed >> (n * 4 % 60)) as usize + n) % alphabet.len()]).collect();
            if let Ok(confirmed) = confirm(&typed, &target) {
                assert_eq!(typed.trim_matches(' '), "erase disk 1");
                assert_eq!(confirmed.identity().number, 1);
            }
        }
    }
}
