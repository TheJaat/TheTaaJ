//! The "tpm" service as tpm2's Transport (tpmd-1, k182-3): each command
//! sent to tpmd with a channel for its answer, waited for `wait` ticks.
//! tpmd answers with the TPM's response, or "error: " and why the command
//! could not be carried. Used by tpmcheck and keyd.

use alloc::string::String;
use alloc::vec::Vec;

use taaj::Handle;
use tpm2::Transport;

/// What `exchange` says when tpmd did not answer in time - with no TPM,
/// the name is there (init makes its channel either way) and nothing
/// reads it.
pub const NO_ANSWER: &str = "no answer from tpmd";

pub struct Service {
    pub handle: Handle,
    pub wait: u64,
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
        let (n, _) = got.map_err(|_| String::from(NO_ANSWER))?;
        reply.truncate(n);
        if let Some(why) = reply.strip_prefix(b"error: ") {
            return Err(String::from_utf8_lossy(why).into());
        }
        Ok(reply)
    }
}

/// Whether `error` is tpmd's silence: no TPM.
pub fn no_tpm(error: &tpm2::Error) -> bool {
    matches!(error, tpm2::Error::Transport(why) if why == NO_ANSWER)
}
