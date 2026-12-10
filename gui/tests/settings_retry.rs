//! `taaj::settings`' rule for looking for settingsd again
//! (`user/src/settings_retry.rs`), tested on the host: the user crate
//! is built for TheTaaJ only, and the file uses nothing, so it is taken
//! here as a module of its own.

#[path = "../../user/src/settings_retry.rs"]
mod settings_retry;

use settings_retry::Retry;

#[test]
fn a_lost_settingsd_is_looked_for_again_doubling_from_2_s_to_60() {
    let mut retry = Retry::new(200, 6000);
    assert_eq!(retry.at(), None);
    assert!(!retry.due(1_000_000), "nothing lost: nothing due");
    // Lost at 1000: looked for at 1200, then 400, 800... later.
    let mut now = 1000;
    let mut gaps = Vec::new();
    for _ in 0..8 {
        let at = retry.lost(now);
        gaps.push(at - now);
        assert!(!retry.due(at - 1));
        assert!(retry.due(at));
        assert!(!retry.due(at), "due once");
        now = at;
    }
    assert_eq!(gaps, [200, 400, 800, 1600, 3200, 6000, 6000, 6000]);
    assert_eq!(retry.gap(), 6000);
    // Back: the next loss waits the first gap again.
    retry.back();
    assert_eq!((retry.at(), retry.lost(now) - now), (None, 200));
    retry.back();
    assert_eq!(retry.at(), None);
    // Never wrapping at the end of time.
    let mut late = Retry::new(200, 6000);
    assert_eq!(late.lost(u64::MAX - 5), u64::MAX);
}
