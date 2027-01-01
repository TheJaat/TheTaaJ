//! tlsget - a page over HTTPS (K37): TLS 1.3 to a server - or TLS 1.2
//! to one that speaks no 1.3 (tls12-1) - its chain of certificates
//! checked up to an anchor this machine trusts, and an HTTP GET on it.
//!
//!   tlsget ADDRESS PORT NAME ANCHOR [PATH]
//!
//! ADDRESS and PORT: where the server is (an IPv4 address); NAME: who its
//! certificate must say it is (a DNS name or the address); ANCHOR: the
//! trusted certificate, a file of DER (Ed25519, ECDSA or RSA, as the
//! `tls` crate reads them); PATH: what to ask for, "/" if not
//! said. The connection's version and suite are printed once it is made,
//! then the answer as it comes, then how the connection ended.
//!
//! The cryptography is `crypto::Chosen`, the suite the Era's rule gives
//! real secrets (K180: each algorithm from the library that earned it).

#![no_std]
#![no_main]

use alloc::string::String;
use alloc::vec::Vec;

use taaj::net::{Ipv4, Net};
use taaj::{eprintln, print, println};
use tls::{Anchors, ClientConfig, ClientOptions, Connection, Trust, Version, CLIENT_RANDOM};

extern crate alloc;

taaj::program!(main);

/// How long the whole exchange may take: thirty seconds.
const PATIENCE: u64 = 3000;

fn address(text: &str) -> Option<Ipv4> {
    let mut bytes = [0u8; 4];
    let mut parts = text.split('.');
    for byte in &mut bytes {
        *byte = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(Ipv4(bytes))
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let (to, port, name, anchor, path) = match words[..] {
        [to, port, name, anchor] => (to, port, name, anchor, "/"),
        [to, port, name, anchor, path] => (to, port, name, anchor, path),
        _ => {
            eprintln!("usage: tlsget ADDRESS PORT NAME ANCHOR [PATH]");
            return 2;
        }
    };
    let (Some(to), Ok(port)) = (address(to), port.parse::<u16>()) else {
        eprintln!("tlsget: an IPv4 address and a port, please");
        return 2;
    };
    if path.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        eprintln!("tlsget: {path:?} is not a path to ask for");
        return 2;
    }

    // The anchor, from the disk.
    let Some(files) = taaj::file_service() else {
        eprintln!("tlsget: no files for this program");
        return 1;
    };
    let mut der = Vec::new();
    if let Err(error) = files.read(anchor, |piece| der.extend_from_slice(piece)) {
        eprintln!("tlsget: {anchor}: {}", error.describe());
        return 1;
    }
    let Ok(anchors) = Anchors::new(alloc::vec![der]) else {
        eprintln!("tlsget: {anchor} is not a certificate this can trust (Ed25519, ECDSA P-256 or P-384, or RSA; DER)");
        return 1;
    };

    let mut random = [0u8; CLIENT_RANDOM];
    if taaj::random(&mut random).is_err() {
        eprintln!("tlsget: no random numbers from the kernel: no secret can be made");
        return 1;
    }
    let now = (taaj::realtime_ns() / 1_000_000_000) as i64;
    let config = ClientConfig { name: String::from(name), trust: Trust::Anchors(anchors), now, random };
    // 1.2 offered beside 1.3: 1.3 is preferred, and a server that speaks
    // it cannot make tlsget speak 1.2 (the downgrade sentinel).
    let options = ClientOptions { tls12: true, alpn: Vec::new() };
    let Some(mut tls) = Connection::<crypto::Chosen>::client_with_options(config, options) else {
        eprintln!("tlsget: {name} is not a name a certificate can have");
        return 2;
    };

    let Some(net) = Net::find() else {
        eprintln!("tlsget: no network for this program");
        return 1;
    };
    let mut stream = match net.tcp_connect(to, port) {
        Ok(stream) => stream,
        Err(error) => {
            eprintln!("tlsget: {}:{port}: {}", to, error.describe());
            return 1;
        }
    };

    let deadline = taaj::ticks() + PATIENCE;
    let mut asked = false;
    let mut buffer = [0u8; 4096];
    let mut bytes = 0usize;
    loop {
        let out = tls.take_output();
        if !out.is_empty() && stream.write(&out).is_err() {
            eprintln!("tlsget: the connection broke while sending");
            return 1;
        }
        if tls.is_connected() && !asked {
            asked = true;
            let version = match tls.version() {
                Some(Version::Tls12) => "1.2",
                Some(Version::Tls13) => "1.3",
                None => "?",
            };
            println!("tlsget: TLS {version} with {name}, {}; its certificate checked", tls.suite_name().unwrap_or("?"));
            let request = alloc::format!("GET {path} HTTP/1.0\r\nHost: {name}\r\n\r\n");
            if let Err(error) = tls.write(request.as_bytes()) {
                eprintln!("tlsget: {error:?}");
                return 1;
            }
            continue;
        }
        loop {
            let n = tls.read(&mut buffer);
            if n == 0 {
                break;
            }
            bytes += n;
            print!("{}", String::from_utf8_lossy(&buffer[..n]));
        }
        if tls.peer_closed() {
            break;
        }
        match stream.read_until(&mut buffer, deadline) {
            Ok(Some(0)) => break,
            Ok(Some(n)) => {
                if let Err(error) = tls.receive(&buffer[..n]) {
                    let _ = stream.write(&tls.take_output());
                    match error {
                        tls::Error::Sent(alert) => eprintln!("tlsget: refused: {}", alert.describe()),
                        tls::Error::Received(code) => eprintln!("tlsget: the server ended it: alert {code}"),
                        other => eprintln!("tlsget: {other:?}"),
                    }
                    return 1;
                }
            }
            Ok(None) => {
                eprintln!("tlsget: no answer in {} seconds", PATIENCE / 100);
                return 1;
            }
            Err(error) => {
                eprintln!("tlsget: {}", error.describe());
                return 1;
            }
        }
    }
    tls.close();
    let _ = stream.write(&tls.take_output());
    println!();
    println!("tlsget: {bytes} bytes, {}", if tls.peer_closed() { "and the server closed it in order" } else { "and the connection ended" });
    0
}
