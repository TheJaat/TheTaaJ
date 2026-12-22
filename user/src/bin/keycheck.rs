//! keycheck: the keyring (K182) checked from a program, on TheTaaJ - what
//! the host tests of the `keyring` crate cannot reach: keyd's channels.
//!
//!   keycheck            every check below, with "keyring" and
//!                       "keyring.admin"; the ring's passphrase is
//!                       "keycheck-passphrase" (a test disk's ring)
//!   keycheck kept NAME  the kept key NAME still opens and seals (after
//!                       a restart of the machine or of keyd)
//!
//! Hybrid signing keys (keyring-pq-1): their blocks' form here; that
//! they check, by `pkg add` in keyring-test (`hybrid` says why).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use crypto::{Chosen, Suite};
use pkg::signature::{BLOCK, BLOCK_HYBRID, PUBLIC_HYBRID};
use taaj::keyring::{Key, KeyError, Keyring, Kind, BAD_NAME, DATA_MAX, EXISTS, FORGED, HOST_SIGNED_MAX, LENGTH, LOCKED, NO_SUCH, REFUSED, SIGN_MEMORY_MAX, WRONG_KIND};
use taaj::println;

taaj::program!(main);

const PASSPHRASE: &[u8] = b"keycheck-passphrase";

struct Checks(u32);

impl Checks {
    fn check(&mut self, ok: bool, what: &str) {
        if !ok {
            println!("[keycheck] FAILED: {what}");
            taaj::exit(1);
        }
        self.0 += 1;
    }
}

/// Whether keyd answered `status`; if not, what it answered is said, for
/// the check's failure.
fn refused(result: Result<impl Sized, KeyError>, status: u8) -> bool {
    match result {
        Err(KeyError::Refused(got, _)) if got == status => true,
        Err(error) => {
            println!("[keycheck] wanted status {status}, got {error:?}");
            false
        }
        Ok(_) => {
            println!("[keycheck] wanted status {status}, got OK");
            false
        }
    }
}

/// Unlocked with keycheck's passphrase, waiting out the pause after a
/// wrong one (REFUSED, "too soon"): true if the ring was made by it.
fn unlock(admin: &Keyring) -> Result<bool, KeyError> {
    for _ in 0..200 {
        match admin.unlock(PASSPHRASE) {
            Err(KeyError::Refused(REFUSED, _)) => taaj::sleep(10),
            other => return other,
        }
    }
    admin.unlock(PASSPHRASE)
}

const PACKAGE: &str = "TheTaaJ package 1";

