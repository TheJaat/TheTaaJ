//! What `git-remote-http` trusts (k261-rest-1): the certificates in
//! /etc/tls, as before, unless git's settings name a file of its own -
//! `http.sslCAInfo` (for the address, `git config --get-urlmatch`), or
//! GIT_SSL_CAINFO over it, as git's own http.c reads them. The file is
//! PEM's `-----BEGIN CERTIFICATE-----` blocks, as curl's CA bundles are,
//! or one DER certificate - the two forms cargo's `http.cainfo` takes on
//! TheTaaJ (ports/cargo/curl-taaj-tls.c). Checking is never turned off:
//! `http.sslVerify` false or GIT_SSL_NO_VERIFY set is refused, said, not
//! silently ignored - as curl-taaj-tls.c refuses VERIFYPEER off.
//!
//! Only the deciding and the reading are here, with no system calls, so
//! that they are tested on the host: `rustc --edition 2021 --test
//! user/src/bin/common/git_trust.rs` (`make git-trust-host-test`).
//! Whether each certificate is one the TLS code can use is the caller's
//! question (`tls::x509`, connect.rs).

// This file alone is the crate when it is tested on the host.
#[cfg(test)]
extern crate std as alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// The file of certificates to trust in place of /etc/tls, if any -
/// from `config`, what `git config --get-urlmatch http URL` printed
/// ("http.KEY VALUE" a line, keys in lower case), and git's
/// `environment` - or why the helper must not go on.
pub fn ca_file(config: &str, environment: &[String]) -> Result<Option<String>, String> {
    let variable = |name: &str| environment.iter().find_map(|v| v.strip_prefix(name)?.strip_prefix('='));
    if variable("GIT_SSL_NO_VERIFY").is_some() {
        return Err(String::from(NOT_OFF_ENV));
    }
    let mut file = None;
    for line in config.lines() {
        // "KEY VALUE", or "KEY" alone for a key with no `=` (true).
        let (key, value) = match line.split_once(' ') {
            Some((key, value)) => (key, Some(value)),
            None => (line, None),
        };
        match (key, value) {
            // git's false (git-config(1), "boolean"): the empty string too.
            ("http.sslverify", Some(value)) if matches!(value.trim().to_ascii_lowercase().as_str(), "false" | "no" | "off" | "0" | "") => {
                return Err(String::from(NOT_OFF_CONFIG));
            }
            ("http.sslcainfo", value) => file = value.map(String::from),
            _ => {}
        }
    }
    if let Some(given) = variable("GIT_SSL_CAINFO") {
        file = Some(String::from(given));
    }
    // An empty one is none, as git's; `~/` is the home's (git's path type).
    Ok(file.filter(|f| !f.is_empty()).map(|f| match (f.strip_prefix("~/"), variable("HOME")) {
        (Some(rest), Some(home)) => alloc::format!("{}/{rest}", home.trim_end_matches('/')),
        _ => f,
    }))
}

pub const NOT_OFF_CONFIG: &str = "http.sslVerify is false: git on TheTaaJ always checks the server's certificate, and does not turn that off (http.sslCAInfo names certificates to trust)";
pub const NOT_OFF_ENV: &str = "GIT_SSL_NO_VERIFY is set: git on TheTaaJ always checks the server's certificate, and does not turn that off (GIT_SSL_CAINFO names certificates to trust)";

const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";

/// The certificates in `bytes`, DER each: every PEM certificate block
/// (other blocks - a key, say - left out, as curl does), or the file
/// itself if it is not PEM text (one DER certificate, which starts with
/// a SEQUENCE). Never an empty list: a file with none is refused, as
/// is a block whose base64 is broken or that does not end.
pub fn certificates(bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    if bytes.first() == Some(&0x30) {
        return Ok(alloc::vec![bytes.to_vec()]);
    }
    let text = core::str::from_utf8(bytes).map_err(|_| String::from("neither PEM text nor a DER certificate"))?;
    let mut all = Vec::new();
    let mut body: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        match &mut body {
            None if line == BEGIN => body = Some(String::new()),
            None => {}
            Some(_) if line == BEGIN => return Err(String::from("a certificate begins inside another")),
            Some(collected) if line == END => {
                let der = base64(collected).ok_or_else(|| String::from("a certificate whose base64 is broken"))?;
                if der.is_empty() {
                    return Err(String::from("an empty certificate"));
                }
                all.push(der);
                body = None;
            }
            Some(collected) => collected.push_str(line),
        }
    }
    if body.is_some() {
        return Err(String::from("a certificate that does not end"));
    }
    if all.is_empty() {
        return Err(String::from("no certificate in it"));
    }
    Ok(all)
}

