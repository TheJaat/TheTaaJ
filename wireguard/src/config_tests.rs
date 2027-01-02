//! The configuration reader: what wg-quick's files hold is taken, what
//! they may hold but is not done here is refused by line and key, and no
//! error shows a value.

use super::*;
use alloc::format;

fn key(byte: u8) -> String {
    key_to_base64(&[byte; KEY])
}

fn good() -> String {
    format!(
        "# a comment\n[Interface]\nPrivateKey = {}\nListenPort = 51820\nAddress = 10.99.0.2/24\nDNS = 10.99.0.1, example.org\n\n[Peer]  # the server\nPublicKey = {}\nPresharedKey = {}\nAllowedIPs = 0.0.0.0/0, 10.98.0.0/16\nEndpoint = 192.0.2.1:51820\nPersistentKeepalive = 25\n",
        key(1),
        key(2),
        key(3)
    )
}

#[test]
fn base64_keys_round_trip_and_are_canonical() {
    for byte in [0u8, 1, 0x7f, 0xff] {
        let mut k = [byte; KEY];
        k[31] = 0x5a;
        assert_eq!(key_from_base64(&key_to_base64(&k)), Some(k));
    }
    // RFC 4648's test string, padded to 32 bytes of 'f'.
    assert_eq!(key_to_base64(&[b'f'; 32]), "ZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmY=");
    let good = key_to_base64(&[9; 32]);
    assert!(key_from_base64(&good[..43]).is_none(), "no padding");
    assert!(key_from_base64(&format!("{good}=")).is_none(), "too long");
    let mut odd: Vec<u8> = good.into_bytes();
    // The last character's two unused bits set: not canonical.
    odd[42] = b'B';
    assert!(key_from_base64(core::str::from_utf8(&odd).unwrap()).is_none());
    odd[42] = b'*';
    assert!(key_from_base64(core::str::from_utf8(&odd).unwrap()).is_none());
}

#[test]
fn a_wg_quick_file_is_read() {
    let config = Config::parse(&good(), Mode::Import).unwrap();
    assert_eq!(config.private, Some(crate::primitives::clamp([1; KEY])));
    assert_eq!(config.listen_port, Some(51820));
    assert_eq!(config.addresses, vec![Network { address: Address::V4([10, 99, 0, 2]), prefix: 24 }]);
    assert_eq!(config.dns, vec!["10.99.0.1".to_string(), "example.org".to_string()]);
    assert_eq!(config.warnings, vec![WARN_DNS]);
    let peer = &config.peers[0];
    assert_eq!(peer.public, [2; KEY]);
    assert_eq!(peer.preshared, Some([3; KEY]));
    assert_eq!(peer.allowed, vec![Network::new(Address::V4([0; 4]), 0).unwrap(), Network::new(Address::V4([10, 98, 0, 0]), 16).unwrap()]);
    assert_eq!(peer.endpoint, Some(Where::At(Endpoint { address: Address::V4([192, 0, 2, 1]), port: 51820 })));
    assert_eq!(peer.keepalive, 25);
    // Case of keys and sections, CRLF, and spaces do not matter.
    let loose = good().replace("PrivateKey", "privatekey").replace("[Peer]", "[ peer ]").replace('\n', "\r\n");
    assert_eq!(Config::parse(&loose, Mode::Import).unwrap(), config);
}

#[test]
fn stored_text_holds_no_secret_and_reads_back() {
    let config = Config::parse(&good(), Mode::Import).unwrap();
    let text = config.stored_text();
    assert!(!text.contains(&key(1)) && !text.contains(&key(3)), "{text}");
    assert!(text.contains("PresharedKey = (sealed)"));
    assert!(Config::parse(&text, Mode::Import).is_err(), "not importable as it is: no PrivateKey");
    let mut back = Config::parse(&text, Mode::Stored).unwrap();
    assert!(back.put_secrets(&config.secrets()));
    assert_eq!(back.private, config.private);
    assert_eq!(back.peers, config.peers);
    assert!(!back.put_secrets(&[0; 32]), "the wrong length");
    // (sealed) only in a stored file.
    assert!(Config::parse(&text.replace("[Interface]\n", &format!("[Interface]\nPrivateKey = {}\n", key(1))), Mode::Import).is_err());
}

