//! `/etc/network`'s reading and writing (net-keep-1).

use super::*;
use crate::addressing::Problem;

const MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
const OTHER: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x57];

fn ip(text: &str) -> Ipv4 {
    Ipv4::parse(text).unwrap()
}

/// By hand with no router and no name server.
fn bare(mac: [u8; 6], address: &str) -> Entry {
    Entry { mac, manual: Manual { address: ip(address), prefix: 24, router: Ipv4::NONE, name_server: Ipv4::NONE }, routes: Vec::new() }
}

fn entry(mac: [u8; 6], address: &str) -> Entry {
    Entry { mac, manual: Manual { address: ip(address), prefix: 24, router: ip("10.0.2.2"), name_server: ip("10.0.2.3") }, routes: Vec::new() }
}

#[test]
fn a_whole_line_reads_and_writes_back() {
    let text = "interface 52:54:00:12:34:56 address 10.0.2.50/24 router 10.0.2.2 dns 10.0.2.3 route 192.168.9.0/24 via 10.0.2.9 route 10.77.0.0/16\n";
    let kept = parse(text).unwrap();
    assert_eq!(kept.entries.len(), 1);
    let one = &kept.entries[0];
    assert_eq!(one.mac, MAC);
    assert_eq!(one.manual, Manual { address: ip("10.0.2.50"), prefix: 24, router: ip("10.0.2.2"), name_server: ip("10.0.2.3") });
    assert_eq!(one.routes, alloc::vec![Route { network: ip("192.168.9.0"), prefix: 24, via: ip("10.0.2.9") }, Route { network: ip("10.77.0.0"), prefix: 16, via: Ipv4::NONE }]);
    assert_eq!(one.check(), Ok(()));
    assert_eq!(alloc::format!("{}\n", one.line()), text);
    assert_eq!(parse(&kept.text()).unwrap(), kept);
    assert!(kept.text().starts_with(FILE_HEAD));
}

#[test]
fn the_least_line_and_words_in_any_order_after_the_address() {
    let kept = parse("interface 52:54:00:12:34:56 address 192.168.1.9/30").unwrap();
    assert_eq!(kept.entries[0].manual, Manual { address: ip("192.168.1.9"), prefix: 30, router: Ipv4::NONE, name_server: Ipv4::NONE });
    let kept = parse("interface 52:54:00:12:34:56 address 10.0.2.50/24 route 10.9.0.0/16 dns 1.1.1.1 router 10.0.2.2").unwrap();
    assert_eq!(kept.entries[0].manual.name_server, ip("1.1.1.1"));
    assert_eq!(kept.entries[0].manual.router, ip("10.0.2.2"));
    assert_eq!(kept.entries[0].routes.len(), 1);
    // Upper-case hex, tabs, comments, blank lines, no last newline.
    let kept = parse("# kept\n\n\tinterface 52:54:00:AB:cd:EF\taddress 10.0.2.50/24 # by hand\n   \n").unwrap();
    assert_eq!(kept.entries[0].mac, [0x52, 0x54, 0x00, 0xab, 0xcd, 0xef]);
    assert_eq!(kept.entries[0].line(), "interface 52:54:00:ab:cd:ef address 10.0.2.50/24");
    assert_eq!(parse("").unwrap(), Kept::default());
    assert_eq!(parse("# nothing\n").unwrap(), Kept::default());
}