/// Standard base64 (RFC 4648, 4), padded; None if it is not.
fn base64(text: &str) -> Option<Vec<u8>> {
    fn value(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    }
    let bytes = text.as_bytes();
    if bytes.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, group) in bytes.chunks(4).enumerate() {
        let last = index + 1 == bytes.len() / 4;
        let pad = group.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut word = 0u32;
        for &c in &group[..4 - pad] {
            word = word << 6 | value(c)?;
        }
        word <<= 6 * pad as u32;
        let three = [(word >> 16) as u8, (word >> 8) as u8, word as u8];
        out.extend_from_slice(&three[..3 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pem(der: &[u8]) -> String {
        // Encoded here independently of base64() above, 64 to a line.
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut text = String::new();
        for chunk in der.chunks(3) {
            let word = chunk.iter().fold(0u32, |w, &b| w << 8 | b as u32) << (8 * (3 - chunk.len()));
            for i in 0..4 {
                text.push(if i <= chunk.len() { ALPHABET[(word >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
            }
        }
        let lines: Vec<&str> = text.as_bytes().chunks(64).map(|l| core::str::from_utf8(l).unwrap()).collect();
        alloc::format!("{BEGIN}\n{}\n{END}\n", lines.join("\n"))
    }

    #[test]
    fn one_der_file_is_one_certificate() {
        let der = [0x30, 0x03, 0x02, 0x01, 0x05];
        assert_eq!(certificates(&der).unwrap(), alloc::vec![der.to_vec()]);
    }

    #[test]
    fn every_pem_block_of_every_length() {
        let a: Vec<u8> = (0..100u8).collect();
        let b: Vec<u8> = (0..101u8).rev().collect();
        let c: Vec<u8> = (0..102u8).map(|x| x.wrapping_mul(7)).collect();
        let text = alloc::format!("bundle\n{}\nbetween\n{}{}", pem(&a), pem(&b), pem(&c));
        assert_eq!(certificates(text.as_bytes()).unwrap(), alloc::vec![a, b, c]);
    }

    #[test]
    fn crlf_and_other_blocks() {
        let a: Vec<u8> = (0..47u8).collect();
        let text = alloc::format!("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n{}", pem(&a)).replace('\n', "\r\n");
        assert_eq!(certificates(text.as_bytes()).unwrap(), alloc::vec![a]);
    }

    #[test]
    fn refusals_say_why() {
        assert_eq!(certificates(b"just text\n").unwrap_err(), "no certificate in it");
        assert_eq!(certificates(b"").unwrap_err(), "no certificate in it");
        assert_eq!(certificates(alloc::format!("{BEGIN}\nAAAA\n").as_bytes()).unwrap_err(), "a certificate that does not end");
        assert_eq!(certificates(alloc::format!("{BEGIN}\nAA*A\n{END}\n").as_bytes()).unwrap_err(), "a certificate whose base64 is broken");
        assert_eq!(certificates(alloc::format!("{BEGIN}\nAAA\n{END}\n").as_bytes()).unwrap_err(), "a certificate whose base64 is broken");
        assert_eq!(certificates(alloc::format!("{BEGIN}\nA=AA\n{END}\n").as_bytes()).unwrap_err(), "a certificate whose base64 is broken");
        assert_eq!(certificates(alloc::format!("{BEGIN}\nAA==AAAA\n{END}\n").as_bytes()).unwrap_err(), "a certificate whose base64 is broken");
        assert_eq!(certificates(alloc::format!("{BEGIN}\n{END}\n").as_bytes()).unwrap_err(), "an empty certificate");
        assert_eq!(certificates(alloc::format!("{BEGIN}\n{BEGIN}\n").as_bytes()).unwrap_err(), "a certificate begins inside another");
        assert_eq!(certificates(&[0xff, 0xfe]).unwrap_err(), "neither PEM text nor a DER certificate");
    }

    fn env(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| String::from(*s)).collect()
    }

    #[test]
    fn the_ca_file_from_config_or_environment() {
        assert_eq!(ca_file("", &[]).unwrap(), None);
        assert_eq!(ca_file("http.sslverify true\nhttp.postbuffer 1000\n", &env(&["HOME=/home/ann"])).unwrap(), None);
        assert_eq!(ca_file("http.sslcainfo /etc/ca.pem\n", &[]).unwrap().as_deref(), Some("/etc/ca.pem"));
        assert_eq!(ca_file("http.sslcainfo ca dir/x.pem\n", &[]).unwrap().as_deref(), Some("ca dir/x.pem"));
        assert_eq!(ca_file("http.sslcainfo ~/ca.pem\n", &env(&["HOME=/home/ann/"])).unwrap().as_deref(), Some("/home/ann/ca.pem"));
        assert_eq!(ca_file("http.sslcainfo ~/ca.pem\n", &[]).unwrap().as_deref(), Some("~/ca.pem"));
        assert_eq!(ca_file("http.sslcainfo /a.pem\n", &env(&["GIT_SSL_CAINFO=/b.pem"])).unwrap().as_deref(), Some("/b.pem"));
        assert_eq!(ca_file("http.sslcainfo \n", &[]).unwrap(), None);
        assert_eq!(ca_file("", &env(&["GIT_SSL_CAINFOX=/x", "XGIT_SSL_CAINFO=/y"])).unwrap(), None);
    }

    #[test]
    fn checking_is_never_turned_off() {
        for off in ["false", "no", "off", "0", "FALSE", "Off"] {
            assert_eq!(ca_file(&alloc::format!("http.sslverify {off}\n"), &[]).unwrap_err(), NOT_OFF_CONFIG, "{off}");
        }
        assert_eq!(ca_file("http.sslcainfo /a.pem\nhttp.sslverify false\n", &[]).unwrap_err(), NOT_OFF_CONFIG);
        assert_eq!(ca_file("http.sslverify \n", &[]).unwrap_err(), NOT_OFF_CONFIG);
        for on in ["true", "yes", "on", "1"] {
            assert!(ca_file(&alloc::format!("http.sslverify {on}\n"), &[]).is_ok(), "{on}");
        }
        assert!(ca_file("http.sslverify\n", &[]).is_ok());
        assert_eq!(ca_file("", &env(&["GIT_SSL_NO_VERIFY=1"])).unwrap_err(), NOT_OFF_ENV);
        assert_eq!(ca_file("", &env(&["GIT_SSL_NO_VERIFY="])).unwrap_err(), NOT_OFF_ENV);
        assert!(ca_file("", &env(&["GIT_SSL_NO_VERIFYX=1"])).is_ok());
    }

    #[test]
    fn padding() {
        assert_eq!(base64("TWFu").unwrap(), b"Man");
        assert_eq!(base64("TWE=").unwrap(), b"Ma");
        assert_eq!(base64("TQ==").unwrap(), b"M");
        assert!(base64("T===").is_none());
    }
}
