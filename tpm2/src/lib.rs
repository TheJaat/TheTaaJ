//! TPM 2.0, the part that seals a secret to the machine's state (K182:
//! "keys sealed to the TPM where there is one"): the commands, marshalled
//! as the TPM 2.0 Library specification (Part 2, structures; Part 3,
//! commands) says, over any `Transport` - TheTaaJ's TPM driver when
//! there is one, swtpm's socket in the host tests.
//!
//! What sealing is here:
//!
//! - The storage key is a primary key under the owner hierarchy made
//!   from a fixed template (ECC P-256, AES-128-CFB: the TCG's "SRK"
//!   shape). The TPM derives a primary key from its own seed and the
//!   template, so the same key comes back on every boot, and nothing
//!   has to be kept in the TPM between them.
//! - The secret (at most 128 bytes: a key that wraps keys) becomes a
//!   keyed-hash object under it whose only authorisation is a policy:
//!   PolicyPCR over the PCRs chosen, as they are when sealing. The
//!   object's private part leaves the TPM encrypted under the storage
//!   key; `Sealed` holds it and the public part, to be kept anywhere.
//! - Unsealing loads it again and opens a policy session that runs
//!   PolicyPCR with the PCRs as they are now. If any differs - another
//!   kernel measured (K107 measures it into PCR 9), another loader -
//!   the session's digest is not the object's policy and the TPM
//!   refuses (TPM_RC_POLICY_FAIL). On another machine the storage key is
//!   not the same, and the object does not load.
//!
//! The policy's digest is computed here (`policy_pcr_digest`) as the
//! TPM does (Part 3, 23.7) and checked against the TPM's own in the
//! tests, from a trial session.
//!
//! Not here: parameter encryption and salted, bound sessions. The secret
//! crosses the bus between the CPU and the TPM in the clear when it is
//! unsealed, which protects against a disk taken away, not against a
//! probe on the board. Nor a dictionary-attack-protected password on
//! the object: it is sealed to PCRs alone.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// What carries a command to the TPM and its response back: one whole
/// command, one whole response.
pub trait Transport {
    fn exchange(&mut self, command: &[u8]) -> Result<Vec<u8>, String>;
}

// Part 2's constants: tags, command codes, handles, algorithms.
const ST_NO_SESSIONS: u16 = 0x8001;
const ST_SESSIONS: u16 = 0x8002;

const CC_CREATE_PRIMARY: u32 = 0x131;
const CC_STARTUP: u32 = 0x144;
const CC_CREATE: u32 = 0x153;
const CC_LOAD: u32 = 0x157;
const CC_UNSEAL: u32 = 0x15E;
const CC_FLUSH_CONTEXT: u32 = 0x165;
const CC_START_AUTH_SESSION: u32 = 0x176;
const CC_GET_RANDOM: u32 = 0x17B;
const CC_PCR_READ: u32 = 0x17E;
const CC_POLICY_PCR: u32 = 0x17F;
const CC_PCR_EXTEND: u32 = 0x182;
const CC_POLICY_GET_DIGEST: u32 = 0x189;
const CC_NV_DEFINE_SPACE: u32 = 0x12A;
const CC_NV_INCREMENT: u32 = 0x134;
const CC_POLICY_NV: u32 = 0x149;
const CC_NV_READ: u32 = 0x14E;
const CC_NV_READ_PUBLIC: u32 = 0x169;

const RH_OWNER: u32 = 0x4000_0001;
const RH_NULL: u32 = 0x4000_0007;
const RS_PW: u32 = 0x4000_0009;

const ALG_AES: u16 = 0x0006;
const ALG_KEYEDHASH: u16 = 0x0008;
const ALG_SHA256: u16 = 0x000B;
const ALG_NULL: u16 = 0x0010;
const ALG_ECC: u16 = 0x0023;
const ALG_CFB: u16 = 0x0043;
const ECC_NIST_P256: u16 = 0x0003;

const SE_POLICY: u8 = 0x01;
const SE_TRIAL: u8 = 0x03;

// Object attributes (Part 2, 8.3).
const FIXED_TPM: u32 = 1 << 1;
const FIXED_PARENT: u32 = 1 << 4;
const SENSITIVE_DATA_ORIGIN: u32 = 1 << 5;
const USER_WITH_AUTH: u32 = 1 << 6;
const NO_DA: u32 = 1 << 10;
const RESTRICTED: u32 = 1 << 16;
const DECRYPT: u32 = 1 << 17;

// TPMA_NV's bits (Part 2, 13.4), and TPM_NT_COUNTER in its type field.
const NV_AUTHWRITE: u32 = 1 << 2;
const NV_COUNTER: u32 = 1 << 4;
const NV_AUTHREAD: u32 = 1 << 18;
const NV_NO_DA: u32 = 1 << 25;
const NV_WRITTEN: u32 = 1 << 29;
/// TPM_EO_UNSIGNED_LE (Part 2, 6.8): PolicyNV's "the index's value is at
/// most operandB".
const EO_UNSIGNED_LE: u16 = 0x0009;