#[test]
fn what_does_not_read_is_damage_with_its_line() {
    let damaged = [
        ("interface 52:54:00:12:34:56", 1),
        ("interface 52:54:00:12:34:56 address", 1),
        ("interface 52:54:00:12:34 address 10.0.2.50/24", 1),
        ("interface 52:54:00:12:34:56:78 address 10.0.2.50/24", 1),
        ("interface 52-54-00-12-34-56 address 10.0.2.50/24", 1),
        ("interface 5:54:00:12:34:56 address 10.0.2.50/24", 1),
        ("interface 52:54:00:12:34:5g address 10.0.2.50/24", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/31", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/0", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/024", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.050/24", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/+4", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.256/24", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 router", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 router 10.0.2.2 router 10.0.2.2", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 dns 1.1.1.1 dns 1.1.1.1", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 router ten", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 route 10.9.0.0", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 route 10.9.0.0/33", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 route 10.9.0.0/16 via", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 route 10.9.0.0/16 via 10.0.2.9 via 10.0.2.9", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 gateway 10.0.2.2", 1),
        ("interface 52:54:00:12:34:56 router 10.0.2.2 address 10.0.2.50/24", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 router\u{a0}10.0.2.2", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 router 10.0.2.2\u{a0}", 1),
        ("address 10.0.2.50/24", 1),
        ("Interface 52:54:00:12:34:56 address 10.0.2.50/24", 1),
        ("# fine\ngarbage", 2),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24\r\n", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24\ninterface 52:54:00:12:34:56 address 10.0.2.51/24", 2),
        ("# a\n\ninterface 52:54:00:12:34:56 address 10.0.2.50/24 \u{0}", 3),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 route 10.9.0.0/16 route 10.9.0.0/16 via 10.0.2.9", 1),
        ("interface 52:54:00:12:34:56 address 10.0.2.50/24 route 10.9.0.0/16\ninterface 52:54:00:12:34:57 address 10.0.3.50/24 route 10.9.0.0/16", 2),
    ];
    for (text, line) in damaged {
        match parse(text) {
            Err((at, _)) => assert_eq!(at, line, "{text:?}"),
            Ok(kept) => panic!("{text:?} read as {kept:?}"),
        }
    }
}

#[test]
fn limits_make_damage() {
    let routes: String = (0..ROUTES_MOST).map(|n| alloc::format!(" route 10.{n}.0.0/16")).collect();
    let line = alloc::format!("interface 52:54:00:12:34:56 address 192.168.0.5/24{routes}");
    assert_eq!(parse(&line).unwrap().entries[0].routes.len(), ROUTES_MOST);
    assert!(matches!(parse(&alloc::format!("{line} route 10.99.0.0/16")), Err((1, _))));
    let lines: String = (0..LINES_MOST).map(|n| alloc::format!("interface 52:54:00:12:34:{n:02x} address 10.0.{n}.5/24\n")).collect();
    assert_eq!(parse(&lines).unwrap().entries.len(), LINES_MOST);
    let more = alloc::format!("{lines}interface 52:54:00:12:35:00 address 10.0.99.5/24\n");
    assert_eq!(parse(&more).map_err(|(line, _)| line), Err(LINES_MOST + 1));
    // Past FILE_MOST, whatever it says: damaged, not read up to a cut.
    let long = alloc::format!("{}{}", "#".repeat(FILE_MOST), "\n");
    assert_eq!(parse(&long).map_err(|(line, _)| line), Err(1));
    assert!(parse(&"#".repeat(FILE_MOST)).is_ok());
}

#[test]
fn the_most_a_file_can_hold_is_within_its_limit() {
    // LINES_MOST lines of ROUTES_MOST routes, each with the longest
    // words: the text `Kept::text` writes still reads.
    let mut kept = Kept::default();
    for n in 0..LINES_MOST {
        let mac = [0x52, 0x54, 0xaa, 0xbb, 0xcc, n as u8];
        let routes = (0..ROUTES_MOST).map(|r| Route { network: Ipv4([200, 100 + n as u8, 200 - r as u8, 0]), prefix: 24, via: Ipv4([192, 168, 100, 200 + r as u8]) }).collect();
        kept.entries.push(Entry { mac, manual: Manual { address: Ipv4([192, 168, 100, 100 + n as u8]), prefix: 24, router: ip("192.168.100.254"), name_server: ip("255.255.255.254") }, routes });
    }
    let text = kept.text();
    assert!(text.len() <= FILE_MOST, "{}", text.len());
    assert_eq!(parse(&text).unwrap(), kept);
}

