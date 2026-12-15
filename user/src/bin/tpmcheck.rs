//! tpmcheck (tpmd-1, K182): the "tpm" service used as K182's sealing
//! will use it - tpm2's commands over a Transport that is the service:
//! each command sent with a channel for its answer.
//!
//! It asks for 16 random bytes, seals a secret to PCR 16 (the debug PCR:
//! no measurement of the boot is touched), unseals it, extends PCR 16 and
//! checks the TPM now refuses to unseal. Each step is printed; it ends
//! with "tpmcheck: sealed, unsealed, refused after PCR 16 changed".

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use taaj::{eprintln, println, Handle};
use tpm2::{Tpm, Transport};

taaj::program!(main);

/// The service as a transport: a command, its answer within `wait`
/// ticks.
struct Service {
    handle: Handle,
    wait: u64,
}

impl Transport for Service {
    fn exchange(&mut self, command: &[u8]) -> Result<Vec<u8>, String> {
        let (answer, theirs) = taaj::channel_create().map_err(|_| String::from("no channel for the answer"))?;
        if taaj::send(self.handle, command, &[theirs]).is_err() {
            let _ = taaj::close(theirs);
            let _ = taaj::close(answer);
            return Err(String::from("tpmd did not take the command"));
        }
        let mut reply = Vec::new();
        reply.resize(abi::MESSAGE_MAX as usize, 0);
        let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + self.wait);
        let _ = taaj::close(answer);
        let (n, _) = got.map_err(|_| String::from("no answer from tpmd"))?;
        reply.truncate(n);
        if let Some(why) = reply.strip_prefix(b"error: ") {
            return Err(String::from_utf8_lossy(why).into());
        }
        Ok(reply)
    }
}

fn main() -> i64 {
    let Some(service) = taaj::services().and_then(|services| services.lookup("tpm").ok()) else {
        eprintln!("tpmcheck: no TPM here (no \"tpm\" service)");
        return 1;
    };
    // The first command, random bytes, is quick: 5 s. With no TPM the
    // name may be there (init makes its channel either way) with no
    // tpmd reading it - silence, then, is no TPM.
    let mut tpm = Tpm::new(Service { handle: service, wait: 5 * abi::TICKS_PER_SECOND });
    let step = |what: &str, result: Result<(), tpm2::Error>| match result {
        Ok(()) => {
            println!("tpmcheck: {what}");
            true
        }
        Err(why) => {
            eprintln!("tpmcheck: {what}: {}", why.describe());
            false
        }
    };
    match tpm.random(16) {
        Ok(_) => println!("tpmcheck: 16 random bytes"),
        Err(tpm2::Error::Transport(why)) if why == "no answer from tpmd" => {
            eprintln!("tpmcheck: no TPM here (\"tpm\" does not answer: no tpmd)");
            return 1;
        }
        Err(why) => {
            eprintln!("tpmcheck: 16 random bytes: {}", why.describe());
            return 1;
        }
    }
    // A primary key on a slow TPM takes seconds: 30 s at most.
    tpm.transport.wait = 30 * abi::TICKS_PER_SECOND;
    let secret = b"a key that wraps keys";
    let sealed = match tpm.seal(secret, &[16]) {
        Ok(sealed) => sealed,
        Err(why) => {
            eprintln!("tpmcheck: sealing to PCR 16: {}", why.describe());
            return 1;
        }
    };
    println!("tpmcheck: sealed to PCR 16 ({} bytes kept)", sealed.to_bytes().len());
    match tpm.unseal(&sealed) {
        Ok(back) if back == secret => println!("tpmcheck: unsealed, the same secret"),
        Ok(_) => {
            eprintln!("tpmcheck: unsealed, but not the secret sealed");
            return 1;
        }
        Err(why) => {
            eprintln!("tpmcheck: unsealing: {}", why.describe());
            return 1;
        }
    }
    if !step("PCR 16 extended", tpm.pcr_extend(16, &[0x5A; 32])) {
        return 1;
    }
    match tpm.unseal(&sealed) {
        Err(why) => println!("tpmcheck: refused after PCR 16 changed ({})", why.describe()),
        Ok(_) => {
            eprintln!("tpmcheck: unsealed after PCR 16 changed - the policy did not hold");
            return 1;
        }
    }
    println!("tpmcheck: sealed, unsealed, refused after PCR 16 changed");
    0
}