/// keyd's epoch (j102-kernel-1, second review): an NV counter at this
/// index, in the owner's range of the TCG's handle registry (0x01800000
/// to 0x01BFFFFF). Every copy keyd seals is bound to it - PolicyNV, "the
/// counter is at most E", E the value the copy was sealed for - and keyd
/// increments it after sealing new copies: every copy sealed before
/// stops unsealing, wherever it was kept (a snapshot, a disk image).
/// A counter never goes back: undefined and defined again, the TPM
/// starts it at the highest value any counter of it ever held.
pub const EPOCH_INDEX: u32 = 0x0180_7A4A;

/// TPM_RC_INITIALIZE: Startup when the TPM has already started.
pub const RC_INITIALIZE: u32 = 0x100;
/// The policy session's digest is not the object's policy (a format-1
/// code: TPM_RC_POLICY_FAIL, 0x09D, for the first session).
pub const RC_POLICY_FAIL: u32 = 0x99D;
/// TPM_RC_NV_RATE (a warning, RC_WARN + 0x020): the TPM is rate-limiting
/// NV writes - asked again a little later, it answers (third review).
pub const RC_NV_RATE: u32 = 0x920;
/// What `epoch` and `epoch_bump` say when keyd's counter's index answers
/// only another authorization (third review): someone defined the same
/// public area with a password - a permanent no-seal, told as such.
pub const EPOCH_SQUATTED: &str = "the TPM's epoch counter at 0x01807A4A belongs to someone else: clear the TPM to use sealing";

/// The most a sealed secret may be (a keyed-hash object's data, as TPMs
/// commonly allow: MAX_SYM_DATA).
pub const SECRET_MAX: usize = 128;

/// PCRs a selection can name: the 24 of a PC client TPM.
pub const PCR_COUNT: u8 = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The transport failed.
    Transport(String),
    /// The TPM answered with this response code.
    Tpm(u32),
    /// A response that is not what the command's should be.
    Malformed,
    /// A secret longer than SECRET_MAX, a PCR past 23, a sealed blob
    /// that does not parse.
    Argument(&'static str),
}

impl Error {
    pub fn describe(&self) -> String {
        match self {
            Error::Transport(why) => why.clone(),
            Error::Tpm(code) if *code == RC_POLICY_FAIL => String::from("the TPM refused: the PCRs are not what they were when it was sealed"),
            Error::Tpm(code) => alloc::format!("the TPM refused (response code {code:#x})"),
            Error::Malformed => String::from("the TPM's response is malformed"),
            Error::Argument(why) => String::from(*why),
        }
    }
}

/// A command being marshalled.
struct Command {
    bytes: Vec<u8>,
}

impl Command {
    fn new(code: u32, sessions: bool) -> Command {
        let mut bytes = Vec::with_capacity(64);
        bytes.extend_from_slice(&(if sessions { ST_SESSIONS } else { ST_NO_SESSIONS }).to_be_bytes());
        bytes.extend_from_slice(&[0; 4]); // the size, set by `finish`
        bytes.extend_from_slice(&code.to_be_bytes());
        Command { bytes }
    }
    fn u8(&mut self, v: u8) -> &mut Self {
        self.bytes.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.bytes.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.bytes.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn raw(&mut self, v: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(v);
        self
    }
    /// A TPM2B: a 16-bit size, then the bytes.
    fn sized(&mut self, v: &[u8]) -> &mut Self {
        self.u16(v.len() as u16).raw(v)
    }
    /// The authorisation area of one session (Part 1, 18.6): the
    /// password session with an empty password, or a policy session
    /// that needs no HMAC.
    fn auth(&mut self, session: u32) -> &mut Self {
        // sessionHandle, nonce (empty), attributes (none: a policy
        // session ends with the command), hmac (empty).
        self.u32(4 + 2 + 1 + 2).u32(session).u16(0).u8(0).u16(0)
    }
    fn finish(mut self) -> Vec<u8> {
        let size = self.bytes.len() as u32;
        self.bytes[2..6].copy_from_slice(&size.to_be_bytes());
        self.bytes
    }
}

/// A response being read.
struct Response<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Response<'a> {
    fn u8(&mut self) -> Result<u8, Error> {
        let v = *self.bytes.get(self.at).ok_or(Error::Malformed)?;
        self.at += 1;
        Ok(v)
    }
    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(n).ok_or(Error::Malformed)?;
        let b = self.bytes.get(self.at..end).ok_or(Error::Malformed)?;
        self.at = end;
        Ok(b)
    }
    fn sized(&mut self) -> Result<&'a [u8], Error> {
        let n = self.u16()?;
        self.take(usize::from(n))
    }
}

