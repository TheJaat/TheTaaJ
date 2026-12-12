//! Keys as OpenSSH keeps them in files: an Ed25519 private key
//! (`ssh-keygen -t ed25519`'s "OPENSSH PRIVATE KEY", PROTOCOL.key), a
//! public key's line (`ssh-ed25519 AAAA... comment`), and known_hosts
//! (sshd(8), "SSH_KNOWN_HOSTS FILE FORMAT") - the plain form, a line per
//! host. Not here: keys with a passphrase (bcrypt-pbkdf), other key
//! types, known_hosts' hashed names (`|1|`) and patterns with `*`/`?`/`!`.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crypto::{ct, Suite};

use crate::wire::{self, Reader};

pub const ED25519: &str = "ssh-ed25519";

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 (RFC 4648), with its padding.
pub fn base64(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Base64 back to bytes, spaces and line ends passed over; None for
/// anything else that is not base64.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut bits = 0u32;
    let mut count = 0;
    let mut ended = false;
    for c in text.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            ended = true;
            continue;
        }
        if ended {
            return None;
        }
        let value = ALPHABET.iter().position(|&a| a == c)? as u32;
        bits = bits << 6 | value;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    // Leftover bits must be a partial sextet's zero fill, never a byte.
    (count < 6).then_some(out)
}

/// The public key's blob: `string "ssh-ed25519", string key`.
pub fn blob(public: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::new();
    wire::string(&mut out, ED25519.as_bytes());
    wire::string(&mut out, public);
    out
}

/// An Ed25519 key from its blob; None for another type or a bad blob.
pub fn from_blob(blob: &[u8]) -> Option<[u8; 32]> {
    let mut r = Reader::new(blob);
    if r.string().ok()? != ED25519.as_bytes() {
        return None;
    }
    let key = r.fixed::<32>().ok()?;
    r.end().ok()?;
    Some(key)
}

/// `ssh-ed25519 AAAA...`, as a public key's line and known_hosts have it.
pub fn public_line(public: &[u8; 32]) -> String {
    format!("{ED25519} {}", base64(&blob(public)))
}

/// SHA-256 fingerprint as ssh-keygen -l shows it: base64 without padding.
pub fn fingerprint(public: &[u8; 32]) -> String {
    let digest = crypto::sha2::sha256(&blob(public));
    format!("SHA256:{}", base64(&digest).trim_end_matches('='))
}

/// An identity: an Ed25519 private key. Wiped when dropped.
pub struct Identity {
    pub seed: [u8; 32],
    pub public: [u8; 32],
    pub comment: String,
}

impl Drop for Identity {
    fn drop(&mut self) {
        ct::wipe(&mut self.seed);
    }
}

impl core::fmt::Debug for Identity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Identity").field("public", &self.public).field("comment", &self.comment).finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// Not an OpenSSH private key file.
    NotAKey,
    /// One under a passphrase: not read here yet.
    Encrypted,
    /// A key, but not an Ed25519 one.
    NotEd25519,
    /// Its checks fail: the two check words differ, or the public key
    /// in it is not the private key's.
    Damaged,
}

impl KeyError {
    pub fn describe(self) -> &'static str {
        match self {
            KeyError::NotAKey => "not an OpenSSH private key",
            KeyError::Encrypted => "a key under a passphrase, which this ssh cannot open yet",
            KeyError::NotEd25519 => "not an Ed25519 key (ssh-keygen -t ed25519)",
            KeyError::Damaged => "a damaged key: its checks fail",
        }
    }
}

const BEGIN: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";
const END: &str = "-----END OPENSSH PRIVATE KEY-----";
const MAGIC: &[u8] = b"openssh-key-v1\0";

/// An unencrypted Ed25519 key, as `ssh-keygen -t ed25519 -N ''` writes it:
///
/// ```text
/// "openssh-key-v1\0"  string cipher ("none")  string kdf ("none")
/// string kdf options ("")  uint32 keys (1)  string public blob
/// string private part:  uint32 check  uint32 check  string type
///     string public (32)  string seed || public (64)  string comment
///     padding 1, 2, 3...
/// ```
pub fn private_key<S: Suite>(text: &str) -> Result<Identity, KeyError> {
    let text = text.trim();
    let inner = text.strip_prefix(BEGIN).and_then(|rest| rest.strip_suffix(END)).ok_or(KeyError::NotAKey)?;
    let mut bytes = unbase64(inner).ok_or(KeyError::NotAKey)?;
    let result = parse_private::<S>(&bytes);
    ct::wipe(&mut bytes);
    result
}

