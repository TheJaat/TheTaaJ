//! roots BUNDLE.pem OUT_DIR [NOW] - the public roots a TheTaaJ disk
//! trusts (https-roots-1), from a PEM bundle (tls/roots/mozilla.pem):
//! each certificate this crate reads, current at NOW (seconds since
//! 1970; today if not given) and a CA, written to OUT_DIR as
//! `HASH.der`, HASH the first 16 hex digits of its SHA-256. Each one it
//! leaves out is said, with why, and the counts at the end: so a root
//! the crate cannot read shows when the bundle is refreshed, and is not
//! a disk's whole trust failing (`Anchors::new` refuses a set with any
//! it cannot read).
//!
//!   cargo run --example roots -- tls/roots/mozilla.pem build/roots

use std::fmt::Write as _;
use std::process::ExitCode;

use tls::x509::Certificate;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (Some(bundle), Some(out)) = (arguments.first(), arguments.get(1)) else {
        eprintln!("usage: roots BUNDLE.pem OUT_DIR [NOW]");
        return ExitCode::from(2);
    };
    let now = match arguments.get(2) {
        Some(text) => match text.parse::<i64>() {
            Ok(now) => now,
            Err(_) => {
                eprintln!("roots: NOW must be seconds since 1970: {text}");
                return ExitCode::from(2);
            }
        },
        None => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64),
    };
    let text = match std::fs::read_to_string(bundle) {
        Ok(text) => text,
        Err(why) => {
            eprintln!("roots: cannot read {bundle}: {why}");
            return ExitCode::from(1);
        }
    };
    if let Err(why) = std::fs::create_dir_all(out) {
        eprintln!("roots: cannot make {out}: {why}");
        return ExitCode::from(1);
    }
    let (mut kept, mut left) = (0usize, 0usize);
    for (index, der) in pem_certificates(&text).into_iter().enumerate() {
        let der = match der {
            Ok(der) => der,
            Err(why) => {
                println!("roots: certificate {index}: left out: {why}");
                left += 1;
                continue;
            }
        };
        let why = match Certificate::parse(&der) {
            Err(alert) => Some(format!("this crate cannot read it ({alert:?})")),
            Ok(c) if !c.ca => Some(String::from("not a CA")),
            Ok(c) if !(c.not_before <= now && now <= c.not_after) => Some(format!("not current (valid {} to {})", c.not_before, c.not_after)),
            Ok(_) => None,
        };
        if let Some(why) = why {
            println!("roots: certificate {index}: left out: {why}");
            left += 1;
            continue;
        }
        let mut name = String::new();
        for byte in &crypto::sha2::sha256(&der)[..8] {
            let _ = write!(name, "{byte:02x}");
        }
        if let Err(why) = std::fs::write(format!("{out}/{name}.der"), &der) {
            eprintln!("roots: cannot write {out}/{name}.der: {why}");
            return ExitCode::from(1);
        }
        kept += 1;
    }
    println!("roots: {kept} kept, {left} left out");
    if kept == 0 {
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

/// Each `-----BEGIN CERTIFICATE-----` block's bytes, or why not.
fn pem_certificates(text: &str) -> Vec<Result<Vec<u8>, String>> {
    let mut all = Vec::new();
    let mut body: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line == "-----BEGIN CERTIFICATE-----" {
            body = Some(String::new());
        } else if line == "-----END CERTIFICATE-----" {
            if let Some(body) = body.take() {
                all.push(base64(&body).ok_or_else(|| String::from("its base64 is not")));
            }
        } else if let Some(body) = body.as_mut() {
            body.push_str(line);
        }
    }
    all
}

/// Standard base64 (RFC 4648, 4), padded.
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
    for (n, group) in bytes.chunks(4).enumerate() {
        let last = n + 1 == bytes.len() / 4;
        let pad = group.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut word = 0u32;
        for &c in &group[..4 - pad] {
            word = word << 6 | value(c)?;
        }
        word <<= 6 * pad as u32;
        out.extend_from_slice(&word.to_be_bytes()[1..4 - pad]);
    }
    Some(out)
}
