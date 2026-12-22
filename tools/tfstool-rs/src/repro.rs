//! Reproducible disks (repro-2, J25): what tfstool and pkgtool do when
//! a build asks for the same bytes from the same inputs.
//!
//! Without the mode both tools are as they were: a new volume's id is
//! random, a file's time is the host's clock, ML-DSA signs hedged (fresh
//! randomness for each signature). That stays the default because a disk
//! made for use - the run disk kept from one run to the next, a stick -
//! is better with what each of those gives:
//!
//! - a random volume id keeps two disks apart when both are attached
//!   (volid-1: the file service and `install` tell disks by it);
//! - the real time keeps `make` on TheTaaJ right about what is newer on
//!   a kept disk: a source put from a changed, uncommitted tree with the
//!   commit's time would look older than the object built from the old
//!   one, and would not be built again;
//! - hedged ML-DSA (FIPS 204's default) is the stronger against faults
//!   and side channels where signing happens.
//!
//! `TAAJ_REPRODUCIBLE=1` asks for the mode (make sets it for
//! `REPRO_DISKS=yes`, and repro-disk-test does). Then:
//!
//! - the clock is `SOURCE_DATE_EPOCH` (seconds since 1970, the commit's
//!   time as make exports it), which must then be set - never silently
//!   the host's clock;
//! - a volume id not given is made from a seed (`volume_id_from_seed`):
//!   mkfs's `--volume-id-seed TEXT`, or else the image's file name, so
//!   two disks of one build (two names) still get two ids, and the same
//!   disk of two builds one;
//! - a GPT disk's GUIDs are made from the disk's contents (`guid_seed`),
//!   as mkiso makes the MBR's disk signature from the image (repro-1);
//! - pkgtool signs with ML-DSA's deterministic variant (FIPS 204: rnd all
//!   zeros), the repository index's time is SOURCE_DATE_EPOCH.
//!
//! Never made reproducible, in either mode: an encrypted volume (its
//! master key and every seal's nonce are random, which its secrecy needs)
//! and a new signing key (`pkgtool key`: the build is given one instead,
//! as repro-1 gives the kernel's).

use std::env;

/// The variable that asks for the mode.
pub const VARIABLE: &str = "TAAJ_REPRODUCIBLE";

/// Whether the reproducible mode is asked for, and its clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The default: random ids, the host's clock, hedged signatures.
    Ordinary,
    /// The same bytes from the same inputs; the time, in seconds since
    /// 1970, is SOURCE_DATE_EPOCH's.
    Reproducible { epoch: u64 },
}

impl Mode {
    /// The mode from the two variables' values, as `env::var` gives them.
    /// `TAAJ_REPRODUCIBLE` unset, empty or "0": ordinary; "1": the mode,
    /// with SOURCE_DATE_EPOCH needed. Anything else is refused, so that a
    /// mistyped value never quietly gives a random disk.
    pub fn from_values(asked: Option<&str>, epoch: Option<&str>) -> Result<Mode, String> {
        match asked {
            None | Some("") | Some("0") => Ok(Mode::Ordinary),
            Some("1") => {
                let text = epoch.ok_or_else(|| format!("{VARIABLE}=1 needs SOURCE_DATE_EPOCH (the commit's time, seconds since 1970)"))?;
                // Digits only, as the specification says (no sign, no
                // spaces); and small enough to be a time in nanoseconds.
                let epoch = Some(text)
                    .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|t| t.parse::<u64>().ok())
                    .filter(|&e| e.checked_mul(1_000_000_000).is_some())
                    .ok_or_else(|| format!("SOURCE_DATE_EPOCH={text:?} is not a time (seconds since 1970, digits only)"))?;
                Ok(Mode::Reproducible { epoch })
            }
            Some(other) => Err(format!("{VARIABLE}={other:?}: 1 for the reproducible mode, 0 or unset for none")),
        }
    }

    /// The mode the environment asks for.
    pub fn from_env() -> Result<Mode, String> {
        let asked = env::var(VARIABLE).ok();
        let epoch = env::var("SOURCE_DATE_EPOCH").ok();
        Mode::from_values(asked.as_deref(), epoch.as_deref())
    }

    pub fn reproducible(self) -> bool {
        matches!(self, Mode::Reproducible { .. })
    }

    /// The time a file written now is given, in nanoseconds since 1970:
    /// SOURCE_DATE_EPOCH's in the mode, else None (the host's clock).
    pub fn fixed_time(self) -> Option<u64> {
        match self {
            Mode::Ordinary => None,
            Mode::Reproducible { epoch } => Some(epoch * 1_000_000_000),
        }
    }

    /// ML-DSA's rnd for a signature: zeros in the mode (FIPS 204's
    /// deterministic variant, section 3.4 and Algorithm 2: the signature's
    /// mask then comes from the private key's K and the message alone, as
    /// Ed25519's nonce does - one message, one signature, and nothing of
    /// the key shown by signing it twice). None: take fresh random bytes.
    pub fn signing_rnd(self) -> Option<[u8; 32]> {
        self.reproducible().then_some([0u8; 32])
    }
}

