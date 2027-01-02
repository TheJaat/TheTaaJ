use super::*;

/// wlan's scan answer, as `line` in user/src/bin/wlan.rs writes it for
/// the simulated radio (wifi-test.sh's lines), with a name of blanks and
/// an Enterprise network.
const SCAN: &str = "4 networks found\n\
TheTaaJ-open                     02:54:61:61:4a:a1  channel  1   -54 dBm  open  NOT ENCRYPTED: anyone nearby can read what is sent\n\
TheTaaJ-sim                      02:54:61:61:4a:a0  channel  6   -42 dBm  WPA2-Personal\n\
TheTaaJ-sim3                     02:54:61:61:4a:a3  channel 11   -48 dBm  WPA3-Personal\n\
Cafe on the corner               02:54:61:61:4a:b0  channel 11   -70 dBm  WPA2/WPA3-Personal\n\
TheTaaJ-eap                      02:54:61:61:4a:a5  channel  9   -50 dBm  WPA2-Enterprise\n\
odd?name                         02:54:61:61:4a:b1  channel  3   -80 dBm  WPA2-Personal\n\
a line that is not one\n\
                                 02:54:61:61:4a:b2  channel  3   -80 dBm  WPA2-Personal\n\
late                             02:54:61:61:4a:b3  channel  3   loud dBm  WPA2-Personal\n\
short                            02:54:61:61:4a:b4  channel\n";

#[test]
fn a_scan_is_read_back_a_network_a_line() {
    let found = scanned(SCAN);
    let names: std::vec::Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    // The strongest first; -80 twice kept in the order heard.
    assert_eq!(names, ["TheTaaJ-sim", "TheTaaJ-sim3", "TheTaaJ-eap", "TheTaaJ-open", "Cafe on the corner", "odd?name"]);
    assert_eq!(found[3], Found { name: "TheTaaJ-open".into(), signal: -54, security: "open".into(), open: true });
    assert_eq!(found[0].row(), "TheTaaJ-sim  -42 dBm  WPA2-Personal");
    assert_eq!(found[3].row(), "TheTaaJ-open  -54 dBm  open, not encrypted");
    assert_eq!(found[4].security, "WPA2/WPA3-Personal");
    let joinable: std::vec::Vec<bool> = found.iter().map(Found::joinable).collect();
    assert_eq!(joinable, [true, true, false, true, true, false]);
    assert!(scanned("").is_empty());
    assert!(scanned("0 networks found\n").is_empty());
}

#[test]
fn addresses_are_told_from_words() {
    assert!(is_mac("02:54:61:61:4a:a1"));
    assert!(!is_mac("02:54:61:61:4a"));
    assert!(!is_mac("02-54-61-61-4a-a1"));
    assert!(!is_mac("02:54:61:61:4a:g1"));
}

#[test]
fn the_networks_kept_are_read_back() {
    let (first, names) = kept("2 networks kept this run; the file waits for the keyring to be unlocked\nTheTaaJ-sim3\nTheTaaJ-open (open: not encrypted)\n");
    assert_eq!(first, "2 networks kept this run; the file waits for the keyring to be unlocked");
    assert_eq!(names, [(String::from("TheTaaJ-sim3"), false), (String::from("TheTaaJ-open"), true)]);
    assert_eq!(kept("0 networks kept\n"), (String::from("0 networks kept"), std::vec::Vec::new()));
    assert_eq!(kept(""), (String::new(), std::vec::Vec::new()));
}

#[test]
fn passphrases_are_wpa2_s() {
    assert!(passphrase_ok("taaj-wifi-test"));
    assert!(passphrase_ok("12345678"));
    assert!(passphrase_ok(&"x".repeat(63)));
    assert!(!passphrase_ok("1234567"));
    assert!(!passphrase_ok(&"x".repeat(64)));
    assert!(!passphrase_ok("tab\there!"));
    assert!(!passphrase_ok("grüße-grüße"));
}

