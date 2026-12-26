//! keyring: the keyring (K182), from the shell - on "keyring.admin", or,
//! in a user's session (users-4), on their own ring's "keyring": there
//! make, list, open, public, sign and forget are about the user's ring,
//! which the log-in unlocked; unlock is the session's, and lock locks
//! their ring until the screen lock's password opens it (keyd-lock-1).
//!
//!   keyring state                  locked or unlocked
//!   keyring unlock < FILE          the passphrase read from standard input
//!                                  (the first unlock makes the ring)
//!   keyring unlock shown           the same, typed at the keyboard
//!   keyring lock                   the master key forgotten (in a
//!                                  session, their ring's, until the
//!                                  screen lock's password: keyd-lock-1)
//!   keyring wait [NAME]            until the ring is unlocked (and NAME
//!                                  kept): "unlocked", or why not - a
//!                                  session's ring locked with the screen
//!                                  answers "locked" (keyd-lock-1)
//!   keyring list                   the kept keys
//!   keyring make seal|sign|sign-hybrid|sign-p256|derive NAME
//!                                  a new key, kept
//!   keyring public NAME            a kept signing key's public key, in hex
//!                                  (a sign-p256 key's: 04, x, y)
//!   keyring public NAME raw        the same as its .pub file holds it
//!                                  (keyring public k raw > k.pub)
//!   keyring sign NAME CONTEXT... < IN > OUT
//!                                  IN copied to OUT with a signature block
//!                                  of CONTEXT after it (docs/signatures.md),
//!                                  by the kept key NAME - the context's
//!                                  words joined by spaces (the shell has
//!                                  no quotes): a package signed with
//!                                  `keyring sign k TheTaaJ package 1`
//!   keyring forget NAME            a kept key removed
//!   keyring import seal|sign|sign-p256|derive NAME FILE
//!                                  the key in FILE (32 bytes, made
//!                                  elsewhere: an encrypted volume's, by
//!                                  tfstool) kept as NAME (K184); FILE
//!                                  can then go (`rm --wipe FILE`: it and
//!                                  its older copies wiped)
//!   keyring import seal|sign|sign-p256|derive NAME -
//!                                  the key from standard input instead
//!                                  (k184-rest-1): 32 bytes, or 64 hex
//!                                  digits on one line - piped, or typed
//!                                  (shown as it is typed); never a file
//!
//!   keyring tpm seal               the system ring's master key kept a
//!                                  second time, sealed to the TPM's PCRs
//!                                  0, 4, 7 and 9 and its counter:
//!                                  unlocked at the start with no
//!                                  passphrase while they are the same
//!                                  (k182-3; j102-kernel-1). Refused at a
//!                                  BIOS start: nothing measures its kernel
//!   keyring tpm forget             that copy removed (the TPM's counter
//!                                  moved two on: no copy of it unseals).
//!                                  Exit 1 if the counter could not be
//!                                  moved (tpm-forget-2: a copy kept
//!                                  elsewhere may still unseal), or there
//!                                  was no copy and no counter to move
//!   keyring tpm unlock             the ring unlocked by that copy
//!
//! A sign-hybrid key (keyring-pq-1) is Ed25519 and ML-DSA-65; it signs
//! blocks only, version 2, both halves over the same message.
//!
//! A sign-p256 key (ecdsa-keyd-1) is an ECDSA key on P-256: its 32 bytes
//! are the private scalar (1 to n - 1; imported as a TLS server's key
//! file or an SSH key holds it). Programs have it sign through keyd -
//! SHA-256 of what they send, RFC 6979's nonce - and it signs no blocks.
//!
//! The passphrase is never an argument: the shell writes each line it
//! runs to the log. It is read from standard input, a line, and wiped.
//! Typed at the keyboard, the terminal shows it as it is typed - and
//! what the screen shows is in the system log (logd keeps the terminal's
//! lines): keyring-test found it there. Until the terminal can be told
//! not to show it (termios, J85), `keyring unlock` refuses the keyboard,
//! and `keyring unlock shown` takes it, saying so.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::keyring::{CounterEnd, Forgot, KeyError, Keyring, Kind, DIGEST, FORGED, NO_SUCH, PASSPHRASE_MAX};
use taaj::{eprintln, print, println};

taaj::program!(main);