/// A volume id made from `seed`: the first 16 bytes of SHA-256 over a
/// label and the seed. Never all zeros, which means "no id": a digest
/// starting with 16 zero bytes will not happen, but the rule holds anyway.
pub fn volume_id_from_seed(seed: &str) -> [u8; 16] {
    let mut message = b"TaajFS volume id\0".to_vec();
    message.extend_from_slice(seed.as_bytes());
    let digest = crypto::sha2::sha256(&message);
    let mut id = [0u8; 16];
    id.copy_from_slice(&digest[..16]);
    if id == [0; 16] {
        id[15] = 1;
    }
    id
}

/// The seed for a volume whose id is not given, in the mode: the image's
/// file name, not its path (two builds in two places make the same disk
/// under the same name).
pub fn seed_of_image(image: &str) -> &str {
    image.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or(image)
}

/// 48 bytes for a GPT disk's three GUIDs (the disk's, the TaajFS
/// partition's, the ESP's), in the mode: SHA-256 of what the disk holds,
/// stretched with a counter - a disk with other contents gets other
/// GUIDs, as random ones would differ.
pub fn guid_seed(parts: &[&[u8]]) -> [u8; 48] {
    let mut all = b"TaajFS GPT GUIDs\0".to_vec();
    for part in parts {
        all.extend_from_slice(&(part.len() as u64).to_le_bytes());
        all.extend_from_slice(part);
    }
    let first = crypto::sha2::sha256(&all);
    let mut out = [0u8; 48];
    for (i, chunk) in out.chunks_mut(32).enumerate() {
        let mut block = first.to_vec();
        block.push(i as u8);
        chunk.copy_from_slice(&crypto::sha2::sha256(&block)[..chunk.len()]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_is_asked_for_only_by_one() {
        assert_eq!(Mode::from_values(None, Some("1797811496")), Ok(Mode::Ordinary), "SOURCE_DATE_EPOCH alone (make always exports it) asks for nothing");
        assert_eq!(Mode::from_values(Some(""), None), Ok(Mode::Ordinary));
        assert_eq!(Mode::from_values(Some("0"), None), Ok(Mode::Ordinary));
        assert_eq!(Mode::from_values(Some("1"), Some("1797811496")), Ok(Mode::Reproducible { epoch: 1_797_811_496 }));
        assert!(Mode::from_values(Some("yes"), Some("1")).is_err(), "a mistyped value is refused, not taken as no");
        assert!(Mode::from_values(Some("1"), None).is_err(), "the mode without a time is refused, never the host's clock");
        for bad in ["", "12x", "-5", " 5", "1e9", "99999999999999999999"] {
            assert!(Mode::from_values(Some("1"), Some(bad)).is_err(), "{bad:?}");
        }
        assert!(Mode::from_values(Some("1"), Some("18446744073")).is_ok(), "the last second a u64 of nanoseconds holds");
        assert!(Mode::from_values(Some("1"), Some("18446744074")).is_err());
    }

    #[test]
    fn the_mode_fixes_the_time_and_the_signing_rnd() {
        let mode = Mode::Reproducible { epoch: 1_797_811_496 };
        assert_eq!(mode.fixed_time(), Some(1_797_811_496_000_000_000));
        assert_eq!(mode.signing_rnd(), Some([0; 32]));
        assert_eq!(Mode::Ordinary.fixed_time(), None);
        assert_eq!(Mode::Ordinary.signing_rnd(), None);
    }

    #[test]
    fn a_seed_gives_one_id_and_two_seeds_two() {
        assert_eq!(volume_id_from_seed("boot64.disk"), volume_id_from_seed("boot64.disk"));
        assert_ne!(volume_id_from_seed("boot64.disk"), volume_id_from_seed("ahci64.disk"));
        assert_ne!(volume_id_from_seed(""), [0; 16]);
        // Fixed, so that a change to the derivation is seen: disks made
        // by two versions of the tool would differ.
        let id = volume_id_from_seed("disk.img");
        let mut message = b"TaajFS volume id\0".to_vec();
        message.extend_from_slice(b"disk.img");
        assert_eq!(id[..], crypto::sha2::sha256(&message)[..16]);
    }

    #[test]
    fn an_image_seeds_by_its_name_not_its_place() {
        assert_eq!(seed_of_image("build/one/disk.img"), "disk.img");
        assert_eq!(seed_of_image("/a/longer/place/build/disk.img"), "disk.img");
        assert_eq!(seed_of_image("disk.img"), "disk.img");
        assert_eq!(seed_of_image("odd/"), "odd/");
    }

    #[test]
    fn gpt_guids_follow_the_contents() {
        let a = guid_seed(&[b"volume", b"esp"]);
        assert_eq!(a, guid_seed(&[b"volume", b"esp"]));
        assert_ne!(a, guid_seed(&[b"volume", b"esq"]));
        assert_ne!(a, guid_seed(&[b"volumee", b"sp"]), "the parts' lengths are hashed too");
        assert_ne!(a[..16], a[16..32]);
        assert_ne!(a[16..32], a[32..]);
    }
}
