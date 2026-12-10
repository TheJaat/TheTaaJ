//! Names this machine knows without asking anyone: `/etc/hosts`, and
//! `localhost`.
//!
//! The file's form is the one every Unix has:
//!
//! ```text
//! # comment
//! 127.0.0.1   localhost
//! ::1         localhost ip6-localhost
//! 10.0.2.2    host gateway      # names after the address: aliases
//! ```
//!
//! An address, then one or more names, separated by spaces or tabs;
//! from `#` to the end of the line, nothing. A line whose first word is
//! not an address (IPv4 or IPv6), or that has no name, is skipped - the
//! rest of the file still counts. Names are matched with case ignored,
//! and a name asked for with a dot at the end ("host.") is the name
//! without it. Every line that names it counts, in the file's order.
//!
//! Only the parsing is here, tested on the host; reading the file, and
//! looking again when it changes, is `taaj::net::hosts`.

use alloc::vec::Vec;

use crate::{Ip, Ipv4, Ipv6};

/// Where the file is.
pub const PATH: &str = "/etc/hosts";

/// What `localhost` is when the file does not say: both loopbacks,
/// IPv4's first.
pub const LOCALHOST: [Ip; 2] = [Ip::V4(Ipv4([127, 0, 0, 1])), Ip::V6(Ipv6::LOOPBACK)];

/// The name as it is compared: without a dot at the end.
fn bare(name: &str) -> &str {
    name.strip_suffix('.').unwrap_or(name)
}

/// Whether `name` is `localhost` (any case, a dot at the end or not).
pub fn is_localhost(name: &str) -> bool {
    bare(name).eq_ignore_ascii_case("localhost")
}

/// Each line's address and names, the lines that are not one skipped.
pub fn entries(text: &str) -> impl Iterator<Item = (Ip, core::str::SplitAsciiWhitespace<'_>)> {
    text.lines().filter_map(|line| {
        let line = line.split_once('#').map_or(line, |(before, _)| before);
        let mut words = line.split_ascii_whitespace();
        let address = Ip::parse(words.next()?)?;
        // At least one name.
        words.clone().next()?;
        Some((address, words))
    })
}

/// The addresses the file `text` gives `name`, in its order, each once.
/// Empty if it names it nowhere (or `name` is empty).
pub fn lookup(text: &str, name: &str) -> Vec<Ip> {
    let name = bare(name);
    let mut found: Vec<Ip> = Vec::new();
    if name.is_empty() {
        return found;
    }
    for (address, mut names) in entries(text) {
        if names.any(|one| bare(one).eq_ignore_ascii_case(name)) && !found.contains(&address) {
            found.push(address);
        }
    }
    found
}

/// The name the file gives `address`: the first name on the first line
/// with that address (its canonical name - the rest are aliases). None
/// if no line has it.
pub fn name_of(text: &str, address: Ip) -> Option<&str> {
    entries(text).find(|(at, _)| *at == address).and_then(|(_, mut names)| names.next())
}

/// As `name_of`, and `localhost` for a loopback address the file does
/// not name (127.0.0.0/8, ::1).
pub fn name_or_localhost(found: Option<alloc::string::String>, address: Ip) -> Option<alloc::string::String> {
    let loopback = match address {
        Ip::V4(v4) => v4.0[0] == 127,
        Ip::V6(v6) => v6 == Ipv6::LOOPBACK,
    };
    found.or_else(|| loopback.then(|| alloc::string::String::from("localhost")))
}

/// What the machine knows of `name` without the network: the file's
/// addresses for it if it names it; else, for `localhost`, both
/// loopbacks. Empty: ask a name server.
pub fn known(text: Option<&str>, name: &str) -> Vec<Ip> {
    or_localhost(text.map(|text| lookup(text, name)).unwrap_or_default(), name)
}

/// `found`, what the file gives `name` - or, if it gives nothing and
/// `name` is `localhost`, both loopbacks.
pub fn or_localhost(found: Vec<Ip>, name: &str) -> Vec<Ip> {
    if found.is_empty() && is_localhost(name) {
        return LOCALHOST.to_vec();
    }
    found
}

/// The most addresses one answer to the network service's HOSTS carries.
pub const ANSWER_MAX: usize = 16;

/// Addresses as the network service's HOSTS answer carries them: 16
/// bytes each, an IPv4 one as ::ffff:a.b.c.d; ANSWER_MAX at most, the
/// rest left out.
pub fn encode(addresses: &[Ip], out: &mut Vec<u8>) {
    for address in addresses.iter().take(ANSWER_MAX) {
        out.extend_from_slice(&address.to_ipv6().0);
    }
}

