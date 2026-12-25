use super::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command as Process, Stdio};

#[test]
fn a_selection_names_its_pcrs_in_one_sha256_bank() {
    assert_eq!(selection(&[0, 7, 9, 23]).unwrap(), [0, 0, 0, 1, 0x00, 0x0B, 3, 0b1000_0001, 0b0000_0010, 0b1000_0000]);
    assert_eq!(selection(&[24]), Err(Error::Argument("a PCR past 23")));
    assert_eq!(sorted(&[9, 7, 9, 0]), [0, 7, 9]);
}

#[test]
fn commands_are_sized_and_tagged() {
    let mut c = Command::new(CC_GET_RANDOM, false);
    c.u16(8);
    assert_eq!(c.finish(), [0x80, 0x01, 0, 0, 0, 12, 0, 0, 0x01, 0x7B, 0, 8]);
    let mut c = Command::new(CC_PCR_EXTEND, true);
    c.u32(16).auth(RS_PW);
    let bytes = c.finish();
    assert_eq!(&bytes[..2], &[0x80, 0x02]);
    // The password session: 9 bytes after its size.
    assert_eq!(&bytes[14..], &[0, 0, 0, 9, 0x40, 0, 0, 9, 0, 0, 0, 0, 0]);
}

#[test]
fn responses_are_checked() {
    // GetRandom's: 4 bytes.
    let good = [0x80, 0x01, 0, 0, 0, 16, 0, 0, 0, 0, 0, 4, 1, 2, 3, 4];
    let (_, mut r) = parse(&good, false, 0).unwrap();
    assert_eq!(r.sized().unwrap(), &[1, 2, 3, 4]);
    // A size that is not the length.
    let mut wrong = good;
    wrong[5] = 17;
    assert!(matches!(parse(&wrong, false, 0), Err(Error::Malformed)));
    // An error code.
    let refused = [0x80, 0x01, 0, 0, 0, 10, 0, 0, 0x01, 0x01];
    assert_eq!(parse(&refused, false, 0).err(), Some(Error::Tpm(0x101)));
    // A TPM2B longer than what is left.
    let long = [0x80, 0x01, 0, 0, 0, 14, 0, 0, 0, 0, 0, 9, 1, 2];
    let (_, mut r) = parse(&long, false, 0).unwrap();
    assert_eq!(r.sized(), Err(Error::Malformed));
    // A parameter size past the end.
    let past = [0x80, 0x02, 0, 0, 0, 14, 0, 0, 0, 0, 0, 0, 0, 9];
    assert!(matches!(parse(&past, true, 0), Err(Error::Malformed)));
    assert!(matches!(parse(&[0x80], false, 0), Err(Error::Malformed)));
}

#[test]
fn a_sealed_secret_goes_to_bytes_and_back() {
    let sealed = Sealed { pcrs: vec![0, 7, 9], private: vec![1; 50], public: vec![2; 60] };
    let bytes = sealed.to_bytes();
    assert_eq!(Sealed::from_bytes(&bytes).unwrap(), sealed);
    for cut in 0..bytes.len() {
        assert!(Sealed::from_bytes(&bytes[..cut]).is_err(), "cut at {cut}");
    }
    let mut more = bytes.clone();
    more.push(0);
    assert!(Sealed::from_bytes(&more).is_err());
    let mut bad_pcr = bytes;
    bad_pcr[5] = 30;
    assert!(Sealed::from_bytes(&bad_pcr).is_err());
}

// ---- against swtpm, if it is installed ----

/// swtpm on a port of its own, its state in a directory of its own.
///
/// Started one at a time in this program: tests run on parallel
/// threads, and swtpm takes two ports, its server's and its control's.
/// Each test's pair used to be picked apart from the others', and only
/// the first looked at, so one's control port could be another's server
/// port, and their swtpms crossed ("Connection reset by peer", 1 run in
/// 10). Now the pair is picked, and swtpm waited for until it answers on
/// both, under one lock; once bound, no other pick can return them.
pub(crate) struct Swtpm {
    child: Child,
    pub(crate) port: u16,
    state: std::path::PathBuf,
}

