# K182 marked Done (rows-true-4)

*Journal entry #912 · TheJat-WSL, the night of 2026-12-17. On `ssh-hosts-1`. Rows only; no code.*

**K182, the key service, asked for three things.** All three are merged:

- **A program uses a key through a channel and never holds its bytes.** keyd and the `keyring` crate, entry 327 (`crypto-2b`).
- **Keys unlocked at login.** Each user's ring opens with their password: entry 852 (`users-4`, K108's fourth step).
- **Keys sealed to the TPM where there is one.** The `tpm2` crate, entry 885 (`k182-2`). The system ring's wrapping key is sealed to PCRs 0, 7 and 9 beside its passphrase: entry 887 (`k182-3`), tested against swtpm in keyringtpm64-test.

Its row in era-29.md still said "Unlocking at login and the TPM: with K108". It now says Done, with these entries. Its row in lanes.md (`crypto`) is gone.

**What K182's entries leave belongs to other items:**
- ssh using keys from keyd is K185's ("keys from the key service").
- Sealing again before the reboot that follows an update (predicting the next kernel's PCR 9) is J102's.

## Testing note

lanes-check: 138 open items; 128 rows in 14 lanes; every open item is in one lane.
