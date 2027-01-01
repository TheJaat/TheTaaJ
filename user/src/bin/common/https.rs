//! A file over HTTPS (J101): tlsget's exchange - TLS 1.3, the server's
//! chain checked up to an anchor, an HTTP/1.0 GET - with the body handed
//! on as it comes, not printed. For `pkg`, which fetches a repository's
//! index and packages.

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use pkg::fetch::{self, HEAD_MAX};
use taaj::net::{Lookup, Net};
use tls::{Anchors, ClientConfig, Connection, Trust, CLIENT_RANDOM};

/// A service's names (softwared's, among its file's grants), for the
/// network: a program's own come flagged (`taaj::services`), a
/// service's by position, so it says which (`set_names`). 0: none.
static NAMES: AtomicU64 = AtomicU64::new(0);

/// The names to ask for "net" on, for a service not given them flagged.
#[allow(dead_code)]
pub fn set_names(names: taaj::Handle) {
    NAMES.store(names, Ordering::Relaxed);
}

/// The network service: from the program's own names, else from those
/// `set_names` gave.
fn network() -> Option<Net> {
    Net::find().or_else(|| {
        let names = NAMES.load(Ordering::Relaxed);
        (names != 0).then(|| taaj::services::Services::new(names)).and_then(|services| services.lookup("net").ok()).map(Net::new)
    })
}

/// How long one file may take to come: two minutes.
const PATIENCE: u64 = 12000;

/// `path` from `host`:`port`, its certificate under one of `anchors`
/// and naming `host`. Each piece of the body goes to `body`, which may
/// stop it with an error. Only a 200 is taken; the answer's end is the
/// server closing - whether all of it came is the caller's to check
/// (the index's signature, a package's size and SHA-256).
pub fn get(host: &str, port: u16, anchors: &[Vec<u8>], path: &str, body: &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let Ok(anchors) = Anchors::new(anchors.to_vec()) else {
        return Err(String::from("an anchor that is not a certificate this can trust"));
    };
    let mut random = [0u8; CLIENT_RANDOM];
    taaj::random(&mut random).map_err(|_| String::from("no random numbers from the kernel"))?;
    let now = (taaj::realtime_ns() / 1_000_000_000) as i64;
    let config = ClientConfig { name: String::from(host), trust: Trust::Anchors(anchors), now, random };
    let mut tls = Connection::<crypto::Chosen>::client(config).ok_or_else(|| alloc::format!("{host} is not a name a certificate can have"))?;

    let net = network().ok_or_else(|| String::from("no network for this program"))?;
    let address = match net.resolve(host, None) {
        Ok(addresses) if !addresses.is_empty() => addresses[0],
        Ok(_) => return Err(alloc::format!("{host}: no address")),
        Err(Lookup::NoSuchName) => return Err(alloc::format!("{host}: no such name")),
        Err(Lookup::NoAddress) => return Err(alloc::format!("{host}: no IPv4 address")),
        Err(Lookup::NoAnswer) => return Err(alloc::format!("{host}: the name server did not answer")),
        Err(Lookup::Failed) => return Err(alloc::format!("{host}: the name could not be looked up")),
    };
    let mut stream = net.tcp_connect(address, port).map_err(|error| String::from(error.describe()))?;

    let deadline = taaj::ticks() + PATIENCE;
    let mut asked = false;
    // The head, until it has all come; then None, and the body goes on.
    let mut head: Option<Vec<u8>> = Some(Vec::new());
    let mut buffer = alloc::vec![0u8; 16384];
    loop {
        let out = tls.take_output();
        if !out.is_empty() && stream.write(&out).is_err() {
            return Err(String::from("the connection broke while sending"));
        }
        if tls.is_connected() && !asked {
            asked = true;
            let request = alloc::format!("GET {path} HTTP/1.0\r\nHost: {host}\r\n\r\n");
            tls.write(request.as_bytes()).map_err(|error| alloc::format!("{error:?}"))?;
            continue;
        }
        loop {
            let n = tls.read(&mut buffer);
            if n == 0 {
                break;
            }
            match head.as_mut() {
                None => body(&buffer[..n])?,
                Some(held) => {
                    held.extend_from_slice(&buffer[..n]);
                    if let Some(parsed) = fetch::head(held).map_err(String::from)? {
                        if parsed.status != 200 {
                            return Err(alloc::format!("{path}: the server answered {}", parsed.status));
                        }
                        let rest = held.split_off(parsed.body);
                        head = None;
                        if !rest.is_empty() {
                            body(&rest)?;
                        }
                    } else if held.len() > HEAD_MAX {
                        return Err(String::from("a response head too long"));
                    }
                }
            }
        }
        if tls.peer_closed() {
            break;
        }
        match stream.read_until(&mut buffer, deadline) {
            Ok(Some(0)) => break,
            Ok(Some(n)) => {
                if let Err(error) = tls.receive(&buffer[..n]) {
                    let _ = stream.write(&tls.take_output());
                    return Err(match error {
                        tls::Error::Sent(alert) => alloc::format!("TLS refused: {}", alert.describe()),
                        tls::Error::Received(code) => alloc::format!("the server ended TLS: alert {code}"),
                        other => alloc::format!("TLS: {other:?}"),
                    });
                }
            }
            Ok(None) => return Err(alloc::format!("no answer in {} seconds", PATIENCE / 100)),
            Err(error) => return Err(String::from(error.describe())),
        }
    }
    tls.close();
    let _ = stream.write(&tls.take_output());
    if head.is_some() {
        return Err(String::from("the connection ended before the answer's head"));
    }
    Ok(())
}