#[test]
fn refused_with_line_and_key_never_the_value() {
    let secret = key(0x77);
    let cases: &[(&str, usize, Option<&str>)] = &[
        ("PostUp = iptables -A FORWARD", 3, Some("PostUp")),
        ("PreDown = rm -rf /", 3, Some("PreDown")),
        ("Table = off", 3, Some("Table")),
        ("FwMark = 0x1", 3, Some("FwMark")),
        ("SaveConfig = true", 3, Some("SaveConfig")),
        ("Frobnicate = 1", 3, Some("Frobnicate")),
        ("ListenPort = 51820", 4, Some("ListenPort")),
        ("ListenPort = 65536", 3, Some("ListenPort")),
        ("MTU = 100", 3, Some("MTU")),
        ("Address = 10.0.0.1/33", 3, Some("Address")),
        ("Address = 10.0.0.01/24", 3, Some("Address")),
        ("Address = 10.0.0/24", 3, Some("Address")),
        ("no equals sign", 3, None),
    ];
    for (line, at, name) in cases {
        let text = format!("[Interface]\nPrivateKey = {secret}\n{line}\nListenPort = 1\n");
        let error = Config::parse(&text, Mode::Import).unwrap_err();
        assert_eq!((error.line, error.key.as_deref()), (*at, *name), "{line}: {error}");
        assert!(!format!("{error}").contains(&secret[..10]));
    }
    // A bad key's text is never in the error.
    let text = format!("[Interface]\nPrivateKey = {}x\n", &secret[..43]);
    let error = Config::parse(&text, Mode::Import).unwrap_err();
    assert!(!format!("{error}").contains(&secret[..20]), "{error}");
    let peer_cases: &[(&str, &str)] = &[
        ("PublicKey = AAAA", "PublicKey"),
        ("Endpoint = 192.0.2.1", "Endpoint"),
        ("Endpoint = 192.0.2.1:99999", "Endpoint"),
        ("Endpoint = [::1:51820", "Endpoint"),
        ("AllowedIPs = 10.0.0.0/8, nonsense", "AllowedIPs"),
        ("AllowedIPs = ::/129", "AllowedIPs"),
        ("PersistentKeepalive = -1", "PersistentKeepalive"),
        ("PrivateKey = x", "PrivateKey"),
    ];
    for (line, name) in peer_cases {
        let text = format!("[Interface]\nPrivateKey = {secret}\n[Peer]\nPublicKey = {}\n{line}\n", key(2));
        let error = Config::parse(&text, Mode::Import).unwrap_err();
        assert_eq!((error.line, error.key.as_deref()), (5, Some(*name)), "{line}: {error}");
    }
}

#[test]
fn whole_file_rules() {
    let private = format!("PrivateKey = {}", key(1));
    let bad: &[String] = &[
        String::new(),
        format!("{private}\n"),
        "[Interface]\n".into(),
        format!("[Interface]\n{private}\n[Interface]\n"),
        format!("[Interface]\n{private}\n[Peer]\nEndpoint = 192.0.2.1:1\n"),
        format!("[Interface]\n{private}\n[Peer]\n[Peer]\nPublicKey = {}\n", key(2)),
        format!("[Interface]\n{private}\n[Peer]\nPublicKey = {}\n[Peer]\nPublicKey = {}\n", key(2), key(2)),
        format!("[Interface]\n{private}\n[Peer]\nPublicKey = {}\nPublicKey = {}\n", key(2), key(3)),
        format!("[Interface]\n{private}\n[Peer]\nPublicKey = {}\n", key_to_base64(&crate::primitives::public(&crate::primitives::clamp([1; 32])))),
        format!("[Interface]\n{private}\n[Nope]\n"),
        format!("[Interface\n{private}\n"),
    ];
    for text in bad {
        assert!(Config::parse(text, Mode::Import).is_err(), "{text}");
    }
    // Limits.
    let mut many = format!("[Interface]\n{private}\n");
    for n in 0..=PEERS_MAX {
        let mut k = [0u8; 32];
        k[..8].copy_from_slice(&(n as u64 + 100).to_le_bytes());
        many += &format!("[Peer]\nPublicKey = {}\n", key_to_base64(&k));
    }
    assert!(Config::parse(&many, Mode::Import).is_err());
    assert!(Config::parse(&"#".repeat(TEXT_MAX + 1), Mode::Import).is_err());
}

