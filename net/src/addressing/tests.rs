use super::*;

fn ip(a: u8, b: u8, c: u8, d: u8) -> Ipv4 {
    Ipv4([a, b, c, d])
}

fn manual() -> Manual {
    Manual { address: ip(10, 0, 2, 50), prefix: 24, router: ip(10, 0, 2, 2), name_server: ip(10, 0, 2, 3) }
}

#[test]
fn addresses_are_read_strictly() {
    assert_eq!(parse_address("10.0.2.50", Field::Address), Ok(ip(10, 0, 2, 50)));
    assert_eq!(parse_address("  192.168.1.1 ", Field::Router), Ok(ip(192, 168, 1, 1)));
    assert_eq!(parse_address("0.0.0.0", Field::Address), Ok(Ipv4::NONE));
    for bad in ["", "10.0.2", "10.0.2.50.1", "10.0.2.256", "10.0.02.5", "010.0.2.5", "10.0.2.+5", "10.0.2. 5", "10..2.5", "a.b.c.d", "1000.0.0.1", "10.0.2.5/24"] {
        assert_eq!(parse_address(bad, Field::NameServer), Err(Problem::NotAnAddress(Field::NameServer)), "{bad:?}");
    }
    assert_eq!(parse_optional("", Field::Router), Ok(Ipv4::NONE));
    assert_eq!(parse_optional("   ", Field::Router), Ok(Ipv4::NONE));
    assert_eq!(parse_optional("10.0.2.2", Field::Router), Ok(ip(10, 0, 2, 2)));
    assert_eq!(parse_optional("10.0.2", Field::Router), Err(Problem::NotAnAddress(Field::Router)));
}

#[test]
fn prefixes_are_bits_or_masks() {
    assert_eq!(parse_prefix("24"), Ok(24));
    assert_eq!(parse_prefix("/16"), Ok(16));
    assert_eq!(parse_prefix(" 8 "), Ok(8));
    assert_eq!(parse_prefix("255.255.255.0"), Ok(24));
    assert_eq!(parse_prefix("255.255.252.0"), Ok(22));
    assert_eq!(parse_prefix("128.0.0.0"), Ok(1));
    assert_eq!(parse_prefix("255.255.255.252"), Ok(30));
    for bad in ["", "/", "0", "31", "32", "33", "240", "-1", "+8", "2 4", "255.0.255.0", "255.255.255.254", "255.255.255.255", "0.0.0.0", "255.255.255", "x", "08", "00", "024"] {
        assert_eq!(parse_prefix(bad), Err(Problem::NotAPrefix), "{bad:?}");
    }
}

#[test]
fn only_a_machine_s_address_is_usable() {
    assert_eq!(usable(ip(10, 0, 2, 15)), Ok(()));
    assert_eq!(usable(ip(223, 255, 255, 254)), Ok(()));
    assert_eq!(usable(ip(0, 1, 2, 3)), Err(Unusable::ThisNetwork));
    assert_eq!(usable(ip(127, 0, 0, 1)), Err(Unusable::Loopback));
    assert_eq!(usable(ip(224, 0, 0, 1)), Err(Unusable::Multicast));
    assert_eq!(usable(ip(239, 255, 255, 250)), Err(Unusable::Multicast));
    assert_eq!(usable(ip(240, 0, 0, 1)), Err(Unusable::Reserved));
    assert_eq!(usable(Ipv4::BROADCAST), Err(Unusable::Reserved));
}

