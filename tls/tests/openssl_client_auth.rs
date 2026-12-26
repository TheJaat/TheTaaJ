//! Client certificates and the exporter against OpenSSL (k218-eap-1), over
//! TCP on this host:
//!
//!   - our client, with an Ed25519 or ECDSA P-256 certificate, to
//!     `openssl s_server -Verify 1 -verify_return_error`, which requires
//!     one and checks it and its CertificateVerify - each cipher suite and
//!     group; s_server's -keymatexport and its key log's EXPORTER_SECRET
//!     checked against our exporter and our EAP-TLS key material;
//!   - `openssl s_client -cert` to our server that requires a client's
//!     certificate, and its -keymatexport against ours.
//!
//! Passed over, and said so, where there is no `openssl`.

use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crypto::{Ours, Suite};
use tls::{Anchors, ClientCheck, ClientConfig, ClientIdentity, Connection, KeySigner, ServerConfig, ServerKey, Trust, CLIENT_RANDOM, SERVER_RANDOM};

fn certs(name: &str) -> String {
    format!("{}/tests/certs/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(certs(name)).unwrap()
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
    let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ u64::from(salt) ^ (std::process::id() as u64) << 8;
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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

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
            Err(error) => return connection.error().map_or_else(|| panic!("{error}"), Err),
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

/// The identities: (name, leaf + intermediate, key, the root that signed
/// it).
fn identity<S: Suite + 'static>(kind: &str) -> (ClientIdentity, &'static str) {
    match kind {
        "ed" => {
            let seed: [u8; 32] = read("ed-client.seed").try_into().unwrap();
            (ClientIdentity { chain: vec![read("ed-client.der"), read("intermediate.der")], signer: Box::new(KeySigner::<S>::new(ServerKey::Ed25519(seed))) }, "root.pem")
        }
        _ => {
            let key = tls::keyfile::read(&read("ec-client.pk8.der")).unwrap();
            (ClientIdentity { chain: vec![read("ec-client.der"), read("ec-intermediate.der")], signer: Box::new(KeySigner::<S>::new(key)) }, "ec-root.pem")
        }
    }
}

/// s_server requiring a client's certificate signed under `root`, with
/// `more`; what it prints, gathered.
fn s_server(suite: &str, root: &str, keylog: &str, more: &[&str]) -> (Server, u16, Arc<Mutex<String>>) {
    for _ in 0..8 {
        let port = free_port();
        let mut child = Command::new("openssl")
            .args(["s_server", "-www", "-tls1_3", "-accept", &port.to_string(), "-ciphersuites", suite])
            .args(["-cert", &certs("leaf.pem"), "-key", &certs("leaf.key.pem"), "-cert_chain", &certs("intermediate.pem")])
            .args(["-Verify", "1", "-verify_return_error", "-verifyCAfile", &certs(root), "-CAfile", &certs(root)])
            .args(["-keymatexport", "EXPORTER_EAP_TLS_Key_Material", "-keymatexportlen", "128", "-keylogfile", keylog])
            .args(more)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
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
            let said = Arc::new(Mutex::new(String::new()));
            let gathered = said.clone();
            std::thread::spawn(move || {
                let mut line = String::new();
                while out.read_line(&mut line).is_ok_and(|n| n > 0) {
                    gathered.lock().unwrap().push_str(&line);
                    line.clear();
                }
            });
            let mut errors = child.stderr.take().unwrap();
            let gathered = said.clone();
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = errors.read_to_string(&mut text);
                gathered.lock().unwrap().push_str(&text);
            });
            return (Server(child), port, said);
        }
        let _ = child.wait();
    }
    panic!("s_server did not start, on eight ports in turn");
}

/// TLS-Exporter (RFC 8446, 7.5) from an exporter master secret, written
/// out here with HMAC alone - to check ours by.
fn exporter_by_hand(secret: &[u8], label: &[u8], context: &[u8], length: usize) -> Vec<u8> {
    let expand_label = |secret: &[u8], label: &[u8], context: &[u8], length: usize| {
        let mut info = vec![(length >> 8) as u8, length as u8, (6 + label.len()) as u8];
        info.extend_from_slice(b"tls13 ");
        info.extend_from_slice(label);
        info.push(context.len() as u8);
        info.extend_from_slice(context);
        let (mut out, mut previous) = (Vec::new(), Vec::new());
        for n in 1..=length.div_ceil(32) as u8 {
            previous = Ours::hmac_sha256(secret, &[previous.as_slice(), &info, &[n]].concat()).to_vec();
            out.extend_from_slice(&previous);
        }
        out.truncate(length);
        out
    };
    let derived = expand_label(secret, label, &Ours::sha256(b""), 32);
    expand_label(&derived, b"exporter", &Ours::sha256(context), length)
}

