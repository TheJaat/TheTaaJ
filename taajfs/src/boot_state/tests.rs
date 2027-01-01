use super::*;

fn state(text: &str) -> State {
    State::parse(text.as_bytes()).unwrap()
}

#[test]
fn the_state_reads_back_as_the_loaders_write_it() {
    let s = State { good: b'a', trying: b'b', left: 1 };
    let text = s.text();
    assert_eq!(&text[..], b"good=a try=b left=1            \n");
    assert_eq!(State::parse(&text), Some(s));
    assert_eq!(State::parse(b"good=c try=- left=0"), None);
    assert_eq!(State::parse(b"good=a try=x left=0"), None);
    assert_eq!(State::parse(b"good=a try=- left=x"), None);
    assert_eq!(State::parse(b"good=a try=-"), None);
    // A key inside another word is not the field.
    assert_eq!(State::parse(b"xgood=a try=- left=0"), None);
}

/// A try is one start (j102-pkg-1): left 0 or 1, anything else refused -
/// pkg::system::at_boot relies on it.
#[test]
fn a_try_has_one_start_left_at_most() {
    assert_eq!(State::parse(b"good=a try=b left=1"), Some(State { good: b'a', trying: b'b', left: 1 }));
    assert_eq!(State::parse(b"good=a try=b left=0"), Some(State { good: b'a', trying: b'b', left: 0 }));
    for left in [b'2', b'3', b'9'] {
        let text = [&b"good=a try=b left="[..], &[left]].concat();
        assert_eq!(State::parse(&text), None, "left={}", left as char);
    }
}

#[test]
fn a_try_goes_in_the_slot_that_is_not_good() {
    assert_eq!(state("good=a try=- left=0").other(), b'b');
    assert_eq!(state("good=b try=- left=0").other(), b'a');
    assert_eq!(state("good=b try=- left=0").tried(), state("good=b try=a left=1"));
    assert_eq!(state("good=a try=b left=1").untried(), state("good=a try=- left=0"));
}

#[test]
fn back_tries_the_kernel_before_once_unless_it_is_being_tried() {
    // B came up and is good; A, the kernel before, tried again.
    assert_eq!(state("good=b try=- left=0").back(None), Ok(state("good=b try=a left=1")));
    assert_eq!(state("good=b try=a left=1").back(None), Err(BackRefused::AlreadyTrying));
    // A try the loader gave up on (left 0) may be put up again by hand.
    assert_eq!(state("good=b try=a left=0").back(None), Ok(state("good=b try=a left=1")));
    // Review: a kernel that never came up is not "the kernel before" - a
    // try that failed, or one refused after its file was written.
    assert_eq!(state("good=b try=- left=0").back(Some(b'a')), Err(BackRefused::NeverRan));
    assert_eq!(state("good=b try=a left=0").back(Some(b'a')), Err(BackRefused::NeverRan));
    // `unrun` naming the good slot (stale) does not stop it.
    assert_eq!(state("good=b try=- left=0").back(Some(b'b')), Ok(state("good=b try=a left=1")));
}

#[test]
fn a_start_of_the_kernel_tried_makes_it_good() {
    let s = state("good=a try=b left=0");
    assert_eq!(s.at_start(b'b', Some(b'b')), Start::CameUp(state("good=b try=- left=0")));
    assert_eq!(s.at_start(b'b', None), Start::CameUp(state("good=b try=- left=0")));
}

#[test]
fn a_start_after_the_loader_gave_up_is_told_by_tried() {
    // The loader wrote try=- and booted A: only `tried` says B was tried.
    let s = state("good=a try=- left=0");
    assert_eq!(s.at_start(b'a', Some(b'b')), Start::FellBack(b'b'));
    // Nothing put up: the good kernel, as every start.
    assert_eq!(s.at_start(b'a', None), Start::Good { stale: false });
    // `tried` naming the good kernel: a start that came up, cut off
    // before removing it.
    assert_eq!(s.at_start(b'a', Some(b'a')), Start::Good { stale: true });
    // Put up during this start (still pending): not a failure, and not
    // a plain good start either - keyd is not told (its copy is wanted).
    assert_eq!(state("good=a try=b left=1").at_start(b'a', Some(b'b')), Start::Pending);
    // A cut before the state was written (tried written, try=- still):
    // a try that never happened lets go of its copy too, harmlessly.
    assert_eq!(state("good=a try=- left=0").at_start(b'a', Some(b'b')), Start::FellBack(b'b'));
}

#[test]
fn a_kernel_booted_by_name_is_neither() {
    assert_eq!(state("good=a try=- left=0").at_start(b'b', Some(b'b')), Start::Neither);
    assert_eq!(state("good=b try=- left=0").at_start(b'a', None), Start::Neither);
}

#[test]
fn tried_is_one_slot_and_a_newline() {
    assert_eq!(parse_tried(&tried_text(b'a')), Some(b'a'));
    assert_eq!(parse_tried(&tried_text(b'b')), Some(b'b'));
    assert_eq!(parse_tried(b"c\n"), None);
    assert_eq!(parse_tried(b"b"), None);
    assert_eq!(parse_tried(b"b\n\n"), None);
    assert_eq!(slot_path(b'a'), "kernel/kernel.elf");
    assert_eq!(slot_path(b'b'), "kernel/kernel-b.elf");
}