#[test]
fn a_line_that_reads_but_no_machine_can_have_is_invalid() {
    let invalid = |text: &str| parse(text).unwrap().entries[0].check();
    let line = |rest: &str| alloc::format!("interface 52:54:00:12:34:56 address {rest}");
    assert_eq!(invalid(&line("10.0.2.50/24 router 10.0.3.2")), Err(Invalid::Setting(Problem::RouterElsewhere)));
    assert_eq!(invalid(&line("10.0.2.50/24 router 10.0.2.50")), Err(Invalid::Setting(Problem::RouterIsThisMachine)));
    assert_eq!(invalid(&line("10.0.2.50/24 router 10.0.2.255")), Err(Invalid::Setting(Problem::RouterNotAMachine)));
    assert_eq!(invalid(&line("10.0.2.0/24")), Err(Invalid::Setting(Problem::NetworkAddress)));
    assert_eq!(invalid(&line("10.0.2.255/24")), Err(Invalid::Setting(Problem::BroadcastAddress)));
    assert!(matches!(invalid(&line("127.0.0.5/8")), Err(Invalid::Setting(Problem::Unusable(..)))));
    assert!(matches!(invalid(&line("224.0.0.5/24")), Err(Invalid::Setting(Problem::Unusable(..)))));
    assert_eq!(invalid(&line("10.0.2.50/24 dns 10.0.2.50")), Err(Invalid::Setting(Problem::NameServerNotAMachine)));
    assert!(matches!(invalid(&line("10.0.2.50/24 route 10.9.1.0/16")), Err(Invalid::RouteNetwork(_))));
    assert!(matches!(invalid(&line("10.0.2.50/24 route 10.9.0.0/16 via 10.0.3.9")), Err(Invalid::RouteRouter(_))));
    assert!(matches!(invalid(&line("10.0.2.50/24 route 10.9.0.0/16 via 10.0.2.50")), Err(Invalid::RouteRouter(_))));
    assert!(matches!(invalid(&line("10.0.2.50/24 route 10.9.0.0/16 via 10.0.2.0")), Err(Invalid::RouteRouter(_))));
    assert!(matches!(invalid(&line("10.0.2.50/24 route 10.9.0.0/16 via 10.0.2.255")), Err(Invalid::RouteRouter(_))));
    let mut twice = parse(&line("10.0.2.50/24 route 10.9.0.0/16")).unwrap().entries.remove(0);
    twice.routes.push(Route { network: ip("10.9.0.0"), prefix: 16, via: ip("10.0.2.9") });
    assert!(matches!(twice.check(), Err(Invalid::RouteTwice(_))));
    assert_eq!(invalid("interface 53:54:00:12:34:56 address 10.0.2.50/24"), Err(Invalid::NotACard));
    assert_eq!(invalid("interface 00:00:00:00:00:00 address 10.0.2.50/24"), Err(Invalid::NotACard));
    // A route straight out of the card, to a host; another network's
    // name server: fine.
    assert_eq!(invalid(&line("10.0.2.50/24 dns 8.8.8.8 route 10.9.9.9/32")), Ok(()));
    let mut many = parse(&line("10.0.2.50/24")).unwrap().entries.remove(0);
    many.routes = (0..=ROUTES_MOST).map(|n| Route { network: Ipv4([10, 9, n as u8, 0]), prefix: 24, via: Ipv4::NONE }).collect();
    assert_eq!(many.check(), Err(Invalid::TooManyRoutes));
    // Every refusal says something.
    for why in [Invalid::NotACard, Invalid::Tunnel, Invalid::TooManyRoutes, Invalid::AddressTwice(OTHER), Invalid::RouteTwice(Route { network: ip("10.9.0.0"), prefix: 16, via: Ipv4::NONE })] {
        assert!(!why.describe().is_empty());
    }
    assert_eq!(Invalid::AddressTwice(OTHER).describe(), "the address is kept for another card, 52:54:00:12:34:57");
}