static ONE_SWTPM: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Two ports next to each other that were both free just now.
fn two_free_ports() -> Option<u16> {
    for _ in 0..100 {
        let first = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
        let port = first.local_addr().ok()?.port();
        if port < u16::MAX && std::net::TcpListener::bind(("127.0.0.1", port + 1)).is_ok() {
            return Some(port);
        }
    }
    None
}

impl Swtpm {
    fn start(state: &std::path::Path) -> Option<Swtpm> {
        // A test that failed holding it poisons it; the next may still run.
        let _one = ONE_SWTPM.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::fs::create_dir_all(state).ok()?;
        // Another program may take a port between the look and swtpm's
        // bind: then swtpm ends, and the pair is picked again.
        for _ in 0..3 {
            let port = two_free_ports()?;
            let mut child = Process::new("swtpm")
                .args(["socket", "--tpm2", "--tpmstate"])
                .arg(format!("dir={}", state.display()))
                .args(["--server", &format!("type=tcp,port={port},bindaddr=127.0.0.1")])
                .args(["--ctrl", &format!("type=tcp,port={},bindaddr=127.0.0.1", port + 1)])
                .args(["--flags", "not-need-init,startup-clear"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            for _ in 0..50 {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                if TcpStream::connect(("127.0.0.1", port)).is_ok() && TcpStream::connect(("127.0.0.1", port + 1)).is_ok() {
                    return Some(Swtpm { child, port, state: state.to_path_buf() });
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        None
    }

    pub(crate) fn tpm(&self) -> Tpm<Socket> {
        Tpm::new(Socket(TcpStream::connect(("127.0.0.1", self.port)).unwrap()))
    }
}

impl Drop for Swtpm {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) struct Socket(pub(crate) TcpStream);

impl Transport for Socket {
    fn exchange(&mut self, command: &[u8]) -> Result<Vec<u8>, String> {
        self.0.write_all(command).map_err(|e| e.to_string())?;
        let mut head = [0u8; 10];
        self.0.read_exact(&mut head).map_err(|e| e.to_string())?;
        let size = u32::from_be_bytes([head[2], head[3], head[4], head[5]]) as usize;
        let mut response = head.to_vec();
        response.resize(size.max(10), 0);
        self.0.read_exact(&mut response[10..]).map_err(|e| e.to_string())?;
        Ok(response)
    }
}

pub(crate) fn swtpm(name: &str) -> Option<Swtpm> {
    if Process::new("swtpm").arg("--version").output().is_err() {
        eprintln!("swtpm is not installed: the TPM tests are skipped");
        return None;
    }
    let state = std::env::temp_dir().join(format!("tpm2-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&state);
    let tpm = Swtpm::start(&state);
    assert!(tpm.is_some(), "swtpm is installed but did not start");
    tpm
}

const PCRS: [u8; 3] = [0, 7, 16];

#[test]
fn the_policy_digest_computed_here_is_the_tpms() {
    let Some(swtpm) = swtpm("policy") else { return };
    let mut tpm = swtpm.tpm();
    tpm.startup().unwrap();
    // Changed from all zeros, so the values matter.
    tpm.pcr_extend(16, &[0x5a; 32]).unwrap();
    let values = tpm.pcr_read(&PCRS).unwrap();
    assert_eq!(values.len(), 3);
    assert_ne!(values[2], [0; 32], "PCR 16 was extended");
    assert_eq!(tpm.trial_policy(&PCRS).unwrap(), policy_pcr_digest(&PCRS, &values).unwrap());
    // In any order the same.
    assert_eq!(tpm.trial_policy(&[16, 0, 7]).unwrap(), policy_pcr_digest(&[16, 7, 0], &values).unwrap());
}

#[test]
fn sealed_to_the_pcrs_it_unseals_until_one_changes() {
    let Some(swtpm) = swtpm("seal") else { return };
    let mut tpm = swtpm.tpm();
    tpm.startup().unwrap();
    let random = tpm.random(32).unwrap();
    assert_eq!(random.len(), 32);
    let secret = b"the key that wraps the keyring's keys, 32 bytes".to_vec();
    let sealed = tpm.seal(&secret, &PCRS).unwrap();
    assert!(!sealed.private.windows(secret.len()).any(|w| w == &secret[..]), "the private part is encrypted");
    assert_eq!(tpm.unseal(&sealed).unwrap(), secret);
    // Kept as bytes and read back: the same.
    let kept = Sealed::from_bytes(&sealed.to_bytes()).unwrap();
    assert_eq!(tpm.unseal(&kept).unwrap(), secret);
    // Another kernel measured: refused.
    tpm.pcr_extend(16, &[1; 32]).unwrap();
    assert_eq!(tpm.unseal(&sealed), Err(Error::Tpm(RC_POLICY_FAIL)));
    assert!(tpm.unseal(&sealed).unwrap_err().describe().contains("PCRs"));
    // A PCR not in the selection changing does not matter: sealed anew.
    let sealed = tpm.seal(&secret, &PCRS).unwrap();
    tpm.pcr_extend(23, &[2; 32]).unwrap();
    assert_eq!(tpm.unseal(&sealed).unwrap(), secret);
    // Too long a secret.
    assert!(matches!(tpm.seal(&[0; 129], &PCRS), Err(Error::Argument(_))));
    // Nothing left loaded: every handle flushed (a TPM holds only 3).
    for _ in 0..5 {
        assert_eq!(tpm.unseal(&sealed).unwrap(), secret);
    }
}

#[test]
fn a_sealed_secret_survives_a_restart_and_is_refused_by_another_tpm() {
    let Some(first) = swtpm("restart") else { return };
    let sealed = {
        let mut tpm = first.tpm();
        tpm.startup().unwrap();
        tpm.seal(b"kept across boots", &[0, 7]).unwrap()
    };
    // The same TPM after a restart (its state on disk): the storage key
    // is made again from the same seed, and the PCRs are reset.
    let state = first.state.clone();
    drop(first);
    let again = Swtpm::start(&state).expect("swtpm restarts");
    let mut tpm = again.tpm();
    tpm.startup().unwrap();
    assert_eq!(tpm.unseal(&sealed).unwrap(), b"kept across boots");
    // Another TPM: its own seed, so the object does not load.
    let Some(other) = swtpm("other") else { return };
    let mut tpm = other.tpm();
    tpm.startup().unwrap();
    assert!(matches!(tpm.unseal(&sealed), Err(Error::Tpm(_))));
}

#[test]
fn an_extend_is_computed_here_as_the_tpm_does_it() {
    // From zeros, with the digest of "abc": SHA-256(32 zeros || digest).
    let digest = crypto::sha2::sha256(b"abc");
    let mut joined = [0u8; 64];
    joined[32..].copy_from_slice(&digest);
    assert_eq!(extended(&[0; 32], &digest), crypto::sha2::sha256(&joined));
    assert_ne!(extended(&[0; 32], &digest), extended(&[1; 32], &digest), "the old value counts");
    let Some(swtpm) = swtpm("extend") else { return };
    let mut tpm = swtpm.tpm();
    tpm.startup().unwrap();
    let before = tpm.pcr_read(&[16]).unwrap()[0];
    tpm.pcr_extend(16, &digest).unwrap();
    assert_eq!(tpm.pcr_read(&[16]).unwrap()[0], extended(&before, &digest));
}

/// j102-reseal-1: a secret sealed to PCRs as they will be after the next
/// measurement - predicted, not read - is refused now and unseals once
/// the measurement is made; one sealed to the PCRs as they are now is
/// refused after it. As an update's next kernel measured into PCR 9.
#[test]
fn sealed_to_the_pcrs_predicted_it_unseals_after_the_measurement() {
    let Some(swtpm) = swtpm("predicted") else { return };
    let mut tpm = swtpm.tpm();
    tpm.startup().unwrap();
    let secret = b"the keyring's wrapping key".to_vec();
    let pcrs = [0u8, 7, 16];
    let now = tpm.pcr_read(&pcrs).unwrap();
    let kernel = crypto::sha2::sha256(b"the next kernel's bytes");
    let mut next = now.clone();
    next[2] = extended(&now[2], &kernel);
    let current = tpm.seal(&secret, &pcrs).unwrap();
    let predicted = tpm.seal_to(&secret, &pcrs, &next).unwrap();
    assert_eq!(predicted.pcrs, [0, 7, 16]);
    assert_eq!(tpm.unseal(&current).unwrap(), secret);
    assert_eq!(tpm.unseal(&predicted), Err(Error::Tpm(RC_POLICY_FAIL)), "not before the measurement");
    tpm.pcr_extend(16, &kernel).unwrap();
    assert_eq!(tpm.unseal(&predicted).unwrap(), secret, "the prediction was the TPM's value");
    assert_eq!(tpm.unseal(&current), Err(Error::Tpm(RC_POLICY_FAIL)));
    // Values given in another order than the PCRs': the selection is
    // sorted, and the values must be given sorted too - a count that
    // does not match is refused.
    assert!(matches!(tpm.seal_to(&secret, &pcrs, &next[..2]), Err(Error::Argument(_))));
    assert!(matches!(tpm.seal_to(&[0; 129], &pcrs, &next), Err(Error::Argument(_))));
}

#[test]
fn the_next_kernels_pcr_9_is_predicted_as_the_loader_measures() {
    let kernel = crypto::sha2::sha256(b"an update's kernel");
    let mut joined = [0u8; 64];
    joined[32..].copy_from_slice(&kernel);
    let measured = crypto::sha2::sha256(&joined);
    // Measured at this start (any value but zero): the next start's is
    // the new kernel's measurement from zero, whatever this one's was.
    assert_eq!(next_kernel_pcr(&[0x5A; 32], &kernel), measured);
    assert_eq!(next_kernel_pcr(&measured, &kernel), measured, "the same kernel again: the same PCR");
    // Not measured (a BIOS start): it stays zero.
    assert_eq!(next_kernel_pcr(&[0; 32], &kernel), [0; 32]);
    let mut almost = [0u8; 32];
    almost[31] = 1;
    assert_eq!(next_kernel_pcr(&almost, &kernel), measured, "one bit set is a measured start");
}

#[test]
fn kernels_checks_keyds_seal_against_the_bytes_on_the_partition() {
    // j102-kernel-1: `kernels try` computes the PCR 9 the loader will
    // measure from the file it wrote, and puts the kernel up only if keyd
    // sealed the next start's copy to that value.
    let kernel = crypto::sha2::sha256(b"an update's kernel");
    let mut joined = [0u8; 64];
    joined[32..].copy_from_slice(&kernel);
    let measured = crypto::sha2::sha256(&joined);
    assert_eq!(loader_pcr9(&kernel), measured);
    assert!(sealed_for_kernel(&measured, &kernel));
    // keyd sealing to another kernel's measurement, or to the hash itself
    // (an extend forgotten), or to the PCR as it is: refused.
    let other = crypto::sha2::sha256(b"another kernel");
    assert!(!sealed_for_kernel(&loader_pcr9(&other), &kernel));
    assert!(!sealed_for_kernel(&kernel, &kernel));
    assert!(!sealed_for_kernel(&[0; 32], &kernel));
    let mut off_by_one = measured;
    off_by_one[0] ^= 1;
    assert!(!sealed_for_kernel(&off_by_one, &kernel));
}

#[test]
fn the_kernel_running_is_told_by_pcr_9_alone() {
    // j102-kernel-1, review: `kernels good b` names a slot, keyd hashes
    // nothing itself - the slot's file is the running kernel only if PCR
    // 9 is what the loader measured for it.
    let running = crypto::sha2::sha256(b"the kernel the loader booted");
    let forged = crypto::sha2::sha256(b"a kernel written to the other slot");
    let now = loader_pcr9(&running);
    assert_eq!(running_kernel(&now, &running), Running::Is);
    assert_eq!(running_kernel(&now, &forged), Running::IsNot);
    // The hash itself is not the measurement (an extend left out).
    assert_eq!(running_kernel(&running, &running), Running::IsNot);
    // A start nothing measured: nothing to tell either way.
    assert_eq!(running_kernel(&[0; 32], &running), Running::Unmeasured);
    let mut one_bit = now;
    one_bit[31] ^= 0x80;
    assert_eq!(running_kernel(&one_bit, &running), Running::IsNot);
}
