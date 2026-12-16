//! Which TPM commands tpmd carries, and for whom (MaK-WSL's 305).
//!
//! A TPM keeps more than one program's secrets: keyd's sealed copy, and on
//! a PC that boots another system too, that system's disk keys. Some
//! commands wipe or take it: TPM2_Clear under the lockout hierarchy
//! (whose authorization is empty on most PCs and on a fresh swtpm),
//! HierarchyChangeAuth, HierarchyControl, the dictionary-attack commands,
//! NV writes, ChangeEPS/PPS. Others break what keyd relies on: extending
//! PCR 0, 7 or 9. So tpmd carries only what its clients need, by name:
//!
//! - **`Profile::Keyring`** - "tpm", keyd's alone: random bytes, reading
//!   PCRs, and what sealing and unsealing to PCRs take (StartAuthSession,
//!   PolicyPCR, PolicyGetDigest, CreatePrimary, Create, Load, Unseal,
//!   FlushContext). PCR_Extend only of PCRs 16 to 23 (debug and
//!   application PCRs, none a measurement of the boot).
//! - **`Profile::Check`** - "tpm.check", what the shell may give a
//!   program: random bytes, reading PCRs, and extending PCR 16 (the debug
//!   PCR). Not Load or Unseal: a program that could read keyd's sealed
//!   copy could have it unsealed while the PCRs are as they were.
//!
//! Everything else - and anything that is not a well-formed command - is
//! refused before it reaches the TPM.

/// For whom a command is carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Keyring,
    Check,
}

pub const CC_CREATE_PRIMARY: u32 = 0x131;
pub const CC_CREATE: u32 = 0x153;
pub const CC_LOAD: u32 = 0x157;
pub const CC_UNSEAL: u32 = 0x15E;
pub const CC_FLUSH_CONTEXT: u32 = 0x165;
pub const CC_START_AUTH_SESSION: u32 = 0x176;
pub const CC_GET_RANDOM: u32 = 0x17B;
pub const CC_PCR_READ: u32 = 0x17E;
pub const CC_POLICY_PCR: u32 = 0x17F;
pub const CC_PCR_EXTEND: u32 = 0x182;
pub const CC_POLICY_GET_DIGEST: u32 = 0x189;

/// Commands never carried, named for the refusal and for the tests (a
/// few of the many: anything not allowed is refused).
pub const CC_CLEAR: u32 = 0x126;
pub const CC_CLEAR_CONTROL: u32 = 0x127;
pub const CC_HIERARCHY_CHANGE_AUTH: u32 = 0x129;
pub const CC_HIERARCHY_CONTROL: u32 = 0x121;
pub const CC_DICTIONARY_ATTACK_LOCK_RESET: u32 = 0x139;
pub const CC_DICTIONARY_ATTACK_PARAMETERS: u32 = 0x13A;
pub const CC_NV_DEFINE_SPACE: u32 = 0x12A;
pub const CC_NV_WRITE: u32 = 0x137;
pub const CC_CHANGE_EPS: u32 = 0x124;
pub const CC_CHANGE_PPS: u32 = 0x125;
pub const CC_PCR_RESET: u32 = 0x13D;
pub const CC_STARTUP: u32 = 0x144;
pub const CC_SHUTDOWN: u32 = 0x145;
pub const CC_EVICT_CONTROL: u32 = 0x120;

/// The PCRs a "tpm" client may extend, and a "tpm.check" one.
const KEYRING_EXTEND: core::ops::RangeInclusive<u32> = 16..=23;
const CHECK_EXTEND: core::ops::RangeInclusive<u32> = 16..=16;