/// `response` checked: its size, its code; then a reader past the
/// header, the handles (`handles` of them, returned), and with sessions
/// the parameter size - so that what follows is the parameters.
fn parse(response: &[u8], sessions: bool, handles: usize) -> Result<(Vec<u32>, Response<'_>), Error> {
    let mut r = Response { bytes: response, at: 0 };
    let tag = r.u16()?;
    let size = r.u32()?;
    let code = r.u32()?;
    if size as usize != response.len() {
        return Err(Error::Malformed);
    }
    if code != 0 {
        return Err(Error::Tpm(code));
    }
    if tag != if sessions { ST_SESSIONS } else { ST_NO_SESSIONS } {
        return Err(Error::Malformed);
    }
    let mut found = Vec::with_capacity(handles);
    for _ in 0..handles {
        found.push(r.u32()?);
    }
    if sessions {
        let parameters = r.u32()? as usize;
        // The parameters, and the session responses after them.
        let end = r.at.checked_add(parameters).ok_or(Error::Malformed)?;
        if end > response.len() {
            return Err(Error::Malformed);
        }
        return Ok((found, Response { bytes: &response[..end], at: r.at }));
    }
    Ok((found, r))
}

/// Whether a response code is TPM_RC_HANDLE (a format-one code, Part 2,
/// 6.6: its error number 0x0B with bit 7 set, whichever handle it names):
/// what NV_ReadPublic answers for an index not defined.
fn is_handle_error(code: u32) -> bool {
    code & 0x80 != 0 && code & 0x3F == 0x0B
}

/// Whether a response code is a failed authorization (format one, Part
/// 2, 6.6): TPM_RC_AUTH_FAIL (0x0E) or TPM_RC_BAD_AUTH (0x22, an index
/// with no dictionary-attack lockout), for whichever session.
fn is_auth_failure(code: u32) -> bool {
    code & 0x80 != 0 && matches!(code & 0x3F, 0x0E | 0x22)
}

/// A response of the epoch index's own commands, a failed authorization
/// told as the index squatted (`EPOCH_SQUATTED`).
fn epoch_answer(response: &[u8]) -> Result<Response<'_>, Error> {
    match parse(response, true, 0) {
        Ok((_, r)) => Ok(r),
        Err(Error::Tpm(code)) if is_auth_failure(code) => Err(Error::Argument(EPOCH_SQUATTED)),
        Err(e) => Err(e),
    }
}

/// PCRs as a TPML_PCR_SELECTION of SHA-256 PCRs (one bank).
fn selection(pcrs: &[u8]) -> Result<[u8; 10], Error> {
    let mut bitmap = [0u8; 3];
    for &pcr in pcrs {
        if pcr >= PCR_COUNT {
            return Err(Error::Argument("a PCR past 23"));
        }
        bitmap[usize::from(pcr / 8)] |= 1 << (pcr % 8);
    }
    let mut out = [0u8; 10];
    out[..4].copy_from_slice(&1u32.to_be_bytes());
    out[4..6].copy_from_slice(&ALG_SHA256.to_be_bytes());
    out[6] = 3;
    out[7..].copy_from_slice(&bitmap);
    Ok(out)
}

/// The PCRs of a selection in the TPM's order: ascending.
fn sorted(pcrs: &[u8]) -> Vec<u8> {
    let mut v = pcrs.to_vec();
    v.sort_unstable();
    v.dedup();
    v
}

/// A policy session's digest after PolicyPCR over `pcrs` whose values
/// are `values` (each 32 bytes, in ascending PCR order), from a fresh
/// session (Part 3, 23.7: policyDigest' = H(policyDigest || TPM_CC_PolicyPCR
/// || pcrs || H(values))).
pub fn policy_pcr_digest(pcrs: &[u8], values: &[[u8; 32]]) -> Result<[u8; 32], Error> {
    let mut joined = crypto::sha2::Sha256::new();
    for value in values {
        joined.update(value);
    }
    let pcr_digest = joined.finish();
    let mut h = crypto::sha2::Sha256::new();
    h.update(&[0u8; 32]);
    h.update(&CC_POLICY_PCR.to_be_bytes());
    h.update(&selection(&sorted(pcrs))?);
    h.update(&pcr_digest);
    Ok(h.finish())
}