#[test]
fn at_boot_an_invalid_line_is_skipped_and_the_rest_used() {
    let kept = parse("interface 52:54:00:12:34:56 address 10.0.2.50/24 router 10.0.3.2\ninterface 52:54:00:12:34:57 address 10.0.5.50/24\n").unwrap();
    assert!(matches!(usable_entry(&kept, MAC), Some(Err(Invalid::Setting(Problem::RouterElsewhere)))));
    assert_eq!(usable_entry(&kept, OTHER).unwrap().unwrap().manual.address, ip("10.0.5.50"));
    assert!(usable_entry(&kept, [2, 0, 0, 0, 0, 1]).is_none());
}

#[test]
fn set_remove_and_the_checks_at_save() {
    let mut kept = Kept::default();
    assert!(kept.set(entry(MAC, "10.0.2.50")));
    assert!(kept.set(entry(OTHER, "10.0.2.51")));
    assert_eq!(kept.check_all(), Ok(()));
    // In place, the order kept.
    assert!(kept.set(entry(MAC, "10.0.2.52")));
    assert_eq!(kept.entries[0].manual.address, ip("10.0.2.52"));
    assert_eq!(kept.entries.len(), 2);
    // One address for two cards: refused at save, the second named.
    assert!(kept.set(entry(OTHER, "10.0.2.52")));
    assert_eq!(kept.check_all(), Err((OTHER, Invalid::AddressTwice(MAC))));
    // A bad line refused at save.
    let mut bad = entry(OTHER, "10.0.2.53");
    bad.manual.router = ip("10.0.9.1");
    assert!(kept.set(bad));
    assert_eq!(kept.check_all(), Err((OTHER, Invalid::Setting(Problem::RouterElsewhere))));
    // A route kept for two cards: refused at save.
    let mut routed = entry(OTHER, "10.0.2.53");
    routed.routes.push(Route { network: ip("10.9.0.0"), prefix: 16, via: Ipv4::NONE });
    kept.entries[0].routes.push(Route { network: ip("10.9.0.0"), prefix: 16, via: ip("10.0.2.9") });
    assert!(kept.set(routed));
    assert!(matches!(kept.check_all(), Err((OTHER, Invalid::RouteOtherCard(_, MAC)))));
    kept.entries[0].routes.clear();
    assert!(kept.remove(OTHER));
    assert!(!kept.remove(OTHER));
    assert_eq!(kept.check_all(), Ok(()));
    // No more than LINES_MOST.
    let mut full = Kept::default();
    for n in 0..LINES_MOST {
        assert!(full.set(entry([2, 0, 0, 0, 0, n as u8], "10.0.2.50")));
    }
    assert!(!full.set(entry([2, 0, 0, 0, 1, 0], "10.0.2.50")));
    assert!(full.set(entry([2, 0, 0, 0, 0, 0], "10.0.2.60")), "in place of one there is room");
}

#[test]
fn macs_read_and_written() {
    assert_eq!(parse_mac("52:54:00:12:34:56"), Some(MAC));
    assert_eq!(parse_mac("FF:ff:00:00:00:01"), Some([0xff, 0xff, 0, 0, 0, 1]));
    for bad in ["", "52:54:00:12:34", "52:54:00:12:34:56:", ":52:54:00:12:34:56", "52:54:00:12:34:+5", "052:54:00:12:34:56", "52::54:00:12:34:56"] {
        assert_eq!(parse_mac(bad), None, "{bad}");
    }
    assert_eq!(mac_text(&[0xab, 0, 1, 2, 3, 0xff]), "ab:00:01:02:03:ff");
}