#[test]
fn rules_read_as_netfilter_s() {
    assert_eq!(rule(Ipv4::NONE, 0, 0, 0), "from anywhere");
    assert_eq!(rule(Ipv4([10, 9, 9, 0]), 24, 17, 53), "from 10.9.9.0/24 udp to port 53");
    assert_eq!(rule(Ipv4([10, 0, 2, 2]), 32, 6, 22), "from 10.0.2.2/32 tcp to port 22");
    assert_eq!(rule(Ipv4::NONE, 0, 1, 0), "from anywhere icmp");
    assert_eq!(rule(Ipv4::NONE, 0, 47, 0), "from anywhere protocol 47");
    assert_eq!(rule(Ipv4::NONE, 0, 0, 8080), "from anywhere to port 8080");
}

#[test]
fn what_the_page_may_do_is_what_it_was_given() {
    let admin = Rights { net: true, admin: true, wifi: true };
    assert!(admin.changes());
    assert_eq!(admin.read_only(), None);
    assert_eq!(admin.no_wifi(), None);
    // A user's session (K108): "net" alone - it looks, and is told why
    // it cannot change anything.
    let user = Rights { net: true, admin: false, wifi: false };
    assert!(!user.changes());
    assert_eq!(user.read_only(), Some("Read-only: only an administrator can change the network"));
    assert_eq!(user.no_wifi(), Some("Wi-Fi is an administrator's to change"));
    // An administrator's on a machine without Wi-Fi.
    assert_eq!(Rights { wifi: false, ..admin }.no_wifi(), Some("No Wi-Fi on this machine"));
    // net.admin alone, no "net": nothing to ask.
    let nothing = Rights { net: false, admin: true, wifi: false };
    assert!(!nothing.changes());
    assert_eq!(nothing.read_only(), Some("No network service for this program"));
}

fn wired() -> Shown {
    Shown {
        number: 0,
        card: Card::Wired,
        up: true,
        address: Ipv4([10, 0, 2, 15]),
        prefix: 24,
        router: Ipv4([10, 0, 2, 2]),
        manual: false,
        name_server: Ipv4([10, 0, 2, 3]),
        lease: Some((Ipv4([10, 0, 2, 2]), 86400)),
        trial_left: 0,
    }
}

#[test]
fn an_interface_is_a_row_and_three_lines() {
    assert_eq!(wired().row(), "0 wired, up: 10.0.2.15/24 (DHCP)");
    assert_eq!(wired().details(), ["Router: 10.0.2.2", "DNS: 10.0.2.3", "DHCP lease from 10.0.2.2, for 24 h"]);
    let manual = Shown { manual: true, lease: None, trial_left: 12, address: Ipv4([10, 0, 2, 50]), ..wired() };
    assert_eq!(manual.row(), "0 wired, up: 10.0.2.50/24 (manual)");
    assert_eq!(manual.details()[2], "Set by hand; on trial, going back in 12 s unless kept");
    let usb = Shown { number: 2, card: Card::Usb, ..wired() };
    assert_eq!(usb.row(), "2 USB, up: 10.0.2.15/24 (DHCP)");
    let wifi = Shown { number: 1, card: Card::Wifi, up: false, address: Ipv4::NONE, prefix: 0, router: Ipv4::NONE, name_server: Ipv4::NONE, lease: None, ..wired() };
    assert_eq!(wifi.row(), "1 Wi-Fi, down: no address (DHCP)");
    assert_eq!(wifi.details(), ["Router: none", "DNS: none", "DHCP: no lease (no server answered)"]);
}

#[test]
fn leases_are_said_in_the_largest_whole_unit() {
    assert_eq!(duration(86400), "24 h");
    assert_eq!(duration(3600), "1 h");
    assert_eq!(duration(5400), "90 min");
    assert_eq!(duration(60), "1 min");
    assert_eq!(duration(90), "90 s");
    assert_eq!(duration(0), "0 s");
    assert_eq!(trial_text(20), "going back in 20 s unless kept");
}