/// The epoch counter's public area (TPMS_NV_PUBLIC): the index, SHA-256,
/// a counter read and incremented with its own (empty) authorization,
/// outside dictionary-attack lockout, no policy, 8 bytes. `written` once
/// it has been incremented: the TPM sets that bit, and the index's Name -
/// what PolicyNV binds - changes with it.
pub fn epoch_public(written: bool) -> Vec<u8> {
    let mut attributes = NV_AUTHWRITE | NV_COUNTER | NV_AUTHREAD | NV_NO_DA;
    if written {
        attributes |= NV_WRITTEN;
    }
    let mut out = Vec::with_capacity(14);
    out.extend_from_slice(&EPOCH_INDEX.to_be_bytes());
    out.extend_from_slice(&ALG_SHA256.to_be_bytes());
    out.extend_from_slice(&attributes.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // authPolicy: none
    out.extend_from_slice(&8u16.to_be_bytes()); // dataSize
    out
}

/// The epoch counter's Name once written: SHA-256's algorithm id, then
/// the SHA-256 of its public area. Computed here, never taken from the
/// TPM: an index someone defined at EPOCH_INDEX with other attributes
/// (one they could write at will) has another Name, and no copy bound to
/// this one unseals with it.
pub fn epoch_name() -> [u8; 34] {
    let mut name = [0u8; 34];
    name[..2].copy_from_slice(&ALG_SHA256.to_be_bytes());
    name[2..].copy_from_slice(&crypto::sha2::sha256(&epoch_public(true)));
    name
}

/// A policy digest after PolicyNV - the epoch counter at most `epoch` -
/// on top of `old` (Part 3, 23.9: policyDigest' = H(policyDigest ||
/// TPM_CC_PolicyNV || H(operandB || offset || operation) || nvIndex's
/// Name)).
fn policy_nv_digest(old: &[u8; 32], epoch: u64) -> [u8; 32] {
    let mut args = crypto::sha2::Sha256::new();
    args.update(&epoch.to_be_bytes());
    args.update(&0u16.to_be_bytes());
    args.update(&EO_UNSIGNED_LE.to_be_bytes());
    let args = args.finish();
    let mut h = crypto::sha2::Sha256::new();
    h.update(old);
    h.update(&CC_POLICY_NV.to_be_bytes());
    h.update(&args);
    h.update(&epoch_name());
    h.finish()
}

/// The policy a copy is sealed under: PolicyPCR over `pcrs` having
/// `values`, then, with an epoch, PolicyNV - the counter at most it.
pub fn policy_digest(pcrs: &[u8], values: &[[u8; 32]], epoch: Option<u64>) -> Result<[u8; 32], Error> {
    let pcr = policy_pcr_digest(pcrs, values)?;
    Ok(match epoch {
        Some(epoch) => policy_nv_digest(&pcr, epoch),
        None => pcr,
    })
}

/// A SHA-256 PCR's value after it held `from` and was extended with
/// `digest` (Part 1, 17.3: new = H(old || digest)). From all zeros - a
/// PCR at reset - with SHA-256 of a kernel, this is PCR 9 after
/// TheTaaJBoot measured that kernel (boot-4: `HashLogExtendEvent`, the
/// one measurement into PCR 9).
pub fn extended(from: &[u8; 32], digest: &[u8; 32]) -> [u8; 32] {
    let mut h = crypto::sha2::Sha256::new();
    h.update(from);
    h.update(digest);
    h.finish()
}

/// TheTaaJ's PCR 9 at the next start (j102-reseal-1), its kernel's
/// SHA-256 `kernel`, from PCR 9 `now` at this one: the same loader
/// measures the next kernel as it measured this one - once, from a PCR
/// at zero (boot-4) - so `extended(zeros, kernel)` if `now` is not zero.
/// A zero PCR 9 is a start no loader measured (a BIOS boot): the next
/// one, by the same loader, measures nothing either, and it stays zero.
pub fn next_kernel_pcr(now: &[u8; 32], kernel: &[u8; 32]) -> [u8; 32] {
    if *now == [0; 32] {
        [0; 32]
    } else {
        loader_pcr9(kernel)
    }
}

/// PCR 9 once TheTaaJBoot has measured a kernel whose file's SHA-256 is
/// `kernel` (boot-4: one extend from zeros). What `kernels try` computes
/// itself from the bytes on the EFI system partition, to check the PCR 9
/// keyd sealed the next start's copy to (j102-kernel-1, J102).
pub fn loader_pcr9(kernel: &[u8; 32]) -> [u8; 32] {
    extended(&[0; 32], kernel)
}

/// Whether keyd's copy for the next start, sealed to PCR 9 `sealed_to`,
/// is the one a start of the kernel `kernel` (its file's SHA-256) will
/// unseal (j102-kernel-1): if not, the update's first start would ask
/// for the passphrase, and `kernels try` does not put it up.
pub fn sealed_for_kernel(sealed_to: &[u8; 32], kernel: &[u8; 32]) -> bool {
    *sealed_to == loader_pcr9(kernel)
}

/// Whether a kernel file is the kernel running, by PCR 9 (j102-kernel-1,
/// review): what keyd checks before it acts on `kernels good`'s word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Running {
    /// PCR 9 is what TheTaaJBoot measured for this file.
    Is,
    /// PCR 9 is another kernel's: the slot named is not the one running.
    IsNot,
    /// PCR 9 is zero - no loader measured this start (a BIOS boot) - or
    /// the loader's "not measured" value (third review: it was told as
    /// IsNot, so `kernels good` refused a start whose measurement had
    /// failed instead of saying nothing was checked): nothing can be
    /// told, and no copy is ever sealed for another kernel's start.
    Unmeasured,
}