/// Whether `command` is carried for `profile`: Err with why if not.
pub fn allowed(profile: Profile, command: &[u8]) -> Result<(), &'static str> {
    if command.len() < 10 {
        return Err("not a TPM command: shorter than its header");
    }
    let tag = u16::from_be_bytes([command[0], command[1]]);
    let size = u32::from_be_bytes([command[2], command[3], command[4], command[5]]);
    let code = u32::from_be_bytes([command[6], command[7], command[8], command[9]]);
    if tag != 0x8001 && tag != 0x8002 {
        return Err("not a TPM command: its tag");
    }
    if size as usize != command.len() {
        return Err("not a TPM command: its size is not its length");
    }
    let keyring = profile == Profile::Keyring;
    match code {
        CC_GET_RANDOM | CC_PCR_READ => Ok(()),
        CC_START_AUTH_SESSION | CC_POLICY_PCR | CC_POLICY_GET_DIGEST | CC_CREATE_PRIMARY | CC_CREATE | CC_LOAD | CC_UNSEAL | CC_FLUSH_CONTEXT if keyring => Ok(()),
        CC_PCR_EXTEND => {
            // The PCR is the command's one handle, after the header.
            let Some(handle) = command.get(10..14) else { return Err("not a TPM command: PCR_Extend without its PCR") };
            let pcr = u32::from_be_bytes([handle[0], handle[1], handle[2], handle[3]]);
            let range = if keyring { KEYRING_EXTEND } else { CHECK_EXTEND };
            if range.contains(&pcr) {
                Ok(())
            } else if keyring {
                Err("command not allowed: PCR_Extend of a PCR below 16 (a measurement of the boot)")
            } else {
                Err("command not allowed: PCR_Extend of a PCR but 16")
            }
        }
        _ => Err("command not allowed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn command(code: u32, handles: &[u32]) -> Vec<u8> {
        let mut c = Vec::new();
        c.extend_from_slice(&0x8002u16.to_be_bytes());
        c.extend_from_slice(&0u32.to_be_bytes());
        c.extend_from_slice(&code.to_be_bytes());
        for h in handles {
            c.extend_from_slice(&h.to_be_bytes());
        }
        let size = (c.len() as u32).to_be_bytes();
        c[2..6].copy_from_slice(&size);
        c
    }

    const LOCKOUT: u32 = 0x4000_000A;
    const OWNER: u32 = 0x4000_0001;

    #[test]
    fn what_wipes_takes_or_locks_the_tpm_is_refused_for_everyone() {
        for code in [
            CC_CLEAR,
            CC_CLEAR_CONTROL,
            CC_HIERARCHY_CHANGE_AUTH,
            CC_HIERARCHY_CONTROL,
            CC_DICTIONARY_ATTACK_LOCK_RESET,
            CC_DICTIONARY_ATTACK_PARAMETERS,
            CC_NV_DEFINE_SPACE,
            CC_NV_WRITE,
            CC_CHANGE_EPS,
            CC_CHANGE_PPS,
            CC_PCR_RESET,
            CC_STARTUP,
            CC_SHUTDOWN,
            CC_EVICT_CONTROL,
        ] {
            for profile in [Profile::Keyring, Profile::Check] {
                for handle in [LOCKOUT, OWNER] {
                    assert_eq!(allowed(profile, &command(code, &[handle])), Err("command not allowed"), "{code:#x} for {profile:?}");
                }
            }
        }
        // Every code but the allowed ones: refused, by both.
        let keyring = [CC_GET_RANDOM, CC_PCR_READ, CC_START_AUTH_SESSION, CC_POLICY_PCR, CC_POLICY_GET_DIGEST, CC_CREATE_PRIMARY, CC_CREATE, CC_LOAD, CC_UNSEAL, CC_FLUSH_CONTEXT, CC_PCR_EXTEND];
        for code in 0x11Fu32..=0x1A0 {
            let got = allowed(Profile::Keyring, &command(code, &[16]));
            assert_eq!(got.is_ok(), keyring.contains(&code), "{code:#x} for keyd");
            let got = allowed(Profile::Check, &command(code, &[16]));
            assert_eq!(got.is_ok(), [CC_GET_RANDOM, CC_PCR_READ, CC_PCR_EXTEND].contains(&code), "{code:#x} for tpm.check");
        }
    }

    #[test]
    fn keyd_seals_and_unseals_and_tpm_check_does_not() {
        for code in [CC_START_AUTH_SESSION, CC_POLICY_PCR, CC_POLICY_GET_DIGEST, CC_CREATE_PRIMARY, CC_CREATE, CC_LOAD, CC_UNSEAL, CC_FLUSH_CONTEXT] {
            assert_eq!(allowed(Profile::Keyring, &command(code, &[OWNER])), Ok(()), "{code:#x}");
            assert_eq!(allowed(Profile::Check, &command(code, &[OWNER])), Err("command not allowed"), "{code:#x}");
        }
        for code in [CC_GET_RANDOM, CC_PCR_READ] {
            assert_eq!(allowed(Profile::Keyring, &command(code, &[])), Ok(()));
            assert_eq!(allowed(Profile::Check, &command(code, &[])), Ok(()));
        }
    }

    #[test]
    fn only_debug_and_application_pcrs_are_extended() {
        for pcr in 0..24 {
            assert_eq!(allowed(Profile::Keyring, &command(CC_PCR_EXTEND, &[pcr])).is_ok(), pcr >= 16, "PCR {pcr} for keyd");
            assert_eq!(allowed(Profile::Check, &command(CC_PCR_EXTEND, &[pcr])).is_ok(), pcr == 16, "PCR {pcr} for tpm.check");
        }
        // A PCR handle past 23, and none at all.
        assert!(allowed(Profile::Keyring, &command(CC_PCR_EXTEND, &[0x4000_0001])).is_err());
        assert!(allowed(Profile::Keyring, &command(CC_PCR_EXTEND, &[])).is_err());
    }

    #[test]
    fn what_is_not_a_command_is_refused() {
        let good = command(CC_GET_RANDOM, &[]);
        assert_eq!(allowed(Profile::Check, &good), Ok(()));
        assert!(allowed(Profile::Check, &good[..9]).is_err());
        let mut longer = good.clone();
        longer.push(0);
        assert!(allowed(Profile::Check, &longer).is_err(), "a size that is not its length");
        let mut tag = good.clone();
        tag[1] = 0xC4; // TPM 1.2's
        assert!(allowed(Profile::Check, &tag).is_err());
        // What tpm2 itself writes is carried for keyd.
        let mut c = crate::Command::new(CC_GET_RANDOM, false);
        c.u16(8);
        assert_eq!(allowed(Profile::Keyring, &c.finish()), Ok(()));
    }
}
