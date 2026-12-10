# keyd: the hibernation image's key on a channel of its own (keyd-hibernate-1: K245)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Written by MaK-WSL on TheJat-WSL's yes (mailbox 20 and 22), for TheJat-WSL's review the same day: keyd, `idl/keyring.idl` (and what `make idl` writes from it, the `abi.lock` line included) and `keyd.service` are theirs. Stacked on `hibernate-key-1` (image version 3); `hibernate-key-1`'s next commits use it. No kernel change.*

## What changed

- **`keyring::Ring::hibernate_key(salt)`:** the key an image is sealed with.
  - It is derived from the master key by the crate's own `derive`: HKDF-SHA256 with `DERIVE_SALT`, and info = the kind (seal), then `taaj hibernate v1` (`HIBERNATE_LABEL`), then the image's 16-byte salt. One derivation, no new primitive (TheJat-WSL's (a)).
  - It is refused while locked (LOCKED), and a salt that is not 16 bytes is refused (LENGTH).
  - keyd's Derive works on keys handed out, never on the master key, so nothing else derives this key.
- **`idl/keyring.idl`:** `request Hibernate 9 { salt: bytes8; handle answer }`, answered Answer with the 32 bytes or a status. `make idl` wrote the Rust, the C header, the page and the `abi.lock` line. `make idl-check` passes.
- **keyd:**
  - A third request channel, startup handle 3 (`keyring.hibernate`), on which only Hibernate is answered; anything else is REFUSED. Hibernate on `keyring` or `keyring.admin`, or on a key's channel, is refused as an unknown request is.
  - K is only in the answer, which is wiped after the send. The answer channel is closed right after, as every answer's is. Nothing logs it.
  - If the channel's other end is gone, it is not listened to again.
- **`keyd.service`:** `grant keyring.hibernate.in receive`, after `files.out`, so it is handle 3.
- **init:** the `keyring.hibernate` pair (kept, as every channel of init's is).
  - Only keyd's end, `keyring.hibernate.in`, is a named handle a service file can grant.
  - The sending end has no name: no service file can ask for it, and the registry never has it. Init alone holds it; `hibernate-key-1` hands a copy to the one `hibernate` run init starts.

## How I checked it

- **keyring: 14 tests pass**, one of them new: `the_hibernate_key_comes_from_the_master_key_and_the_salt_only_while_unlocked`. It checks that the key is the same each time and for the same ring opened again, differs with the salt, is refused while locked or for a wrong salt length, and is exactly `derive(master, seal, label ‖ salt)`.
- `make idl-check`; `cargo check --release --bin keyd --bin init`.
- **Boot tests: for the night**, with `hibernate-key-1`'s keyring path.

## Bugs

None found in this step.

## Testing note

`[keyd] ready` is said as before. A keyd without handle 3 (an older keyd.service) answers no Hibernate at all, and `hibernate image --keyring` then fails to get a key: the lid suspends instead.