/// A small, fixed-seed generator for the fuzzing below.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn garbage_never_panics() {
    let mut dice = Dice(0x5eed_1234_abcd_0001);
    let words = ["interface", "address", "router", "dns", "route", "via", "52:54:00:12:34:56", "10.0.2.50/24", "10.0.2.2", "0.0.0.0/0", "#", "\t", " ", "\n", "/", ":", "255.255.255.255/32", "1.2.3", "ff:ff:ff:ff:ff:ff", "\u{a0}", "\r"];
    for _ in 0..50_000 {
        let mut text = String::new();
        for _ in 0..dice.below(24) {
            if dice.below(4) == 0 {
                // Raw bytes that are text.
                for _ in 0..dice.below(8) {
                    text.push(char::from_u32(dice.below(0x300) as u32).unwrap_or('?'));
                }
            } else {
                text.push_str(words[dice.below(words.len() as u64) as usize]);
                text.push(' ');
            }
        }
        if let Ok(kept) = parse(&text) {
            // Whatever reads, writes back to the same.
            assert_eq!(parse(&kept.text()).unwrap(), kept, "{text:?}");
            for entry in &kept.entries {
                let _ = entry.check().map_err(|why| why.describe());
            }
            let _ = kept.check_all();
        }
    }
}

#[test]
fn fuzzed_valid_files_read_back_equal() {
    let mut dice = Dice(0x0dd_ba11_cafe_f00d);
    for _ in 0..20_000 {
        let mut kept = Kept::default();
        for n in 0..dice.below(LINES_MOST as u64 + 1) {
            let prefix = 1 + dice.below(PREFIX_MOST as u64) as u8;
            let address = Ipv4::from_u32(dice.next() as u32);
            // (Each network once in the file: one named twice is damage.)
            let mut routes: Vec<Route> = Vec::new();
            for _ in 0..dice.below(ROUTES_MOST as u64 + 1) {
                let prefix = 1 + dice.below(32) as u8;
                let route = Route { network: Ipv4::from_u32(dice.next() as u32 & Ipv4::mask(prefix)), prefix, via: if dice.below(2) == 0 { Ipv4::NONE } else { Ipv4::from_u32(dice.next() as u32) } };
                let same = |there: &Route| there.network == route.network && there.prefix == route.prefix;
                if !routes.iter().any(same) && !kept.entries.iter().any(|entry: &Entry| entry.routes.iter().any(same)) {
                    routes.push(route);
                }
            }
            let maybe = |dice: &mut Dice| if dice.below(2) == 0 { Ipv4::NONE } else { Ipv4::from_u32(dice.next() as u32) };
            let manual = Manual { address, prefix, router: maybe(&mut dice), name_server: maybe(&mut dice) };
            kept.entries.push(Entry { mac: [2, 0, 0, 0, (n >> 8) as u8, n as u8], manual, routes });
        }
        let text = kept.text();
        let back = parse(&text).unwrap_or_else(|why| panic!("{why:?}: {text}"));
        assert_eq!(back, kept);
        // And `check` agrees whatever was made (it does not panic, and a
        // setting Manual::check refuses is refused here too).
        for entry in &kept.entries {
            if entry.manual.check().is_err() {
                assert!(entry.check().is_err());
            }
        }
        let _ = back.check_all();
    }
}