/// The addresses in a HOSTS answer's bytes; None if they are not whole
/// addresses, or more than ANSWER_MAX.
pub fn decode(bytes: &[u8]) -> Option<Vec<Ip>> {
    if bytes.len() % 16 != 0 || bytes.len() / 16 > ANSWER_MAX {
        return None;
    }
    Some(bytes.chunks_exact(16).map(|chunk| Ip::from_ipv6(Ipv6(chunk.try_into().unwrap_or([0; 16])))).collect())
}

/// The file put on a disk that has none (tools/put-hosts.sh).
pub const DEFAULT: &str = include_str!("../../tools/hosts.default");

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;
    use alloc::vec;

    fn v4(a: u8, b: u8, c: u8, d: u8) -> Ip {
        Ip::V4(Ipv4([a, b, c, d]))
    }

    #[test]
    fn an_address_then_names_and_aliases() {
        let text = "10.0.2.2   gateway  host.example   host\n192.168.1.5\tprinter\n";
        assert_eq!(lookup(text, "gateway"), vec![v4(10, 0, 2, 2)]);
        assert_eq!(lookup(text, "host"), vec![v4(10, 0, 2, 2)], "an alias");
        assert_eq!(lookup(text, "host.example"), vec![v4(10, 0, 2, 2)]);
        assert_eq!(lookup(text, "printer"), vec![v4(192, 168, 1, 5)], "a tab between");
        assert!(lookup(text, "nobody").is_empty());
        assert!(lookup(text, "10.0.2.2").is_empty(), "the address is not a name");
        assert!(lookup(text, "").is_empty());
    }

    #[test]
    fn case_and_a_dot_at_the_end_do_not_matter() {
        let text = "10.1.1.1 MixedCase.Example\n";
        assert_eq!(lookup(text, "mixedcase.example"), vec![v4(10, 1, 1, 1)]);
        assert_eq!(lookup(text, "MIXEDCASE.EXAMPLE."), vec![v4(10, 1, 1, 1)]);
        assert_eq!(lookup("10.1.1.2 dotted.\n", "dotted"), vec![v4(10, 1, 1, 2)]);
    }

    #[test]
    fn comments_blank_lines_and_spaces_anywhere() {
        let text = "# a comment: 10.9.9.9 commented\n\n   \t\n  10.0.0.1   one # 10.0.0.2 two\n#10.0.0.3 three\n10.0.0.4 four#joined\r\n";
        assert_eq!(lookup(text, "one"), vec![v4(10, 0, 0, 1)]);
        assert!(lookup(text, "commented").is_empty());
        assert!(lookup(text, "two").is_empty(), "after a # on the line");
        assert!(lookup(text, "three").is_empty());
        assert_eq!(lookup(text, "four"), vec![v4(10, 0, 0, 4)], "a comment right after a name, and a CR");
    }

    #[test]
    fn a_wrong_line_is_skipped_and_the_rest_still_counts() {
        let text = "999.1.1.1 bad\nnot-an-address name\n10.0.0.7\n::g alsobad\n1.2.3 short\n10.0.0.8 good\n";
        assert!(lookup(text, "bad").is_empty());
        assert!(lookup(text, "name").is_empty());
        assert!(lookup(text, "alsobad").is_empty());
        assert!(lookup(text, "short").is_empty());
        assert_eq!(lookup(text, "good"), vec![v4(10, 0, 0, 8)]);
        // A line with an address and no name says nothing, and is no error.
        assert_eq!(entries(text).count(), 1);
    }

    #[test]
    fn ipv6_and_several_lines_for_one_name() {
        let text = "::1 localhost\n127.0.0.1 localhost\nfe80::1 router\n2001:db8::5 both\n10.0.0.5 both\n10.0.0.5 both again\n";
        assert_eq!(lookup(text, "router"), vec![Ip::V6(Ipv6::parse("fe80::1").unwrap())]);
        assert_eq!(lookup(text, "both"), vec![Ip::V6(Ipv6::parse("2001:db8::5").unwrap()), v4(10, 0, 0, 5)], "in the file's order, each once");
        assert_eq!(lookup(text, "localhost"), vec![Ip::V6(Ipv6::LOOPBACK), v4(127, 0, 0, 1)], "the file's order, not ours");
    }

    #[test]
    fn a_long_line_and_many_names() {
        let mut text = String::from("10.2.3.4");
        for n in 0..2000 {
            text.push_str(&alloc::format!(" name{n}"));
        }
        text.push_str("\n10.2.3.5 after\n");
        assert!(text.len() > 16 * 1024);
        assert_eq!(lookup(&text, "name1999"), vec![v4(10, 2, 3, 4)]);
        assert_eq!(lookup(&text, "after"), vec![v4(10, 2, 3, 5)]);
    }

    #[test]
    fn localhost_without_the_file_and_with_it() {
        assert_eq!(known(None, "localhost"), LOCALHOST.to_vec());
        assert_eq!(known(None, "LocalHost."), LOCALHOST.to_vec());
        assert_eq!(known(Some(""), "localhost"), LOCALHOST.to_vec(), "an empty file");
        assert_eq!(known(Some("10.0.0.1 other\n"), "localhost"), LOCALHOST.to_vec(), "a file that does not name it");
        assert_eq!(known(Some("127.0.0.1 localhost\n"), "localhost"), vec![v4(127, 0, 0, 1)], "the file's word");
        assert!(known(None, "example").is_empty());
        assert!(known(Some("10.0.0.1 other\n"), "example").is_empty());
        assert_eq!(known(Some("10.0.0.1 other\n"), "other"), vec![v4(10, 0, 0, 1)]);
        assert!(is_localhost("localhost") && !is_localhost("localhost.example") && !is_localhost("local"));
    }

    #[test]
    fn an_answer_both_ways() {
        let addresses = vec![v4(10, 0, 0, 1), Ip::V6(Ipv6::parse("2001:db8::7").unwrap()), Ip::V6(Ipv6::LOOPBACK)];
        let mut bytes = Vec::new();
        encode(&addresses, &mut bytes);
        assert_eq!(bytes.len(), 48);
        assert_eq!(decode(&bytes), Some(addresses));
        assert_eq!(decode(&[]), Some(vec![]));
        assert_eq!(decode(&bytes[..20]), None, "not whole addresses");
        // More than an answer carries: the first ANSWER_MAX.
        let many: Vec<Ip> = (0..40).map(|n| v4(10, 0, 1, n)).collect();
        let mut bytes = Vec::new();
        encode(&many, &mut bytes);
        assert_eq!(decode(&bytes), Some(many[..ANSWER_MAX].to_vec()));
        bytes.extend_from_slice(&[0; 16]);
        assert_eq!(decode(&bytes), None, "more than ANSWER_MAX");
        assert_eq!(or_localhost(vec![], "localhost"), LOCALHOST.to_vec());
        assert_eq!(or_localhost(vec![v4(127, 0, 0, 2)], "localhost"), vec![v4(127, 0, 0, 2)]);
        assert!(or_localhost(vec![], "other").is_empty());
    }

    #[test]
    fn an_address_s_name() {
        let text = "# x\n10.0.0.1 first alias1 alias2\n10.0.0.1 second\n::1 localhost6\n10.0.0.2\nbad 10.0.0.3\n10.0.0.3 third\n";
        assert_eq!(name_of(text, v4(10, 0, 0, 1)), Some("first"), "the first name of the first line");
        assert_eq!(name_of(text, Ip::V6(Ipv6::LOOPBACK)), Some("localhost6"));
        assert_eq!(name_of(text, v4(10, 0, 0, 2)), None, "an address with no name is no line");
        assert_eq!(name_of(text, v4(10, 0, 0, 3)), Some("third"), "after a wrong line");
        assert_eq!(name_of(text, v4(10, 0, 0, 9)), None);
        assert_eq!(name_or_localhost(None, v4(127, 0, 0, 1)).as_deref(), Some("localhost"));
        assert_eq!(name_or_localhost(None, v4(127, 1, 2, 3)).as_deref(), Some("localhost"));
        assert_eq!(name_or_localhost(None, Ip::V6(Ipv6::LOOPBACK)).as_deref(), Some("localhost"));
        assert_eq!(name_or_localhost(None, v4(10, 0, 0, 9)), None);
        assert_eq!(name_or_localhost(Some(String::from("mine")), v4(127, 0, 0, 1)).as_deref(), Some("mine"));
        assert_eq!(name_of(DEFAULT, v4(127, 0, 0, 1)), Some("localhost"));
    }

    #[test]
    fn the_default_file_gives_both_loopbacks() {
        assert_eq!(lookup(DEFAULT, "localhost"), LOCALHOST.to_vec());
        assert_eq!(lookup(DEFAULT, "ip6-localhost"), vec![Ip::V6(Ipv6::LOOPBACK)]);
        assert!(DEFAULT.ends_with('\n'));
    }
}