fn kind(word: &str) -> Option<Kind> {
    match word {
        "seal" => Some(Kind::Seal),
        "sign" => Some(Kind::Sign),
        "sign-hybrid" => Some(Kind::SignHybrid),
        "sign-p256" => Some(Kind::SignP256),
        "derive" => Some(Kind::Derive),
        _ => None,
    }
}

/// A line of standard input, without its end; None if there is none.
fn read_passphrase(out: &mut [u8; PASSPHRASE_MAX + 2]) -> Option<usize> {
    let mut input = taaj::input();
    if !input.is_given() {
        return None;
    }
    let mut length = 0;
    while length < out.len() {
        let got = input.read(&mut out[length..]);
        if got == 0 {
            break;
        }
        length += got;
        if out[..length].contains(&b'\n') {
            break;
        }
    }
    let end = out[..length].iter().position(|&b| b == b'\n' || b == b'\r').unwrap_or(length);
    Some(end)
}

/// The most standard input `import NAME -` reads: 64 hex digits and a
/// line's end, with room to tell more from that.
const IMPORT_MAX: usize = 80;

/// `keyring import KIND NAME -` (k184-rest-1): the key read from standard
/// input into a buffer that never grows and is wiped - 32 bytes as they
/// are, or 64 hex digits (a line typed or pasted; spaces and the line's
/// end around them left out). From the keyboard, the first line; from a
/// pipe, everything until its end.
fn import_input(key: &mut [u8; 32]) -> Result<(), &'static str> {
    let mut input = taaj::input();
    if !input.is_given() {
        return Err("no standard input: pipe the key in, or type it as 64 hex digits");
    }
    let keyboard = taaj::input_is_keyboard();
    let mut buffer = [0u8; IMPORT_MAX];
    let mut length = 0;
    let mut more = false;
    loop {
        if length == buffer.len() {
            let mut spill = [0u8; 1];
            more = input.read(&mut spill) != 0;
            crypto::ct::wipe(&mut spill);
            break;
        }
        let got = input.read(&mut buffer[length..]);
        if got == 0 {
            break;
        }
        length += got;
        if keyboard && buffer[..length].contains(&b'\n') {
            break;
        }
    }
    let result = decode_key(&buffer[..length], more, !keyboard, key);
    crypto::ct::wipe(&mut buffer);
    result
}

/// What standard input gave, made the key: 32 bytes as they are (if
/// `raw`: not typed - 31 characters and Enter are 32 bytes too), else 64
/// hex digits with only spaces and line ends around them.
fn decode_key(given: &[u8], more: bool, raw: bool, key: &mut [u8; 32]) -> Result<(), &'static str> {
    if more {
        return Err("more than a key on standard input");
    }
    if raw && given.len() == key.len() {
        key.copy_from_slice(given);
        return Ok(());
    }
    let blank = |b: &u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let start = given.iter().position(|b| !blank(b)).unwrap_or(given.len());
    let end = given.iter().rposition(|b| !blank(b)).map_or(start, |at| at + 1);
    let digits = &given[start..end];
    if digits.len() != 2 * key.len() {
        return Err("a key is 32 bytes, or 64 hex digits");
    }
    let value = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    };
    for (byte, pair) in key.iter_mut().zip(digits.chunks_exact(2)) {
        let (Some(high), Some(low)) = (value(pair[0]), value(pair[1])) else {
            crypto::ct::wipe(key);
            return Err("not hex digits: a key is 32 bytes, or 64 hex digits");
        };
        *byte = high << 4 | low;
    }
    Ok(())
}

/// How long `keyring wait` waits for keyd's answer.
const WAIT_MOST: u64 = 600 * abi::TICKS_PER_SECOND;

fn usage() -> i64 {
    eprintln!("usage: keyring state | unlock [shown] | lock | wait [NAME] | tpm seal|forget|unlock | list | make seal|sign|sign-hybrid|sign-p256|derive NAME | public NAME [raw] | sign NAME CONTEXT... < IN > OUT | forget NAME | import seal|sign|sign-p256|derive NAME FILE|-");
    2
}