/// Hybrid signing keys (keyring-pq-1), through keyd's channels; `seal`
/// and `signer`: a sealing key and an Ed25519 key. Their blocks' form is
/// checked here; whether they check is pkg's to say - `pkg add` takes a
/// package signed this way in keyring-test, and the keyring crate's host
/// tests run every refusal. (Checking them here would put ML-DSA's
/// verification in keycheck, on every test disk: 86 KiB, more room than
/// a test disk has to spare.)
fn hybrid(checks: &mut Checks, ring: &Keyring, seal: &Key, signer: &Key) {
    let hybrid = ring.make(Kind::SignHybrid).expect("a hybrid signing key");
    checks.check(hybrid.describe().ok() == Some((Kind::SignHybrid, false)), "a hybrid key describes itself");
    let public = hybrid.public_key().expect("its public key");
    checks.check(public.len() == PUBLIC_HYBRID, "a hybrid public key is 1984 bytes");
    let id = Chosen::sha256(&[&b"TheTaaJ hybrid key 1\0"[..], &public].concat());
    // Its blocks: version 2, algorithm 2, its id.
    let digest = Chosen::sha256(b"a package's bytes");
    let block = hybrid.sign_block(PACKAGE, &digest).expect("a block");
    let tail = &block[block.len().saturating_sub(BLOCK)..];
    checks.check(block.len() == BLOCK_HYBRID && tail[..6] == *b"TSIG\x02\x02" && tail[6..38] == id, "a hybrid key's block is version 2's, with its id");
    checks.check(hybrid.sign_block(PACKAGE, &digest).ok().is_some_and(|again| again.len() == block.len() && again[..3309] != block[..3309] && again[3309..] == block[3309..]), "each block's ML-DSA half drawn afresh (hedged), its Ed25519 half the same");
    // Its halves sign together only: no Ed25519 signature alone.
    checks.check(refused(hybrid.sign(b"x"), WRONG_KIND), "a hybrid key does not sign alone with Ed25519");
    checks.check(refused(hybrid.public(), LENGTH), "nor has an Ed25519 public key alone");
    checks.check(refused(hybrid.seal(b"", b"x"), WRONG_KIND), "a hybrid key does not seal");
    checks.check(refused(seal.sign_block(PACKAGE, &digest), WRONG_KIND), "a sealing key signs no block");
    for context in ["", "tab\there", "\u{e9}", &"x".repeat(65)] {
        checks.check(refused(hybrid.sign_block(context, &digest), LENGTH), "a context not 1 to 64 printable ASCII is LENGTH");
    }
    // An Ed25519 key's block: version 1, and its signature is Ed25519's
    // over pkg's message.
    let ed = signer.public().expect("its public key");
    let block = signer.sign_block(PACKAGE, &digest).expect("an Ed25519 key's block");
    let message = [PACKAGE.as_bytes(), &[0], &digest].concat();
    let signature: [u8; 64] = block[38..].try_into().unwrap_or([0; 64]);
    checks.check(block.len() == BLOCK && block[..6] == *b"TSIG\x01\x01" && block[6..38] == Chosen::sha256(&ed), "an Ed25519 key's block is version 1's, with its id");
    checks.check(Chosen::ed25519_verify(&ed, &message, &signature).is_ok(), "and its signature is over pkg's message");
    // Derived: the same hybrid key each time for the same context.
    let root = ring.make(Kind::Derive).expect("a deriving key");
    let one = root.derive(Kind::SignHybrid, b"hybrid").expect("a derived hybrid key");
    let two = root.derive(Kind::SignHybrid, b"hybrid").expect("derived again");
    checks.check(one.public_key().ok().is_some_and(|key| key.len() == PUBLIC_HYBRID) && one.public_key().ok() == two.public_key().ok(), "a derived hybrid key is the same each time");
}

