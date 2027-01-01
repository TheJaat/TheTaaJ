//! OpenSSH's client against this crate's server (sshd-1), over TCP on
//! this host. The server runs in a thread here, on a free port, with
//! a host key and the user's key made by ssh-keygen in a temporary
//! directory. Its commands are the test's own:
//!
//!   - `say WORDS`: WORDS and a new line; `fail`: a line to stderr and
//!     status 7;
//!   - `count N`: N bytes (`i % 251`), to see every byte come through
//!     the window and the new key exchanges the client asks for
//!     (`RekeyLimit`);
//!   - `cat`: the input back, after the client's EOF.
//!
//! Each key exchange method and cipher by turn, as the client's
//! options name them; the host key checked by the client against a
//! known_hosts with the server's line (StrictHostKeyChecking yes); a
//! key the server does not let in, refused. ECDSA on P-256 (ssh-ecdsa-1):
//! the server's ecdsa-sha2-nistp256 host key, from a file and signing
//! elsewhere as keyd's does, alone and beside its Ed25519 key, checked by
//! the client against known_hosts; an ECDSA user key let in, another
//! refused.
//!
//! Passed over, and said so, where there is no ssh: `SSH` names one,
//! else /usr/bin/ssh.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crypto::{Ours, Suite};
use ssh::keys::{self, PublicKey, Signing};
use ssh::{HostKey, Question, Server, ServerConfig};

fn ssh() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("SSH").unwrap_or_else(|| "/usr/bin/ssh".into()));
    if path.is_file() {
        Some(path)
    } else {
        eprintln!("no ssh here ({}): the tests of OpenSSH's client against the server are passed over", path.display());
        None
    }
}

fn keygen(path: &Path) {
    keygen_type(path, &["-t", "ed25519"]);
}

fn keygen_type(path: &Path, kind: &[&str]) {
    let status = Command::new("ssh-keygen").arg("-q").args(kind).args(["-N", "", "-C", "sshd-1 test", "-f"]).arg(path).status().expect("ssh-keygen");
    assert!(status.success());
}

fn read_identity(path: &Path) -> Signing {
    keys::any_private_key::<Ours>(&std::fs::read_to_string(path).unwrap()).unwrap().into()
}

fn read_public(path: &Path) -> PublicKey {
    read_identity(path).public().unwrap()
}

/// A P-256 host key kept elsewhere, as keyd keeps the machine's: asked
/// for its point and to sign H, the scalar never handed over.
struct Kept {
    private: [u8; 32],
    public: PublicKey,
}

impl ssh::Signer for Kept {
    fn algorithm(&self) -> &'static str {
        keys::ECDSA_P256
    }

    fn public(&mut self) -> Option<PublicKey> {
        Some(self.public)
    }

    fn sign(&mut self, data: &[u8]) -> Option<[u8; 64]> {
        Ours::ecdsa_p256_sign(&self.private, &Ours::sha256(data), crypto::rsa::Digest::Sha256).ok()
    }
}

fn kept(path: &Path) -> HostKey {
    match keys::any_private_key::<Ours>(&std::fs::read_to_string(path).unwrap()).unwrap() {
        keys::PrivateKey::P256(identity) => Signing::Signer(Box::new(Kept { private: identity.private, public: PublicKey::P256(identity.public) })),
        other => panic!("not an ECDSA key: {other:?}"),
    }
}

/// What the server saw of one connection.
#[derive(Debug, Default)]
struct Seen {
    user: Option<String>,
    /// The key exchange method agreed.
    method: Option<&'static str>,
    rekeys: u32,
    error: Option<String>,
    asked: u32,
}

/// The test's commands: started once the server was told to run one;
/// called again as the connection goes on.
struct Command_ {
    words: Vec<u8>,
    written: usize,
    input: Vec<u8>,
    exited: bool,
}

