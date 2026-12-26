//! tpmcheck (tpmd-1, K182): the TPM through "tpm.check", the name the
//! shell may give a program (MaK-WSL's 305) - tpm2's commands over a
//! Transport that is tpmd's service, each command sent with a channel for
//! its answer.
//!
//!   tpmcheck          random bytes; PCRs 0, 4, 7, 9 and 16 read; PCR 16
//!                     extended and read again; then what tpmd must refuse
//!                     here: extending PCR 9, TPM2_Clear, and sealing (a
//!                     primary key made) - keyd's alone. It ends with
//!                     "tpmcheck: random bytes, PCRs read, PCR 16
//!                     extended; PCR 9, Clear and sealing refused".
//!   tpmcheck pcrs     PCRs 0, 4, 7, 9 and 16, each a line - what the
//!                     keyring's TPM copy is sealed to (k182-3), and the
//!                     debug PCR.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;

use taaj::{eprintln, println};
use tpm2::{Tpm, Transport};

#[path = "common/tpm_service.rs"]
mod tpm_service;
use tpm_service::{no_tpm, Service};

taaj::program!(main);

/// The PCRs printed: the keyring copy's four (PCR 4 since j102-kernel-1's
/// second review), and the debug PCR.
const SHOWN: [u8; 5] = [0, 4, 7, 9, 16];
/// PCR 9's and PCR 16's places among SHOWN's values (a PCR added to
/// SHOWN moves them: j102-kernel-1's fifth review missed one).
const PCR9_AT: usize = 3;
const PCR16_AT: usize = 4;
const _: () = assert!(SHOWN[PCR9_AT] == 9 && SHOWN[PCR16_AT] == 16);

/// TPM2_Clear under the lockout hierarchy, its header and handle only: it
/// must never reach the TPM (and without its authorization area the TPM
/// would refuse it as malformed, if it did).
const CLEAR: [u8; 14] = [0x80, 0x02, 0, 0, 0, 14, 0, 0, 0x01, 0x26, 0x40, 0, 0, 0x0A];

fn hex(bytes: &[u8]) -> String {
    let mut out = String::new();
    for b in bytes {
        out.push_str(&alloc::format!("{b:02x}"));
    }
    out
}

/// Whether `result` is tpmd's refusal.
fn refused<T>(result: &Result<T, tpm2::Error>) -> bool {
    matches!(result, Err(tpm2::Error::Transport(why)) if why.starts_with("command not allowed"))
}

fn main() -> i64 {
    let Some(service) = taaj::services().and_then(|services| services.lookup("tpm.check").ok()) else {
        eprintln!("tpmcheck: no TPM here (no \"tpm.check\" service)");
        return 1;
    };
    // The first command, random bytes, is quick: 5 s. With no TPM the
    // name is there (init makes its channel either way) with no tpmd
    // reading it - silence, then, is no TPM.
    let mut tpm = Tpm::new(Service { handle: service, wait: 5 * abi::TICKS_PER_SECOND });
    let arguments = taaj::arguments();
    let only_pcrs = match &arguments[..] {
        [] => false,
        [what] if what == "pcrs" => true,
        _ => {
            eprintln!("tpmcheck: usage: tpmcheck [pcrs]");
            return 2;
        }
    };
    match tpm.random(16) {
        Ok(_) if only_pcrs => {}
        Ok(_) => println!("tpmcheck: 16 random bytes"),
        Err(why) if no_tpm(&why) => {
            eprintln!("tpmcheck: no TPM here (\"tpm.check\" does not answer: no tpmd)");
            return 1;
        }
        Err(why) => {
            eprintln!("tpmcheck: 16 random bytes: {}", why.describe());
            return 1;
        }
    }
    tpm.transport.wait = 30 * abi::TICKS_PER_SECOND;
    let values = match tpm.pcr_read(&SHOWN) {
        Ok(values) => values,
        Err(why) => {
            eprintln!("tpmcheck: reading PCRs: {}", why.describe());
            return 1;
        }
    };
    for (pcr, value) in SHOWN.iter().zip(&values) {
        println!("tpmcheck: PCR {pcr} {}", hex(value));
    }
    if only_pcrs {
        return 0;
    }

    // PCR 16, the debug PCR: extended, and read changed.
    if let Err(why) = tpm.pcr_extend(16, &[0x5A; 32]) {
        eprintln!("tpmcheck: extending PCR 16: {}", why.describe());
        return 1;
    }
    match tpm.pcr_read(&[16]) {
        Ok(after) if after.first() != values.get(PCR16_AT) => println!("tpmcheck: PCR 16 extended"),
        Ok(_) => {
            eprintln!("tpmcheck: PCR 16 extended, but it reads the same");
            return 1;
        }
        Err(why) => {
            eprintln!("tpmcheck: reading PCR 16: {}", why.describe());
            return 1;
        }
    }

    // What "tpm.check" must not do.
    let extend9 = tpm.pcr_extend(9, &[0x5A; 32]);
    let clear = tpm.transport.exchange(&CLEAR).map_err(tpm2::Error::Transport);
    let seal = tpm.seal(b"not for tpm.check", &[16], None);
    let mut all = true;
    for (what, refused_here) in [("extending PCR 9", refused(&extend9)), ("TPM2_Clear", refused(&clear)), ("sealing", refused(&seal))] {
        if refused_here {
            println!("tpmcheck: {what}: refused, as it must be");
        } else {
            eprintln!("tpmcheck: {what} was not refused");
            all = false;
        }
    }
    if !all {
        return 1;
    }
    // PCR 9 is as it was.
    match tpm.pcr_read(&[9]) {
        Ok(now) if now.first() == values.get(PCR9_AT) => {}
        _ => {
            eprintln!("tpmcheck: PCR 9 changed");
            return 1;
        }
    }
    println!("tpmcheck: random bytes, PCRs read, PCR 16 extended; PCR 9, Clear and sealing refused");
    0
}