fn everything(checks: &mut Checks, ring: &Keyring, admin: &Keyring) {
    // A key for as long as it is held: sealed and opened.
    let seal = ring.make(Kind::Seal).expect("a sealing key");
    checks.check(seal.describe().ok() == Some((Kind::Seal, false)), "a new sealing key describes itself, not kept");
    let sealed = seal.seal(b"about", b"what keycheck keeps").expect("sealed");
    let data: &[u8] = b"what keycheck keeps";
    checks.check(sealed.len() == data.len() + taaj::keyring::SEALED_EXTRA, "a seal is the data and 40 bytes");
    checks.check(!sealed.windows(data.len()).any(|w| w == data), "the data is not in what was sealed");
    checks.check(seal.unseal(b"about", &sealed).ok().as_deref() == Some(&b"what keycheck keeps"[..]), "sealed data opens with its key");
    let mut changed = sealed.clone();
    changed[30] ^= 1;
    checks.check(refused(seal.unseal(b"about", &changed), FORGED), "a changed seal is FORGED");
    checks.check(refused(seal.unseal(b"other", &sealed), FORGED), "other additional data is FORGED");
    let other = ring.make(Kind::Seal).expect("another sealing key");
    checks.check(refused(other.unseal(b"about", &sealed), FORGED), "another key's seal is FORGED");
    // The longest, and one byte too many.
    let long = vec![0x77u8; DATA_MAX];
    let sealed_long = seal.seal(b"", &long).expect("the longest sealed");
    checks.check(seal.unseal(b"", &sealed_long).ok().as_deref() == Some(&long[..]), "the longest data, sealed and opened");
    checks.check(refused(seal.seal(b"", &vec![0u8; DATA_MAX + 1]), LENGTH), "longer than DATA_MAX is LENGTH");
    // What a sealing key does not do.
    checks.check(refused(seal.sign(b"x"), WRONG_KIND), "a sealing key does not sign");
    checks.check(refused(seal.derive(Kind::Seal, b"x"), WRONG_KIND), "a sealing key does not derive");

    // Signing: verified here, through `crypto::Chosen`, by its public key.
    let signer = ring.make(Kind::Sign).expect("a signing key");
    let public = signer.public().expect("its public key");
    let signature = signer.sign(b"a package's bytes").expect("a signature");
    checks.check(Chosen::ed25519_verify(&public, b"a package's bytes", &signature).is_ok(), "a signature verifies with its public key");
    checks.check(Chosen::ed25519_verify(&public, b"another's bytes", &signature).is_err(), "and not for other bytes");
    checks.check(refused(signer.seal(b"", b"x"), WRONG_KIND), "a signing key does not seal");
    hybrid(checks, ring, &seal, &signer);

    // Deriving: the same key each time for the same context.
    let root = ring.make(Kind::Derive).expect("a deriving key");
    let disk = root.derive(Kind::Seal, b"disk 1").expect("derived");
    let again = root.derive(Kind::Seal, b"disk 1").expect("derived again");
    let elsewhere = root.derive(Kind::Seal, b"disk 2").expect("derived for another context");
    let block = disk.seal(b"block 7", b"a block's bytes").expect("sealed by the derived key");
    checks.check(again.unseal(b"block 7", &block).is_ok(), "a key derived again opens what the first sealed");
    checks.check(refused(elsewhere.unseal(b"block 7", &block), FORGED), "a key for another context does not");
    checks.check(refused(root.seal(b"", b"x"), WRONG_KIND), "a deriving key does not seal");
    checks.check(refused(root.derive(Kind::Seal, &vec![0u8; 256]), LENGTH), "a context longer than 255 is LENGTH");
    let signer2 = root.derive(Kind::Sign, b"signer").expect("a derived signing key");
    let signer3 = root.derive(Kind::Sign, b"signer").expect("derived again");
    checks.check(signer2.public().ok() == signer3.public().ok(), "a derived signing key has the same public key each time");
    drop((disk, again, elsewhere, signer2, signer3));

    // Requests on the wrong channel.
    checks.check(refused(ring.list(), REFUSED), "list is keyring.admin's");
    checks.check(refused(ring.unlock(PASSPHRASE), REFUSED), "unlock is keyring.admin's");
    checks.check(refused(ring.lock(), REFUSED), "lock is keyring.admin's");

    // The ring: unlocked with the test's passphrase - made, on a disk
    // with no ring yet, by this first unlock.
    let _ = admin.lock();
    checks.check(admin.unlocked().ok() == Some(false), "locked");
    checks.check(refused(admin.make_kept(Kind::Seal, "keycheck"), LOCKED), "no kept key while locked");
    checks.check(unlock(admin).is_ok(), "unlocked with keycheck's passphrase (the ring made, if there was none)");
    checks.check(admin.unlocked().ok() == Some(true), "unlocked");
    admin.lock().expect("locked again");
    checks.check(refused(admin.unlock(b"not keycheck's passphrase"), FORGED), "a wrong passphrase is FORGED");
    checks.check(admin.unlocked().ok() == Some(false), "and leaves it locked");
    // Asked again at once, unlocking is refused for a while.
    checks.check(refused(admin.unlock(PASSPHRASE), REFUSED), "unlocking right after a wrong passphrase is refused");
    checks.check(unlock(admin).is_ok(), "then unlocked with the right one");

    // Kept keys.
    let _ = admin.forget("keycheck");
    // Kept keys are keyring.admin's: names have no owner yet (K108).
    checks.check(refused(ring.make_kept(Kind::Seal, "keycheck"), REFUSED), "a kept key is not made on keyring");
    let kept = admin.make_kept(Kind::Seal, "keycheck").expect("a kept key");
    checks.check(kept.describe().ok() == Some((Kind::Seal, true)), "a kept key describes itself as kept");
    checks.check(refused(admin.make_kept(Kind::Seal, "keycheck"), EXISTS), "a name kept already is EXISTS");
    checks.check(refused(admin.make_kept(Kind::Seal, "Bad Name"), BAD_NAME), "a bad name is BAD_NAME");
    checks.check(refused(admin.open("nothing-here"), NO_SUCH), "no such kept key is NO_SUCH");
    checks.check(refused(ring.open("keycheck"), REFUSED), "a kept key is not opened on keyring");
    let kept_seal = kept.seal(b"kept", b"for after a restart").expect("sealed by the kept key");
    let reopened = admin.open("keycheck").expect("the kept key opened");
    checks.check(reopened.unseal(b"kept", &kept_seal).is_ok(), "the kept key opened again opens what it sealed");
    checks.check(admin.list().map(|names| names.iter().any(|n| n == "keycheck")).unwrap_or(false), "listed");
    // A kept hybrid key: opened again, the same key.
    let _ = admin.forget("keycheck-hybrid");
    let kept_hybrid = admin.make_kept(Kind::SignHybrid, "keycheck-hybrid").expect("a kept hybrid key");
    checks.check(kept_hybrid.describe().ok() == Some((Kind::SignHybrid, true)), "a kept hybrid key describes itself");
    let hybrid_again = admin.open("keycheck-hybrid").expect("the kept hybrid key opened");
    checks.check(kept_hybrid.public_key().ok().is_some_and(|key| key.len() == 1984) && kept_hybrid.public_key().ok() == hybrid_again.public_key().ok(), "and opened again it is the same key");
    volume_checks(checks, &kept, &kept_seal);
    let slot = keyd_volume_checks(checks, admin);
    host_checks(checks, ring, admin);
    kernel_key_checks(checks, ring, admin);
    admin.forget("keycheck-hybrid").expect("forgotten");
    drop((kept_hybrid, hybrid_again));

    // Locked: kept keys' channels close; others go on.
    admin.lock().expect("locked");
    checks.check(matches!(reopened.seal(b"", b"x"), Err(KeyError::Unreachable(_))), "a kept key's channel is closed by lock");
    checks.check(seal.seal(b"", b"x").is_ok(), "a key not kept goes on after lock");
    checks.check(refused(admin.open("keycheck"), LOCKED), "no kept key opened while locked");
    if let Some((id, wrapped)) = slot.as_ref() {
        checks.check(refused(admin.unwrap_volume(id, wrapped), LOCKED), "no keyd-volume slot opened while locked");
        checks.check(refused(admin.wrap_volume(id, &[1; 32]), LOCKED), "nor one made");
    }
    checks.check(unlock(admin).is_ok(), "unlocked again");
    if let Some((id, wrapped)) = slot.as_ref() {
        checks.check(admin.unwrap_volume(id, wrapped).ok() == Some(*VOLUME_MASTER), "the keyd-volume slot opens after lock and unlock: the same derived key");
    }
    let after = admin.open("keycheck").expect("opened after unlocking again");
    checks.check(after.unseal(b"kept", &kept_seal).is_ok(), "the same kept key after lock and unlock");
    // (Left kept, sealed - the test seals a line with it to check after a
    // restart: `keycheck kept keycheck`.)

    // Many keys, dropped: keyd lets go of each (its channel closed).
    for _ in 0..200 {
        let key: Key = ring.make(Kind::Seal).expect("one of many");
        drop(key);
    }
    checks.check(ring.make(Kind::Seal).is_ok(), "keys dropped are let go of: still room");
}

