//! This crate's client against OpenSSH's sshd, over TCP on this host:
//! an sshd of our own on a free port, with a configuration, host key and
//! authorized_keys in a temporary directory, run as whoever runs the
//! test (no root: it can log in only as that user). Each key exchange
//! method and cipher by turn (the server's configuration names one);
//! a command's output, its errors and its exit status; output larger
//! than the window (the room given back as it is read), input larger
//! than the server's; a key the server does not know, refused. ECDSA on
//! P-256 (ssh-ecdsa-1): sshd's ecdsa-sha2-nistp256 host key, when it is
//! the only type sshd offers, checked here; an ECDSA user key from a
//! file and one signing elsewhere (as keyd's does) let in by sshd.
//!
//! Passed over, and said so, where there is no sshd: `SSHD` names one,
//! else /usr/sbin/sshd.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crypto::{Ours, Suite};
use ssh::keys::{PublicKey, Signing};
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
    host_public: PublicKey,
    host_ecdsa: PublicKey,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn keygen(path: &Path) {
    keygen_type(path, &["-t", "ed25519"]);
}

/// A key of the type `kind` gives (ssh-keygen's -t and -b).
fn keygen_type(path: &Path, kind: &[&str]) {
    let status = Command::new("ssh-keygen").arg("-q").args(kind).args(["-N", "", "-C", "ssh-1 test", "-f"]).arg(path).status().expect("ssh-keygen");
    assert!(status.success());
}

fn read_identity(path: &Path) -> Signing {
    ssh::keys::any_private_key::<Ours>(&std::fs::read_to_string(path).unwrap()).unwrap().into()
}

/// A public key file's key, as ssh-keygen wrote it.
fn read_public(path: &Path) -> PublicKey {
    let text = std::fs::read_to_string(path).unwrap();
    let data = text.split_whitespace().nth(1).unwrap();
    PublicKey::from_blob(&ssh::keys::unbase64(data).unwrap()).unwrap()
}

/// A P-256 key kept elsewhere (as keyd keeps it): asked for its point
/// and to sign, the scalar never handed over. `wrong`: it signs with
/// another key than the one it names.
struct Kept {
    private: [u8; 32],
    public: PublicKey,
    wrong: bool,
}

impl ssh::Signer for Kept {
    fn algorithm(&self) -> &'static str {
        ssh::keys::ECDSA_P256
    }

    fn public(&mut self) -> Option<PublicKey> {
        Some(self.public)
    }

    fn sign(&mut self, data: &[u8]) -> Option<[u8; 64]> {
        let mut private = self.private;
        private[31] ^= u8::from(self.wrong);
        Ours::ecdsa_p256_sign(&private, &Ours::sha256(data), crypto::rsa::Digest::Sha256).ok()
    }
}

/// The P-256 scalar of an ECDSA key file, for `Kept`.
fn kept(path: &Path, wrong: bool) -> Signing {
    match ssh::keys::any_private_key::<Ours>(&std::fs::read_to_string(path).unwrap()).unwrap() {
        ssh::keys::PrivateKey::P256(identity) => Signing::Signer(Box::new(Kept { private: identity.private, public: PublicKey::P256(identity.public), wrong })),
        other => panic!("not an ECDSA key: {other:?}"),
    }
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
        keygen_type(&directory.join("host_ecdsa"), &["-t", "ecdsa", "-b", "256"]);
        keygen_type(&directory.join("user_ecdsa"), &["-t", "ecdsa", "-b", "256"]);
        keygen_type(&directory.join("stranger_ecdsa"), &["-t", "ecdsa", "-b", "256"]);
        let authorized = std::fs::read_to_string(directory.join("user.pub")).unwrap() + &std::fs::read_to_string(directory.join("user_ecdsa.pub")).unwrap();
        std::fs::write(directory.join("authorized_keys"), authorized).unwrap();
        let port = free_port();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host\nHostKey {d}/host_ecdsa\nAuthorizedKeysFile {d}/authorized_keys\nPidFile {d}/sshd.pid\n\
             PasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nLogLevel VERBOSE\n{options}\n",
            d = directory.display()
        );
        std::fs::write(directory.join("sshd_config"), config).unwrap();
        let log = std::fs::File::create(directory.join("sshd.log")).unwrap();
        let child = Command::new(sshd).arg("-D").arg("-e").arg("-f").arg(directory.join("sshd_config")).stdin(Stdio::null()).stdout(log.try_clone().unwrap()).stderr(log).spawn().expect("sshd");
        let host_public = read_public(&directory.join("host.pub"));
        let host_ecdsa = read_public(&directory.join("host_ecdsa.pub"));
        let deadline = Instant::now() + Duration::from_secs(10);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < deadline, "sshd did not listen: {}", std::fs::read_to_string(directory.join("sshd.log")).unwrap_or_default());
            std::thread::sleep(Duration::from_millis(50));
        }
        Sshd { child, port, directory, host_public, host_ecdsa }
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
    run_with::<S>(sshd, read_identity(&sshd.directory.join(key)), sshd.host_public, command, input)
}