impl Command_ {
    fn step<S: Suite>(&mut self, server: &mut Server<S>) {
        if self.exited {
            return;
        }
        let words = String::from_utf8(self.words.clone()).unwrap();
        let mut parts = words.splitn(2, ' ');
        match (parts.next().unwrap(), parts.next()) {
            ("say", Some(rest)) => {
                server.write(rest.as_bytes());
                server.write(b"\n");
                server.exit(0);
                self.exited = true;
            }
            ("fail", None) => {
                server.write_error(b"it failed\n");
                server.exit(7);
                self.exited = true;
            }
            ("count", Some(n)) => {
                let n: usize = n.parse().unwrap();
                while self.written < n && server.pending() < 256 * 1024 {
                    let chunk: Vec<u8> = (self.written..(self.written + 16384).min(n)).map(|i| (i % 251) as u8).collect();
                    self.written += chunk.len();
                    server.write(&chunk);
                }
                if self.written == n {
                    server.exit(0);
                    self.exited = true;
                }
            }
            ("cat", None) => {
                self.input.extend_from_slice(&server.take_input());
                if server.input_closed() {
                    let input = std::mem::take(&mut self.input);
                    server.write(&input);
                    server.exit(0);
                    self.exited = true;
                }
            }
            _ => {
                server.write_error(b"no such command\n");
                server.exit(127);
                self.exited = true;
            }
        }
    }
}

/// Serves one connection on `listener`, letting in `user` with `key`.
fn serve<S: Suite>(listener: TcpListener, hosts: Vec<HostKey>, user: String, key: PublicKey) -> Seen {
    // A client that never comes fails the test rather than hanging it.
    listener.set_nonblocking(true).unwrap();
    let waited = Instant::now();
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == ErrorKind::WouldBlock && waited.elapsed() < Duration::from_secs(30) => thread::sleep(Duration::from_millis(10)),
            Err(e) => panic!("no client came: {e}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let mut seed = [0u8; 32];
    std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut seed).unwrap();
    let mut server = Server::<S>::new(ServerConfig { hosts, random: seed });
    let mut seen = Seen::default();
    let mut command: Option<Command_> = None;
    let mut buffer = vec![0u8; 65536];
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let output = server.take_output();
        if !output.is_empty() && stream.write_all(&output).is_err() {
            break;
        }
        if server.is_finished() || Instant::now() > deadline {
            break;
        }
        // With more to send, only a glance at what came; else a wait.
        let glance = if server.pending() > 0 { Duration::from_micros(200) } else { Duration::from_millis(20) };
        stream.set_read_timeout(Some(glance)).unwrap();
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(error) = server.receive(&buffer[..n]) {
                    seen.error = Some(ssh::server::describe(&error));
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        while let Some(question) = server.question().cloned() {
            seen.asked += 1;
            let yes = match &question {
                Question::Login { user: asked, key: offered, .. } => *asked == user && *offered == key,
                Question::Run { command: words } => {
                    command = Some(Command_ { words: words.clone(), written: 0, input: Vec::new(), exited: false });
                    true
                }
                // These tests run commands; a terminal or a shell is
                // refused (sshd-3's own tests ask for them).
                Question::Terminal { .. } | Question::Shell => false,
            };
            if let Err(error) = server.answer(yes) {
                seen.error = Some(ssh::server::describe(&error));
            }
        }
        if let Some(command) = command.as_mut() {
            if !server.is_closed() {
                command.step(&mut server);
            }
        }
    }
    let _ = stream.write_all(&server.take_output());
    seen.user = server.user().map(String::from);
    seen.method = server.negotiated().map(|n| n.method.name());
    seen.rekeys = server.rekeys();
    seen
}