#[test]
fn the_hold_record_reads_back_and_only_a_good_one() {
    let manual = entry(MAC, "10.0.2.50").manual;
    let bytes = hold_bytes(MAC, &Held::Manual(manual));
    assert_eq!(bytes.len(), HOLD_SIZE);
    assert_eq!(from_hold(&bytes), Some((MAC, Held::Manual(manual))));
    assert_eq!(from_hold(&hold_bytes(OTHER, &Held::Dhcp)), Some((OTHER, Held::Dhcp)));
    assert_eq!(from_hold(&bytes[..HOLD_SIZE - 1]), None);
    let mut longer = bytes.to_vec();
    longer.push(0);
    assert_eq!(from_hold(&longer), None);
    // A setting no machine can have is not taken back, nor a mode but 0
    // or 1, nor DHCP's with a setting after it.
    let mut bad = bytes;
    bad[11] = 31;
    assert_eq!(from_hold(&bad), None);
    bad = bytes;
    bad[12..16].copy_from_slice(&[10, 9, 9, 9]);
    assert_eq!(from_hold(&bad), None, "the router off the network");
    bad = bytes;
    bad[0] = 2;
    assert_eq!(from_hold(&bad), None);
    bad = bytes;
    bad[0] = 0;
    assert_eq!(from_hold(&bad), None);
    let mut dice = Dice(7);
    for _ in 0..20_000 {
        let junk: Vec<u8> = (0..dice.below(24)).map(|_| dice.next() as u8).collect();
        if let Some((_, Held::Manual(manual))) = from_hold(&junk) {
            assert_eq!(manual.check(), Ok(()));
        }
    }
}

#[test]
fn the_reading_tries_again_is_ready_once_read_and_gives_up() {
    let mut reading = Reading::start(1000);
    assert!(!reading.ready());
    assert_eq!(reading.next(), Some(1000));
    assert_eq!(reading.due(1000), Due::Try);
    // The file service not answering: tried again AGAIN later.
    reading.tried(false, 1000);
    assert_eq!(reading.due(1000 + AGAIN - 1), Due::Nothing);
    assert_eq!(reading.next(), Some(1000 + AGAIN));
    assert_eq!(reading.due(1000 + AGAIN), Due::Try);
    reading.tried(false, 1000 + AGAIN);
    // A change asked meanwhile: the file tried at once, the change still
    // refused until it is read.
    reading.now(1000 + AGAIN + 5);
    assert_eq!(reading.due(1000 + AGAIN + 5), Due::Try);
    assert!(!reading.ready());
    // A late read: ready from now on, nothing due any more.
    reading.tried(true, 1000 + AGAIN + 5);
    assert_eq!(reading, Reading::Read);
    assert!(reading.ready());
    assert_eq!(reading.due(u64::MAX), Due::Nothing);
    assert_eq!(reading.next(), None);
    reading.now(5);
    reading.tried(false, 5);
    assert_eq!(reading, Reading::Read, "nothing undoes a read");
    // Never answered: given up at GIVE_UP, said once, and ready.
    let mut never = Reading::start(0);
    let mut at = 0;
    while at < GIVE_UP {
        if never.due(at) == Due::Try {
            never.tried(false, at);
        }
        assert!(!never.ready());
        at += 1000;
    }
    assert_eq!(never.next(), Some(GIVE_UP));
    assert_eq!(never.due(GIVE_UP), Due::GiveUp);
    assert_eq!(never.due(GIVE_UP + 1), Due::Nothing);
    assert!(never.ready());
    never.tried(true, GIVE_UP + 2);
    assert_eq!(never, Reading::GivenUp);
}