/// `run` with our key given, and the host key sshd is to show.
fn run_with<S: Suite>(sshd: &Sshd, identity: Signing, host: PublicKey, command: &str, input: &[u8]) -> Result<Ran, Error> {
    let mut random = [0u8; 32];
    std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut random).unwrap();
    let mut client = Client::<S>::new(Config { user: user(), command: command.to_string(), identity, random, host_keys: ssh::kex::host_key_order(&[host.algorithm()]) });
    let mut stream = TcpStream::connect(("127.0.0.1", sshd.port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut buffer = vec![0u8; 65536];
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut written = false;
    loop {
        assert!(Instant::now() < deadline, "no end in 30 seconds; sshd said:\n{}", sshd.log());
        if let Some(key) = client.host_key() {
            assert_eq!(key, host, "the host key is the one in the file");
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

/// ssh-ecdsa-1: ECDSA P-256 host and user keys against OpenSSH's sshd.
fn ecdsa<S: Suite>(path: &Path) {
    // sshd has both host keys: we take Ed25519, our first.
    let sshd = Sshd::start(path, &format!("{}-ecdsa-both", S::NAME), "");
    let ran = run::<S>(&sshd, "user", "echo ed25519", b"").unwrap();
    assert_eq!(ran.negotiated.unwrap().host_key, ssh::keys::ED25519);
    // The same sshd, its ECDSA key alone known (run_with asks for the
    // known type first, as ssh does from known_hosts): ECDSA, not an
    // Ed25519 key that would have to be refused as changed.
    let identity = read_identity(&sshd.directory.join("user"));
    let ran = run_with::<S>(&sshd, identity, sshd.host_ecdsa, "echo known", b"").unwrap_or_else(|e| panic!("{e:?}; sshd said:\n{}", sshd.log()));
    assert_eq!(ran.stdout, b"known\n");
    assert_eq!(ran.negotiated.unwrap().host_key, ssh::keys::ECDSA_P256);
    // Each exchange method with an ECDSA host key, and an ECDSA user key
    // from ssh-keygen's file.
    for method in ["mlkem768x25519-sha256", "curve25519-sha256"] {
        let sshd = Sshd::start(path, &format!("{}-ecdsa-{method}", S::NAME), &format!("HostKeyAlgorithms ecdsa-sha2-nistp256\nKexAlgorithms {method}"));
        let identity = read_identity(&sshd.directory.join("user_ecdsa"));
        let ran = run_with::<S>(&sshd, identity, sshd.host_ecdsa, "echo ecdsa; exit 4", b"").unwrap_or_else(|e| panic!("{method}: {e:?}; sshd said:\n{}", sshd.log()));
        assert_eq!(ran.stdout, b"ecdsa\n");
        assert_eq!(ran.exit, Some(Exit::Status(4)));
        assert_eq!(ran.negotiated.unwrap().host_key, ssh::keys::ECDSA_P256);
        assert!(sshd.log().contains("Accepted publickey") && sshd.log().contains("ECDSA SHA256:"), "sshd said:\n{}", sshd.log());
        eprintln!("{}: an ECDSA host key and user key with {method}: ran", S::NAME);
    }
    let sshd = Sshd::start(path, &format!("{}-ecdsa-kept", S::NAME), "HostKeyAlgorithms ecdsa-sha2-nistp256");
    // A user key kept elsewhere, as keyd's: let in.
    let ran = run_with::<S>(&sshd, kept(&sshd.directory.join("user_ecdsa"), false), sshd.host_ecdsa, "echo kept", b"").unwrap();
    assert_eq!(ran.stdout, b"kept\n");
    // One that signs with another key than it names: nothing is sent.
    assert_eq!(run_with::<S>(&sshd, kept(&sshd.directory.join("user_ecdsa"), true), sshd.host_ecdsa, "echo kept", b"").err(), Some(Error::KeyFailed));
    // An ECDSA key sshd does not know.
    match run_with::<S>(&sshd, read_identity(&sshd.directory.join("stranger_ecdsa")), sshd.host_ecdsa, "echo hello", b"") {
        Err(Error::Refused(methods)) => assert!(methods.contains("publickey"), "{methods}"),
        other => panic!("a stranger's key: {:?}", other.map(|r| r.stdout)),
    }
}

#[test]
fn ecdsa_against_sshd() {
    let Some(path) = sshd() else { return };
    ecdsa::<Ours>(&path);
    #[cfg(feature = "audited")]
    ecdsa::<crypto::Audited>(&path);
}