#[test]
fn a_setting_is_checked_whole() {
    assert_eq!(manual().check(), Ok(()));
    // No router, no name server: a network of its own.
    assert_eq!(Manual { router: Ipv4::NONE, name_server: Ipv4::NONE, ..manual() }.check(), Ok(()));
    let bad = |changed: Manual| changed.check().unwrap_err();
    assert_eq!(bad(Manual { address: ip(127, 0, 0, 5), ..manual() }), Problem::Unusable(Field::Address, Unusable::Loopback));
    assert_eq!(bad(Manual { prefix: 0, ..manual() }), Problem::NotAPrefix);
    assert_eq!(bad(Manual { prefix: 31, ..manual() }), Problem::NotAPrefix);
    assert_eq!(bad(Manual { address: ip(10, 0, 2, 0), ..manual() }), Problem::NetworkAddress);
    assert_eq!(bad(Manual { address: ip(10, 0, 2, 255), ..manual() }), Problem::BroadcastAddress);
    assert_eq!(bad(Manual { router: ip(10, 0, 3, 2), ..manual() }), Problem::RouterElsewhere);
    assert_eq!(bad(Manual { router: ip(10, 0, 2, 50), ..manual() }), Problem::RouterIsThisMachine);
    assert_eq!(bad(Manual { router: ip(10, 0, 2, 255), ..manual() }), Problem::RouterNotAMachine);
    assert_eq!(bad(Manual { address: ip(10, 0, 0, 5), prefix: 16, router: ip(10, 0, 0, 0), ..manual() }), Problem::RouterNotAMachine);
    assert_eq!(bad(Manual { router: ip(224, 0, 0, 2), ..manual() }), Problem::Unusable(Field::Router, Unusable::Multicast));
    assert_eq!(bad(Manual { name_server: ip(0, 0, 0, 1), ..manual() }), Problem::Unusable(Field::NameServer, Unusable::ThisNetwork));
    // On its network: not the machine, nor the network's own or broadcast.
    assert_eq!(bad(Manual { name_server: ip(10, 0, 2, 50), ..manual() }), Problem::NameServerNotAMachine);
    assert_eq!(bad(Manual { name_server: ip(10, 0, 2, 0), ..manual() }), Problem::NameServerNotAMachine);
    assert_eq!(bad(Manual { name_server: ip(10, 0, 2, 255), ..manual() }), Problem::NameServerNotAMachine);
    // A name server anywhere: it is reached through the router.
    assert_eq!(Manual { name_server: ip(9, 9, 9, 9), ..manual() }.check(), Ok(()));
}

#[test]
fn a_setting_is_read_from_its_four_fields() {
    assert_eq!(Manual::from_text("10.0.2.50", "24", "10.0.2.2", "10.0.2.3"), Ok(manual()));
    assert_eq!(Manual::from_text("10.0.2.50", "255.255.255.0", "", ""), Ok(Manual { router: Ipv4::NONE, name_server: Ipv4::NONE, ..manual() }));
    assert_eq!(Manual::from_text("10.0.2", "24", "", ""), Err(Problem::NotAnAddress(Field::Address)));
    assert_eq!(Manual::from_text("10.0.2.50", "33", "", ""), Err(Problem::NotAPrefix));
    assert_eq!(Manual::from_text("10.0.2.50", "24", "x", ""), Err(Problem::NotAnAddress(Field::Router)));
    assert_eq!(Manual::from_text("10.0.2.50", "24", "", "8.8.8"), Err(Problem::NotAnAddress(Field::NameServer)));
    assert_eq!(Manual::from_text("10.0.2.50", "24", "192.168.1.1", ""), Err(Problem::RouterElsewhere));
}

#[test]
fn every_problem_says_what_is_wrong() {
    let all = [
        Problem::NotAnAddress(Field::Address),
        Problem::NotAnAddress(Field::Router),
        Problem::NotAnAddress(Field::NameServer),
        Problem::NotAPrefix,
        Problem::Unusable(Field::Address, Unusable::ThisNetwork),
        Problem::Unusable(Field::Router, Unusable::Loopback),
        Problem::Unusable(Field::NameServer, Unusable::Multicast),
        Problem::Unusable(Field::Address, Unusable::Reserved),
        Problem::NetworkAddress,
        Problem::BroadcastAddress,
        Problem::RouterElsewhere,
        Problem::RouterIsThisMachine,
        Problem::RouterNotAMachine,
        Problem::NameServerNotAMachine,
    ];
    let said: std::vec::Vec<String> = all.iter().map(|problem| problem.describe()).collect();
    for (n, text) in said.iter().enumerate() {
        assert!(!text.is_empty());
        assert!(said[..n].iter().all(|other| other != text), "{text} said twice");
    }
    assert_eq!(said[0], "the address is not an address: four numbers, 0 to 255, with dots between (10.0.2.50)");
    assert_eq!(said[3], "the prefix is not 1 to 30 (24, /24 or 255.255.255.0)");
    assert_eq!(said[5], "the router cannot be a machine's: 127.x.x.x is this machine itself");
}

type Before = u32;

fn table() -> Table<Before, 4> {
    Table::default()
}

