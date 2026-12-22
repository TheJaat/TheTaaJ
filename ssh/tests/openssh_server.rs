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
//! key the server does not let in, refused.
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
use ssh::keys::{self, Identity};
use ssh::{Question, Server, ServerConfig};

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
    let status = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "sshd-1 test", "-f"]).arg(path).status().expect("ssh-keygen");
    assert!(status.success());
}

fn read_identity(path: &Path) -> Identity {
    keys::private_key::<Ours>(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// What the server saw of one connection.
#[derive(Debug, Default)]
struct Seen {
    user: Option<String>,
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
fn serve<S: Suite>(listener: TcpListener, host: Identity, user: String, key: [u8; 32]) -> Seen {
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
    let mut server = Server::<S>::new(ServerConfig { host: host.into(), random: seed });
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
    setup
}

/// OpenSSH's ssh running `command` with `input` and `options`, against
/// a server let in `key` only; the client's output and the server's view.
fn run<S: Suite>(ssh: &Path, setup: &Setup, key: &Path, command: &str, input: &[u8], options: &[&str]) -> (Output, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = read_identity(&setup.host);
    let known = setup.directory.join("known_hosts");
    std::fs::write(&known, format!("[127.0.0.1]:{port} {}\n", keys::public_line(&host.public))).unwrap();
    let user = String::from("tester");
    let allowed = read_identity(&setup.user_key).public;
    let server = thread::spawn(move || serve::<S>(listener, host, user, allowed));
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

    // 3 MB through new key exchanges every 64 KiB, which the client asks for.
    let n = 3_000_000;
    let (output, seen) = run::<S>(ssh, setup, &setup.user_key, &format!("count {n}"), b"", &["RekeyLimit=64K"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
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
    std::fs::write(&known, format!("[127.0.0.1]:{port} {}\n", keys::public_line(&read_identity(&other).public))).unwrap();
    let host = read_identity(&setup.host);
    let allowed = read_identity(&setup.user_key).public;
    let server = thread::spawn(move || serve::<S>(listener, host, String::from("tester"), allowed));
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

#[test]
fn openssh_client_against_our_server() {
    let Some(ssh) = ssh() else { return };
    let setup = setup("ours");
    each_method_and_cipher::<Ours>(&ssh, &setup);
    the_rest::<Ours>(&ssh, &setup);
}

#[cfg(feature = "audited")]
#[test]
fn openssh_client_against_our_server_with_the_audited_suite() {
    let Some(ssh) = ssh() else { return };
    let setup = setup("audited");
    each_method_and_cipher::<crypto::Audited>(&ssh, &setup);
    the_rest::<crypto::Audited>(&ssh, &setup);
}
