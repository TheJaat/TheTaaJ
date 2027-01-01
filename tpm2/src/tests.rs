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
    let sealed = Sealed { pcrs: vec![0, 7, 9], epoch: None, private: vec![1; 50], public: vec![2; 60] };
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
    let sealed = tpm.seal(&secret, &PCRS, None).unwrap();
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
    let sealed = tpm.seal(&secret, &PCRS, None).unwrap();
    tpm.pcr_extend(23, &[2; 32]).unwrap();
    assert_eq!(tpm.unseal(&sealed).unwrap(), secret);
    // Too long a secret.
    assert!(matches!(tpm.seal(&[0; 129], &PCRS, None), Err(Error::Argument(_))));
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
        tpm.seal(b"kept across boots", &[0, 7], None).unwrap()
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
    let current = tpm.seal(&secret, &pcrs, None).unwrap();
    let predicted = tpm.seal_to(&secret, &pcrs, &next, None).unwrap();
    assert_eq!(predicted.pcrs, [0, 7, 16]);
    assert_eq!(tpm.unseal(&current).unwrap(), secret);
    assert_eq!(tpm.unseal(&predicted), Err(Error::Tpm(RC_POLICY_FAIL)), "not before the measurement");
    tpm.pcr_extend(16, &kernel).unwrap();
    assert_eq!(tpm.unseal(&predicted).unwrap(), secret, "the prediction was the TPM's value");
    assert_eq!(tpm.unseal(&current), Err(Error::Tpm(RC_POLICY_FAIL)));
    // Values given in another order than the PCRs': the selection is
    // sorted, and the values must be given sorted too - a count that
    // does not match is refused.
    assert!(matches!(tpm.seal_to(&secret, &pcrs, &next[..2], None), Err(Error::Argument(_))));
    assert!(matches!(tpm.seal_to(&[0; 129], &pcrs, &next, None), Err(Error::Argument(_))));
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

