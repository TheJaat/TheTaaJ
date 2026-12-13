//! This crate against OpenSSL, over TCP on this host: its client to
//! `openssl s_server`, and `openssl s_client` to its server - each cipher
//! suite, the certificates of tests/certs (Ed25519; and RSA and ECDSA,
//! tls-2, for our client). OpenSSL checks our server's chain and name; we
//! check its. Passed over, and said so, where there is no `openssl`.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crypto::{Ours, Suite};
use tls::{Anchors, ClientConfig, Connection, ServerConfig, ServerKey, Trust, CLIENT_RANDOM, SERVER_RANDOM};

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

/// A port free now.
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

/// Seconds since 1970, now.
fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Moves bytes between `connection` and `stream` until `done` says so,
/// or the time is up. What arrived is in the connection.
fn pump<S: Suite>(connection: &mut Connection<S>, stream: &mut TcpStream, done: impl Fn(&Connection<S>) -> bool) -> Result<(), tls::Error> {
    stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut buffer = [0u8; 8192];
    while Instant::now() < deadline {
        let out = connection.take_output();
        if !out.is_empty() {
            stream.write_all(&out).unwrap();
        }
        if done(connection) {
            return Ok(());
        }
        match stream.read(&mut buffer) {
            Ok(0) => return connection.error().map_or(Ok(()), Err),
            Ok(n) => connection.receive(&buffer[..n])?,
            Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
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

/// `openssl s_server` with the leaf and its chain, answering HTTP with a
/// page of what it did (-www); `more`, its other options. Its port: one
/// free when asked, taken by s_server once it says ACCEPT - and if another
/// took that port first, s_server ends, and another port is tried. (A
/// connection made to see whether it listens could reach whoever took the
/// port instead.)
fn s_server(suite: &str, more: &[&str]) -> (Server, u16) {
    s_server_with(suite, "", more)
}

/// As `s_server`, with the chain `kind` (`rsa-`, `ec-`, `ec384-`; "" for
/// Ed25519's) - its leaf, the leaf's key and the intermediate.
fn s_server_with(suite: &str, kind: &str, more: &[&str]) -> (Server, u16) {
    let intermediate = match kind {
        "" => "intermediate.pem",
        "rsa-" => "rsa-intermediate.pem",
        _ => "ec-intermediate.pem",
    };
    let (leaf, key) = (format!("{kind}leaf.pem"), format!("{kind}leaf.key.pem"));
    use std::io::BufRead;
    for _ in 0..8 {
        let port = free_port();
        let mut child = Command::new("openssl")
            .args(["s_server", "-www", "-tls1_3", "-accept", &port.to_string(), "-ciphersuites", suite])
            .args(["-cert", &certs(&leaf), "-key", &certs(&key), "-cert_chain", &certs(intermediate)])
            .args(more)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        let mut listening = false;
        while out.read_line(&mut line).is_ok_and(|n| n > 0) {
            if line.starts_with("ACCEPT") {
                listening = true;
                break;
            }
            line.clear();
        }
        if listening {
            // What it says from now on, read and dropped: a full pipe would
            // stop it.
            std::thread::spawn(move || std::io::copy(&mut out, &mut std::io::sink()));
            return (Server(child), port);
        }
        let _ = child.wait();
    }
    panic!("s_server did not start, on eight ports in turn");
}

fn our_client_to_s_server(suite: &str, cipher: tls::keys::Cipher, more: &[&str]) {
    let (_server, port) = s_server(suite, more);
    let anchors = Anchors::new(vec![std::fs::read(certs("root.der")).unwrap()]).unwrap();
    let config = ClientConfig { name: "taaj.test".into(), trust: Trust::Anchors(anchors), now: now(), random: random::<CLIENT_RANDOM>(1) };
    let mut client = Connection::<Ours>::client(config).unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    pump(&mut client, &mut stream, Connection::is_connected).unwrap();
    assert_eq!(client.cipher(), cipher);
    client.write(b"GET / HTTP/1.0\r\n\r\n").unwrap();
    pump(&mut client, &mut stream, |c| c.peer_closed()).unwrap();
    let mut page = vec![0u8; client.readable()];
    client.read(&mut page);
    let page = String::from_utf8_lossy(&page);
    assert!(page.starts_with("HTTP/1.0 200 ok"), "{page}");
    assert!(page.contains("TLSv1.3"), "{page}");
}

/// Our client to s_server with an RSA or ECDSA chain: the chain checked
/// to its root, and the server's CertificateVerify - RSA-PSS with the hash
/// `-sigalgs` makes it use, or ECDSA - checked; then a page read.
fn public_web_server<S: Suite>(kind: &str, root: &str, sigalgs: Option<&str>) {
    let more: Vec<&str> = sigalgs.map(|sigalgs| vec!["-sigalgs", sigalgs]).unwrap_or_default();
    let (_server, port) = s_server_with("TLS_AES_128_GCM_SHA256", kind, &more);
    let anchors = Anchors::new(vec![std::fs::read(certs(root)).unwrap()]).unwrap();
    let config = ClientConfig { name: "taaj.test".into(), trust: Trust::Anchors(anchors), now: now(), random: random::<CLIENT_RANDOM>(5) };
    let mut client = Connection::<S>::client(config).unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    pump(&mut client, &mut stream, Connection::is_connected).unwrap_or_else(|error| panic!("{kind} {sigalgs:?}: {error:?}"));
    client.write(b"GET / HTTP/1.0\r\n\r\n").unwrap();
    pump(&mut client, &mut stream, |c| c.peer_closed()).unwrap();
    let mut page = vec![0u8; client.readable()];
    client.read(&mut page);
    let page = String::from_utf8_lossy(&page);
    assert!(page.starts_with("HTTP/1.0 200 ok") && page.contains("TLSv1.3"), "{kind} {sigalgs:?}: {page}");
}

#[test]
fn our_client_to_rsa_and_ecdsa_servers() {
    if !have_openssl() {
        return;
    }
    fn each<S: Suite>() {
        for sigalgs in ["rsa_pss_rsae_sha256", "rsa_pss_rsae_sha384", "rsa_pss_rsae_sha512"] {
            public_web_server::<S>("rsa-", "rsa-root.der", Some(sigalgs));
        }
        public_web_server::<S>("ec-", "ec-root.der", None);
        public_web_server::<S>("ec384-", "ec-root.der", None);
    }
    each::<Ours>();
    #[cfg(feature = "audited")]
    each::<crypto::Audited>();
}

/// Our client to s_server with `-groups` (tls-4): with only P-256, which
/// our first share is not, s_server sends a HelloRetryRequest and our
/// client answers with a P-256 share; the handshake's Finished messages
/// check the transcript, message_hash and all. With X25519 too, no retry.
#[test]
fn our_client_by_group() {
    if !have_openssl() {
        return;
    }
    fn each<S: Suite>() {
        // X25519MLKEM768 alone (mlkem-1): our first share, so no retry;
        // with P-256 alone, the retry's transcript holds the hash of a
        // ClientHello of 1.5 KB.
        for groups in ["X25519MLKEM768", "X25519MLKEM768:X25519", "P-256", "X25519", "P-256:X25519", "X25519:P-256"] {
            let (_server, port) = s_server("TLS_AES_128_GCM_SHA256", &["-groups", groups]);
            let anchors = Anchors::new(vec![std::fs::read(certs("root.der")).unwrap()]).unwrap();
            let config = ClientConfig { name: "taaj.test".into(), trust: Trust::Anchors(anchors), now: now(), random: random::<CLIENT_RANDOM>(9) };
            let mut client = Connection::<S>::client(config).unwrap();
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            pump(&mut client, &mut stream, Connection::is_connected).unwrap_or_else(|error| panic!("-groups {groups}: {error:?}"));
            client.write(b"GET / HTTP/1.0\r\n\r\n").unwrap();
            pump(&mut client, &mut stream, |c| c.peer_closed()).unwrap();
            let mut page = vec![0u8; client.readable()];
            client.read(&mut page);
            let page = String::from_utf8_lossy(&page);
            assert!(page.starts_with("HTTP/1.0 200 ok") && page.contains("TLSv1.3"), "-groups {groups}: {page}");
        }
    }
    each::<Ours>();
    #[cfg(feature = "audited")]
    each::<crypto::Audited>();
}

#[test]
fn our_client_to_openssls_server() {
    if !have_openssl() {
        return;
    }
    our_client_to_s_server("TLS_AES_128_GCM_SHA256", tls::keys::Cipher::Aes128Gcm, &[]);
    our_client_to_s_server("TLS_CHACHA20_POLY1305_SHA256", tls::keys::Cipher::ChaCha20Poly1305, &[]);
    // A server that asks for a client's certificate, and goes on without
    // one: the client answers with none, as the standard allows.
    our_client_to_s_server("TLS_AES_128_GCM_SHA256", tls::keys::Cipher::Aes128Gcm, &["-verify", "1"]);
}

/// Our server, echoing a line back, and `openssl s_client` checking it:
/// the chain to root.pem, the name, and the echo.
fn s_client_to_our_server(suite: &str) {
    s_client_to_a_server::<Ours>(suite, false, None);
}

/// As above; with `ecdsa`, our server's key is ECDSA P-256 (tls-3), read
/// from its PKCS #8 file, and s_client trusts only the ECDSA root.
/// `groups`, if any, is s_client's -groups: its key share is the first's
/// (tls-4: our server takes X25519's or P-256's). `S` is the server's
/// suite.
fn s_client_to_a_server<S: Suite>(suite: &str, ecdsa: bool, groups: Option<&str>) {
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
        let mut server = Connection::<S>::server(ServerConfig { chain, key, random: random::<SERVER_RANDOM>(2) }).unwrap();
        pump(&mut server, &mut stream, |s| s.readable() >= 6 || s.peer_closed()).unwrap();
        let mut line = vec![0u8; server.readable()];
        server.read(&mut line);
        server.write(b"echo: ").unwrap();
        server.write(&line).unwrap();
        server.close();
        let _ = pump(&mut server, &mut stream, |s| !s.wants_write());
        line
    });
    let mut client = Command::new("openssl")
        .args(["s_client", "-tls1_3", "-connect", &format!("127.0.0.1:{port}"), "-ciphersuites", suite])
        .args(["-CAfile", &certs(if ecdsa { "ec-root.pem" } else { "root.pem" }), "-servername", "taaj.test", "-verify_hostname", "taaj.test", "-verify_return_error", "-ign_eof"])
        .args(groups.map(|groups| vec!["-groups", groups]).unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    client.stdin.take().unwrap().write_all(b"hello\n").unwrap();
    let output = client.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert_eq!(serving.join().unwrap(), b"hello\n");
    assert!(said.contains("Verify return code: 0 (ok)"), "{said}");
    assert!(said.contains(&format!("Cipher is {suite}")) || said.contains(&format!("Ciphersuite: {suite}")), "{said}");
    assert!(said.contains("echo: hello"), "{said}");
    if let Some(groups) = groups {
        let p256 = said.contains("prime256v1") || said.contains("secp256r1") || said.contains("P-256");
        assert_eq!(p256, groups.starts_with("P-256"), "the group, for -groups {groups}: {said}");
        let hybrid = said.contains("Negotiated TLS1.3 group: X25519MLKEM768");
        assert_eq!(hybrid, groups.starts_with("X25519MLKEM768"), "the group, for -groups {groups}: {said}");
    }
    if ecdsa {
        // OpenSSL names what our CertificateVerify was signed with.
        assert!(said.contains("Peer signature type: ecdsa_secp256r1_sha256") || said.contains("Peer signature type: ECDSA"), "{said}");
    }
}

#[test]
fn openssls_client_to_our_ecdsa_server() {
    if !have_openssl() {
        return;
    }
    s_client_to_a_server::<Ours>("TLS_AES_128_GCM_SHA256", true, None);
    s_client_to_a_server::<Ours>("TLS_CHACHA20_POLY1305_SHA256", true, None);
}

/// s_client with only X25519MLKEM768 (mlkem-1), with it first, with only
/// P-256, with P-256 first, and with only X25519 (tls-4): our server takes
/// the share it is sent. OpenSSL names the group it used. Our server in
/// each suite: with the audited one, mlkem-native encapsulates to
/// OpenSSL's ML-KEM key (mlkem-2).
#[test]
fn openssls_client_to_our_server_by_group() {
    if !have_openssl() {
        return;
    }
    for groups in ["X25519MLKEM768", "X25519MLKEM768:X25519", "P-256", "P-256:X25519", "X25519"] {
        s_client_to_a_server::<Ours>("TLS_AES_128_GCM_SHA256", false, Some(groups));
        #[cfg(feature = "audited")]
        s_client_to_a_server::<crypto::Audited>("TLS_AES_128_GCM_SHA256", false, Some(groups));
    }
}

#[test]
fn openssls_client_to_our_server() {
    if !have_openssl() {
        return;
    }
    s_client_to_our_server("TLS_AES_128_GCM_SHA256");
    s_client_to_our_server("TLS_CHACHA20_POLY1305_SHA256");
}