struct Setup {
    directory: PathBuf,
    host: PathBuf,
    user_key: PathBuf,
    stranger: PathBuf,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn setup(name: &str) -> Setup {
    let directory = std::env::temp_dir().join(format!("sshd-1-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let setup = Setup { host: directory.join("host"), user_key: directory.join("user"), stranger: directory.join("stranger"), directory };
    for key in [&setup.host, &setup.user_key, &setup.stranger] {
        keygen(key);
    }
    for key in ["host_ecdsa", "user_ecdsa", "stranger_ecdsa"] {
        keygen_type(&setup.directory.join(key), &["-t", "ecdsa", "-b", "256"]);
    }
    setup
}

/// OpenSSH's ssh running `command` with `input` and `options`, against
/// a server let in `key` only; the client's output and the server's view.
fn run<S: Suite>(ssh: &Path, setup: &Setup, key: &Path, command: &str, input: &[u8], options: &[&str]) -> (Output, Seen) {
    let hosts = vec![read_identity(&setup.host)];
    run_with::<S>(ssh, setup, hosts, &read_public(&setup.host), &read_public(&setup.user_key), key, command, input, options)
}

/// `run` with the server's host keys, the one known_hosts has, and the
/// key the server lets in, given (ssh-ecdsa-1).
#[allow(clippy::too_many_arguments)]
fn run_with<S: Suite>(ssh: &Path, setup: &Setup, hosts: Vec<HostKey>, known_key: &PublicKey, allowed: &PublicKey, key: &Path, command: &str, input: &[u8], options: &[&str]) -> (Output, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let known = setup.directory.join("known_hosts");
    std::fs::write(&known, format!("[127.0.0.1]:{port} {}\n", known_key.line())).unwrap();
    let user = String::from("tester");
    let allowed = *allowed;
    let server = thread::spawn(move || serve::<S>(listener, hosts, user, allowed));
    let mut child = Command::new(ssh)
        .args(if std::env::var_os("SSHD1_VERBOSE").is_some() { &["-vv"][..] } else { &[][..] })
        .args(["-F", "/dev/null", "-p", &port.to_string(), "-i"])
        .arg(key)
        .args(["-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-o", "LogLevel=ERROR", "-o"])
        .arg(format!("UserKnownHostsFile={}", known.display()))
        .args(options.iter().flat_map(|option| ["-o", option]))
        .arg("tester@127.0.0.1")
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("ssh");
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    (output, server.join().unwrap())
}

fn each_method_and_cipher<S: Suite>(ssh: &Path, setup: &Setup) {
    for method in ["mlkem768x25519-sha256", "curve25519-sha256", "curve25519-sha256@libssh.org"] {
        for cipher in ["chacha20-poly1305@openssh.com", "aes256-gcm@openssh.com"] {
            let (output, seen) = run::<S>(ssh, setup, &setup.user_key, "say hello there", b"", &[&format!("KexAlgorithms={method}"), &format!("Ciphers={cipher}")]);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{method} {cipher}: {:?} {stderr} {seen:?}", output.status);
            assert_eq!(output.stdout, b"hello there\n", "{method} {cipher}");
            assert_eq!(seen.user.as_deref(), Some("tester"));
            assert_eq!(seen.error, None, "{method} {cipher}");
        }
    }
}

fn the_rest<S: Suite>(ssh: &Path, setup: &Setup) {
    // Errors and the status.
    let (output, _) = run::<S>(ssh, setup, &setup.user_key, "fail", b"", &[]);
    assert_eq!(output.status.code(), Some(7));
    if std::env::var_os("SSHD1_VERBOSE").is_none() { assert_eq!(output.stderr, b"it failed\n"); }

    // 3 MB through new key exchanges every 64 KiB, which the client asks
    // for - in the hybrid, named (ssh-pq-tests-1): not left to the
    // client's default.
    let n = 3_000_000;
    let (output, seen) = run::<S>(ssh, setup, &setup.user_key, &format!("count {n}"), b"", &["KexAlgorithms=mlkem768x25519-sha256", "RekeyLimit=64K"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(seen.method, Some("mlkem768x25519-sha256"));
    assert_eq!(output.stdout.len(), n);
    assert!(output.stdout.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8), "every byte as sent");
    if std::env::var_os("SSHD1_VERBOSE").is_some() { std::fs::write("/tmp/claude-1000/sshd1-client.log", &output.stderr).unwrap(); }
    assert!(seen.rekeys >= 10, "new key exchanges: {}", seen.rekeys);
    assert_eq!(seen.error, None);

    // Input: more than the window, back whole.
    let input: Vec<u8> = (0..5_000_000).map(|i| (i % 241) as u8).collect();
    let (output, seen) = run::<S>(ssh, setup, &setup.user_key, "cat", &input, &[]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stdout == input, "the input came back whole ({} bytes of {})", output.stdout.len(), input.len());
    assert_eq!(seen.error, None);

    // A key the server does not let in.
    let (output, seen) = run::<S>(ssh, setup, &setup.stranger, "say no", b"", &[]);
    assert_eq!(output.status.code(), Some(255));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Permission denied (publickey)"), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stdout.is_empty());
    assert_eq!(seen.user, None);
    assert!(seen.asked >= 1, "the server was asked about the stranger's key");

    // The server's key not the one in known_hosts: the client refuses it.
    let other = setup.directory.join("other");
    keygen(&other);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let known = setup.directory.join("known_hosts");
    std::fs::write(&known, format!("[127.0.0.1]:{port} {}\n", read_public(&other).line())).unwrap();
    let host = read_identity(&setup.host);
    let allowed = read_public(&setup.user_key);
    let server = thread::spawn(move || serve::<S>(listener, vec![host], String::from("tester"), allowed));
    let output = Command::new(ssh)
        .args(["-F", "/dev/null", "-p", &port.to_string(), "-i"])
        .arg(&setup.user_key)
        .args(["-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-o"])
        .arg(format!("UserKnownHostsFile={}", known.display()))
        .args(["tester@127.0.0.1", "say no"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(255));
    assert!(String::from_utf8_lossy(&output.stderr).contains("HOST IDENTIFICATION HAS CHANGED"), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(server.join().unwrap().user, None);
}

/// ssh-ecdsa-1: ECDSA P-256 host and user keys with OpenSSH's client.
fn ecdsa<S: Suite>(ssh: &Path, setup: &Setup) {
    let host = setup.directory.join("host_ecdsa");
    let user = setup.directory.join("user_ecdsa");
    let (host_ecdsa, user_ecdsa) = (read_public(&host), read_public(&user));
    let said = |output: &Output| String::from_utf8_lossy(&output.stderr).into_owned();
    // The ECDSA host key alone, from a file, and an ECDSA user key, with
    // each method: OpenSSH checks the host key's signature on H.
    for method in ["mlkem768x25519-sha256", "curve25519-sha256"] {
        let (output, seen) = run_with::<S>(ssh, setup, vec![read_identity(&host)], &host_ecdsa, &user_ecdsa, &user, "say ecdsa", b"", &[&format!("KexAlgorithms={method}")]);
        assert!(output.status.success(), "{method}: {} {seen:?}", said(&output));
        assert_eq!(output.stdout, b"ecdsa\n");
        assert_eq!((seen.user.as_deref(), seen.error), (Some("tester"), None));
    }
    // Both host keys: known_hosts' type is the one OpenSSH asks for (it
    // puts the types it knows first), Ed25519 or ECDSA, each checked.
    for known in [&host_ecdsa, &read_public(&setup.host)] {
        let hosts = vec![read_identity(&setup.host), read_identity(&host)];
        let (output, seen) = run_with::<S>(ssh, setup, hosts, known, &user_ecdsa, &user, "say both", b"", &[]);
        assert!(output.status.success(), "{}: {} {seen:?}", known.algorithm(), said(&output));
        assert_eq!(output.stdout, b"both\n");
    }
    // The ECDSA host key kept elsewhere, as keyd keeps it; an Ed25519
    // user key with it.
    let (output, seen) = run_with::<S>(ssh, setup, vec![kept(&host)], &host_ecdsa, &read_public(&setup.user_key), &setup.user_key, "say kept", b"", &[]);
    assert!(output.status.success(), "{} {seen:?}", said(&output));
    assert_eq!(output.stdout, b"kept\n");
    // An ECDSA key the server does not let in.
    let (output, seen) = run_with::<S>(ssh, setup, vec![read_identity(&host)], &host_ecdsa, &user_ecdsa, &setup.directory.join("stranger_ecdsa"), "say no", b"", &[]);
    assert_eq!(output.status.code(), Some(255));
    assert!(said(&output).contains("Permission denied (publickey)"), "{}", said(&output));
    assert_eq!(seen.user, None);
    // An ECDSA host key known_hosts does not have: the client refuses.
    let other = setup.directory.join(format!("other_ecdsa-{}", S::NAME));
    keygen_type(&other, &["-t", "ecdsa", "-b", "256"]);
    let (output, seen) = run_with::<S>(ssh, setup, vec![read_identity(&host)], &read_public(&other), &user_ecdsa, &user, "say no", b"", &["LogLevel=INFO"]);
    assert_eq!(output.status.code(), Some(255));
    assert!(said(&output).contains("HOST IDENTIFICATION HAS CHANGED"), "{}", said(&output));
    assert_eq!(seen.user, None);
}

#[test]
fn openssh_client_against_our_server() {
    let Some(ssh) = ssh() else { return };
    let setup = setup("ours");
    each_method_and_cipher::<Ours>(&ssh, &setup);
    the_rest::<Ours>(&ssh, &setup);
}

#[test]
fn openssh_client_against_our_server_ecdsa() {
    let Some(ssh) = ssh() else { return };
    let setup = setup("ecdsa");
    ecdsa::<Ours>(&ssh, &setup);
    #[cfg(feature = "audited")]
    ecdsa::<crypto::Audited>(&ssh, &setup);
}

#[cfg(feature = "audited")]
#[test]
fn openssh_client_against_our_server_with_the_audited_suite() {
    let Some(ssh) = ssh() else { return };
    let setup = setup("audited");
    each_method_and_cipher::<crypto::Audited>(&ssh, &setup);
    the_rest::<crypto::Audited>(&ssh, &setup);
}