/// The kernel whose file's SHA-256 is `kernel`, against PCR 9 `now` at
/// this start (j102-kernel-1). The loader names the slot it booted on the
/// command line, which nothing measures, and the EFI system partition
/// the slots live on is not authenticated: only PCR 9 says which bytes
/// really run.
pub fn running_kernel(now: &[u8; 32], kernel: &[u8; 32]) -> Running {
    if sealable_pcr9(now).is_err() {
        Running::Unmeasured
    } else if sealed_for_kernel(now, kernel) {
        Running::Is
    } else {
        Running::IsNot
    }
}

/// What TheTaaJBoot measures into PCR 9 in the kernel's place when the
/// firmware would not measure the kernel (j102-kernel-1, second review):
/// the firmware's SHA-256 of this text (the loader's `UnmeasuredText`,
/// without its NUL). A start whose measurement failed then has a PCR 9
/// no kernel's file gives, rather than the zero of a start nothing
/// measured.
pub const UNMEASURED_TEXT: &[u8] = b"TheTaaJ kernel not measured";

/// PCR 9 after the loader measured UNMEASURED_TEXT from zero.
pub fn unmeasured_pcr9() -> [u8; 32] {
    extended(&[0; 32], &crypto::sha2::sha256(UNMEASURED_TEXT))
}

/// Why keyd seals nothing to PCR 9 as it is (j102-kernel-1, second
/// review): a copy sealed to it would unseal for whatever kernel such a
/// start runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsealable {
    /// Zero: no loader measured this start's kernel - a BIOS start
    /// (TheTaaJ's BIOS loader measures nothing), or firmware without
    /// TCG2 - so any kernel started the same way has it too.
    Zero,
    /// The loader's UNMEASURED_TEXT: it could not measure the kernel.
    Unmeasured,
}

/// Whether keyd may seal the keyring's copy to a start whose PCR 9 is
/// `now` (or will be, predicted).
pub fn sealable_pcr9(now: &[u8; 32]) -> Result<(), Unsealable> {
    if *now == [0; 32] {
        Err(Unsealable::Zero)
    } else if *now == unmeasured_pcr9() {
        Err(Unsealable::Unmeasured)
    } else {
        Ok(())
    }
}

/// A secret sealed: the object's private part (encrypted by the TPM
/// under its storage key) and public part, and the PCRs it is sealed
/// to - all it takes to unseal it on the same machine in the same
/// state, and nothing anyone can use elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sealed {
    pub pcrs: Vec<u8>,
    /// The epoch it was sealed for (j102-kernel-1, second review): it
    /// unseals only while the counter at EPOCH_INDEX is at most this.
    /// None for one sealed before there was an epoch (PCRs alone).
    pub epoch: Option<u64>,
    pub private: Vec<u8>,
    pub public: Vec<u8>,
}

const SEALED_MAGIC: &[u8; 4] = b"TPMS";
const SEALED_EPOCH_MAGIC: &[u8; 4] = b"TPME";

impl Sealed {
    /// Whether the TPM's epoch counter, at `counter` (None: not made),
    /// has ended this copy (j102-kernel-1, second review): one sealed for
    /// an epoch the counter has passed - the TPM would refuse it too -
    /// or one sealed with no epoch where a counter exists, so before it
    /// was made: a copy kept from before every later seal, which PolicyNV
    /// cannot end. keyd does not try either.
    pub fn ended_by(&self, counter: Option<u64>) -> bool {
        match (self.epoch, counter) {
            (None, Some(_)) => true,
            (Some(epoch), Some(counter)) => epoch < counter,
            (_, None) => false,
        }
    }

    /// As bytes to keep: "TPMS", the PCRs (a count and each), then the
    /// private and public parts as TPM2Bs - or, with an epoch, "TPME"
    /// and the epoch (8 bytes, big-endian) after the PCRs.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(if self.epoch.is_some() { SEALED_EPOCH_MAGIC } else { SEALED_MAGIC });
        out.push(self.pcrs.len() as u8);
        out.extend_from_slice(&self.pcrs);
        if let Some(epoch) = self.epoch {
            out.extend_from_slice(&epoch.to_be_bytes());
        }
        for part in [&self.private, &self.public] {
            out.extend_from_slice(&(part.len() as u16).to_be_bytes());
            out.extend_from_slice(part);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Sealed, Error> {
        let bad = Error::Argument("not a sealed secret");
        let mut r = Response { bytes, at: 0 };
        let magic = r.take(4).map_err(|_| bad.clone())?;
        let with_epoch = match magic {
            m if m == SEALED_MAGIC => false,
            m if m == SEALED_EPOCH_MAGIC => true,
            _ => return Err(bad),
        };
        let count = r.u8().map_err(|_| bad.clone())?;
        let pcrs = r.take(usize::from(count)).map_err(|_| bad.clone())?.to_vec();
        if pcrs.iter().any(|&p| p >= PCR_COUNT) {
            return Err(bad);
        }
        let epoch = if with_epoch {
            let b = r.take(8).map_err(|_| bad.clone())?;
            Some(u64::from_be_bytes(b.try_into().map_err(|_| bad.clone())?))
        } else {
            None
        };
        let private = r.sized().map_err(|_| bad.clone())?.to_vec();
        let public = r.sized().map_err(|_| bad.clone())?.to_vec();
        if r.at != bytes.len() {
            return Err(bad);
        }
        Ok(Sealed { pcrs, epoch, private, public })
    }
}

pub struct Tpm<T: Transport> {
    pub transport: T,
}

impl<T: Transport> Tpm<T> {
    pub fn new(transport: T) -> Tpm<T> {
        Tpm { transport }
    }