/// keyring.volumes (k184-rest-1): mnt's channel opens a kept sealing key,
/// which unwraps a volume's master key and nothing else; the ring's other
/// requests are refused on it. `kept` is the kept sealing key "keycheck",
/// `kept_seal` what it sealed with the AAD "kept"; "keycheck-hybrid" is a
/// kept signing key.
fn volume_checks(checks: &mut Checks, kept: &Key, kept_seal: &[u8]) {
    let Some(volumes) = Keyring::volumes() else {
        checks.check(false, "given keyring.volumes");
        return;
    };
    checks.check(matches!(volumes.unlocked(), Ok(true)), "keyring.volumes says the ring is unlocked");
    checks.check(refused(volumes.list(), REFUSED), "list is not keyring.volumes's");
    checks.check(refused(volumes.make_kept(Kind::Seal, "keycheck-volume"), REFUSED), "a kept key is not made on keyring.volumes");
    checks.check(refused(volumes.import(Kind::Seal, "keycheck-volume", &[7u8; 32]), REFUSED), "nor taken in");
    checks.check(refused(volumes.forget("keycheck"), REFUSED), "nor forgotten");
    checks.check(refused(volumes.lock(), REFUSED), "lock is not keyring.volumes's");
    checks.check(refused(volumes.unlock(PASSPHRASE), REFUSED), "nor unlock");
    checks.check(refused(volumes.open("keycheck-hybrid"), WRONG_KIND), "a signing key is not opened on keyring.volumes");
    checks.check(refused(volumes.open("nothing-here"), NO_SUCH), "no such kept key is NO_SUCH there too");
    // A volume's master key, wrapped as a keyd slot is (tfs-crypt-4).
    let id = [0x5A; 16];
    let master = b"a volume's master key, 32 bytes.";
    let wrapped = kept.seal(&taaj::sealed::aad(&id), master).expect("a master key wrapped by the kept key");
    let key = volumes.open("keycheck").expect("the kept sealing key opened on keyring.volumes");
    checks.check(key.unseal(&taaj::sealed::aad(&id), &wrapped).ok().as_deref() == Some(&master[..]), "it unwraps the volume's master key");
    checks.check(refused(key.unseal(b"kept", kept_seal), REFUSED), "but not what else the key sealed");
    let mut longer = taaj::sealed::aad(&id);
    longer.push(0);
    checks.check(refused(key.unseal(&longer, &wrapped), REFUSED), "nor with an AAD that only begins as a volume's");
    checks.check(refused(key.seal(&taaj::sealed::aad(&id), b"x"), REFUSED), "and it seals nothing");
    checks.check(key.describe().ok() == Some((Kind::Seal, true)), "it says what it is");
}