fn our_client_to_s_server<S: Suite + 'static>(suite: &str, kind: &str, groups: &str) {
    let keylog = format!("{}/tls-keylog-{}-{kind}-{}", std::env::temp_dir().display(), std::process::id(), groups.replace(':', "-"));
    let _ = std::fs::remove_file(&keylog);
    let (identity, root) = identity::<S>(kind);
    let (_server, port, said) = s_server(suite, root, &keylog, &["-groups", groups]);
    let anchors = Anchors::new(vec![read("root.der")]).unwrap();
    let config = ClientConfig { name: "taaj.test".into(), trust: Trust::Anchors(anchors), now: now(), random: random::<CLIENT_RANDOM>(kind.len() as u8) };
    let mut client = Connection::<S>::client_with_identity(config, identity).unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let what = format!("{suite} {kind} {groups}");
    pump(&mut client, &mut stream, Connection::is_connected).unwrap_or_else(|error| panic!("{what}: {error:?}"));
    client.write(b"GET / HTTP/1.0\r\n\r\n").unwrap();
    pump(&mut client, &mut stream, |c| c.peer_closed()).unwrap_or_else(|error| panic!("{what}: {error:?}: {}", said.lock().unwrap()));
    let mut page = vec![0u8; client.readable()];
    client.read(&mut page);
    let page = String::from_utf8_lossy(&page);
    assert!(page.starts_with("HTTP/1.0 200 ok") && page.contains("TLSv1.3"), "{what}: {page}");
    // s_server's page shows the client's certificate, which it checked.
    assert!(page.contains("ann@taaj.test"), "{what}: the client's certificate in s_server's page: {page}");
    // The key log's exporter master secret: our exporter, and our EAP-TLS
    // key material (context 0x0D, which s_server cannot be given), from it
    // by hand.
    let log = std::fs::read_to_string(&keylog).unwrap();
    let _ = std::fs::remove_file(&keylog);
    let secret = log.lines().find_map(|line| line.strip_prefix("EXPORTER_SECRET ")).map(|rest| unhex(rest.split(' ').nth(1).unwrap())).unwrap_or_else(|| panic!("{what}: no EXPORTER_SECRET in {log}"));
    let mut ours = [0u8; 128];
    client.export(b"EXPORTER_EAP_TLS_Key_Material", b"", &mut ours).unwrap();
    assert_eq!(ours.to_vec(), exporter_by_hand(&secret, b"EXPORTER_EAP_TLS_Key_Material", b"", 128), "{what}");
    assert_eq!(client.eap_tls_key_material().unwrap().to_vec(), exporter_by_hand(&secret, b"EXPORTER_EAP_TLS_Key_Material", &[0x0D], 128), "{what}");
    assert_eq!(client.eap_tls_method_id().unwrap().to_vec(), exporter_by_hand(&secret, b"EXPORTER_EAP_TLS_Method-Id", &[0x0D], 64), "{what}");
    // And s_server's own -keymatexport, if it printed one (with -www it
    // may not): the same as ours with no context.
    let printed = said.lock().unwrap().clone();
    if let Some(material) = printed.lines().find_map(|line| line.trim().strip_prefix("Keying material: ")) {
        assert_eq!(material.trim(), hex(&ours), "{what}");
    }
}

#[test]
fn our_client_with_a_certificate_to_s_server() {
    if !have_openssl() {
        return;
    }
    fn each<S: Suite + 'static>() {
        for suite in ["TLS_AES_128_GCM_SHA256", "TLS_CHACHA20_POLY1305_SHA256"] {
            for kind in ["ed", "ec"] {
                our_client_to_s_server::<S>(suite, kind, "X25519MLKEM768:X25519:P-256");
            }
        }
        for groups in ["X25519MLKEM768", "X25519", "P-256"] {
            for kind in ["ed", "ec"] {
                our_client_to_s_server::<S>("TLS_AES_128_GCM_SHA256", kind, groups);
            }
        }
    }
    each::<Ours>();
    #[cfg(feature = "audited")]
    each::<crypto::Audited>();
}