#[test]
fn only_net_admin_changes_anything() {
    let mut table = table();
    assert_eq!(table.set(false, 0, 1, Wanted::Manual(manual()), 20, 0, 7), Err(Refused::NotAllowed));
    assert_eq!(table.set(false, 0, 1, Wanted::Dhcp, 0, 0, 7), Err(Refused::NotAllowed));
    // Refused before anything else is looked at: even a bad request.
    assert_eq!(table.set(false, 9, 1, Wanted::Dhcp, 999, 0, 7), Err(Refused::NotAllowed));
    assert!(!table.manual(0));
    assert_eq!(table.set(true, 0, 1, Wanted::Manual(manual()), 20, 0, 7), Ok(()));
    assert_eq!(table.confirm(false, 0, 1, true, 0), Err(Refused::NotAllowed));
    assert_eq!(table.confirm(false, 0, 1, false, 0), Err(Refused::NotAllowed));
    // Still on trial: the refusals changed nothing.
    assert_eq!(table.describe(0, 0).trial_left, 20);
}

#[test]
fn bad_requests_are_refused() {
    let mut table = table();
    // No such interface (the service has one; the table room for four).
    assert_eq!(table.set(true, 1, 1, Wanted::Dhcp, 0, 0, 7), Err(Refused::Bad(None)));
    assert_eq!(table.set(true, 4, 9, Wanted::Dhcp, 0, 0, 7), Err(Refused::Bad(None)));
    assert_eq!(table.set(true, 0, 1, Wanted::Dhcp, TRIAL_MAX_SECONDS + 1, 0, 7), Err(Refused::Bad(None)));
    let broken = Manual { router: ip(10, 9, 9, 9), ..manual() };
    assert_eq!(table.set(true, 0, 1, Wanted::Manual(broken), 20, 0, 7), Err(Refused::Bad(Some(Problem::RouterElsewhere))));
    assert_eq!(table.confirm(true, 9, 1, true, 0), Err(Refused::Bad(None)));
    // An interface the table has room for, but the service has not.
    assert_eq!(table.confirm(true, 1, 1, true, 0), Err(Refused::Bad(None)));
    assert_eq!(table.confirm(true, 0, 1, true, 0), Err(Refused::NoTrial));
    assert_eq!(table.describe(0, 0), Described { manual: false, trial_left: 0, name_server: Ipv4::NONE, lease: None });
    // An interface past the table's room says nothing.
    assert_eq!(table.describe(7, 0), Described { manual: false, trial_left: 0, name_server: Ipv4::NONE, lease: None });
    assert!(!table.manual(7));
    assert_eq!(table.name_server(7), Ipv4::NONE);
}

#[test]
fn a_trial_not_kept_goes_back_by_itself() {
    let mut table = table();
    let lease = Lease { server: ip(10, 0, 2, 2), seconds: 86400 };
    table.leased(0, lease, Some(ip(10, 0, 2, 3)));
    assert_eq!(table.describe(0, 0), Described { manual: false, trial_left: 0, name_server: ip(10, 0, 2, 3), lease: Some(lease) });
    let manual = Manual { name_server: ip(9, 9, 9, 9), ..manual() };
    assert_eq!(table.set(true, 0, 2, Wanted::Manual(manual), 20, 1_000, 41), Ok(()));
    assert!(table.manual(0));
    assert_eq!(table.name_server(0), ip(9, 9, 9, 9));
    assert_eq!(table.describe(0, 1_000), Described { manual: true, trial_left: 20, name_server: ip(9, 9, 9, 9), lease: None });
    // Rounded up: 0.5 s left is 1.
    assert_eq!(table.describe(0, 20_500).trial_left, 1);
    assert_eq!(table.next_end(), Some(21_000));
    // A second change while one is on trial: confirmed or undone first.
    assert_eq!(table.set(true, 0, 2, Wanted::Dhcp, 20, 2_000, 42), Err(Refused::Busy));
    // While DHCP is not asked, its answers are not taken either.
    table.leased(0, Lease { server: ip(1, 1, 1, 1), seconds: 5 }, None);
    assert_eq!(table.describe(0, 2_000).lease, None);
    assert_eq!(table.due(20_999), None);
    assert_eq!(table.due(21_000), Some((0, 41)));
    assert_eq!(table.due(21_000), None);
    assert_eq!(table.next_end(), None);
    // As it was: DHCP's, its lease and name server.
    assert_eq!(table.describe(0, 21_000), Described { manual: false, trial_left: 0, name_server: ip(10, 0, 2, 3), lease: Some(lease) });
    // And a late "keep" is told it ran out.
    assert_eq!(table.confirm(true, 0, 2, true, 21_000), Err(Refused::NoTrial));
}