/// keyd-volume's master key in keycheck's checks.
const VOLUME_MASTER: &[u8; 32] = b"keyd-volume's master key, 32 b.!";

/// keyd-volume slots (k184-rest-2): WrapVolume on keyring.admin, and
/// UnwrapVolume there and on keyring.volumes - the same master key back,
/// for this volume alone. The slot made, for the checks after `lock`.
/// SignMemory (kernel-keyring-1, M4): a kernel signing key - kept in the
/// system ring as `kernel.*`, had on keyring.admin - signs a memory
/// object's bytes, plain Ed25519, the same as Sign of the same bytes; no
/// other key does; and keyd signs a copy, so a client that changes the
/// object while it asks never gets a signature of two messages at once.
fn kernel_key_checks(checks: &mut Checks, ring: &Keyring, admin: &Keyring) {
    const SIZE: usize = 256 * 1024;
    let key = admin.make_kept(Kind::Sign, "kernel.keycheck").expect("a kernel signing key made");
    let public = key.public().expect("its public key");
    let data: alloc::vec::Vec<u8> = (0..SIZE).map(|i| (i * 7 % 251) as u8).collect();
    let memory = taaj::memory_create(SIZE as u64).expect("a memory object");
    taaj::memory_write_or_map(memory, 0, &data[..SIZE / 2]).expect("its first half written");
    taaj::memory_write_or_map(memory, (SIZE / 2) as u64, &data[SIZE / 2..]).expect("and its second");
    let signature = key.sign_memory(memory, SIZE as u64).expect("256 KiB signed");
    checks.check(Chosen::ed25519_verify(&public, &data, &signature).is_ok(), "SignMemory: a kernel key signs 256 KiB, and it verifies");
    checks.check(key.sign_memory(memory, 1000).ok() == key.sign(&data[..1000]).ok(), "the first 1000 bytes the same as Sign signs them: plain Ed25519");
    checks.check(refused(key.sign_memory(memory, 0), LENGTH), "0 bytes: LENGTH");
    checks.check(refused(key.sign_memory(memory, SIGN_MEMORY_MAX + 1), LENGTH), "over 64 MiB: LENGTH");
    let end = taaj::memory_size(memory).unwrap_or(SIZE as u64);
    checks.check(refused(key.sign_memory(memory, end + 1), LENGTH), "past the object's end: LENGTH");
    let plain = admin.make_kept(Kind::Sign, "keycheck-not-kernel").expect("a kept signing key not named kernel.");
    checks.check(refused(plain.sign_memory(memory, 1000), REFUSED), "a kept key not named kernel. signs no memory");
    let moment = ring.make(Kind::Sign).expect("a signing key for the moment");
    checks.check(refused(moment.sign_memory(memory, 1000), REFUSED), "nor a key for the moment");
    let seal = admin.make_kept(Kind::Seal, "kernel.keycheck-seal").expect("a sealing key named kernel.");
    checks.check(refused(seal.sign_memory(memory, 1000), WRONG_KIND), "a kernel. key that does not sign: WRONG_KIND");
    let again = admin.open("kernel.keycheck").expect("the kernel key opened again");
    checks.check(again.sign_memory(memory, SIZE as u64).ok() == Some(signature), "opened again on keyring.admin, it signs the same");

    // The object changed while keyd is asked: one byte flipped between
    // two values, again and again, by another thread. A signature must
    // verify for one of the two messages - never for neither, which a
    // keyd signing from the object itself (Ed25519 reads it twice) could
    // give, and two of those give the key away.
    const AT: usize = 200_000;
    let (one, two) = (data[AT], data[AT] ^ 0xff);
    let mut second = data.clone();
    second[AT] = two;
    let stop = alloc::sync::Arc::new(core::sync::atomic::AtomicBool::new(false));
    let flips = alloc::sync::Arc::new(core::sync::atomic::AtomicU64::new(0));
    // A writer on each CPU, or the check proves nothing. keyd signs on
    // whichever CPU it is given, and is not preempted for the few
    // milliseconds a signature takes; a writer sharing that CPU waits
    // until it is done, and every signature then sees one steady message.
    // So kernel-keyring-1's mutation boot (keyd signing from the caller's
    // mapping) passed twice: unpinned, then with one writer pinned to the
    // CPU keyd was not on. With one writer pinned to each CPU, whichever
    // keyd signs on, the other flips the byte while it reads.
    // The CPUs this thread may run on (its affinity: every CPU there),
    // at most 8, one writer each.
    let mut cpus = [0u8; 32];
    let cpus_here = match taaj::sched_affinity_get(abi::sched::THREAD, 0, &mut cpus) {
        Ok(n) => cpus[..n].iter().map(|byte| byte.count_ones()).sum::<u32>().min(8),
        Err(_) => 0,
    };
    let mut writers = alloc::vec::Vec::new();
    let mut pinned = true;
    for cpu in 0..cpus_here {
        let (stop, flips) = (stop.clone(), flips.clone());
        let pin = [1u8 << cpu];
        let told = alloc::sync::Arc::new(core::sync::atomic::AtomicU8::new(0));
        let told_here = told.clone();
        writers.push((
            taaj::thread::spawn(move || {
                let ok = taaj::sched_affinity_set(abi::sched::THREAD, 0, &pin).is_ok();
                told_here.store(if ok { 1 } else { 2 }, core::sync::atomic::Ordering::Release);
                while !stop.load(core::sync::atomic::Ordering::Relaxed) {
                    for byte in [two, one] {
                        let _ = taaj::memory_write_or_map(memory, AT as u64, &[byte]);
                    }
                    flips.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                }
            })
            .expect("a writer thread"),
            told,
        ));
    }
    for (_, told) in &writers {
        while told.load(core::sync::atomic::Ordering::Acquire) == 0 {
            taaj::yield_now();
        }
        pinned &= told.load(core::sync::atomic::Ordering::Acquire) == 1;
    }
    let (mut first_seen, mut second_seen, mut neither, mut raced) = (0, 0, 0, 0);
    for _ in 0..30 {
        let before = flips.load(core::sync::atomic::Ordering::Relaxed);
        let signed = key.sign_memory(memory, SIZE as u64);
        if flips.load(core::sync::atomic::Ordering::Relaxed) > before + 1 {
            raced += 1;
        }
        match signed {
            Ok(signature) if Chosen::ed25519_verify(&public, &data, &signature).is_ok() => first_seen += 1,
            Ok(signature) if Chosen::ed25519_verify(&public, &second, &signature).is_ok() => second_seen += 1,
            _ => neither += 1,
        }
    }
    stop.store(true, core::sync::atomic::Ordering::Relaxed);
    for (writer, _) in writers {
        writer.join();
    }
    println!(
        "keycheck: SignMemory while another thread flipped a byte {} times ({raced} of 30 calls with flips during them; a writer pinned to each of {cpus_here} CPUs: {pinned}): {first_seen} signatures of the one message, {second_seen} of the other, {neither} of neither",
        flips.load(core::sync::atomic::Ordering::Relaxed)
    );
    checks.check(pinned && cpus_here >= 2 && raced >= 20, "the race was run: a writer on every CPU, the byte flipped during most calls");
    checks.check(neither == 0, "signed while changed: each signature is of one whole message, never of two");
    let _ = taaj::close(memory);
    drop((key, again, plain, moment, seal));
    for name in ["kernel.keycheck", "kernel.keycheck-seal", "keycheck-not-kernel"] {
        admin.forget(name).expect("the kernel checks' keys forgotten");
    }
}