fn parse_private<S: Suite>(bytes: &[u8]) -> Result<Identity, KeyError> {
    let rest = bytes.strip_prefix(MAGIC).ok_or(KeyError::NotAKey)?;
    let mut r = Reader::new(rest);
    let bad = |_| KeyError::NotAKey;
    let cipher = r.string().map_err(bad)?;
    let kdf = r.string().map_err(bad)?;
    let _options = r.string().map_err(bad)?;
    if cipher != b"none" || kdf != b"none" {
        return Err(KeyError::Encrypted);
    }
    if r.u32().map_err(bad)? != 1 {
        return Err(KeyError::NotAKey);
    }
    let public = from_blob(r.string().map_err(bad)?).ok_or(KeyError::NotEd25519)?;
    let private = r.string().map_err(bad)?;
    let mut p = Reader::new(private);
    let damaged = |_| KeyError::Damaged;
    if p.u32().map_err(damaged)? != p.u32().map_err(damaged)? {
        return Err(KeyError::Damaged);
    }
    if p.string().map_err(damaged)? != ED25519.as_bytes() {
        return Err(KeyError::NotEd25519);
    }
    let again = p.fixed::<32>().map_err(damaged)?;
    let both = p.string().map_err(damaged)?;
    let comment = String::from_utf8_lossy(p.string().map_err(damaged)?).into_owned();
    let padding = p.rest();
    if both.len() != 64 || padding.iter().enumerate().any(|(i, &b)| b as usize != i + 1) {
        return Err(KeyError::Damaged);
    }
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&both[..32]);
    let identity = Identity { seed, public, comment };
    ct::wipe(&mut seed);
    if again != public || both[32..] != public || S::ed25519_public(&identity.seed) != public {
        return Err(KeyError::Damaged);
    }
    Ok(identity)
}

/// What known_hosts says of a host's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known {
    /// A line for this host has this key.
    Yes,
    /// There are lines for this host, none with this key: someone may
    /// be in the middle, or the host's key changed.
    Changed,
    /// The key is marked @revoked.
    Revoked,
    /// No line for this host.
    Unknown,
}

/// How known_hosts names a host: as it is for port 22, `[host]:port`
/// for any other.
pub fn host_name(host: &str, port: u16) -> String {
    if port == 22 {
        String::from(host)
    } else {
        format!("[{host}]:{port}")
    }
}

/// `host`'s key against `file`, known_hosts' text.
pub fn known(file: &str, host: &str, port: u16, key: &[u8; 32]) -> Known {
    let name = host_name(host, port);
    let mut seen = false;
    for line in file.lines() {
        let mut words = line.split_ascii_whitespace();
        let Some(mut first) = words.next() else { continue };
        if first.starts_with('#') {
            continue;
        }
        let marker = first.starts_with('@').then_some(first);
        if marker.is_some() {
            let Some(next) = words.next() else { continue };
            first = next;
        }
        if !first.split(',').any(|pattern| pattern.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let (Some(kind), Some(data)) = (words.next(), words.next()) else { continue };
        let same = kind == ED25519 && unbase64(data).and_then(|blob| from_blob(&blob)).is_some_and(|their| their == *key);
        match marker {
            Some("@revoked") if same => return Known::Revoked,
            Some(_) => continue,
            None if same => return Known::Yes,
            None => seen = true,
        }
    }
    if seen {
        Known::Changed
    } else {
        Known::Unknown
    }
}

/// The line to add for a host's key.
pub fn known_line(host: &str, port: u16, key: &[u8; 32]) -> String {
    format!("{} {}\n", host_name(host, port), public_line(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_as_rfc_4648_shows_it() {
        for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(plain.as_bytes()), coded);
            assert_eq!(unbase64(coded).as_deref(), Some(plain.as_bytes()));
        }
        assert_eq!(unbase64("Zm9v\nYmFy"), Some(b"foobar".to_vec()));
        assert_eq!(unbase64("Zm9v!"), None);
        assert_eq!(unbase64("Zg==Zg"), None);
        assert_eq!(unbase64("Z"), None);
    }

    #[test]
    fn known_hosts_lines() {
        let key = [7u8; 32];
        let other = [8u8; 32];
        let file = alloc::format!(
            "# comment\n\nexample.org {}\n[10.0.2.2]:2222,alias {}\n@revoked bad.example {}\n@cert-authority * {}\n",
            public_line(&key),
            public_line(&other),
            public_line(&key),
            public_line(&key)
        );
        assert_eq!(known(&file, "example.org", 22, &key), Known::Yes);
        assert_eq!(known(&file, "EXAMPLE.org", 22, &key), Known::Yes);
        assert_eq!(known(&file, "example.org", 22, &other), Known::Changed);
        assert_eq!(known(&file, "example.org", 2222, &key), Known::Unknown);
        assert_eq!(known(&file, "10.0.2.2", 2222, &other), Known::Yes);
        assert_eq!(known(&file, "alias", 22, &other), Known::Yes);
        assert_eq!(known(&file, "bad.example", 22, &key), Known::Revoked);
        assert_eq!(known(&file, "nowhere", 22, &key), Known::Unknown);
        let line = known_line("10.0.2.2", 2222, &key);
        assert_eq!(known(&line, "10.0.2.2", 2222, &key), Known::Yes);
        assert!(line.starts_with("[10.0.2.2]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA"));
    }
}