#[test]
fn the_loaders_slot_is_the_command_lines_last_word() {
    // Review: both loaders append their own word last.
    assert_eq!(loader_slot("slot=a"), Some(b'a'));
    assert_eq!(loader_slot("recovery slot=b"), Some(b'b'));
    assert_eq!(loader_slot("slot=b quiet slot=a"), Some(b'a'));
    assert_eq!(loader_slot("slot=b  "), Some(b'b'));
    // An entry's own word, followed by anything, is not taken.
    assert_eq!(loader_slot("slot=b quiet"), None);
    assert_eq!(loader_slot("slot=c"), None);
    assert_eq!(loader_slot("xslot=a"), None);
    assert_eq!(loader_slot(""), None);
}

#[test]
fn kernels_good_acts_only_on_what_keyd_checked() {
    let came_up = state("good=a try=b left=0").at_start(b'b', Some(b'b'));
    let fell_back = state("good=a try=- left=0").at_start(b'a', Some(b'b'));
    let good = state("good=a try=- left=0").at_start(b'a', None);
    let stale = state("good=a try=- left=0").at_start(b'a', Some(b'a'));
    let b_good = Some(state("good=b try=- left=0"));
    // The slot named is not the kernel running (PCR 9): nothing at all,
    // whatever the files say.
    for start in [came_up, fell_back, good, stale] {
        assert_eq!(after_check(start, b'b', None, Checked::NotRunning), Then::Refuse);
        assert!(!tried_goes(start, Checked::NotRunning, Settled::NotAsked));
    }
    // The tried kernel came up: marked good whatever keyd could say - the
    // A/B fact is the loader's; settled only after a check.
    assert_eq!(after_check(came_up, b'b', None, Checked::Running), Then::Write { state: b_good, remove_unrun: false, settle: true });
    for checked in [Checked::Unmeasured, Checked::NotKept, Checked::Failed] {
        assert_eq!(after_check(came_up, b'b', None, checked), Then::Write { state: b_good, remove_unrun: false, settle: false }, "{checked:?}");
    }
    assert_eq!(after_check(came_up, b'b', Some(b'b'), Checked::Running), Then::Write { state: b_good, remove_unrun: true, settle: true });
    assert_eq!(after_check(came_up, b'b', Some(b'b'), Checked::NotKept), Then::Write { state: b_good, remove_unrun: true, settle: false });
    // Unmeasured (second review): unrun is not cleared on a word nothing
    // checked, and tried is kept.
    assert_eq!(after_check(came_up, b'b', Some(b'b'), Checked::Unmeasured), Then::Write { state: b_good, remove_unrun: false, settle: false });
    assert!(tried_goes(came_up, Checked::Running, Settled::Locked), "tried names the kernel that came up");
    assert!(tried_goes(came_up, Checked::NotKept, Settled::NotAsked));
    assert!(!tried_goes(came_up, Checked::Unmeasured, Settled::NotAsked));
    assert!(!tried_goes(came_up, Checked::Failed, Settled::NotAsked));
    // A try that failed: `tried` goes only once keyd ended the copy, or
    // keeps none; otherwise it stays for the next start.
    assert_eq!(after_check(fell_back, b'a', None, Checked::Running), Then::Write { state: None, remove_unrun: false, settle: true });
    assert!(tried_goes(fell_back, Checked::Running, Settled::Done));
    assert!(tried_goes(fell_back, Checked::Running, Settled::NotKept));
    assert!(tried_goes(fell_back, Checked::NotKept, Settled::NotAsked));
    for settled in [Settled::Locked, Settled::Failed, Settled::Unmeasured, Settled::NotAsked] {
        assert!(!tried_goes(fell_back, Checked::Running, settled), "{settled:?}");
    }
    for checked in [Checked::Unmeasured, Checked::Failed] {
        assert!(!tried_goes(fell_back, checked, Settled::Done), "{checked:?}");
        assert_eq!(after_check(fell_back, b'a', None, checked), Then::Write { state: None, remove_unrun: false, settle: false });
    }
    // The failed kernel stays unrun.
    assert_eq!(after_check(fell_back, b'a', Some(b'b'), Checked::Running), Then::Write { state: None, remove_unrun: false, settle: true });
    // A later good start of A after B's try failed: B is still unrun -
    // `unrun` goes only when the slot it names comes up.
    assert_eq!(after_check(good, b'a', Some(b'b'), Checked::Running), Then::Write { state: None, remove_unrun: false, settle: true });
    assert_eq!(after_check(good, b'a', Some(b'a'), Checked::Running), Then::Write { state: None, remove_unrun: true, settle: true });
    // A good start: a stale `tried` goes, once checked.
    assert!(!tried_goes(good, Checked::Running, Settled::Done));
    assert!(tried_goes(stale, Checked::Running, Settled::Locked));
    assert!(!tried_goes(stale, Checked::Unmeasured, Settled::NotAsked));
    // Pending and by name: nothing, keyd not asked.
    assert_eq!(after_check(Start::Pending, b'a', Some(b'a'), Checked::Running), Then::Write { state: None, remove_unrun: false, settle: false });
    assert_eq!(after_check(Start::Neither, b'b', Some(b'b'), Checked::Running), Then::Write { state: None, remove_unrun: false, settle: false });
    assert!(!tried_goes(Start::Pending, Checked::Running, Settled::Done));
    assert!(!tried_goes(Start::Neither, Checked::Running, Settled::Done));
}