#[test]
fn keeping_a_card_in_place_out_and_with_a_route_moved() {
    let mut kept = Kept::default();
    let mut a = entry(MAC, "10.0.2.50");
    a.routes.push(Route { network: ip("10.77.0.0"), prefix: 16, via: ip("10.0.2.9") });
    assert_eq!(kept.keep_card(MAC, Some(a.clone())), Ok(Change { had: false, moved: Vec::new() }));
    let b_mac = [2, 0, 0, 0, 0, 9];
    let mut b = entry(b_mac, "10.0.3.50");
    b.manual.router = ip("10.0.3.2");
    b.manual.name_server = Ipv4::NONE;
    // The route moved live to card B: it leaves A's line (R1), and the
    // file written reads.
    b.routes.push(Route { network: ip("10.77.0.0"), prefix: 16, via: Ipv4::NONE });
    let change = kept.keep_card(b_mac, Some(b.clone())).unwrap();
    assert_eq!(change.moved, alloc::vec![(a.routes[0], MAC)]);
    assert!(kept.find(MAC).unwrap().routes.is_empty());
    assert_eq!(kept.find(b_mac).unwrap().routes.len(), 1);
    assert_eq!(parse(&kept.text()).unwrap(), kept);
    // In place: A kept again stays first.
    let mut a2 = entry(MAC, "10.0.2.60");
    a2.routes.clear();
    assert!(kept.keep_card(MAC, Some(a2)).unwrap().had);
    assert_eq!(kept.entries[0].manual.address, ip("10.0.2.60"));
    // DHCP's: its line goes; again, nothing had.
    assert!(kept.keep_card(MAC, None).unwrap().had);
    assert!(!kept.keep_card(MAC, None).unwrap().had);
    assert_eq!(kept.entries.len(), 1);
    // Refused, nothing changed: an invalid line, another card's address.
    let before = kept.clone();
    let mut bad = entry(MAC, "10.0.2.50");
    bad.manual.router = ip("10.9.9.9");
    assert_eq!(kept.keep_card(MAC, Some(bad)), Err(Refusal::Invalid(Invalid::Setting(Problem::RouterElsewhere))));
    let mut same = entry(MAC, "10.0.3.50");
    same.manual.router = Ipv4::NONE;
    assert_eq!(kept.keep_card(MAC, Some(same)), Err(Refusal::Invalid(Invalid::AddressTwice(b_mac))));
    assert_eq!(kept, before);
    // Another card's line edited into an invalid one: kept as it is, and
    // does not keep this card from being kept.
    let mut hand = bare([2, 0, 0, 0, 0, 7], "10.0.4.50");
    hand.manual.router = ip("10.0.9.1");
    kept.entries.push(hand);
    assert!(kept.keep_card(MAC, Some(entry(MAC, "10.0.2.70"))).is_ok());
    assert_eq!(kept.entries.len(), 3);
    // Full.
    let mut full = Kept::default();
    for n in 0..LINES_MOST {
        full.keep_card([2, 0, 0, 0, 1, n as u8], Some(bare([2, 0, 0, 0, 1, n as u8], &alloc::format!("10.0.{n}.5")))).unwrap();
    }
    assert_eq!(full.keep_card(MAC, Some(bare(MAC, "10.1.0.5"))), Err(Refusal::Full));
    assert!(full.keep_card([2, 0, 0, 0, 1, 0], Some(bare([2, 0, 0, 0, 1, 0], "10.1.0.5"))).is_ok(), "in its place there is room");
    assert!(!Refusal::Full.describe().is_empty());
}

/// The WireGuard tunnel's card (mak-hand-1): its address is its
/// configuration's, so a line for it - written by hand, or left from
/// before the refusal - is not usable, and keeping one is refused
/// while any other card's line is kept as before.
#[test]
fn the_tunnels_card_is_never_kept() {
    let tunnel = "interface 02:77:67:00:00:01 address 10.99.0.2/24 router 10.99.0.1 dns 10.99.0.1\n";
    let kept = parse(&alloc::format!("{tunnel}interface 52:54:00:12:34:56 address 10.0.2.50/24 router 10.0.2.2 dns 10.0.2.3\n")).unwrap();
    assert_eq!(kept.entries[0].mac, TUNNEL);
    assert_eq!(usable_entry(&kept, TUNNEL), Some(Err(Invalid::Tunnel)));
    assert!(matches!(usable_entry(&kept, MAC), Some(Ok(_))));
    let mut kept = parse("").unwrap();
    let line = Entry { mac: TUNNEL, ..entry(MAC, "10.99.0.2") };
    assert_eq!(kept.keep_card(TUNNEL, Some(line)), Err(Refusal::Invalid(Invalid::Tunnel)));
    assert!(kept.entries.is_empty());
    assert!(kept.keep_card(MAC, Some(entry(MAC, "10.0.2.50"))).is_ok());
    assert_eq!(Invalid::Tunnel.describe(), "the WireGuard tunnel's address is its configuration's (wg import): not kept here");
}
