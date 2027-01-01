//! TLS 1.2 and ALPN against OpenSSL (tls12-1), over TCP on this host:
//!
//!   - our client, offering 1.2 beside 1.3, to `openssl s_server -tls1_2`
//!     with each of the six suites (ECDSA, Ed25519 and RSA chains), over
//!     X25519 and P-256, and with `-alpn`; refused: a server with only CBC
//!     or RSA key transport, one without the extended master secret; and
//!     a 1.3 server still spoken to in 1.3;
//!   - `openssl s_client -tls1_2` to our server with each ECDSA suite, its
//!     Ed25519 key too, and ALPN; a fallback SCSV refused.
//!
//! Every handshake that completes checks both Finished, which OpenSSL
//! computes for itself: our PRF, extended master secret and transcript
//! are OpenSSL's. Passed over, and said so, where there is no `openssl`.

use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crypto::{Ours, Suite};
use tls::{Alert, Anchors, ClientConfig, ClientOptions, Connection, Error, ServerConfig, ServerKey, ServerOptions, Trust, Version, CLIENT_RANDOM, SERVER_RANDOM};

fn certs(name: &str) -> String {
    format!("{}/tests/certs/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn have_openssl() -> bool {
    let found = Command::new("openssl").arg("version").output().is_ok_and(|output| output.status.success());
    if !found {
        eprintln!("no openssl here: the tests against it are passed over");
    }
    found
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn random<const N: usize>(salt: u8) -> [u8; N] {
    let mut bytes = [0u8; N];
    let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ u64::from(salt) ^ std::process::id() as u64;
    for byte in bytes.iter_mut() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    bytes
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Moves bytes between `connection` and `stream` until `done` says so.
fn pump<S: Suite>(connection: &mut Connection<S>, stream: &mut TcpStream, done: impl Fn(&Connection<S>) -> bool) -> Result<(), Error> {
    stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut buffer = [0u8; 8192];
    while Instant::now() < deadline {
        let out = connection.take_output();
        if !out.is_empty() && stream.write_all(&out).is_err() {
            return connection.error().map_or(Ok(()), Err);
        }
        if done(connection) {
            return Ok(());
        }
        match stream.read(&mut buffer) {
            Ok(0) => return connection.error().map_or(Ok(()), Err),
            Ok(n) => {
                if let Err(error) = connection.receive(&buffer[..n]) {
                    let _ = stream.write_all(&connection.take_output());
                    return Err(error);
                }
            }
            Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => return connection.error().map_or(Ok(()), Err),
            Err(error) => panic!("{error}"),
        }
    }
    panic!("timed out");
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `openssl s_server -www` with `args` (its version, suites, chain...),
/// once it says ACCEPT; another port if one was taken first.
fn s_server(args: &[&str]) -> (Server, u16) {
    for _ in 0..8 {
        let port = free_port();
        let mut child = Command::new("openssl")
            .args(["s_server", "-www", "-accept", &port.to_string()])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while out.read_line(&mut line).is_ok_and(|n| n > 0) {
            if line.starts_with("ACCEPT") {
                std::thread::spawn(move || std::io::copy(&mut out, &mut std::io::sink()));
                return (Server(child), port);
            }
            line.clear();
        }
        let _ = child.wait();
    }
    panic!("s_server did not start, on eight ports in turn");
}

/// The chain's s_server options and its root: `kind` "ec-", "rsa-" or ""
/// (Ed25519).
fn chain_args(kind: &str) -> (Vec<String>, &'static str) {
    let (intermediate, root) = match kind {
        "rsa-" => ("rsa-intermediate.pem", "rsa-root.der"),
        "ec-" => ("ec-intermediate.pem", "ec-root.der"),
        _ => ("intermediate.pem", "root.der"),
    };
    let args = vec!["-cert".into(), certs(&format!("{kind}leaf.pem")), "-key".into(), certs(&format!("{kind}leaf.key.pem")), "-cert_chain".into(), certs(intermediate)];
    (args, root)
}

fn our_client<S: Suite>(root: &str, options: ClientOptions, salt: u8) -> Connection<S> {
    let anchors = Anchors::new(vec![std::fs::read(certs(root)).unwrap()]).unwrap();
    let config = ClientConfig { name: "taaj.test".into(), trust: Trust::Anchors(anchors), now: now(), random: random::<CLIENT_RANDOM>(salt) };
    Connection::<S>::client_with_options(config, options).unwrap()
}

fn tls12() -> ClientOptions {
    ClientOptions { tls12: true, alpn: Vec::new() }
}

/// Our client to s_server with `args`: connected, a page read; the page.
fn fetch<S: Suite>(root: &str, options: ClientOptions, args: &[&str]) -> (Connection<S>, String) {
    let (_server, port) = s_server(args);
    let mut client = our_client::<S>(root, options, 3);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    pump(&mut client, &mut stream, Connection::is_connected).unwrap_or_else(|error| panic!("{args:?}: {error:?}"));
    client.write(b"GET / HTTP/1.0\r\n\r\n").unwrap();
    pump(&mut client, &mut stream, |c| c.peer_closed()).unwrap();
    let mut page = vec![0u8; client.readable()];
    client.read(&mut page);
    (client, String::from_utf8_lossy(&page).into_owned())
}

/// Our client to s_server with `args`: the error the handshake ends with.
fn refused(root: &str, args: &[&str]) -> Error {
    let (_server, port) = s_server(args);
    let mut client = our_client::<Ours>(root, tls12(), 4);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    match pump(&mut client, &mut stream, Connection::is_connected) {
        Err(error) => error,
        Ok(()) => panic!("{args:?}: connected"),
    }
}

const SUITES: [(&str, &str, &str); 6] = [
    ("ECDHE-ECDSA-AES128-GCM-SHA256", "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256", "ec-"),
    ("ECDHE-RSA-AES128-GCM-SHA256", "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256", "rsa-"),
    ("ECDHE-ECDSA-CHACHA20-POLY1305", "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256", "ec-"),
    ("ECDHE-RSA-CHACHA20-POLY1305", "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256", "rsa-"),
    ("ECDHE-ECDSA-AES256-GCM-SHA384", "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384", "ec-"),
    ("ECDHE-RSA-AES256-GCM-SHA384", "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384", "rsa-"),
];

#[test]
fn our_client_to_a_tls12_server_each_suite_and_group() {
    if !have_openssl() {
        return;
    }
    fn each<S: Suite>() {
        for (openssl, iana, kind) in SUITES {
            for groups in ["X25519", "P-256"] {
                let (chain, root) = chain_args(kind);
                let mut args: Vec<&str> = vec!["-tls1_2", "-cipher", openssl, "-groups", groups];
                args.extend(chain.iter().map(String::as_str));
                let (client, page) = fetch::<S>(root, tls12(), &args);
                assert!(page.starts_with("HTTP/1.0 200 ok") && page.contains("TLSv1.2") && page.contains(openssl), "{openssl} {groups}: {page}");
                assert_eq!((client.version(), client.suite_name()), (Some(Version::Tls12), Some(iana)), "{openssl} {groups}");
                assert_eq!(client.peer_certificates().len(), 2, "the leaf and the intermediate, as sent");
                assert_eq!(client.alpn(), None);
            }
        }
        // An Ed25519 chain with an ECDHE_ECDSA suite (RFC 8422).
        let (chain, root) = chain_args("");
        let mut args: Vec<&str> = vec!["-tls1_2", "-cipher", "ECDHE-ECDSA-AES128-GCM-SHA256"];
        args.extend(chain.iter().map(String::as_str));
        let (client, page) = fetch::<S>(root, tls12(), &args);
        assert!(page.contains("TLSv1.2"), "Ed25519: {page}");
        assert_eq!(client.version(), Some(Version::Tls12));
        // RSA-PSS and PKCS #1 signatures, each hash.
        for sigalgs in ["RSA-PSS+SHA256", "RSA-PSS+SHA512", "RSA+SHA256", "RSA+SHA384", "RSA+SHA512"] {
            let (chain, root) = chain_args("rsa-");
            let mut args: Vec<&str> = vec!["-tls1_2", "-cipher", "ECDHE-RSA-AES128-GCM-SHA256", "-sigalgs", sigalgs];
            args.extend(chain.iter().map(String::as_str));
            let (client, page) = fetch::<S>(root, tls12(), &args);
            assert!(page.contains("TLSv1.2"), "{sigalgs}: {page}");
            assert_eq!(client.version(), Some(Version::Tls12));
        }
    }
    each::<Ours>();
    #[cfg(feature = "audited")]
    each::<crypto::Audited>();
    #[cfg(feature = "audited")]
    each::<crypto::Chosen>();
}

#[test]
fn alpn_with_openssl_both_versions() {
    if !have_openssl() {
        return;
    }
    let (chain, root) = chain_args("ec-");
    let names = |list: &[&str]| list.iter().map(|name| name.as_bytes().to_vec()).collect::<Vec<_>>();
    for version in ["-tls1_2", "-tls1_3"] {
        let mut args: Vec<&str> = vec![version, "-alpn", "h2,http/1.1"];
        args.extend(chain.iter().map(String::as_str));
        let (client, _) = fetch::<Ours>(root, ClientOptions { tls12: true, alpn: names(&["http/1.1", "h2"]) }, &args);
        assert_eq!(client.alpn(), Some(&b"h2"[..]), "{version}: the server's preference");
        let (client, _) = fetch::<Ours>(root, ClientOptions { tls12: true, alpn: names(&["http/1.1"]) }, &args);
        assert_eq!(client.alpn(), Some(&b"http/1.1"[..]), "{version}");
        // A server that speaks none of ours: OpenSSL refuses.
        let (_server, port) = s_server(&args);
        let mut client = our_client::<Ours>(root, ClientOptions { tls12: true, alpn: names(&["spdy/1"]) }, 5);
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        assert_eq!(pump(&mut client, &mut stream, Connection::is_connected), Err(Error::Received(Alert::NoApplicationProtocol as u8)), "{version}");
        // No ALPN offered: none agreed.
        let (client, _) = fetch::<Ours>(root, tls12(), &args);
        assert_eq!(client.alpn(), None, "{version}");
    }
}

#[test]
fn servers_outside_the_safe_subset_are_refused() {
    if !have_openssl() {
        return;
    }
    let (rsa, rsa_root) = chain_args("rsa-");
    let (ec, ec_root) = chain_args("ec-");
    let with = |chain: &Vec<String>, first: &[&'static str]| -> Vec<String> { first.iter().map(|word| word.to_string()).chain(chain.iter().cloned()).collect() };
    // Only CBC, with ECDHE or RSA key transport; only RSA key transport
    // with GCM: no suite in common - the server says so.
    for cipher in ["ECDHE-RSA-AES128-SHA", "AES128-SHA", "AES128-GCM-SHA256", "AES256-SHA256"] {
        let args = with(&rsa, &["-tls1_2", "-cipher", cipher]);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        assert_eq!(refused(rsa_root, &args), Error::Received(Alert::HandshakeFailure as u8), "{cipher}");
    }
    // No extended master secret: refused here.
    let args = with(&ec, &["-tls1_2", "-no_ems"]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(refused(ec_root, &args), Error::Sent(Alert::HandshakeFailure));
    // The certificate still checked: the RSA chain under the ECDSA root.
    let args = with(&rsa, &["-tls1_2"]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(refused(ec_root, &args), Error::Sent(Alert::UnknownCa));
    // A 1.3 server: still 1.3, with 1.2 offered.
    let args = with(&ec, &[]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (client, page) = fetch::<Ours>(ec_root, tls12(), &args);
    assert!(page.contains("TLSv1.3"), "{page}");
    assert_eq!(client.version(), Some(Version::Tls13));
}

/// `openssl s_client` with `args` to our server (1.2 taken, ALPN h2 then
/// http/1.1), which echoes a line: what s_client said, and the server's
/// result.
fn s_client_to_our_server(ecdsa: bool, args: &[&str]) -> (String, Result<(), Error>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let serving = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let (chain, key) = if ecdsa {
            let chain = vec![std::fs::read(certs("ec-leaf.der")).unwrap(), std::fs::read(certs("ec-intermediate.der")).unwrap()];
            (chain, tls::keyfile::read(&std::fs::read(certs("ec-leaf.pk8.der")).unwrap()).unwrap())
        } else {
            let chain = vec![std::fs::read(certs("leaf.der")).unwrap(), std::fs::read(certs("intermediate.der")).unwrap()];
            (chain, ServerKey::Ed25519(std::fs::read(certs("leaf.seed")).unwrap().try_into().unwrap()))
        };
        let options = ServerOptions { tls12: true, alpn: vec![b"h2".to_vec(), b"http/1.1".to_vec()] };
        let mut server = Connection::<Ours>::server_with_options(ServerConfig { chain, key, random: random::<SERVER_RANDOM>(2) }, options).unwrap();
        pump(&mut server, &mut stream, |s| s.readable() >= 6 || s.peer_closed())?;
        let mut line = vec![0u8; server.readable()];
        server.read(&mut line);
        server.write(b"echo: ")?;
        server.write(&line)?;
        server.close();
        let _ = pump(&mut server, &mut stream, |s| !s.wants_write());
        Ok(())
    });
    let mut client = Command::new("openssl")
        .args(["s_client", "-connect", &format!("127.0.0.1:{port}")])
        .args(["-CAfile", &certs(if ecdsa { "ec-root.pem" } else { "root.pem" }), "-servername", "taaj.test", "-verify_hostname", "taaj.test", "-verify_return_error", "-ign_eof"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    client.stdin.take().unwrap().write_all(b"hello\n").unwrap();
    let output = client.wait_with_output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    (said, serving.join().unwrap())
}

#[test]
fn openssls_tls12_client_to_our_server() {
    if !have_openssl() {
        return;
    }
    for cipher in ["ECDHE-ECDSA-AES128-GCM-SHA256", "ECDHE-ECDSA-CHACHA20-POLY1305", "ECDHE-ECDSA-AES256-GCM-SHA384"] {
        // (Our P-256 certificate's curve must be in the client's groups,
        // RFC 8422 5.3: X25519 alone is refused, below.)
        for groups in ["X25519:P-256", "P-256"] {
            let (said, served) = s_client_to_our_server(true, &["-tls1_2", "-cipher", cipher, "-groups", groups, "-alpn", "http/1.1,h2"]);
            served.unwrap_or_else(|error| panic!("{cipher} {groups}: {error:?}\n{said}"));
            assert!(said.contains("Verify return code: 0 (ok)"), "{said}");
            assert!(said.contains("Protocol  : TLSv1.2") || said.contains("Protocol: TLSv1.2"), "{said}");
            assert!(said.contains(&format!("Cipher is {cipher}")), "{cipher}: {said}");
            assert!(said.contains("ALPN protocol: h2"), "our preference: {said}");
            assert!(said.contains("Extended master secret: yes"), "{said}");
            assert!(said.contains("Secure Renegotiation IS supported"), "{said}");
            assert!(said.contains("echo: hello"), "{said}");
        }
    }
    // Ed25519's key over 1.2.
    let (said, served) = s_client_to_our_server(false, &["-tls1_2"]);
    served.unwrap_or_else(|error| panic!("Ed25519: {error:?}\n{said}"));
    assert!(said.contains("Verify return code: 0 (ok)") && said.contains("echo: hello"), "{said}");
    // A 1.3 client is still spoken to in 1.3.
    let (said, served) = s_client_to_our_server(true, &[]);
    served.unwrap();
    assert!(said.contains("TLSv1.3"), "{said}");
    let (said, served) = s_client_to_our_server(true, &["-tls1_2", "-groups", "X25519"]);
    assert_eq!(served, Err(Error::Sent(Alert::HandshakeFailure)), "{said}");
    // A client that says it fell back from 1.3 (RFC 7507).
    let (said, served) = s_client_to_our_server(true, &["-tls1_2", "-fallback_scsv"]);
    assert_eq!(served, Err(Error::Sent(Alert::InappropriateFallback)), "{said}");
    // ALPN with nothing in common: no_application_protocol.
    let (said, served) = s_client_to_our_server(true, &["-tls1_2", "-alpn", "spdy/1"]);
    assert_eq!(served, Err(Error::Sent(Alert::NoApplicationProtocol)), "{said}");
}