/// `keyring sign`: standard input to standard output, and the block
/// after it. The bytes are hashed as they go by; only the digest goes to
/// keyd, and the key never leaves it.
fn sign(ring: &Keyring, name: &str, context: &str) -> i64 {
    let mut input = taaj::input();
    if !input.is_given() || taaj::output_is_screen() {
        eprintln!("keyring: sign reads what it signs from standard input, and writes it to a file: keyring sign {name} CONTEXT < IN > OUT");
        return 1;
    }
    let key = match ring.open(name) {
        Ok(key) => key,
        Err(error) => {
            eprintln!("keyring: {name}: {}", error.describe());
            return 1;
        }
    };
    let mut digest = crypto::sha2::Sha256::new();
    let mut length = 0u64;
    input.each(|piece| {
        digest.update(piece);
        length += piece.len() as u64;
        let _ = taaj::write(piece);
    });
    let sum: [u8; DIGEST] = digest.finish();
    match key.sign_block(context, &sum) {
        Ok(block) => {
            let _ = taaj::write(&block);
            eprintln!("keyring: {length} bytes signed by {name}, a {} key: a block of {} bytes", key.kind().name(), block.len());
            0
        }
        Err(error) => {
            eprintln!("keyring: {}", error.describe());
            1
        }
    }
}

