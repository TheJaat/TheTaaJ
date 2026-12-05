//! keycheck: the keyring (K182) checked from a program, on TheTaaJ - what
//! the host tests of the `keyring` crate cannot reach: keyd's channels.
//!
//!   keycheck            every check below, with "keyring" and
//!                       "keyring.admin"; the ring's passphrase is
//!                       "keycheck-passphrase" (a test disk's ring)
//!   keycheck kept NAME  the kept key NAME still opens and seals (after
//!                       a restart of the machine or of keyd)

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use crypto::{Audited, Suite};
use taaj::keyring::{Key, KeyError, Keyring, Kind, BAD_NAME, DATA_MAX, EXISTS, FORGED, LENGTH, LOCKED, NO_SUCH, REFUSED, WRONG_KIND};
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

    // Signing: verified here, with the audited library, by its public key.
    let signer = ring.make(Kind::Sign).expect("a signing key");
    let public = signer.public().expect("its public key");
    let signature = signer.sign(b"a package's bytes").expect("a signature");
    checks.check(Audited::ed25519_verify(&public, b"a package's bytes", &signature).is_ok(), "a signature verifies with its public key");
    checks.check(Audited::ed25519_verify(&public, b"another's bytes", &signature).is_err(), "and not for other bytes");
    checks.check(refused(signer.seal(b"", b"x"), WRONG_KIND), "a signing key does not seal");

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

    // Locked: kept keys' channels close; others go on.
    admin.lock().expect("locked");
    checks.check(matches!(reopened.seal(b"", b"x"), Err(KeyError::Unreachable(_))), "a kept key's channel is closed by lock");
    checks.check(seal.seal(b"", b"x").is_ok(), "a key not kept goes on after lock");
    checks.check(refused(admin.open("keycheck"), LOCKED), "no kept key opened while locked");
    checks.check(unlock(admin).is_ok(), "unlocked again");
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