/// keyring.host (keyhost-1, K185 step 7), on the machine: what the
/// machine's sshd may do with it, what it may not, and keyring.admin's
/// Fresh, which logind asks. keyd's own tests check the record
/// (keyring::HostSigned) on the host; these check keyd's answers.
fn host_checks(checks: &mut Checks, ring: &Keyring, admin: &Keyring) {
    let Some(host) = Keyring::host() else {
        checks.check(false, "given keyring.host");
        return;
    };
    checks.check(matches!(host.unlocked(), Ok(true)), "keyring.host says the ring is unlocked");
    checks.check(refused(host.list(), REFUSED), "list is not keyring.host's");
    checks.check(refused(host.make(Kind::Sign), REFUSED), "no key for the moment is made there");
    checks.check(refused(host.make_kept(Kind::Sign, "keycheck-host"), REFUSED), "nor a kept key not named host.");
    checks.check(refused(host.make_kept(Kind::Seal, "host.keycheck-seal"), REFUSED), "nor a host. key that does not sign");
    checks.check(refused(host.make_kept(Kind::SignHybrid, "host.keycheck-hybrid"), REFUSED), "nor a hybrid one");
    checks.check(refused(host.forget("host.keycheck"), REFUSED), "forget is not keyring.host's");
    checks.check(refused(host.lock(), REFUSED), "nor lock");
    checks.check(refused(host.unlock(PASSPHRASE), REFUSED), "nor unlock");
    checks.check(refused(host.open("keycheck"), REFUSED), "a kept key not named host. is not opened there");
    checks.check(refused(host.open("host."), REFUSED), "nor host. alone");
    admin.make_kept(Kind::Seal, "host.keycheck-sealing").expect("a sealing key named host., made on keyring.admin");
    checks.check(refused(host.open("host.keycheck-sealing"), WRONG_KIND), "a host. key that does not sign is not opened there");
    admin.forget("host.keycheck-sealing").expect("forgotten");
    let key = host.host_key("host.keycheck").expect("the host key, made on keyring.host");
    checks.check(admin.list().is_ok_and(|names| names.iter().any(|name| name == "host.keycheck")), "made in the system ring, by its name");
    let public = key.public().expect("its public key");
    let again = host.host_key("host.keycheck").expect("had again");
    checks.check(again.public().ok() == Some(public), "had again, the same key: it is kept");
    // What an SSH server has it sign: an exchange hash.
    let hash = [0x48u8; 32];
    let signature = key.sign(&hash).expect("it signs");
    checks.check(Chosen::ed25519_verify(&public, &hash, &signature).is_ok(), "and the signature verifies with its public key");
    checks.check(again.sign(&[0x47u8; HOST_SIGNED_MAX]).is_ok(), "it signs 64 bytes");
    checks.check(refused(key.sign(&[0x47u8; HOST_SIGNED_MAX + 1]), LENGTH), "but not 65: no exchange hash");
    checks.check(refused(key.sign(&[]), LENGTH), "nor nothing");
    checks.check(refused(key.seal(b"x", b"y"), REFUSED), "it seals nothing");
    checks.check(refused(key.sign_block("taaj", &[0u8; 32]), REFUSED), "signs no package blocks");
    checks.check(refused(key.derive(Kind::Seal, b"context"), REFUSED), "derives nothing");
    checks.check(refused(key.describe(), REFUSED), "and does not describe itself");
    // Fresh: once, for what a key had on keyring.host signed.
    checks.check(matches!(admin.fresh(&hash), Ok(true)), "Fresh: what the host key signed is fresh");
    checks.check(matches!(admin.fresh(&hash), Ok(false)), "once: not twice");
    checks.check(matches!(admin.fresh(&[0x47u8; HOST_SIGNED_MAX]), Ok(true)), "64 bytes signed, by the second channel, are fresh too");
    checks.check(matches!(admin.fresh(&[0x49u8; 32]), Ok(false)), "what it never signed is not");
    checks.check(matches!(admin.fresh(&hash[..31]), Ok(false)), "nor the first 31 bytes of what it signed");
    let other = ring.make(Kind::Sign).expect("a signing key for the moment");
    let other_hash = [0x4Au8; 32];
    other.sign(&other_hash).expect("it signs");
    checks.check(matches!(admin.fresh(&other_hash), Ok(false)), "nor what a key not had on keyring.host signed");
    let opened = admin.open("host.keycheck").expect("the host key opened on keyring.admin");
    let admin_hash = [0x4Bu8; 32];
    opened.sign(&admin_hash).expect("it signs there too");
    checks.check(matches!(admin.fresh(&admin_hash), Ok(false)), "nor what the host key signed when opened on keyring.admin");
    checks.check(refused(admin.fresh(&[]), LENGTH), "an empty hash: LENGTH");
    checks.check(refused(admin.fresh(&[1u8; HOST_SIGNED_MAX + 1]), LENGTH), "one over 64 bytes: LENGTH");
    checks.check(refused(host.fresh(&hash), REFUSED), "Fresh is keyring.admin's: not keyring.host's");
    checks.check(refused(ring.fresh(&hash), REFUSED), "nor keyring's");
    drop((key, again, opened, other));
    admin.forget("host.keycheck").expect("the host key forgotten");
}