/// `keyring tpm forget`'s answer said as it is (tpm-forget-2): 0 only
/// where nothing keyd sealed still unseals and a copy was there to
/// forget, or none was and the TPM's counter moved past any kept
/// elsewhere.
fn forgotten(forgot: &Forgot) -> i64 {
    match (forgot.removed, &forgot.counter) {
        (true, CounterEnd::Moved) => println!("keyring: the TPM's copy forgotten: the passphrase alone unlocks the ring (the TPM's counter moved on: no copy of it kept elsewhere unseals)"),
        (true, CounterEnd::Uncounted) => println!("keyring: the TPM's copy forgotten: the passphrase alone unlocks the ring"),
        (false, CounterEnd::Moved) => println!("keyring: no TPM copy here; the TPM's counter moved on: no copy kept elsewhere unseals"),
        (false, CounterEnd::Uncounted) => eprintln!("keyring: no TPM copy (keyring tpm seal makes one)"),
        (removed, CounterEnd::NotMoved(why)) => {
            let what = if removed { "the TPM's copy removed from /var/keys" } else { "no TPM copy here" };
            eprintln!("keyring: {what}, but the TPM's counter could not be moved on ({why}): a copy kept elsewhere may still unseal - ask again");
        }
    }
    if forgot.done() {
        0
    } else {
        1
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|w| w.as_str()).collect();
    // keyring.admin first: an administrator's shell has both, and
    // "keyring" there is keys for the moment only.
    let Some(ring) = Keyring::admin().or_else(Keyring::new) else {
        eprintln!("keyring: this program was given neither keyring.admin nor a session's keyring");
        return 1;
    };
    let done: Result<(), KeyError> = match words[..] {
        ["state"] => ring.unlocked().map(|unlocked| println!("keyring: {}", if unlocked { "unlocked" } else { "locked" })),
        ["unlock"] | ["unlock", "shown"] => {
            if taaj::input_is_keyboard() && words.len() == 1 {
                eprintln!("keyring: typed here, the passphrase would be shown, and kept in the system log with the screen's lines");
                eprintln!("keyring: give it from a file (keyring unlock < FILE), or say `keyring unlock shown`");
                return 1;
            }
            if taaj::input_is_keyboard() {
                eprintln!("keyring: the passphrase will be shown as it is typed, and kept in the system log");
            }
            let mut buffer = [0u8; PASSPHRASE_MAX + 2];
            let Some(length) = read_passphrase(&mut buffer) else {
                eprintln!("keyring: no passphrase: unlock reads it from standard input");
                return 1;
            };
            let result = if length == 0 || length > PASSPHRASE_MAX {
                eprintln!("keyring: a passphrase is 1 to {PASSPHRASE_MAX} bytes");
                crypto::ct::wipe(&mut buffer);
                return 1;
            } else {
                ring.unlock(&buffer[..length])
            };
            crypto::ct::wipe(&mut buffer);
            result.map(|made| println!("keyring: unlocked{}", if made { " (a new ring, made with this passphrase)" } else { "" }))
        }
        ["lock"] => ring.lock().map(|()| println!("keyring: locked")),
        // keyd-lock-1: WaitUnlocked from the shell - the ring unlocked (and
        // the kept key NAME there, if one is named), or why not: in a
        // session whose ring the screen lock locked, LOCKED at once, and a
        // wait already running when it locks is answered LOCKED too.
        ["wait"] | ["wait", _] => {
            let name = words.get(1).copied().unwrap_or("");
            match ring.wait_unlocked(name).map(|waiting| waiting.answered(taaj::ticks() + WAIT_MOST)) {
                Ok(Some(Ok(()))) => {
                    println!("keyring: wait: unlocked");
                    return 0;
                }
                Ok(Some(Err(error))) | Err(error) => {
                    println!("keyring: wait: {}", error.describe());
                    return 1;
                }
                Ok(None) => {
                    println!("keyring: wait: not answered in {} s", WAIT_MOST / abi::TICKS_PER_SECOND);
                    return 1;
                }
            }
        }
        ["tpm", what @ ("seal" | "forget" | "unlock")] => {
            let done = match what {
                "seal" => ring.tpm_seal().map(|()| println!("keyring: the master key sealed to the TPM (PCRs 0, 4, 7, 9, and its counter): the ring unlocks at the start without the passphrase")),
                "forget" => match ring.tpm_forget() {
                    Ok(forgot) => return forgotten(&forgot),
                    Err(error) => Err(error),
                },
                _ => ring.tpm_unlock().map(|()| println!("keyring: unlocked by the TPM")),
            };
            match done {
                Err(error) if error.status() == Some(NO_SUCH) => {
                    eprintln!("keyring: no TPM copy (keyring tpm seal makes one)");
                    return 1;
                }
                Err(error) if what == "unlock" && error.status() == Some(FORGED) => {
                    eprintln!("keyring: the TPM would not unseal it ({}): unlock with the passphrase", error.describe());
                    return 1;
                }
                done => done,
            }
        }
        ["list"] => ring.list().map(|names| {
            for name in names {
                println!("{name}");
            }
        }),
        ["make", which, name] => match kind(which) {
            Some(kind) => ring.make_kept(kind, name).map(|_| println!("keyring: made {name}, a {which} key")),
            None => return usage(),
        },
        ["public", name] => ring.open(name).and_then(|key| key.public_key()).map(|public| {
            for byte in public {
                print!("{byte:02x}");
            }
            println!();
        }),
        ["public", name, "raw"] => {
            if taaj::output_is_screen() {
                eprintln!("keyring: raw bytes are for a file: keyring public {name} raw > FILE");
                return 1;
            }
            ring.open(name).and_then(|key| key.public_key()).map(|public| {
                let _ = taaj::write(&public);
            })
        }
        ["sign", name, ref context @ ..] if !context.is_empty() => return sign(&ring, name, &context.join(" ")),
        ["forget", name] => ring.forget(name).map(|()| println!("keyring: forgot {name}")),
        ["import", which, name, "-"] => {
            let Some(kind) = kind(which) else { return usage() };
            let mut key = [0u8; 32];
            if let Err(why) = import_input(&mut key) {
                eprintln!("keyring: {why}");
                return 1;
            }
            let result = ring.import(kind, name, &key).map(|()| println!("keyring: imported {name}, a {which} key, from standard input"));
            crypto::ct::wipe(&mut key);
            result
        }
        ["import", which, name, file] => {
            let Some(kind) = kind(which) else { return usage() };
            let Some(files) = taaj::file_service() else {
                eprintln!("keyring: started without the file service");
                return 1;
            };
            // Never grown (a Vec that grew would leave the old buffer
            // unwiped): what does not fit is counted, not kept.
            let mut secret = alloc::vec::Vec::with_capacity(33);
            let mut more = 0;
            if let Err(error) = files.read(file, |piece| {
                let room = (secret.capacity() - secret.len()).min(piece.len());
                secret.extend_from_slice(&piece[..room]);
                more += piece.len() - room;
            }) {
                eprintln!("keyring: {file}: {}", error.describe());
                return 1;
            }
            let result = if secret.len() == 32 && more == 0 {
                ring.import(kind, name, &secret).map(|()| println!("keyring: imported {name}, a {which} key, from {file} (which can go now)"))
            } else {
                eprintln!("keyring: {file} holds {} bytes; a key is 32", secret.len() + more);
                crypto::ct::wipe(&mut secret);
                return 1;
            };
            crypto::ct::wipe(&mut secret);
            result
        }
        _ => return usage(),
    };
    match done {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("keyring: {}", error.describe());
            1
        }
    }
}
