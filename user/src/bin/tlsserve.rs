//! tlsserve - a page over HTTPS from this machine (tls-3): TLS 1.3 as
//! the server - and TLS 1.2 to a client that offers no 1.3 (tls12-1) -
//! with an ECDSA P-256 or Ed25519 key and its certificates, a short page
//! for each connection, and which version it was served over.
//!
//!   tlsserve PORT COUNT KEY CERTIFICATE...
//!
//! PORT: where to listen (1024 and up); COUNT: how many connections to
//! serve, then it ends; KEY: the private key's file, PKCS #8 or SEC 1,
//! DER (tls::keyfile); CERTIFICATE...: the chain's files, DER, the leaf
//! first - whose key must be KEY's.
//!
//! The cryptography is `crypto::Chosen` (K180), as tlsget's is: the key
//! is a real secret.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use taaj::net::{Net, TcpStream};
use taaj::{eprintln, println};
use tls::{Connection, ServerConfig, ServerOptions, Version, SERVER_RANDOM};

taaj::program!(main);

/// How long one connection may take: thirty seconds.
const PATIENCE: u64 = 3000;
const PAGE: &[u8] = b"HTTP/1.0 200 ok\r\nContent-Type: text/plain\r\n\r\nhello over TLS from TheTaaJ\n";

/// One connection: the handshake, a request, the page, close_notify;
/// the version it was over.
fn serve(stream: &mut TcpStream, config: ServerConfig) -> Result<&'static str, String> {
    let options = ServerOptions { tls12: true, alpn: Vec::new() };
    let mut tls = Connection::<crypto::Chosen>::server_with_options(config, options).ok_or("the key is not the leaf certificate's")?;
    let mut version = "?";
    let deadline = taaj::ticks() + PATIENCE;
    let mut buffer = [0u8; 4096];
    let mut request = Vec::new();
    let mut answered = false;
    loop {
        let out = tls.take_output();
        if !out.is_empty() {
            stream.write(&out).map_err(|_| "the connection broke while sending")?;
        }
        if answered && !tls.wants_write() {
            return Ok(version);
        }
        loop {
            let n = tls.read(&mut buffer);
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..n]);
        }
        // A request's end (an empty line), or the client done: the page.
        if !answered && (request.windows(4).any(|w| w == b"\r\n\r\n") || tls.peer_closed()) {
            version = match tls.version() {
                Some(Version::Tls12) => "1.2",
                Some(Version::Tls13) => "1.3",
                None => "?",
            };
            tls.write(PAGE).map_err(|error| alloc::format!("{error:?}"))?;
            tls.close();
            answered = true;
            continue;
        }
        match stream.read_until(&mut buffer, deadline) {
            Ok(Some(0)) => return if answered { Ok(version) } else { Err(String::from("the client went away")) },
            Ok(Some(n)) => {
                if let Err(error) = tls.receive(&buffer[..n]) {
                    let _ = stream.write(&tls.take_output());
                    return Err(match error {
                        tls::Error::Sent(alert) => alloc::format!("refused: {}", alert.describe()),
                        tls::Error::Received(code) => alloc::format!("the client ended it: alert {code}"),
                        other => alloc::format!("{other:?}"),
                    });
                }
            }
            Ok(None) => return Err(alloc::format!("no answer in {} seconds", PATIENCE / 100)),
            Err(error) => return Err(String::from(error.describe())),
        }
    }
}

fn main() -> i64 {
    let command = taaj::command_line();
    // TAAJ_PQ_BACKEND=portable (pq-avx2-1): ML-KEM by the portable build
    // even where AVX2 is usable - to compare, or to test.
    if command.environment.iter().any(|word| word == "TAAJ_PQ_BACKEND=portable") {
        let _ = crypto::audited::set_backend(crypto::audited::Backend::Baseline);
    }
    let arguments = command.arguments;
    let usage = "usage: tlsserve PORT COUNT KEY CERTIFICATE...";
    let (Some(port), Some(count), Some(key), chain) = (
        arguments.first().and_then(|p| p.parse::<u16>().ok()).filter(|&p| p != 0),
        arguments.get(1).and_then(|c| c.parse::<u32>().ok()),
        arguments.get(2),
        arguments.get(3..).unwrap_or(&[]),
    ) else {
        eprintln!("{usage}");
        return 2;
    };
    if chain.is_empty() {
        eprintln!("{usage}");
        return 2;
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("tlsserve: no files for this program");
        return 1;
    };
    let read = |name: &str| -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        match files.read(name, |piece| bytes.extend_from_slice(piece)) {
            Ok(_) => Some(bytes),
            Err(error) => {
                eprintln!("tlsserve: {name}: {}", error.describe());
                None
            }
        }
    };
    let Some(mut key_file) = read(key) else { return 1 };
    let parsed = tls::keyfile::read(&key_file);
    crypto::ct::wipe(&mut key_file);
    let mut key = match parsed {
        Ok(key) => key,
        Err(error) => {
            eprintln!("tlsserve: {key}: not a key this can use ({error:?}): ECDSA P-256 or Ed25519, PKCS #8 or SEC 1, DER");
            return 1;
        }
    };
    let mut certificates = Vec::new();
    for name in chain {
        let Some(der) = read(name) else { return 1 };
        certificates.push(der);
    }
    let Some(net) = Net::find() else {
        eprintln!("tlsserve: no network for this program");
        return 1;
    };
    let mut listener = match net.tcp_listen(port) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("tlsserve: port {port}: {}", error.describe());
            return 1;
        }
    };
    println!("tlsserve: listening on port {port}");
    // Which build of mlkem-native its X25519MLKEM768 runs on (pq-avx2-1):
    // chosen now, by CPUID and XCR0, and the same for every connection.
    println!("tlsserve: ML-KEM-768 by {}", crypto::audited::mlkem_backend());
    let mut served = 0;
    while served < count {
        let mut stream = match listener.accept_until(u64::MAX) {
            Ok(Some(stream)) => stream,
            Ok(None) => continue,
            Err(_) => {
                eprintln!("tlsserve: the network service stopped");
                return 1;
            }
        };
        let mut random = [0u8; SERVER_RANDOM];
        if taaj::random(&mut random).is_err() {
            eprintln!("tlsserve: no random numbers from the kernel: no secret can be made");
            return 1;
        }
        let config = ServerConfig { chain: certificates.clone(), key: key.clone(), random };
        crypto::ct::wipe(&mut random);
        match serve(&mut stream, config) {
            Ok(version) => println!("tlsserve: served a page over TLS {version}"),
            Err(why) => println!("tlsserve: a connection failed: {why}"),
        }
        let _ = stream.shutdown();
        served += 1;
    }
    key.wipe();
    println!("tlsserve: {served} connections served");
    0
}
