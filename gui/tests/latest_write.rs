//! `taaj::latest_write` (`user/src/latest_write.rs`): the settings
//! window's kept volume, one write out at a time and only the latest
//! value (settings-sound-2), tested on the host: the user crate is built
//! for TheTaaJ only, and the file uses nothing, so it is taken here as a
//! module of its own.

#[path = "../../user/src/latest_write.rs"]
mod latest_write;

use latest_write::LatestWrite;

#[test]
fn a_write_with_nothing_out_is_sent_at_once_and_given_up_after_its_patience() {
    let mut keep = LatestWrite::new(500);
    assert_eq!(keep.out(), None);
    assert_eq!(keep.due(), None);
    assert!(!keep.expired(u64::MAX), "nothing out: nothing to give up");
    assert_eq!(keep.want(70, 1000), Some(70));
    assert_eq!(keep.out(), Some(70));
    assert_eq!(keep.due(), Some(1500));
    assert!(!keep.expired(1499));
    assert!(keep.expired(1500));
    assert_eq!(keep.ended(true, 1100), None, "nothing held: nothing more to send");
    assert_eq!(keep.out(), None);
}

#[test]
fn twenty_quick_clicks_send_the_first_and_then_only_the_last() {
    let mut keep = LatestWrite::new(500);
    let mut sent = Vec::new();
    for (n, value) in (0..20u8).map(|n| (n, n * 5)) {
        if let Some(value) = keep.want(value, 1000 + u64::from(n)) {
            sent.push(value);
        }
    }
    assert_eq!(sent, [0], "one write out; the rest held, each replacing the last");
    assert_eq!(keep.held(), Some(95));
    // The first answered: the last click is sent now, due from now.
    assert_eq!(keep.ended(true, 1050), Some(95));
    assert_eq!(keep.out(), Some(95));
    assert_eq!(keep.held(), None);
    assert_eq!(keep.due(), Some(1550));
    assert_eq!(keep.ended(true, 1060), None);
}

#[test]
fn the_last_value_is_sent_after_a_refusal_or_a_write_given_up_on() {
    for kept in [false, true] {
        let mut keep = LatestWrite::new(500);
        assert_eq!(keep.want(10, 0), Some(10));
        assert_eq!(keep.want(20, 1), None);
        // Refused, or no answer by its due tick: the held value is not lost.
        let now = if kept { 100 } else { 500 };
        assert_eq!(keep.ended(kept, now), Some(20));
        assert_eq!(keep.due(), Some(now + 500));
    }
}

#[test]
fn a_held_value_the_same_as_one_just_kept_is_not_sent_again() {
    let mut keep = LatestWrite::new(500);
    assert_eq!(keep.want((50, false), 0), Some((50, false)));
    assert_eq!(keep.want((60, false), 1), None);
    assert_eq!(keep.want((50, false), 2), None, "back to the value out");
    assert_eq!(keep.ended(true, 10), None, "kept already: nothing to send");
    assert_eq!(keep.out(), None);
    assert_eq!(keep.held(), None);
    // But not kept: it is sent again, the user's last word.
    assert_eq!(keep.want((50, false), 20), Some((50, false)));
    assert_eq!(keep.want((50, false), 21), None);
    assert_eq!(keep.ended(false, 30), Some((50, false)));
}

#[test]
fn an_end_with_nothing_out_changes_nothing() {
    let mut keep: LatestWrite<u8> = LatestWrite::new(500);
    assert_eq!(keep.ended(false, 0), None);
    assert_eq!(keep.want(1, 0), Some(1));
}

#[test]
fn the_last_value_kept_is_known_a_write_before_the_last_too() {
    let mut w = LatestWrite::new(100);
    assert_eq!(w.kept(), None);
    // TrueType sent; pixel pressed while it is out (held).
    assert_eq!(w.want('t', 0), Some('t'));
    assert_eq!(w.want('p', 1), None);
    // TrueType kept: pixel goes out next - and TrueType is what is kept.
    assert_eq!(w.ended(true, 2), Some('p'));
    assert_eq!(w.kept(), Some('t'), "an intermediate write kept counts");
    // Pixel refused: the service still keeps TrueType.
    assert_eq!(w.ended(false, 3), None);
    assert_eq!(w.kept(), Some('t'));
    // A later write kept replaces it; one given up on does not.
    assert_eq!(w.want('p', 4), Some('p'));
    assert_eq!(w.ended(true, 5), None);
    assert_eq!(w.kept(), Some('p'));
    assert_eq!(w.want('t', 6), Some('t'));
    assert_eq!(w.ended(false, 200), None);
    assert_eq!(w.kept(), Some('p'));
}