/// s_server asking for ECDSA only, our client's key Ed25519's: it sends
/// no certificate, and s_server, which requires one, refuses.
#[test]
fn s_server_refuses_a_client_with_no_scheme_it_takes() {
    if !have_openssl() {
        return;
    }
    let keylog = format!("{}/tls-keylog-{}-sigalgs", std::env::temp_dir().display(), std::process::id());
    let (identity, root) = identity::<Ours>("ed");
    let (_server, port, said) = s_server("TLS_AES_128_GCM_SHA256", root, &keylog, &["-client_sigalgs", "ecdsa_secp256r1_sha256"]);
    let anchors = Anchors::new(vec![read("root.der")]).unwrap();
    let config = ClientConfig { name: "taaj.test".into(), trust: Trust::Anchors(anchors), now: now(), random: random::<CLIENT_RANDOM>(40) };
    let mut client = Connection::<Ours>::client_with_identity(config, identity).unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _ = pump(&mut client, &mut stream, Connection::is_connected);
    let _ = client.write(b"GET / HTTP/1.0\r\n\r\n");
    let ended = pump(&mut client, &mut stream, |c| c.peer_closed() || c.error().is_some());
    let _ = std::fs::remove_file(&keylog);
    assert_eq!(ended.err().or(client.error()), Some(tls::Error::Received(116)), "certificate_required: {}", said.lock().unwrap());
}

/// s_client with a certificate to our server that requires one: our
/// server checks its chain and CertificateVerify; s_client's
/// -keymatexport is our exporter's.
fn s_client_to_our_server(kind: &str, suite: &str) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let serving = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let chain = vec![read("leaf.der"), read("intermediate.der")];
        let key = ServerKey::Ed25519(read("leaf.seed").try_into().unwrap());
        let anchors = Anchors::new(vec![read("root.der"), read("ec-root.der")]).unwrap();
        let mut server = Connection::<Ours>::server_asking_client(ServerConfig { chain, key, random: random::<SERVER_RANDOM>(2) }, ClientCheck { anchors, now: now(), required: true }).unwrap();
        pump(&mut server, &mut stream, |s| s.readable() >= 6 || s.peer_closed()).unwrap();
        let leaf = server.client_certificate().first().cloned();
        let mut material = [0u8; 128];
        server.export(b"EXPORTER_EAP_TLS_Key_Material", b"", &mut material).unwrap();
        server.write(b"echo\n").unwrap();
        server.close();
        let _ = pump(&mut server, &mut stream, |s| !s.wants_write());
        (leaf, material)
    });
    let (cert, key, chain) = match kind {
        "ed" => ("ed-client.pem", "ed-client.key.pem", "intermediate.pem"),
        _ => ("ec-client.pem", "ec-client.key.pem", "ec-intermediate.pem"),
    };
    let mut client = Command::new("openssl")
        .args(["s_client", "-tls1_3", "-connect", &format!("127.0.0.1:{port}"), "-ciphersuites", suite])
        .args(["-CAfile", &certs("root.pem"), "-servername", "taaj.test", "-verify_return_error", "-ign_eof"])
        .args(["-cert", &certs(cert), "-key", &certs(key), "-cert_chain", &certs(chain)])
        .args(["-keymatexport", "EXPORTER_EAP_TLS_Key_Material", "-keymatexportlen", "128"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    client.stdin.take().unwrap().write_all(b"hello\n").unwrap();
    let output = client.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    let (leaf, material) = serving.join().unwrap();
    let expected_leaf = read(if kind == "ed" { "ed-client.der" } else { "ec-client.der" });
    assert_eq!(leaf.as_ref(), Some(&expected_leaf), "{kind}: {said}");
    let printed = said.lines().find_map(|line| line.trim().strip_prefix("Keying material: ")).unwrap_or_else(|| panic!("{kind}: {said}"));
    assert_eq!(printed.trim(), hex(&material), "{kind} {suite}");
}

#[test]
fn s_client_with_a_certificate_to_our_server() {
    if !have_openssl() {
        return;
    }
    for suite in ["TLS_AES_128_GCM_SHA256", "TLS_CHACHA20_POLY1305_SHA256"] {
        s_client_to_our_server("ed", suite);
        s_client_to_our_server("ec", suite);
    }
}
