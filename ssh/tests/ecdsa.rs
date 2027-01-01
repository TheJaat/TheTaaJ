//! ECDSA on P-256 (ssh-ecdsa-1) against the host's OpenSSH and OpenSSL,
//! with no network: keys and signatures made by one side, read and
//! checked by the other, both ways.
//!
//!   - ssh-keygen: a key it makes reads here as the same key (the file
//!     and the public line); a message it signs (`-Y sign`, SSHSIG)
//!     checks here; a message signed here, in an SSHSIG file of ours,
//!     checks by `ssh-keygen -Y check-novalidate` - over many messages,
//!     so that r and s both come with and without their zero byte;
//!   - openssl: a key it makes is the same key as ssh-keygen's import of
//!     it; its signatures (DER) check here, ours check by `openssl dgst
//!     -verify`.
//!
//! Passed over, and said so, where ssh-keygen or openssl is missing.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crypto::{Ours, Suite};
use ssh::keys::{self, PublicKey, Signing};
use ssh::wire;

fn have(tool: &str) -> bool {
    let there = Command::new(tool).arg("-h").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok();
    if !there {
        eprintln!("no {tool} here: its half of the ECDSA tests is passed over");
    }
    there
}

fn directory(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("ssh-ecdsa-1-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn run(command: &mut Command) -> Vec<u8> {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {}", String::from_utf8_lossy(&output.stderr));
    output.stdout
}

/// SSHSIG's signed bytes (PROTOCOL.sshsig), SHA-512 of the message.
fn sshsig_signed(namespace: &str, message: &[u8]) -> Vec<u8> {
    let mut out = Vec::from(&b"SSHSIG"[..]);
    wire::string(&mut out, namespace.as_bytes());
    wire::string(&mut out, b"");
    wire::string(&mut out, b"sha512");
    wire::string(&mut out, &crypto::sha2::sha512(message));
    out
}

/// An SSHSIG file as `ssh-keygen -Y sign` writes it.
fn sshsig_file(key: &PublicKey, namespace: &str, signature: &[u8; 64]) -> String {
    let mut out = Vec::from(&b"SSHSIG"[..]);
    wire::u32(&mut out, 1);
    wire::string(&mut out, &key.blob());
    wire::string(&mut out, namespace.as_bytes());
    wire::string(&mut out, b"");
    wire::string(&mut out, b"sha512");
    wire::string(&mut out, &key.signature_blob(signature));
    let text = keys::base64(&out);
    let lines: Vec<&str> = text.as_bytes().chunks(70).map(|line| std::str::from_utf8(line).unwrap()).collect();
    format!("-----BEGIN SSH SIGNATURE-----\n{}\n-----END SSH SIGNATURE-----\n", lines.join("\n"))
}

/// The signature blob inside an SSHSIG file.
fn sshsig_blob(text: &str) -> (PublicKey, Vec<u8>) {
    let inner = text.trim().strip_prefix("-----BEGIN SSH SIGNATURE-----").unwrap().strip_suffix("-----END SSH SIGNATURE-----").unwrap();
    let file = keys::unbase64(inner).unwrap();
    let mut r = wire::Reader::new(file.strip_prefix(b"SSHSIG").unwrap());
    assert_eq!(r.u32().unwrap(), 1);
    let key = PublicKey::from_blob(r.string().unwrap()).unwrap();
    for _ in 0..3 {
        r.string().unwrap();
    }
    (key, r.string().unwrap().to_vec())
}

fn read_key(path: &Path) -> Signing {
    keys::any_private_key::<Ours>(&std::fs::read_to_string(path).unwrap()).unwrap().into()
}

fn with_ssh_keygen<S: Suite>(directory: &Path) {
    let path = directory.join(format!("id-{}", S::NAME));
    run(Command::new("ssh-keygen").args(["-q", "-t", "ecdsa", "-b", "256", "-N", "", "-C", "made by ssh-keygen", "-f"]).arg(&path));
    let mut key = read_key(&path);
    let public = key.public().unwrap();
    let line = std::fs::read_to_string(path.with_extension("pub")).unwrap();
    assert!(line.starts_with(&public.line()), "the same key from the file and the line");
    let fingerprint = String::from_utf8(run(Command::new("ssh-keygen").arg("-l").arg("-f").arg(path.with_extension("pub")))).unwrap();
    assert!(fingerprint.contains(&public.fingerprint()), "{fingerprint}");

    // OpenSSH signs, we check.
    for (i, message) in [&b""[..], b"one", &[0x5a; 10_000]].into_iter().enumerate() {
        let file = directory.join(format!("message-{}-{i}", S::NAME));
        std::fs::write(&file, message).unwrap();
        run(Command::new("ssh-keygen").args(["-q", "-Y", "sign", "-n", "file", "-f"]).arg(&path).arg(&file));
        let (signer, blob) = sshsig_blob(&std::fs::read_to_string(file.with_extension("sig")).unwrap_or_else(|_| std::fs::read_to_string(format!("{}.sig", file.display())).unwrap()));
        assert_eq!(signer, public);
        let raw = public.read_signature(&blob).expect("OpenSSH's blob reads");
        assert_eq!(public.signature_blob(&raw), blob);
        assert!(public.verify::<S>(&sshsig_signed("file", message), &raw), "OpenSSH's signature {i}");
        assert!(!public.verify::<S>(&sshsig_signed("file", b"other"), &raw));
    }

    // We sign, OpenSSH checks: r and s each seen with and without a top
    // bit (a zero byte first in the mpint).
    let mut forms = [[false; 2]; 2];
    for i in 0..24u32 {
        let message = format!("signed by ssh-ecdsa-1, number {i}");
        let raw = key.sign::<S>(&public, &sshsig_signed("file", message.as_bytes())).unwrap();
        forms[0][usize::from(raw[0] >> 7)] = true;
        forms[1][usize::from(raw[32] >> 7)] = true;
        let file = directory.join(format!("ours-{}-{i}", S::NAME));
        std::fs::write(&file, sshsig_file(&public, "file", &raw)).unwrap();
        let mut child = Command::new("ssh-keygen").args(["-Y", "check-novalidate", "-n", "file", "-s"]).arg(&file).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        use std::io::Write;
        child.stdin.take().unwrap().write_all(message.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "ssh-keygen refused our signature {i}: {}", String::from_utf8_lossy(&output.stderr));
        // And refuses it for another message.
        let mut child = Command::new("ssh-keygen").args(["-Y", "check-novalidate", "-n", "file", "-s"]).arg(&file).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(b"another message").unwrap();
        assert!(!child.wait().unwrap().success());
    }
    assert_eq!(forms, [[true; 2]; 2], "r and s with and without their zero byte");
}

