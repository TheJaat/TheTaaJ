//! The C names (`--features c`, k235-web-1): taaj/tls.h's calls, as a C
//! program makes them, against a server of this crate in memory and
//! against `openssl s_server` over TCP on this host. A server whose
//! certificate is not for the name asked, not trusted or not valid now
//! is refused, and taaj_tls_error and taaj_tls_certificate_refused say
//! so. Options at creation (tls12-1): the ones refused, ALPN, TLS 1.2
//! against `openssl s_server -tls1_2`, and what the calls say was
//! agreed. (TLS 1.2 against this crate's own server, and the worn-out
//! key's words, are in src/tests12.rs: a 1.2-only server is the crate's
//! private switch.)
#![cfg(feature = "c")]

use std::ffi::{CStr, CString};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::time::{Duration, Instant};

use crypto::Ours;
use tls::c::*;
use tls::{Connection, ServerConfig, ServerKey, ServerOptions, CLIENT_RANDOM, SERVER_RANDOM};

fn certs(name: &str) -> String {
    format!("{}/tests/certs/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(certs(name)).unwrap()
}

/// 2030-01-01: inside every test certificate's years.
const NOW: i64 = 1_893_456_000;

/// A trust of these certificates, each added through the C call.
fn trust(names: &[&str]) -> *mut TaajTlsTrust {
    let trust = taaj_tls_trust_new();
    for name in names {
        let der = read(name);
        assert_eq!(unsafe { taaj_tls_trust_add(trust, der.as_ptr(), der.len()) }, 0, "{name}");
    }
    trust
}

fn client(host: &str, trust: *const TaajTlsTrust, now: i64) -> *mut TaajTls {
    let host = CString::new(host).unwrap();
    let random = [0x5Au8; CLIENT_RANDOM];
    unsafe { taaj_tls_client_with(host.as_ptr(), trust, now, random.as_ptr()) }
}

fn server(chain: &[&str], seed: &str) -> Connection<Ours> {
    let chain = chain.iter().map(|name| read(name)).collect();
    let seed: [u8; 32] = read(seed).try_into().unwrap();
    Connection::server(ServerConfig { chain, key: ServerKey::Ed25519(seed), random: [3; SERVER_RANDOM] }).unwrap()
}

/// All the client has to send, taken in pieces of `piece` bytes.
fn take(tls: *mut TaajTls, piece: usize) -> Vec<u8> {
    let mut all = Vec::new();
    let mut buffer = vec![0u8; piece];
    loop {
        let pending = unsafe { taaj_tls_output_pending(tls) };
        let n = unsafe { taaj_tls_output(tls, buffer.as_mut_ptr(), buffer.len()) };
        assert!(n <= piece && (n == 0) == (pending == 0));
        if n == 0 {
            return all;
        }
        all.extend_from_slice(&buffer[..n]);
    }
}

/// Bytes between the C client and the server until neither has more:
/// the client's last taaj_tls_receive's answer.
fn talk(tls: *mut TaajTls, server: &mut Connection<Ours>, piece: usize) -> i32 {
    let mut status = 0;
    for _ in 0..16 {
        let to_server = take(tls, piece);
        let to_client = server.take_output();
        if to_server.is_empty() && to_client.is_empty() {
            break;
        }
        if !to_server.is_empty() {
            let _ = server.receive(&to_server);
        }
        if !to_client.is_empty() && status == 0 {
            status = unsafe { taaj_tls_receive(tls, to_client.as_ptr(), to_client.len()) };
        }
    }
    status
}

fn error(tls: *const TaajTls) -> Option<String> {
    let message = unsafe { taaj_tls_error(tls) };
    (!message.is_null()).then(|| unsafe { CStr::from_ptr(message) }.to_string_lossy().into_owned())
}

#[test]
fn a_trust_takes_only_certificates_it_reads() {
    let trust = taaj_tls_trust_new();
    let root = read("root.der");
    let p521 = read("ec-p521.der");
    unsafe {
        assert_eq!(taaj_tls_trust_count(trust), 0);
        assert_eq!(taaj_tls_trust_add(trust, b"not a certificate".as_ptr(), 17), -1);
        assert_eq!(taaj_tls_trust_add(trust, ptr::null(), 0), -1, "nothing");
        assert_eq!(taaj_tls_trust_add(trust, p521.as_ptr(), p521.len()), -1, "a P-521 key: not read, left out");
        assert_eq!(taaj_tls_trust_add(trust, root.as_ptr(), root.len() - 1), -1, "cut short");
        assert_eq!(taaj_tls_trust_count(trust), 0);
        assert_eq!(taaj_tls_trust_add(trust, root.as_ptr(), root.len()), 0);
        assert_eq!(taaj_tls_trust_count(trust), 1);
        assert_eq!(taaj_tls_trust_add(ptr::null_mut(), root.as_ptr(), root.len()), -1);
        assert_eq!(taaj_tls_trust_count(ptr::null()), 0);
        taaj_tls_trust_free(trust);
        taaj_tls_trust_free(ptr::null_mut());
    }
}

#[test]
fn a_client_is_made_only_for_a_name() {
    let trust = trust(&["root.der"]);
    let random = [1u8; CLIENT_RANDOM];
    unsafe {
        assert!(taaj_tls_client_with(ptr::null(), trust, NOW, random.as_ptr()).is_null());
        assert!(taaj_tls_client_with(c"taaj.test".as_ptr(), ptr::null(), NOW, random.as_ptr()).is_null(), "no trust: no client");
        assert!(taaj_tls_client_with(c"taaj.test".as_ptr(), trust, NOW, ptr::null()).is_null());
        for bad in [c"", c"a..b", c"space here", c"caf\xc3\xa9.test", c"x\xff", c"/path"] {
            assert!(taaj_tls_client_with(bad.as_ptr(), trust, NOW, random.as_ptr()).is_null(), "{bad:?}");
        }
        let tls = taaj_tls_client_with(c"taaj.test".as_ptr(), trust, NOW, random.as_ptr());
        assert!(!tls.is_null());
        assert_eq!(taaj_tls_connected(tls), 0);
        assert!(taaj_tls_output_pending(tls) > 0, "its ClientHello, ready");
        assert_eq!(taaj_tls_write(tls, b"early".as_ptr(), 5), -1, "not connected yet");
        assert!(error(tls).is_none(), "and that ends nothing");
        taaj_tls_free(tls);
        taaj_tls_trust_free(trust);
    }
}

/// A whole conversation through the C calls: the handshake, a request,
/// an answer bigger than a record, close_notify each way. The bytes to
/// send are taken in pieces of several sizes.
#[test]
fn a_conversation_through_the_c_calls() {
    for piece in [1usize, 7, 100, 16 << 10] {
        let trust = trust(&["root.der"]);
        let tls = client("taaj.test", trust, NOW);
        // The trust is the program's to free while the connection lives.
        unsafe { taaj_tls_trust_free(trust) };
        let mut server = server(&["leaf.der", "intermediate.der"], "leaf.seed");
        assert_eq!(talk(tls, &mut server, piece), 0, "piece {piece}");
        unsafe {
            assert_eq!(taaj_tls_connected(tls), 1);
            assert!(server.is_connected());
            let request = b"GET / HTTP/1.1\r\nHost: taaj.test\r\n\r\n";
            assert_eq!(taaj_tls_write(tls, request.as_ptr(), request.len()), 0);
            talk(tls, &mut server, piece);
            let mut got = [0u8; 64];
            let n = server.read(&mut got);
            assert_eq!(&got[..n], request);
            let answer: Vec<u8> = (0..40_000u32).map(|n| (n % 251) as u8).collect();
            server.write(&answer).unwrap();
            server.close();
            assert_eq!(talk(tls, &mut server, piece), 0);
            let mut read = Vec::new();
            let mut buffer = [0u8; 999];
            loop {
                let n = taaj_tls_read(tls, buffer.as_mut_ptr(), buffer.len());
                if n == 0 {
                    break;
                }
                read.extend_from_slice(&buffer[..n]);
            }
            assert_eq!(read, answer);
            assert_eq!(taaj_tls_peer_closed(tls), 1);
            taaj_tls_close(tls);
            talk(tls, &mut server, piece);
            assert!(server.peer_closed());
            assert!(error(tls).is_none());
            assert_eq!(taaj_tls_certificate_refused(tls), 0);
            assert_eq!(taaj_tls_write(tls, b"x".as_ptr(), 1), -1, "written after close");
            taaj_tls_free(tls);
        }
    }
}

/// Each certificate that will not do: refused, the server told, and the
/// C calls say why - a certificate fault, in words.
#[test]
fn certificates_that_will_not_do() {
    let cases: &[(&str, &[&str], &[&str], &str, i64, &str)] = &[
        ("other.test", &["root.der"], &["leaf.der", "intermediate.der"], "leaf.seed", NOW, "not good, or not for this name"),
        ("x.y.wild.taaj.test", &["root.der"], &["leaf.der", "intermediate.der"], "leaf.seed", NOW, "not for this name"),
        ("10.0.2.3", &["root.der"], &["leaf.der", "intermediate.der"], "leaf.seed", NOW, "not for this name"),
        ("taaj.test", &["other-root.der"], &["leaf.der", "intermediate.der"], "leaf.seed", NOW, "signed by no one trusted"),
        ("taaj.test", &["root.der"], &["leaf.der"], "leaf.seed", NOW, "signed by no one trusted"),
        ("taaj.test", &[], &["leaf.der", "intermediate.der"], "leaf.seed", NOW, "signed by no one trusted"),
        ("taaj.test", &["root.der"], &["expired.der", "intermediate.der"], "expired.seed", NOW, "not valid now"),
        ("taaj.test", &["root.der"], &["leaf.der", "intermediate.der"], "leaf.seed", 1_700_000_000, "not valid now"),
    ];
    for &(name, roots, chain, seed, now, why) in cases {
        let trust = trust(roots);
        let tls = client(name, trust, now);
        assert!(!tls.is_null(), "{name}");
        let mut server = server(chain, seed);
        assert_eq!(talk(tls, &mut server, 512), -1, "{name} {chain:?}");
        let message = error(tls).unwrap_or_else(|| panic!("{name}: no error said"));
        assert!(message.starts_with("the server's certificate was refused: ") && message.contains(why), "{name} {chain:?}: {message}");
        unsafe {
            assert_eq!(taaj_tls_certificate_refused(tls), 1, "{name}");
            assert_eq!(taaj_tls_connected(tls), 0);
            assert!(server.error().is_some(), "{name}: the server was told");
            let more = b"after";
            assert_eq!(taaj_tls_receive(tls, more.as_ptr(), more.len()), -1, "ended stays ended");
            assert_eq!(taaj_tls_write(tls, more.as_ptr(), more.len()), -1);
            taaj_tls_free(tls);
            taaj_tls_trust_free(trust);
        }
    }
}

/// A fault that is not the certificate's: refused, and not said to be
/// the certificate's.
#[test]
fn a_broken_server_is_not_a_certificate_fault() {
    let trust = trust(&["root.der"]);
    let tls = client("taaj.test", trust, NOW);
    let _ = take(tls, 4096);
    // A record of the wrong kind, then nonsense.
    let junk = [22u8, 3, 3, 0, 4, 99, 0, 0, 0];
    unsafe {
        assert_eq!(taaj_tls_receive(tls, junk.as_ptr(), junk.len()), -1);
        let message = error(tls).unwrap();
        assert!(message.starts_with("the connection was refused: "), "{message}");
        assert_eq!(taaj_tls_certificate_refused(tls), 0);
        assert!(taaj_tls_output_pending(tls) > 0, "the alert, to send");
        taaj_tls_free(tls);
        taaj_tls_trust_free(trust);
        // And none of them minds NULL.
        assert_eq!(taaj_tls_receive(ptr::null_mut(), junk.as_ptr(), junk.len()), -1);
        assert_eq!(taaj_tls_output(ptr::null_mut(), ptr::null_mut(), 0), 0);
        assert_eq!(taaj_tls_read(ptr::null_mut(), ptr::null_mut(), 0), 0);
        assert_eq!(taaj_tls_write(ptr::null_mut(), ptr::null(), 0), -1);
        assert_eq!(taaj_tls_connected(ptr::null()), 0);
        assert_eq!(taaj_tls_peer_closed(ptr::null()), 0);
        assert_eq!(taaj_tls_certificate_refused(ptr::null()), 0);
        assert!(taaj_tls_error(ptr::null()).is_null());
        taaj_tls_close(ptr::null_mut());
        taaj_tls_free(ptr::null_mut());
    }
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `openssl s_server -www` with the ECDSA chain (a P-256 leaf for
/// taaj.test and 10.0.2.2), on a free port; None without openssl.
fn s_server() -> Option<(Server, u16)> {
    s_server_with(&["-tls1_3"])
}

/// The same with these arguments for its version and the rest.
fn s_server_with(arguments: &[&str]) -> Option<(Server, u16)> {
    use std::io::BufRead;
    if !Command::new("openssl").arg("version").output().is_ok_and(|output| output.status.success()) {
        eprintln!("no openssl here: the test against it is passed over");
        return None;
    }
    for _ in 0..8 {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut child = Command::new("openssl")
            .args(["s_server", "-www", "-accept", &port.to_string()])
            .args(arguments)
            .args(["-cert", &certs("ec-leaf.pem"), "-key", &certs("ec-leaf.key.pem"), "-cert_chain", &certs("ec-intermediate.pem")])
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
                return Some((Server(child), port));
            }
            line.clear();
        }
        let _ = child.wait();
    }
    panic!("s_server did not start, on eight ports in turn");
}

/// The C calls over TCP to OpenSSL's server, as a C program moves the
/// bytes: until `done`, or the server closes, or ten seconds.
fn pump(tls: *mut TaajTls, stream: &mut TcpStream, done: impl Fn(*mut TaajTls) -> bool) -> i32 {
    stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut buffer = [0u8; 8192];
    while Instant::now() < deadline {
        let out = take(tls, 4096);
        if !out.is_empty() {
            stream.write_all(&out).unwrap();
        }
        if done(tls) {
            return 0;
        }
        match stream.read(&mut buffer) {
            Ok(0) => return 0,
            Ok(n) => {
                if unsafe { taaj_tls_receive(tls, buffer.as_ptr(), n) } != 0 {
                    let out = take(tls, 4096);
                    let _ = stream.write_all(&out);
                    return -1;
                }
            }
            Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return -1,
        }
    }
    panic!("timed out: {:?}", error(tls));
}

#[test]
fn to_openssls_server_by_name_and_not() {
    let Some((_server, port)) = s_server() else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let trust = trust(&["ec-root.der"]);
    // The right name: connected, a page read.
    let tls = client("taaj.test", trust, now);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert_eq!(pump(tls, &mut stream, |tls| unsafe { taaj_tls_connected(tls) } == 1), 0, "{:?}", error(tls));
    let request = b"GET / HTTP/1.0\r\n\r\n";
    unsafe { assert_eq!(taaj_tls_write(tls, request.as_ptr(), request.len()), 0) };
    pump(tls, &mut stream, |tls| unsafe { taaj_tls_peer_closed(tls) } == 1);
    let mut page = vec![0u8; 1 << 16];
    let n = unsafe { taaj_tls_read(tls, page.as_mut_ptr(), page.len()) };
    let page = String::from_utf8_lossy(&page[..n]);
    assert!(page.starts_with("HTTP/1.0 200 ok") && page.contains("TLSv1.3"), "{page}");
    unsafe { taaj_tls_free(tls) };
    // s_server serves one connection at a time: this one closed first.
    drop(stream);
    // Another name for the same server: refused as the certificate's fault.
    let tls = client("wrong.test", trust, now);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert_eq!(pump(tls, &mut stream, |tls| unsafe { taaj_tls_connected(tls) } == 1), -1);
    let message = error(tls).unwrap();
    assert!(message.contains("not for this name"), "{message}");
    unsafe {
        assert_eq!(taaj_tls_certificate_refused(tls), 1);
        taaj_tls_free(tls);
        taaj_tls_trust_free(trust);
    }
}

/// Options of the size this library knows, from `min_version` and the
/// names.
fn options(min_version: i32, names: &[*const std::ffi::c_char]) -> TaajTlsOptions {
    TaajTlsOptions { size: std::mem::size_of::<TaajTlsOptions>(), min_version, alpn: names.as_ptr(), alpn_count: names.len() }
}

fn client_options(host: &std::ffi::CStr, trust: *const TaajTlsTrust, options: *const TaajTlsOptions, now: i64) -> *mut TaajTls {
    let random = [0x5Au8; CLIENT_RANDOM];
    unsafe { taaj_tls_client_options_with(host.as_ptr(), trust, options, now, random.as_ptr()) }
}

/// Options that are not ones allowed: no client. NULL options, and
/// options of none, give today's client: its ClientHello is byte for
/// byte taaj_tls_client_with's.
#[test]
fn options_refused_and_options_of_none() {
    let trust = trust(&["root.der"]);
    let made = |options: &TaajTlsOptions| {
        let tls = client_options(c"taaj.test", trust, options, NOW);
        unsafe { taaj_tls_free(tls) };
        !tls.is_null()
    };
    let long = CString::new(vec![b'a'; 256]).unwrap();
    let longest = CString::new(vec![b'a'; 255]).unwrap();
    assert!(made(&options(0, &[])));
    assert!(made(&options(TLS_1_3, &[])));
    assert!(made(&options(TLS_1_2, &[c"h2".as_ptr(), c"http/1.1".as_ptr(), longest.as_ptr()])));
    for version in [1, 0x0300, 0x0301, 0x0302, 0x0305, -1, 0x0403] {
        assert!(!made(&options(version, &[])), "min_version {version:#x}");
    }
    assert!(!made(&options(0, &[c"".as_ptr()])), "an empty name");
    assert!(!made(&options(0, &[long.as_ptr()])), "256 bytes");
    assert!(!made(&options(0, &[c"h2".as_ptr(), c"h2".as_ptr()])), "twice");
    assert!(!made(&options(0, &[c"h2".as_ptr(), ptr::null()])), "a NULL name");
    assert!(!made(&TaajTlsOptions { alpn: ptr::null(), ..options(0, &[c"h2".as_ptr()]) }), "names counted, none given");
    let one = [c"h2".as_ptr()];
    assert!(!made(&TaajTlsOptions { alpn_count: usize::MAX, ..options(0, &one) }), "a count no list has: refused before reading");
    assert!(!made(&TaajTlsOptions { alpn_count: 0x8000, ..options(0, &one) }), "more names than ALPN holds");
    // Names past what ALPN's list holds (2^16 - 3 bytes encoded).
    let many: Vec<CString> = (0..300).map(|n| CString::new(format!("{n:0>250}")).unwrap()).collect();
    let pointers: Vec<_> = many.iter().map(|name| name.as_ptr()).collect();
    assert!(!made(&options(0, &pointers)), "too many names");
    assert!(made(&options(0, &pointers[..200])), "200 names of 250 bytes fit");
    // The size: smaller than this version's refused; larger only with
    // the rest zero (fields a later version knows, not asked for).
    let known = std::mem::size_of::<TaajTlsOptions>();
    assert!(!made(&TaajTlsOptions { size: known - 1, ..options(0, &[]) }));
    assert!(!made(&TaajTlsOptions { size: 0, ..options(0, &[]) }));
    assert!(!made(&TaajTlsOptions { size: usize::MAX, ..options(0, &[]) }), "a size no struct has");
    #[repr(C)]
    struct Later {
        options: TaajTlsOptions,
        more: [u64; 4],
    }
    let mut later = Later { options: TaajTlsOptions { size: std::mem::size_of::<Later>(), ..options(TLS_1_2, &[]) }, more: [0; 4] };
    let tls = client_options(c"taaj.test", trust, &later.options, NOW);
    assert!(!tls.is_null(), "a later caller's fields, zero");
    unsafe { taaj_tls_free(tls) };
    later.more[3] = 1;
    assert!(client_options(c"taaj.test", trust, &later.options, NOW).is_null(), "a later field asked for: refused, not ignored");

    let hello = |tls: *mut TaajTls| {
        let bytes = take(tls, 4096);
        unsafe { taaj_tls_free(tls) };
        bytes
    };
    let plain = hello(client("taaj.test", trust, NOW));
    assert_eq!(hello(client_options(c"taaj.test", trust, ptr::null(), NOW)), plain, "NULL options");
    assert_eq!(hello(client_options(c"taaj.test", trust, &options(0, &[]), NOW)), plain, "options of none");
    assert_eq!(hello(client_options(c"taaj.test", trust, &options(TLS_1_3, &[]), NOW)), plain, "1.3 at least: the same");
    assert_ne!(hello(client_options(c"taaj.test", trust, &options(TLS_1_2, &[]), NOW)), plain, "1.2 offered");
    unsafe { taaj_tls_trust_free(trust) };
}

/// TLS 1.3 with ALPN against this crate's server: what the calls say was
/// agreed - nothing before, the same after the connection closed.
#[test]
fn what_was_agreed_in_tls13() {
    let trust = trust(&["root.der"]);
    let names = [c"http/1.1".as_ptr(), c"h2".as_ptr()];
    let tls = client_options(c"taaj.test", trust, &options(TLS_1_2, &names), NOW);
    unsafe { taaj_tls_trust_free(trust) };
    let chain = vec![read("leaf.der"), read("intermediate.der")];
    let seed: [u8; 32] = read("leaf.seed").try_into().unwrap();
    let config = ServerConfig { chain: chain.clone(), key: ServerKey::Ed25519(seed), random: [3; SERVER_RANDOM] };
    let options = ServerOptions { tls12: true, alpn: vec![b"h2".to_vec(), b"http/1.1".to_vec()] };
    let mut server = Connection::<Ours>::server_with_options(config, options).unwrap();
    unsafe {
        let mut length = 7usize;
        assert_eq!(taaj_tls_version(tls), 0);
        assert!(taaj_tls_cipher_name(tls).is_null() && taaj_tls_alpn(tls).is_null());
        assert_eq!(taaj_tls_peer_certificate_count(tls), 0);
        assert!(taaj_tls_peer_certificate(tls, 0, &mut length).is_null() && length == 0, "none before");
        assert_eq!(talk(tls, &mut server, 512), 0);
        assert_eq!(taaj_tls_connected(tls), 1);
        assert_eq!(taaj_tls_version(tls), TLS_1_3, "1.3 preferred");
        assert_eq!(CStr::from_ptr(taaj_tls_cipher_name(tls)).to_str().unwrap(), server.suite_name().unwrap());
        assert_eq!(CStr::from_ptr(taaj_tls_alpn(tls)), c"h2", "the server's preference");
        assert_eq!(taaj_tls_peer_certificate_count(tls), 2);
        for (index, der) in chain.iter().enumerate() {
            let at = taaj_tls_peer_certificate(tls, index, &mut length);
            assert_eq!(std::slice::from_raw_parts(at, length), &der[..], "certificate {index}");
        }
        assert!(taaj_tls_peer_certificate(tls, 2, &mut length).is_null() && length == 0);
        assert!(taaj_tls_peer_certificate(tls, 0, ptr::null_mut()).is_null(), "no length: nothing");
        taaj_tls_close(tls);
        server.close();
        talk(tls, &mut server, 512);
        assert_eq!(taaj_tls_peer_closed(tls), 1);
        assert_eq!(taaj_tls_version(tls), TLS_1_3, "kept after close");
        assert_eq!(taaj_tls_peer_certificate_count(tls), 2);
        taaj_tls_free(tls);
        // And none of them minds NULL.
        assert_eq!(taaj_tls_version(ptr::null()), 0);
        assert!(taaj_tls_cipher_name(ptr::null()).is_null() && taaj_tls_alpn(ptr::null()).is_null());
        assert_eq!(taaj_tls_peer_certificate_count(ptr::null()), 0);
        assert!(taaj_tls_peer_certificate(ptr::null(), 0, &mut length).is_null() && length == 0);
    }
    // No name in common: the server refuses (no_application_protocol).
    let trust = self::trust(&["root.der"]);
    let tls = client_options(c"taaj.test", trust, &self::options(0, &[c"spdy/3".as_ptr()]), NOW);
    let seed: [u8; 32] = read("leaf.seed").try_into().unwrap();
    let config = ServerConfig { chain, key: ServerKey::Ed25519(seed), random: [3; SERVER_RANDOM] };
    let mut server = Connection::<Ours>::server_with_options(config, ServerOptions { tls12: false, alpn: vec![b"h2".to_vec()] }).unwrap();
    assert_eq!(talk(tls, &mut server, 512), -1);
    let message = error(tls).unwrap();
    assert!(message.starts_with("the server ended the connection (alert 120)"), "{message}");
    unsafe {
        assert_eq!(taaj_tls_certificate_refused(tls), 0);
        assert_eq!(taaj_tls_version(tls), 0);
        taaj_tls_free(tls);
        taaj_tls_trust_free(trust);
    }
}

/// TLS 1.2 through the C calls, to `openssl s_server -tls1_2` with ALPN:
/// connected and a page read, with 1.2 offered; a client of 1.3 alone
/// refused by the same server, not as a certificate fault; a name the
/// certificate does not have, refused in 1.2 as in 1.3.
#[test]
fn to_openssls_tls12_server() {
    let Some((_server, port)) = s_server_with(&["-tls1_2", "-alpn", "h2,http/1.1"]) else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let trust = trust(&["ec-root.der"]);
    let names = [c"http/1.1".as_ptr()];
    let tls = client_options(c"taaj.test", trust, &options(TLS_1_2, &names), now);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert_eq!(pump(tls, &mut stream, |tls| unsafe { taaj_tls_connected(tls) } == 1), 0, "{:?}", error(tls));
    unsafe {
        assert_eq!(taaj_tls_version(tls), TLS_1_2);
        let suite = CStr::from_ptr(taaj_tls_cipher_name(tls)).to_str().unwrap();
        assert!(suite.starts_with("TLS_ECDHE_ECDSA_WITH_"), "{suite}");
        assert_eq!(CStr::from_ptr(taaj_tls_alpn(tls)), c"http/1.1");
        assert_eq!(taaj_tls_peer_certificate_count(tls), 2);
        let mut length = 0usize;
        let leaf = taaj_tls_peer_certificate(tls, 0, &mut length);
        assert_eq!(std::slice::from_raw_parts(leaf, length), &read("ec-leaf.der")[..]);
        let request = b"GET / HTTP/1.0\r\n\r\n";
        assert_eq!(taaj_tls_write(tls, request.as_ptr(), request.len()), 0);
    }
    pump(tls, &mut stream, |tls| unsafe { taaj_tls_peer_closed(tls) } == 1);
    let mut page = vec![0u8; 1 << 16];
    let n = unsafe { taaj_tls_read(tls, page.as_mut_ptr(), page.len()) };
    let page = String::from_utf8_lossy(&page[..n]);
    assert!(page.starts_with("HTTP/1.0 200 ok") && page.contains("TLSv1.2"), "{page}");
    unsafe { taaj_tls_free(tls) };
    drop(stream);
    // TLS 1.3 alone (no options): the server speaks only 1.2.
    let tls = client("taaj.test", trust, now);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert_eq!(pump(tls, &mut stream, |tls| unsafe { taaj_tls_connected(tls) } == 1), -1);
    assert!(error(tls).is_some());
    unsafe {
        assert_eq!(taaj_tls_certificate_refused(tls), 0);
        assert_eq!(taaj_tls_version(tls), 0);
        taaj_tls_free(tls);
    }
    drop(stream);
    // 1.2 offered, the wrong name: the certificate refused.
    let tls = client_options(c"wrong.test", trust, &options(TLS_1_2, &[]), now);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert_eq!(pump(tls, &mut stream, |tls| unsafe { taaj_tls_connected(tls) } == 1), -1);
    let message = error(tls).unwrap();
    assert!(message.contains("not for this name"), "{message}");
    unsafe {
        assert_eq!(taaj_tls_certificate_refused(tls), 1);
        assert_eq!(taaj_tls_peer_certificate_count(tls), 0, "a chain refused is never handed out");
        taaj_tls_free(tls);
        taaj_tls_trust_free(trust);
    }
}
