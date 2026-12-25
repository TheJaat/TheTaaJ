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
    assert_eq!(state("good=b try=- left=0").back(), Ok(state("good=b try=a left=1")));
    assert_eq!(state("good=b try=a left=1").back(), Err(BackRefused::AlreadyTrying));
    // A try the loader gave up on (left 0) may be put up again by hand.
    assert_eq!(state("good=b try=a left=0").back(), Ok(state("good=b try=a left=1")));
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
    // Put up during this start (still pending): not a failure.
    assert_eq!(state("good=a try=b left=1").at_start(b'a', Some(b'b')), Start::Good { stale: false });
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
