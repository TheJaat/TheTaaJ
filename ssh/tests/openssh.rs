//! This crate's client against OpenSSH's sshd, over TCP on this host:
//! an sshd of our own on a free port, with a configuration, host key and
//! authorized_keys in a temporary directory, run as whoever runs the
//! test (no root: it can log in only as that user). Each key exchange
//! method and cipher by turn (the server's configuration names one);
//! a command's output, its errors and its exit status; output larger
//! than the window (the room given back as it is read), input larger
//! than the server's; a key the server does not know, refused.
//!
//! Passed over, and said so, where there is no sshd: `SSHD` names one,
//! else /usr/sbin/sshd.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crypto::{Ours, Suite};
use ssh::{Client, Config, Error, Exit};

fn sshd() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("SSHD").unwrap_or_else(|| "/usr/sbin/sshd".into()));
    if path.is_file() {
        Some(path)
    } else {
        eprintln!("no sshd here ({}): the tests against OpenSSH are passed over", path.display());
        None
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// An sshd of our own; stopped when dropped.
struct Sshd {
    child: Child,
    port: u16,
    directory: PathBuf,
    host_public: [u8; 32],
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn keygen(path: &Path) {
    let status = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "ssh-1 test", "-f"]).arg(path).status().expect("ssh-keygen");
    assert!(status.success());
}

fn read_identity(path: &Path) -> ssh::keys::Identity {
    ssh::keys::private_key::<Ours>(&std::fs::read_to_string(path).unwrap()).unwrap()
}

impl Sshd {
    /// With `options` (sshd_config lines) after ours.
    fn start(sshd: &Path, name: &str, options: &str) -> Sshd {
        let directory = std::env::temp_dir().join(format!("ssh-1-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        keygen(&directory.join("host"));
        keygen(&directory.join("user"));
        keygen(&directory.join("stranger"));
        std::fs::copy(directory.join("user.pub"), directory.join("authorized_keys")).unwrap();
        let port = free_port();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host\nAuthorizedKeysFile {d}/authorized_keys\nPidFile {d}/sshd.pid\n\
             PasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nLogLevel VERBOSE\n{options}\n",
            d = directory.display()
        );
        std::fs::write(directory.join("sshd_config"), config).unwrap();
        let log = std::fs::File::create(directory.join("sshd.log")).unwrap();
        let child = Command::new(sshd).arg("-D").arg("-e").arg("-f").arg(directory.join("sshd_config")).stdin(Stdio::null()).stdout(log.try_clone().unwrap()).stderr(log).spawn().expect("sshd");
        let host_public = read_identity(&directory.join("host")).public;
        let deadline = Instant::now() + Duration::from_secs(10);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < deadline, "sshd did not listen: {}", std::fs::read_to_string(directory.join("sshd.log")).unwrap_or_default());
            std::thread::sleep(Duration::from_millis(50));
        }
        Sshd { child, port, directory, host_public }
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.directory.join("sshd.log")).unwrap_or_default()
    }
}

struct Ran {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit: Option<Exit>,
    negotiated: Option<ssh::kex::Negotiated>,
}

fn user() -> String {
    std::env::var("USER").unwrap_or_else(|_| String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap().trim().to_string())
}

/// `command` on `sshd` with `key`, `input` written to it.
fn run<S: Suite>(sshd: &Sshd, key: &str, command: &str, input: &[u8]) -> Result<Ran, Error> {
    let identity = read_identity(&sshd.directory.join(key));
    let mut random = [0u8; 32];
    std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut random).unwrap();
    let mut client = Client::<S>::new(Config { user: user(), command: command.to_string(), identity, random });
    let mut stream = TcpStream::connect(("127.0.0.1", sshd.port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut buffer = vec![0u8; 65536];
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut written = false;
    loop {
        assert!(Instant::now() < deadline, "no end in 30 seconds; sshd said:\n{}", sshd.log());
        if let Some(key) = client.host_key() {
            assert_eq!(key, sshd.host_public, "the host key is the one in the file");
            client.trust_host_key()?;
        }
        if client.is_running() && !written {
            written = true;
            client.write(input);
            client.close_input();
        }
        stdout.extend(client.take_stdout());
        stderr.extend(client.take_stderr());
        let out = client.take_output();
        if !out.is_empty() {
            stream.write_all(&out).unwrap();
        }
        if client.is_finished() {
            break;
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => client.receive(&buffer[..n])?,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => panic!("{e}"),
        }
    }
    Ok(Ran { stdout, stderr, exit: client.exit().cloned(), negotiated: client.negotiated() })
}

fn each_method_and_cipher<S: Suite>(sshd_path: &Path) {
    for method in ["mlkem768x25519-sha256", "curve25519-sha256", "curve25519-sha256@libssh.org"] {
        for cipher in ["chacha20-poly1305@openssh.com", "aes256-gcm@openssh.com"] {
            let sshd = Sshd::start(sshd_path, &format!("{}-{method}-{cipher}", S::NAME), &format!("KexAlgorithms {method}\nCiphers {cipher}"));
            let ran = run::<S>(&sshd, "user", "echo hello; echo oops >&2; exit 3", b"").unwrap_or_else(|e| panic!("{method} {cipher}: {e:?}; sshd said:\n{}", sshd.log()));
            assert_eq!(ran.stdout, b"hello\n");
            assert_eq!(ran.stderr, b"oops\n");
            assert_eq!(ran.exit, Some(Exit::Status(3)));
            let n = ran.negotiated.unwrap();
            assert_eq!((n.out.name(), n.into.name(), n.strict), (cipher, cipher, true), "OpenSSH 9.6 on is strict");
            assert_eq!(n.method.name().starts_with("mlkem"), method.starts_with("mlkem"));
            eprintln!("{}: {method}, {cipher}: ran", S::NAME);
        }
    }
}

#[test]
fn against_sshd() {
    let Some(path) = sshd() else { return };
    each_method_and_cipher::<Ours>(&path);
    #[cfg(feature = "audited")]
    each_method_and_cipher::<crypto::Audited>(&path);

    let sshd = Sshd::start(&path, "windows", "");
    // Output past the window: 3 MB, the room given back as it is read.
    let ran = run::<Ours>(&sshd, "user", "head -c 3000000 /dev/zero", b"").unwrap();
    assert_eq!(ran.stdout.len(), 3_000_000, "sshd said:\n{}", sshd.log());
    assert_eq!(ran.exit, Some(Exit::Status(0)));
    // Input past the server's window, echoed back.
    let input: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    let ran = run::<Ours>(&sshd, "user", "cat", &input).unwrap();
    assert!(ran.stdout == input, "cat gave back {} bytes of {}", ran.stdout.len(), input.len());
    // A signal.
    let ran = run::<Ours>(&sshd, "user", "kill -TERM $$", b"").unwrap();
    assert_eq!(ran.exit, Some(Exit::Signal(String::from("TERM"))));
    // A key it does not know.
    match run::<Ours>(&sshd, "stranger", "echo hello", b"") {
        Err(Error::Refused(methods)) => assert!(methods.contains("publickey"), "{methods}"),
        other => panic!("a stranger's key: {:?}", other.map(|r| r.stdout)),
    }
}