#[test]
fn addresses_of_both_families() {
    for (text, want) in [
        ("::", [0u8; 16]),
        ("::1", { let mut a = [0u8; 16]; a[15] = 1; a }),
        ("fd00::1:2", { let mut a = [0u8; 16]; a[0] = 0xfd; a[13] = 1; a[15] = 2; a }),
        ("1:2:3:4:5:6:7:8", [0, 1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0, 7, 0, 8]),
        ("::ffff:192.0.2.1", [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 192, 0, 2, 1]),
    ] {
        assert_eq!(ipv6(text), Some(want), "{text}");
        assert_eq!(ipv6(&address_text(&Address::V6(want))), Some(want));
    }
    for bad in ["", ":", ":::", "1::2::3", "1:2:3:4:5:6:7:8:9", "1:2:3:4:5:6:7", "12345::", "g::", "::1.2.3", "1:2:3:4:5:6:7::8:9"] {
        assert_eq!(ipv6(bad), None, "{bad}");
    }
    assert_eq!(address_text(&Address::V6([0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1])), "2001:db8::1");
    assert_eq!(endpoint("[2001:db8::1]:51820"), Some(Where::At(Endpoint { address: Address::V6(ipv6("2001:db8::1").unwrap()), port: 51820 })));
    assert_eq!(endpoint("vpn.Example.org:443"), Some(Where::Name("vpn.example.org".into(), 443)));
    assert_eq!(endpoint("1.2.3:4"), None, "digits alone are not a name");
    assert_eq!(endpoint("bad_name:1"), None);
    let config = Config::parse(&format!("[Interface]\nPrivateKey = {}\nAddress = fd00::2/64, 10.0.0.2\n", key(1)), Mode::Import).unwrap();
    assert_eq!(config.warnings, vec![WARN_V6_ADDRESS]);
    assert_eq!(config.addresses[1], Network { address: Address::V4([10, 0, 0, 2]), prefix: 32 });
    // The address as written, not masked.
    assert_eq!(config.addresses[0].address, Address::V6(ipv6("fd00::2").unwrap()));
}

/// Random changes to a good file never panic, and an error never shows a
/// key. (The fuzz target `wireguard_config` runs this longer.)
#[test]
fn nothing_panics() {
    let base = good().into_bytes();
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..20_000 {
        let mut text = base.clone();
        for _ in 0..(next() % 8) {
            if text.is_empty() {
                break;
            }
            let at = (next() as usize) % text.len();
            match next() % 4 {
                0 => text[at] = next() as u8,
                1 => {
                    text.remove(at);
                }
                2 => text.insert(at, b"=[]#:/,.\n "[(next() % 10) as usize]),
                _ => text.insert(at, next() as u8),
            }
        }
        if let Ok(text) = core::str::from_utf8(&text) {
            for mode in [Mode::Import, Mode::Stored] {
                if let Err(error) = Config::parse(text, mode) {
                    let shown = format!("{error}");
                    assert!(!shown.contains(&key(1)[..16]) && !shown.contains(&key(3)[..16]));
                }
            }
        }
    }
}

#[test]
fn debug_shows_no_secret() {
    let config = Config::parse(&good(), Mode::Import).unwrap();
    let shown = format!("{config:?}");
    assert!(shown.contains("(hidden)"));
    assert!(!shown.contains(&key_to_base64(config.private.as_ref().unwrap())));
    for peer in &config.peers {
        if let Some(psk) = &peer.preshared {
            assert!(!shown.contains(&key_to_base64(psk)));
        }
    }
    assert!(config.peers.iter().any(|peer| peer.preshared.is_some()), "the file has a preshared key to hide");
}

/// The branch-free base64 (code review, finding 4) against the alphabet,
/// at every byte.
#[test]
fn base64_by_arithmetic_is_the_alphabet() {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for c in 0..=255u8 {
        let want = ALPHABET.iter().position(|&a| a == c).map_or(-1, |v| v as i32);
        assert_eq!(base64_value(c), want, "{c}");
    }
    for v in 0..64u32 {
        assert_eq!(base64_character(v), char::from(ALPHABET[v as usize]), "{v}");
    }
}