#[test]
fn a_keep_after_the_end_is_not_taken_though_not_yet_undone() {
    // The service's loop undoes due trials at its top; a request handled
    // later in the same turn may come after the end.
    let mut table = table();
    assert_eq!(table.set(true, 0, 1, Wanted::Manual(manual()), 20, 1_000, 41), Ok(()));
    assert_eq!(table.confirm(true, 0, 1, true, 21_000), Err(Refused::NoTrial));
    assert_eq!(table.confirm(true, 0, 1, false, 21_500), Err(Refused::NoTrial));
    // Still there for `due` to undo, as it was.
    assert!(table.manual(0));
    assert_eq!(table.due(21_500), Some((0, 41)));
    assert!(!table.manual(0));
}

#[test]
fn a_trial_kept_stays() {
    let mut table = table();
    assert_eq!(table.set(true, 1, 2, Wanted::Manual(manual()), 20, 0, 5), Ok(()));
    assert_eq!(table.confirm(true, 1, 2, true, 19_999), Ok(None));
    assert_eq!(table.due(u64::MAX), None);
    assert!(table.manual(1));
    assert!(!table.manual(0));
    assert_eq!(table.describe(1, 99_000), Described { manual: true, trial_left: 0, name_server: ip(10, 0, 2, 3), lease: None });
    // Back to DHCP, on trial, and undone at once: manual again.
    assert_eq!(table.set(true, 1, 2, Wanted::Dhcp, 20, 100_000, 6), Ok(()));
    assert!(!table.manual(1));
    // DHCP answers while on trial: taken.
    let lease = Lease { server: ip(10, 0, 2, 2), seconds: 3600 };
    table.leased(1, lease, None);
    assert_eq!(table.describe(1, 100_000), Described { manual: false, trial_left: 20, name_server: Ipv4::NONE, lease: Some(lease) });
    assert_eq!(table.confirm(true, 1, 2, false, 100_000), Ok(Some(6)));
    assert_eq!(table.describe(1, 100_000), Described { manual: true, trial_left: 0, name_server: ip(10, 0, 2, 3), lease: None });
}

#[test]
fn a_change_for_good_needs_no_confirming() {
    let mut table = table();
    assert_eq!(table.set(true, 0, 1, Wanted::Manual(manual()), 0, 0, 1), Ok(()));
    assert_eq!(table.next_end(), None);
    assert_eq!(table.confirm(true, 0, 1, true, 0), Err(Refused::NoTrial));
    assert_eq!(table.set(true, 0, 1, Wanted::Dhcp, 0, 0, 2), Ok(()));
    assert!(!table.manual(0));
    // DHCP asked, not yet answered: the name server set by hand stays
    // until a lease names its own.
    assert_eq!(table.name_server(0), ip(10, 0, 2, 3));
    table.leased(0, Lease { server: ip(10, 0, 2, 2), seconds: 60 }, Some(ip(10, 0, 2, 4)));
    assert_eq!(table.name_server(0), ip(10, 0, 2, 4));
}

#[test]
fn trials_on_two_interfaces_end_in_their_order() {
    let mut table = table();
    assert_eq!(table.set(true, 0, 2, Wanted::Manual(manual()), 30, 0, 10), Ok(()));
    assert_eq!(table.set(true, 1, 2, Wanted::Manual(manual()), 10, 0, 11), Ok(()));
    assert_eq!(table.next_end(), Some(10_000));
    assert_eq!(table.due(40_000), Some((0, 10)));
    assert_eq!(table.due(40_000), Some((1, 11)));
    assert_eq!(table.due(40_000), None);
}

#[test]
fn a_card_gone_takes_its_state_and_trial() {
    let mut table = table();
    assert_eq!(table.set(true, 1, 2, Wanted::Manual(manual()), 20, 0, 3), Ok(()));
    table.forget(1);
    table.forget(9);
    assert_eq!(table.next_end(), None);
    assert_eq!(table.due(u64::MAX), None);
    assert!(!table.manual(1));
    assert_eq!(table.describe(1, 0), Described { manual: false, trial_left: 0, name_server: Ipv4::NONE, lease: None });
}

#[test]
fn a_trial_s_time_left_is_never_zero_while_it_runs() {
    let mut table = table();
    assert_eq!(table.set(true, 0, 1, Wanted::Dhcp, TRIAL_MAX_SECONDS, 0, 0), Ok(()));
    assert_eq!(table.describe(0, 0).trial_left, TRIAL_MAX_SECONDS);
    // Past its end, not yet undone (the service's next turn does): 1.
    assert_eq!(table.describe(0, 400_000).trial_left, 1);
}

#[test]
fn fields_have_names() {
    assert_eq!(Field::Address.name(), "the address");
    assert_eq!(Field::Router.name(), "the router");
    assert_eq!(Field::NameServer.name(), "the name server");
}