fn with_openssl<S: Suite>(directory: &Path) {
    let pem = directory.join(format!("openssl-{}.pem", S::NAME));
    run(Command::new("openssl").args(["ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out"]).arg(&pem));
    // ECPrivateKey (RFC 5915), DER: 30 77 02 01 01 04 20 <d> ...
    let der = run(Command::new("openssl").args(["ec", "-outform", "DER", "-in"]).arg(&pem).stderr(Stdio::null()));
    assert_eq!(&der[..7], &[0x30, 0x77, 0x02, 0x01, 0x01, 0x04, 0x20]);
    let identity = keys::P256Identity::new(der[7..39].try_into().unwrap(), String::new()).unwrap();
    let public = PublicKey::P256(identity.public);
    // SubjectPublicKeyInfo: the point is its last 65 bytes.
    let spki = run(Command::new("openssl").args(["ec", "-pubout", "-outform", "DER", "-in"]).arg(&pem).stderr(Stdio::null()));
    assert_eq!(PublicKey::from_raw(&spki[spki.len() - 65..]), Some(public));
    // ssh-keygen's import of OpenSSL's public key is the same key.
    let public_pem = directory.join(format!("openssl-{}.pub.pem", S::NAME));
    run(Command::new("openssl").args(["ec", "-pubout", "-in"]).arg(&pem).arg("-out").arg(&public_pem).stderr(Stdio::null()));
    let line = String::from_utf8(run(Command::new("ssh-keygen").args(["-i", "-m", "PKCS8", "-f"]).arg(&public_pem))).unwrap();
    assert_eq!(line.trim(), public.line());
    let mut key = Signing::from(identity);
    for i in 0..8u32 {
        let message = format!("message {i} for OpenSSL").repeat(i as usize + 1);
        let file = directory.join(format!("openssl-{}-{i}", S::NAME));
        std::fs::write(&file, &message).unwrap();
        // OpenSSL signs (DER), we check.
        let theirs = run(Command::new("openssl").args(["dgst", "-sha256", "-sign"]).arg(&pem).arg(&file));
        let (r, s) = crypto::ecdsa::der_signature(&theirs, 32).unwrap();
        let mut raw = [0u8; 64];
        raw[32 - r.len()..32].copy_from_slice(r);
        raw[64 - s.len()..].copy_from_slice(s);
        assert!(public.verify::<S>(message.as_bytes(), &raw), "OpenSSL's signature {i}");
        assert!(!public.verify::<S>(b"not the message", &raw));
        // We sign, OpenSSL checks.
        let ours = key.sign::<S>(&public, message.as_bytes()).unwrap();
        let signature = directory.join(format!("openssl-{}-{i}.sig", S::NAME));
        std::fs::write(&signature, crypto::ecdsa::encode_der(&ours)).unwrap();
        let said = run(Command::new("openssl").args(["dgst", "-sha256", "-verify"]).arg(&public_pem).arg("-signature").arg(&signature).arg(&file));
        assert_eq!(String::from_utf8_lossy(&said).trim(), "Verified OK");
    }
}

#[test]
fn ecdsa_with_ssh_keygen_and_openssl() {
    let directory = directory("tools");
    if have("ssh-keygen") {
        with_ssh_keygen::<Ours>(&directory);
        #[cfg(feature = "audited")]
        with_ssh_keygen::<crypto::Audited>(&directory);
    }
    if have("openssl") && have("ssh-keygen") {
        with_openssl::<Ours>(&directory);
        #[cfg(feature = "audited")]
        with_openssl::<crypto::Audited>(&directory);
    }
    let _ = std::fs::remove_dir_all(&directory);
}