fn keyd_volume_checks(checks: &mut Checks, admin: &Keyring) -> Option<([u8; 16], [u8; taaj::keyring::WRAPPED])> {
    let id = [0x6B; 16];
    let Ok(wrapped) = admin.wrap_volume(&id, VOLUME_MASTER) else {
        checks.check(false, "a keyd-volume slot made on keyring.admin");
        return None;
    };
    checks.check(!wrapped.windows(8).any(|window| VOLUME_MASTER.windows(8).any(|part| part == window)), "the slot does not hold the master key in the clear");
    checks.check(admin.unwrap_volume(&id, &wrapped).ok() == Some(*VOLUME_MASTER), "keyring.admin opens it: the master key back");
    let again = admin.wrap_volume(&id, VOLUME_MASTER);
    checks.check(again.is_ok_and(|other| other != wrapped && admin.unwrap_volume(&id, &other).ok() == Some(*VOLUME_MASTER)), "wrapped again: another nonce, the same key opens it");
    let Some(volumes) = Keyring::volumes() else {
        checks.check(false, "given keyring.volumes");
        return Some((id, wrapped));
    };
    checks.check(volumes.unwrap_volume(&id, &wrapped).ok() == Some(*VOLUME_MASTER), "keyring.volumes opens it too (mnt's)");
    checks.check(refused(volumes.wrap_volume(&id, VOLUME_MASTER), REFUSED), "but makes none: WrapVolume is keyring.admin's");
    checks.check(refused(volumes.unwrap_volume(&[0x6C; 16], &wrapped), FORGED), "another volume's id: FORGED");
    let mut changed = wrapped;
    changed[40] ^= 1;
    checks.check(refused(volumes.unwrap_volume(&id, &changed), FORGED), "a changed byte: FORGED");
    if let Some(plain) = Keyring::new() {
        checks.check(refused(plain.unwrap_volume(&id, &wrapped), REFUSED), "keyring (plain) opens no keyd-volume slot");
        checks.check(refused(plain.wrap_volume(&id, VOLUME_MASTER), REFUSED), "nor makes one");
    }
    Some((id, wrapped))
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (Some(ring), Some(admin)) = (Keyring::new(), Keyring::admin()) else {
        println!("[keycheck] this program was not given keyring and keyring.admin");
        return 1;
    };
    let mut checks = Checks(0);
    match arguments.first().map(|a| a.as_str()) {
        None => {
            everything(&mut checks, &ring, &admin);
            println!("[keycheck] {} checks, all passed", checks.0);
        }
        Some("kept") if arguments.len() == 2 => {
            checks.check(unlock(&admin) == Ok(false), "the ring kept on the disk is unlocked (not made again)");
            let key = admin.open(&arguments[1]).expect("the kept key");
            let sealed = key.seal(b"kept", b"still").expect("sealed");
            checks.check(key.unseal(b"kept", &sealed).is_ok(), "and seals and opens");
            println!("[keycheck] kept: {} opened from the disk's ring, {} checks, all passed", arguments[1], checks.0);
        }
        _ => {
            println!("usage: keycheck [kept NAME]");
            return 2;
        }
    }
    0
}
