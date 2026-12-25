//! The audio service's CARDS answer (abi::audio::Cards, k240-switch-1),
//! as `sound` reads it, and settingsd's `audio.output` (parse_kept_output)
//! as volumed reads it: any bytes - the service is another program, the
//! settings file anyone's who may change settings. What must hold: no
//! panic; what is taken is written back byte for byte, and keeps the
//! rules `decode` says (names, flags, one card playing at most, at most
//! CARDS_MAX); a kept output read is written back the same.
#![no_main]
use abi::audio::{card_name_ok, kept_output, parse_kept_output, Cards, CARDS_MAX, CARD_IS_REMOVABLE, CARD_NAME_MAX, CARD_PLAYING, CARD_PRESENT};

fuzz::fuzz_target!(|data: &[u8]| {
    if let Some(cards) = Cards::decode(data) {
        let mut out = [0u8; 1024];
        let mut n = Cards::encode_head(cards.follow, cards.chosen, &mut out).expect("a chosen read is written");
        let mut playing = 0;
        for (count, (flags, name)) in cards.iter().enumerate() {
            assert!(count < CARDS_MAX);
            assert!(card_name_ok(name.as_bytes()));
            assert_eq!(flags & !(CARD_PRESENT | CARD_PLAYING | CARD_IS_REMOVABLE), 0);
            playing += usize::from(flags & CARD_PLAYING != 0);
            n += Cards::encode_card(flags, name, &mut out[n..]).expect("a card read is written");
        }
        assert!(playing <= 1);
        assert_eq!(&out[..n], data, "written back as read");
    }
    if let Ok(text) = core::str::from_utf8(data) {
        if let Some((card, follow)) = parse_kept_output(text) {
            let mut out = [0u8; CARD_NAME_MAX + 7];
            assert_eq!(kept_output(card, follow, &mut out), Some(text), "written back as read");
        }
    }
});