    fn run(&mut self, command: Command) -> Result<Vec<u8>, Error> {
        let bytes = command.finish();
        self.transport.exchange(&bytes).map_err(Error::Transport)
    }

    /// TPM2_Startup(CLEAR); already started is fine (firmware starts it).
    pub fn startup(&mut self) -> Result<(), Error> {
        let mut c = Command::new(CC_STARTUP, false);
        c.u16(0);
        match parse(&self.run(c)?, false, 0) {
            Ok(_) | Err(Error::Tpm(RC_INITIALIZE)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Up to `n` random bytes from the TPM (it may give fewer: ask again).
    pub fn random(&mut self, n: u16) -> Result<Vec<u8>, Error> {
        let mut c = Command::new(CC_GET_RANDOM, false);
        c.u16(n);
        let response = self.run(c)?;
        let (_, mut r) = parse(&response, false, 0)?;
        Ok(r.sized()?.to_vec())
    }

    /// The SHA-256 bank's values of `pcrs`, in ascending PCR order.
    pub fn pcr_read(&mut self, pcrs: &[u8]) -> Result<Vec<[u8; 32]>, Error> {
        let pcrs = sorted(pcrs);
        let mut values = Vec::with_capacity(pcrs.len());
        // A response holds at most 8 digests: asked in eights.
        for part in pcrs.chunks(8) {
            let mut c = Command::new(CC_PCR_READ, false);
            c.raw(&selection(part)?);
            let response = self.run(c)?;
            let (_, mut r) = parse(&response, false, 0)?;
            let _update_counter = r.u32()?;
            let out = r.take(10)?;
            if out != selection(part)? {
                // The TPM read fewer than asked (a bank it lacks).
                return Err(Error::Malformed);
            }
            let count = r.u32()?;
            if count as usize != part.len() {
                return Err(Error::Malformed);
            }
            for _ in 0..count {
                let digest = r.sized()?;
                values.push(<[u8; 32]>::try_from(digest).map_err(|_| Error::Malformed)?);
            }
        }
        Ok(values)
    }

    /// PCR `pcr` extended with `digest` in the SHA-256 bank.
    pub fn pcr_extend(&mut self, pcr: u8, digest: &[u8; 32]) -> Result<(), Error> {
        if pcr >= PCR_COUNT {
            return Err(Error::Argument("a PCR past 23"));
        }
        let mut c = Command::new(CC_PCR_EXTEND, true);
        c.u32(u32::from(pcr)).auth(RS_PW).u32(1).u16(ALG_SHA256).raw(digest);
        parse(&self.run(c)?, true, 0).map(|_| ())
    }

    /// The epoch counter's value: None if there is none yet (not
    /// defined, or defined and never incremented). Argument if an index
    /// at EPOCH_INDEX is not keyd's counter (another public area).
    pub fn epoch(&mut self) -> Result<Option<u64>, Error> {
        let mut c = Command::new(CC_NV_READ_PUBLIC, false);
        c.u32(EPOCH_INDEX);
        let response = self.run(c)?;
        let public = match parse(&response, false, 0) {
            Ok((_, mut r)) => r.sized()?.to_vec(),
            Err(Error::Tpm(code)) if is_handle_error(code) => return Ok(None),
            Err(e) => return Err(e),
        };
        if public == epoch_public(false) {
            return Ok(None);
        }
        if public != epoch_public(true) {
            return Err(Error::Argument("the TPM's index for keyd's counter is not one keyd defined"));
        }
        let mut c = Command::new(CC_NV_READ, true);
        c.u32(EPOCH_INDEX).u32(EPOCH_INDEX).auth(RS_PW).u16(8).u16(0);
        let response = self.run(c)?;
        let mut r = epoch_answer(&response)?;
        let data = r.sized()?;
        Ok(Some(u64::from_be_bytes(data.try_into().map_err(|_| Error::Malformed)?)))
    }

    /// The epoch counter's value, the counter defined first if there is
    /// none (under the owner hierarchy: its authorization must be empty,
    /// as for the storage key) and incremented once if it never was (a
    /// counter has no value before).
    pub fn epoch_make(&mut self) -> Result<u64, Error> {
        if let Some(epoch) = self.epoch()? {
            return Ok(epoch);
        }
        let mut c = Command::new(CC_NV_READ_PUBLIC, false);
        c.u32(EPOCH_INDEX);
        let defined = match parse(&self.run(c)?, false, 0) {
            Ok(_) => true,
            Err(Error::Tpm(code)) if is_handle_error(code) => false,
            Err(e) => return Err(e),
        };
        if !defined {
            let mut c = Command::new(CC_NV_DEFINE_SPACE, true);
            c.u32(RH_OWNER).auth(RS_PW).u16(0).sized(&epoch_public(false));
            parse(&self.run(c)?, true, 0)?;
        }
        self.epoch_bump()
    }

    /// The epoch counter incremented: its new value. Every copy sealed
    /// for an epoch below it no longer unseals.
    pub fn epoch_bump(&mut self) -> Result<u64, Error> {
        let mut c = Command::new(CC_NV_INCREMENT, true);
        c.u32(EPOCH_INDEX).u32(EPOCH_INDEX).auth(RS_PW);
        epoch_answer(&self.run(c)?)?;
        self.epoch()?.ok_or(Error::Malformed)
    }

    /// The storage key: the same one from the same TPM every time.
    fn primary(&mut self) -> Result<u32, Error> {
        let mut public = Vec::new();
        public.extend_from_slice(&ALG_ECC.to_be_bytes());
        public.extend_from_slice(&ALG_SHA256.to_be_bytes());
        let attributes = FIXED_TPM | FIXED_PARENT | SENSITIVE_DATA_ORIGIN | USER_WITH_AUTH | NO_DA | RESTRICTED | DECRYPT;
        public.extend_from_slice(&attributes.to_be_bytes());
        public.extend_from_slice(&0u16.to_be_bytes()); // authPolicy: none
        // TPMS_ECC_PARMS: symmetric AES-128-CFB, scheme NULL, P-256, kdf NULL.
        for v in [ALG_AES, 128, ALG_CFB, ALG_NULL, ECC_NIST_P256, ALG_NULL] {
            public.extend_from_slice(&v.to_be_bytes());
        }
        public.extend_from_slice(&[0, 0, 0, 0]); // unique: x and y empty
        let mut c = Command::new(CC_CREATE_PRIMARY, true);
        c.u32(RH_OWNER).auth(RS_PW);
        c.u16(4).u16(0).u16(0); // inSensitive: no auth, no data
        c.sized(&public);
        c.u16(0); // outsideInfo
        c.u32(0); // creationPCR: none
        let response = self.run(c)?;
        let (handles, _) = parse(&response, true, 1)?;
        Ok(handles[0])
    }

    fn flush(&mut self, handle: u32) {
        let mut c = Command::new(CC_FLUSH_CONTEXT, false);
        c.u32(handle);
        let _ = self.run(c);
    }

    /// A policy (or trial) session, with PolicyPCR over `pcrs` as they
    /// are now run in it.
    fn pcr_session(&mut self, pcrs: &[u8], kind: u8) -> Result<u32, Error> {
        let nonce = self.random(16)?;
        if nonce.len() < 16 {
            return Err(Error::Malformed);
        }
        let mut c = Command::new(CC_START_AUTH_SESSION, false);
        c.u32(RH_NULL).u32(RH_NULL).sized(&nonce).u16(0).u8(kind).u16(ALG_NULL).u16(ALG_SHA256);
        let response = self.run(c)?;
        let (handles, _) = parse(&response, false, 1)?;
        let session = handles[0];
        let mut c = Command::new(CC_POLICY_PCR, false);
        c.u32(session).u16(0).raw(&selection(&sorted(pcrs))?);
        if let Err(e) = self.run(c).and_then(|r| parse(&r, false, 0).map(|_| ())) {
            self.flush(session);
            return Err(e);
        }
        Ok(session)
    }

    /// PolicyNV in `session`: the epoch counter at most `epoch`. Read
    /// with the index's own authorization (empty).
    fn policy_nv(&mut self, session: u32, epoch: u64) -> Result<(), Error> {
        let mut c = Command::new(CC_POLICY_NV, true);
        c.u32(EPOCH_INDEX).u32(EPOCH_INDEX).u32(session).auth(RS_PW);
        c.sized(&epoch.to_be_bytes()).u16(0).u16(EO_UNSIGNED_LE);
        parse(&self.run(c)?, true, 0).map(|_| ())
    }

    /// The policy digest the TPM computes for `pcrs` as they are now,
    /// from a trial session: what `policy_pcr_digest` must agree with.
    pub fn trial_policy(&mut self, pcrs: &[u8]) -> Result<[u8; 32], Error> {
        self.trial_policy_with(pcrs, None)
    }

    /// As `trial_policy`, with PolicyNV for `epoch` after PolicyPCR: what
    /// `policy_digest` must agree with.
    pub fn trial_policy_with(&mut self, pcrs: &[u8], epoch: Option<u64>) -> Result<[u8; 32], Error> {
        let session = self.pcr_session(pcrs, SE_TRIAL)?;
        if let Some(epoch) = epoch {
            if let Err(e) = self.policy_nv(session, epoch) {
                self.flush(session);
                return Err(e);
            }
        }
        let mut c = Command::new(CC_POLICY_GET_DIGEST, false);
        c.u32(session);
        let result = self.run(c).and_then(|response| {
            let (_, mut r) = parse(&response, false, 0)?;
            <[u8; 32]>::try_from(r.sized()?).map_err(|_| Error::Malformed)
        });
        self.flush(session);
        result
    }

    /// `secret` sealed to `pcrs` as they are now (and, with `epoch`, to
    /// the epoch counter being at most it).
    pub fn seal(&mut self, secret: &[u8], pcrs: &[u8], epoch: Option<u64>) -> Result<Sealed, Error> {
        if secret.len() > SECRET_MAX {
            return Err(Error::Argument("a secret longer than 128 bytes"));
        }
        let pcrs = sorted(pcrs);
        let values = self.pcr_read(&pcrs)?;
        self.seal_to(secret, &pcrs, &values, epoch)
    }

    /// `secret` sealed to `pcrs` having `values` (one each, in ascending
    /// PCR order) - not necessarily what they are now: what they will be
    /// at the next start, predicted (j102-reseal-1: an update's kernel,
    /// measured into PCR 9, `extended`). Nothing is read from the PCRs:
    /// the policy is computed here as the TPM would from those values.
    /// With `epoch`, PolicyNV follows PolicyPCR: the copy unseals only
    /// while the epoch counter is at most `epoch`.
    pub fn seal_to(&mut self, secret: &[u8], pcrs: &[u8], values: &[[u8; 32]], epoch: Option<u64>) -> Result<Sealed, Error> {
        if secret.len() > SECRET_MAX {
            return Err(Error::Argument("a secret longer than 128 bytes"));
        }
        let pcrs = sorted(pcrs);
        if values.len() != pcrs.len() {
            return Err(Error::Argument("one value for each PCR"));
        }
        let policy = policy_digest(&pcrs, values, epoch)?;
        let parent = self.primary()?;
        let result = self.create(parent, secret, &policy);
        self.flush(parent);
        let (private, public) = result?;
        Ok(Sealed { pcrs, epoch, private, public })
    }

    fn create(&mut self, parent: u32, secret: &[u8], policy: &[u8; 32]) -> Result<(Vec<u8>, Vec<u8>), Error> {
        let mut public = Vec::new();
        public.extend_from_slice(&ALG_KEYEDHASH.to_be_bytes());
        public.extend_from_slice(&ALG_SHA256.to_be_bytes());
        // Only the policy authorises it: no userWithAuth.
        public.extend_from_slice(&(FIXED_TPM | FIXED_PARENT).to_be_bytes());
        public.extend_from_slice(&32u16.to_be_bytes());
        public.extend_from_slice(policy);
        public.extend_from_slice(&ALG_NULL.to_be_bytes()); // scheme
        public.extend_from_slice(&0u16.to_be_bytes()); // unique
        let mut c = Command::new(CC_CREATE, true);
        c.u32(parent).auth(RS_PW);
        c.u16((2 + 2 + secret.len()) as u16).u16(0).sized(secret);
        c.sized(&public).u16(0).u32(0);
        let response = self.run(c)?;
        let (_, mut r) = parse(&response, true, 0)?;
        let private = r.sized()?.to_vec();
        let public = r.sized()?.to_vec();
        Ok((private, public))
    }

    /// The secret `sealed` holds, if the PCRs are as they were.
    pub fn unseal(&mut self, sealed: &Sealed) -> Result<Vec<u8>, Error> {
        let parent = self.primary()?;
        let mut c = Command::new(CC_LOAD, true);
        c.u32(parent).auth(RS_PW).sized(&sealed.private).sized(&sealed.public);
        let loaded = self.run(c).and_then(|response| parse(&response, true, 1).map(|(h, _)| h[0]));
        self.flush(parent);
        let object = loaded?;
        let result = self.pcr_session(&sealed.pcrs, SE_POLICY).and_then(|session| {
            if let Some(epoch) = sealed.epoch {
                if let Err(e) = self.policy_nv(session, epoch) {
                    self.flush(session);
                    return Err(e);
                }
            }
            let mut c = Command::new(CC_UNSEAL, true);
            c.u32(object).auth(session);
            let response = self.run(c);
            // A policy session without continueSession ends with the
            // command if it succeeded; flushed in case it did not.
            self.flush(session);
            let response = response?;
            let (_, mut r) = parse(&response, true, 0)?;
            Ok(r.sized()?.to_vec())
        });
        self.flush(object);
        result
    }
}

pub mod allowed;
pub mod crb;
pub mod tis;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tis_tests;
#[cfg(test)]
mod crb_tests;