#[test]
fn a_sealed_secret_with_an_epoch_goes_to_bytes_and_back() {
    // j102-kernel-1, second review: "TPME", the epoch after the PCRs.
    let sealed = Sealed { pcrs: vec![0, 4, 7, 9], epoch: Some(0x0102_0304_0506_0708), private: vec![1; 50], public: vec![2; 60] };
    let bytes = sealed.to_bytes();
    assert_eq!(&bytes[..4], b"TPME");
    assert_eq!(&bytes[9..17], &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(Sealed::from_bytes(&bytes).unwrap(), sealed);
    for cut in 0..bytes.len() {
        assert!(Sealed::from_bytes(&bytes[..cut]).is_err(), "cut at {cut}");
    }
    // The epoch taken away by changing the magic: the rest no longer
    // parses as an old one (its private part's length is read from the
    // epoch's bytes) - and an old one is never read as having an epoch.
    let mut old = bytes.clone();
    old[..4].copy_from_slice(b"TPMS");
    assert!(Sealed::from_bytes(&old).is_err());
    let plain = Sealed { epoch: None, ..sealed.clone() }.to_bytes();
    assert_eq!(&plain[..4], b"TPMS");
    assert_eq!(Sealed::from_bytes(&plain).unwrap().epoch, None);
}

/// j102-kernel-1, second review: the epoch counter - defined, read,
/// incremented - and a copy bound to it: it unseals while the counter is
/// at most its epoch, and never again once the counter passed it, the
/// PCRs as they were. The policy computed here is the TPM's.
#[test]
fn a_copy_sealed_for_an_epoch_stops_unsealing_once_the_counter_passes_it() {
    let Some(swtpm) = swtpm("epoch") else { return };
    let mut tpm = swtpm.tpm();
    tpm.startup().unwrap();
    assert_eq!(tpm.epoch().unwrap(), None, "no counter on a new TPM");
    let first = tpm.epoch_make().unwrap();
    assert_eq!(tpm.epoch().unwrap(), Some(first));
    assert_eq!(tpm.epoch_make().unwrap(), first, "made once: the same counter after");
    // The policy computed here, with PolicyNV, is the TPM's.
    let values = tpm.pcr_read(&PCRS).unwrap();
    assert_eq!(tpm.trial_policy_with(&PCRS, Some(first + 1)).unwrap(), policy_digest(&PCRS, &values, Some(first + 1)).unwrap());
    assert_ne!(policy_digest(&PCRS, &values, Some(first + 1)).unwrap(), policy_digest(&PCRS, &values, Some(first)).unwrap());
    assert_eq!(policy_digest(&PCRS, &values, None).unwrap(), policy_pcr_digest(&PCRS, &values).unwrap());
    let secret = b"the keyring's wrapping key".to_vec();
    // keyd's order: the new copy for epoch+1 first, then the increment.
    let old = tpm.seal(&secret, &PCRS, Some(first)).unwrap();
    let new = tpm.seal(&secret, &PCRS, Some(first + 1)).unwrap();
    let kept = Sealed::from_bytes(&new.to_bytes()).unwrap();
    assert_eq!(tpm.unseal(&old).unwrap(), secret, "the counter is at the old copy's epoch");
    assert_eq!(tpm.unseal(&kept).unwrap(), secret, "the new copy unseals before the increment (a crash there loses nothing)");
    assert_eq!(tpm.epoch_bump().unwrap(), first + 1);
    assert_eq!(tpm.unseal(&new).unwrap(), secret, "and after it");
    assert!(matches!(tpm.unseal(&old), Err(Error::Tpm(_))), "the copy sealed before is refused, PCRs unchanged");
    // A copy without an epoch: PCRs alone, the counter does not matter.
    let plain = tpm.seal(&secret, &PCRS, None).unwrap();
    tpm.epoch_bump().unwrap();
    assert_eq!(tpm.unseal(&plain).unwrap(), secret);
    assert!(matches!(tpm.unseal(&new), Err(Error::Tpm(_))));
    // The PCRs still count with an epoch.
    let bound = tpm.seal(&secret, &PCRS, Some(first + 2)).unwrap();
    assert_eq!(tpm.unseal(&bound).unwrap(), secret);
    tpm.pcr_extend(16, &[3; 32]).unwrap();
    assert!(matches!(tpm.unseal(&bound), Err(Error::Tpm(_))));
    // Nothing left loaded after the refusals.
    let bound = tpm.seal(&secret, &PCRS, Some(first + 2)).unwrap();
    for _ in 0..5 {
        assert_eq!(tpm.unseal(&bound).unwrap(), secret);
    }
}

/// The counter never goes back: undefined (the owner's authorization is
/// empty on swtpm, as on most PCs) and defined again with the same
/// public area - the same Name - it starts above every value it held, so
/// a copy sealed before still never unseals.
#[test]
fn the_epoch_counter_defined_again_does_not_go_back() {
    let Some(swtpm) = swtpm("epoch-again") else { return };
    let mut tpm = swtpm.tpm();
    tpm.startup().unwrap();
    let first = tpm.epoch_make().unwrap();
    let secret = b"sealed before".to_vec();
    let old = tpm.seal(&secret, &PCRS, Some(first)).unwrap();
    for _ in 0..3 {
        tpm.epoch_bump().unwrap();
    }
    let high = tpm.epoch().unwrap().unwrap();
    // TPM2_NV_UndefineSpace under the owner (tpmd never carries it: the
    // test plays someone booting another system on the machine).
    let mut c = Command::new(0x122, true);
    c.u32(RH_OWNER).u32(EPOCH_INDEX).auth(RS_PW);
    parse(&tpm.run(c).unwrap(), true, 0).unwrap();
    assert_eq!(tpm.epoch().unwrap(), None);
    let again = tpm.epoch_make().unwrap();
    assert!(again >= high, "defined again at {again}, below {high}");
    assert!(matches!(tpm.unseal(&old), Err(Error::Tpm(_))));
    // Someone else's index at keyd's handle (an ordinary one they could
    // write): keyd's epoch() refuses it, and a copy bound to keyd's Name
    // does not unseal with it.
    let new = tpm.seal(&secret, &PCRS, Some(again + 1)).unwrap();
    let mut c = Command::new(0x122, true);
    c.u32(RH_OWNER).u32(EPOCH_INDEX).auth(RS_PW);
    parse(&tpm.run(c).unwrap(), true, 0).unwrap();
    let mut theirs = epoch_public(false);
    theirs[6..10].copy_from_slice(&(NV_AUTHWRITE | NV_AUTHREAD | NV_NO_DA).to_be_bytes());
    let mut c = Command::new(CC_NV_DEFINE_SPACE, true);
    c.u32(RH_OWNER).auth(RS_PW).u16(0).sized(&theirs);
    parse(&tpm.run(c).unwrap(), true, 0).unwrap();
    let mut c = Command::new(0x137, true); // NV_Write: zeros
    c.u32(EPOCH_INDEX).u32(EPOCH_INDEX).auth(RS_PW).sized(&[0; 8]).u16(0);
    parse(&tpm.run(c).unwrap(), true, 0).unwrap();
    assert!(matches!(tpm.epoch(), Err(Error::Argument(_))));
    assert!(matches!(tpm.epoch_make(), Err(Error::Argument(_))));
    assert!(matches!(tpm.unseal(&new), Err(Error::Tpm(_))), "another index's Name: refused");
}

#[test]
fn a_copy_from_before_the_counter_or_an_epoch_it_passed_is_ended() {
    let copy = |epoch| Sealed { pcrs: PCRS.to_vec(), epoch, private: vec![1], public: vec![2] };
    // No counter yet: nothing ended (the TPM decides).
    assert!(!copy(None).ended_by(None));
    assert!(!copy(Some(4)).ended_by(None));
    // A copy with no epoch, once there is a counter: from before it.
    assert!(copy(None).ended_by(Some(1)));
    // One for E: good while the counter is at most E.
    assert!(!copy(Some(4)).ended_by(Some(3)));
    assert!(!copy(Some(4)).ended_by(Some(4)));
    assert!(copy(Some(4)).ended_by(Some(5)));
}

#[test]
fn a_copy_staged_for_an_epoch_whose_increment_failed_never_unseals_after_the_next_seal() {
    // Fourth and eighth reviews: a seal moves the counter to E+1, stages a
    // copy for E+2, and its second increment fails - the staged file is
    // dropped, but a snapshot kept it (and the ring's file may be put
    // back from any time). keyd's next seal (keyring::seal_steps) reads
    // the counter at E+1, moves it to E+2 first, seals for E+3 and moves
    // it there - the kept copy is ended, whatever the file said.
    let Some(first) = swtpm("epoch-reuse") else { return };
    let mut tpm = first.tpm();
    tpm.startup().unwrap();
    let secret = b"the master's wrapping key".to_vec();
    let e = tpm.epoch_make().unwrap();
    assert_eq!(tpm.epoch_bump().unwrap(), e + 1);
    let kept = tpm.seal(&secret, &PCRS, Some(e + 2)).unwrap();
    // The second increment failed: the counter stays at E+1.
    assert_eq!(tpm.epoch().unwrap(), Some(e + 1));
    assert_eq!(tpm.epoch_bump().unwrap(), e + 2);
    let next = tpm.seal(&secret, &PCRS, Some(e + 3)).unwrap();
    assert_eq!(tpm.epoch_bump().unwrap(), e + 3);
    assert_eq!(tpm.unseal(&next).unwrap(), secret);
    assert!(matches!(tpm.unseal(&kept), Err(Error::Tpm(_))), "the copy kept aside, for E+2, no longer unseals");
    assert!(kept.ended_by(Some(e + 3)));
    // The third commit's way, for contrast: sealed for E+1 again and one
    // increment - the copy kept aside unseals.
    let Some(other) = swtpm("epoch-reuse-before") else { return };
    let mut tpm = other.tpm();
    tpm.startup().unwrap();
    let e = tpm.epoch_make().unwrap();
    let kept = tpm.seal(&secret, &PCRS, Some(e + 1)).unwrap();
    let _again = tpm.seal(&secret, &PCRS, Some(e + 1)).unwrap();
    tpm.epoch_bump().unwrap();
    assert_eq!(tpm.unseal(&kept).unwrap(), secret, "reusing the epoch lets the kept copy unseal");
}

#[test]
fn a_counter_at_keyds_index_with_a_password_is_told_as_someone_elses() {
    // Third review: someone defines keyd's exact public area with a
    // non-empty authorization - NV_ReadPublic cannot tell (the password is
    // no part of it), and every NV_Read and NV_Increment keyd sends fails
    // authorization. Told plainly, unwritten and written alike.
    let Some(swtpm) = swtpm("epoch-squatted") else { return };
    let mut tpm = swtpm.tpm();
    tpm.startup().unwrap();
    let mut c = Command::new(CC_NV_DEFINE_SPACE, true);
    c.u32(RH_OWNER).auth(RS_PW).sized(b"pw").sized(&epoch_public(false));
    parse(&tpm.run(c).unwrap(), true, 0).unwrap();
    assert_eq!(tpm.epoch().unwrap(), None, "unwritten: as keyd's own before its first increment");
    assert_eq!(tpm.epoch_make(), Err(Error::Argument(EPOCH_SQUATTED)));
    assert_eq!(tpm.epoch_bump(), Err(Error::Argument(EPOCH_SQUATTED)));
    // Written by its owner, with the password.
    let mut c = Command::new(CC_NV_INCREMENT, true);
    c.u32(EPOCH_INDEX).u32(EPOCH_INDEX).u32(4 + 2 + 1 + 2 + 2).u32(RS_PW).u16(0).u8(0).sized(b"pw");
    parse(&tpm.run(c).unwrap(), true, 0).unwrap();
    assert_eq!(tpm.epoch(), Err(Error::Argument(EPOCH_SQUATTED)));
    assert_eq!(tpm.epoch_make(), Err(Error::Argument(EPOCH_SQUATTED)));
    // Not every refusal is a squatter's: a handle error stays one.
    assert!(!is_auth_failure(0x18B));
    assert!(is_auth_failure(0x98E) && is_auth_failure(0x9A2));
    assert!(!is_auth_failure(RC_NV_RATE) && !is_auth_failure(RC_POLICY_FAIL));
    // TPM_RC_RETRY, a warning (no format-one bit) whose low bits are
    // BAD_AUTH's: not an authorization failure.
    assert!(!is_auth_failure(0x922));
}

#[test]
fn a_counter_defined_but_never_incremented_is_made_whole() {
    // keyd cut off between NV_DefineSpace and its first NV_Increment: the
    // index is there, unwritten (no value yet). epoch() says none - not
    // another index - and epoch_make() increments it, defining nothing.
    let Some(swtpm) = swtpm("epoch-unwritten") else { return };
    let mut tpm = swtpm.tpm();
    tpm.startup().unwrap();
    let mut c = Command::new(CC_NV_DEFINE_SPACE, true);
    c.u32(RH_OWNER).auth(RS_PW).u16(0).sized(&epoch_public(false));
    parse(&tpm.run(c).unwrap(), true, 0).unwrap();
    assert_eq!(tpm.epoch().unwrap(), None);
    let first = tpm.epoch_make().unwrap();
    assert_eq!(tpm.epoch().unwrap(), Some(first));
    assert_eq!(tpm.epoch_make().unwrap(), first, "made once: not moved again");
}

#[test]
fn keyd_seals_nothing_to_a_pcr_9_no_kernel_was_measured_into() {
    // j102-kernel-1, second review: zero (a BIOS start) and the loader's
    // "not measured" value are refused; a kernel's measurement is not.
    assert_eq!(sealable_pcr9(&[0; 32]), Err(Unsealable::Zero));
    assert_eq!(sealable_pcr9(&unmeasured_pcr9()), Err(Unsealable::Unmeasured));
    let kernel = crypto::sha2::sha256(b"a kernel");
    assert_eq!(sealable_pcr9(&loader_pcr9(&kernel)), Ok(()));
    assert_eq!(unmeasured_pcr9(), extended(&[0; 32], &crypto::sha2::sha256(b"TheTaaJ kernel not measured")));
    // The "not measured" value says nothing about the kernel running
    // (third review: it was IsNot, which KernelUp answers FORGED).
    assert_eq!(running_kernel(&unmeasured_pcr9(), &kernel), Running::Unmeasured);
    assert_eq!(running_kernel(&[0; 32], &kernel), Running::Unmeasured);
    assert_eq!(running_kernel(&loader_pcr9(&kernel), &kernel), Running::Is);
    // The loader measures the same text (bootloader's verify.h), where
    // the tree has it.
    let loader = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../bootloader/src/boot/uefi/verify.h");
    if let Ok(source) = std::fs::read_to_string(&loader) {
        let quoted = format!("UnmeasuredText[] = \"{}\";", core::str::from_utf8(UNMEASURED_TEXT).unwrap());
        assert!(source.contains(&quoted), "the loader's text is not tpm2's: {quoted}");
        // A full event log (EFI_VOLUME_FULL) is a measured kernel (third
        // review): told before the failure branch that extends the text.
        let full = source.find("if (Status == EFI_VOLUME_FULL)").expect("the loader takes EFI_VOLUME_FULL for measured");
        let failed = source.find("the TPM did not measure the kernel").expect("the loader's failure line");
        assert!(full < failed, "EFI_VOLUME_FULL is told after the failure branch");
    }
}
