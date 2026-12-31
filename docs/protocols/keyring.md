# The `keyring` protocol

*Version 16. Written by `tools/idl` from `idl/keyring.idl`.*

The keyring (K182), kept by keyd: a program is given a channel to a key, never the key. "keyring" makes keys for the moment; "keyring.admin" also makes, opens, lists and forgets kept keys (names have no owner until K108), and unlocks and locks the ring; since version 2 it also takes a key in from outside (Import, K184, tfs-crypt-4), and answers when the ring is unlocked (WaitUnlocked). A key's own channel - the `key` handle a client gives with Make, Open or Derive, keeping its other end - takes Seal, Unseal, Sign, Public, Derive, Describe and SignBlock. Kinds: 1 seal, 2 sign (Ed25519), 3 derive, since version 2 (keyring-pq-1) 4 sign-hybrid (Ed25519 and ML-DSA-65, which signs only blocks), and since version 14 (ecdsa-keyd-1) 5 sign-p256 (ECDSA on P-256: its 32 bytes the private scalar, 1 to n - 1). Version 2 is one version for keyring-pq-1's SignBlock (22) and tfs-crypt-4's Import (23) and WaitUnlocked (24), neither released alone. Version 3 (users-4, K108) gives each user a ring of their own: Session (25), Rewrap (26) and Retire (27), on keyring.admin. Version 4 (k182-3, K182) keeps the system ring's master key a second time, sealed to the TPM's PCRs, where there is a TPM and keyring.admin asks: TpmSeal (28), TpmForget (29) and TpmUnlock (30), on keyring.admin; users' rings are never sealed to it. Version 4 is one version for k182-3 and k245-keyd-1 (K245's resume after log-in, MaK-WSL's design): HibernateUser (31) and WaitUser (32), on keyring.hibernate only, for the hibernated session's user's own ring. Version 5 (k184-2, K184): VolumeKey (33), on keyring.admin, the key a user's files on a TaajFS volume are sealed with. Version 7 (logind-2, K185): Join (36), on keyring.admin, a second session channel to a user's ring while it is unlocked - for a log-in from another machine, which has no password to unlock it with. Version 8 (keyhost-1, K185 step 7): keyring.host, a third narrow channel beside keyring.volumes, for the machine's sshd - on it Open and Make reach only the system ring's Ed25519 keys named `host.*`, a key so had answers only Sign (of at most 64 bytes, each recorded for 2 minutes) and Public, and WaitUnlocked and State are answered as on keyring.admin; and Fresh (37), on keyring.admin, which says once whether such a key signed given bytes in those 2 minutes - logind's check that an SSH session id was signed by the machine's host key just now. Version 10 (bt-keyring-1, K219): keyring.bluetooth, a fourth narrow channel, for btd's bond table across boots - on it Open and Make reach only the system ring's sealing keys named `bluetooth.*`, a key so had answers only Seal and Unseal (and Describe, its kind alone), and WaitUnlocked and State are answered as on keyring.admin; no request is new. Version 11 (j102-reseal-1, J102): keyring.kernels, a fifth narrow channel, for `kernels try` (an update's kernel put in place) - on it only TpmNext (39), which seals the TPM's copy again for the kernel being put in place as well as for the one running; TpmNext is keyring.admin's too. Version 12 (k218-wifi-1, K218): keyring.wifi, a sixth narrow channel, for wlan's Wi-Fi networks kept across boots - keyring.bluetooth's rules for the system ring's sealing keys named `wifi.*`; no request is new. Still version 12 (k218-eap-1, no message changed): keyring.wifi also opens - never makes - the system ring's Ed25519 signing keys named `wifi.eap.*`, Enterprise networks' client certificates' keys, imported on keyring.admin; a key so had answers only Sign, Public and Describe. Version 13 (j102-kernel-1, J102): on keyring.kernels (and keyring.admin) KernelUp (40), `kernels good`'s, a start's kernel checked against PCR 9 and recorded; KernelSettle (43), once `kernels` has written boot.state, the copies brought in step with the kernel that came up; KernelBack (41), `kernels back`'s, TpmNext for the kernel before, only if it is the one recorded when it came up; and TpmForgetNext (42), a refused try's copy removed. Since version 13 every copy is sealed to PCRs 0, 4, 7 and 9 and to the TPM's epoch counter (an NV counter keyd increments once before sealing and once after, so that every copy sealed before - kept anywhere - stops unsealing), none to a PCR 9 no kernel was measured into, and TpmNext answers the PCR 9 the next start's copy is sealed to. Statuses 14 NOT_YET and 15 NOT_MOVED are version 13's. Version 14 (ecdsa-keyd-1): kind 5, sign-p256 - made (random bytes drawn again until they are in 1 to n - 1), derived (48 bytes of HKDF's output c, the key (c mod (n - 1)) + 1: FIPS 186-5's A.2.1), imported (LENGTH unless in 1 to n - 1) and kept as the other kinds are; Sign answers ECDSA's r || s over SHA-256 of `data`, Public SEC 1's uncompressed point; no request is new, and keyring.host still keeps Ed25519 host keys alone. Version 15 (k218-eap-2): keyring.wifi's `wifi.eap.*` keys may be ECDSA P-256 (kind 5) as well as Ed25519, and such a key had on keyring.wifi signs only what a TLS 1.3 client's CertificateVerify signs - 64 spaces, "TLS 1.3, client CertificateVerify", a zero byte and a 32- or 48-byte transcript hash - REFUSED for any other data; no message changed. Version 16 (login-followups-1, K108): Leave (44), on a user's session channel, the session over - keyd closes that channel and locks the ring if it was the user's last session. Statuses: 0 OK, 1 REFUSED (not on this channel), 2 FORGED (changed, not this key's, or a wrong passphrase), 3 WRONG_KIND, 4 LENGTH, 5 BAD_NAME, 6 DAMAGED, 7 NO_SUCH, 8 EXISTS, 9 LOCKED, 10 STORAGE, 11 RANDOM, 12 MADE (Unlock: there was no ring, one was made), 13 FULL (as many kept keys as there may be), 14 NOT_YET (since version 13: the TPM's copy is still being tried at keyd's start - ask again), 15 NOT_MOVED (since version 13, tpm-forget-2: TpmForget could not move the TPM's epoch counter on - a copy kept elsewhere may still unseal).

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Ping (request 1)

Init's watchdog asks: answered Answer with OK.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Make (request 2)

A new key of `kind`: kept as `name` (keyring.admin's, the ring unlocked), or, with no name, for as long as `key` is open. `key` is from then on the key's channel. Since version 8 also keyring.host's, for a kept sign key named `host.*` alone; since version 10 keyring.bluetooth's, for a kept sealing key named `bluetooth.*` alone, and since version 12 keyring.wifi's, for one named `wifi.*` alone. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | kind | u8 |
| 2 | name | text |

Handles, in order: answer, key.

## Open (request 3)

keyring.admin's: the kept key `name`, its channel `key`. Since version 8 also keyring.host's, for a sign key named `host.*` alone; since version 10 keyring.bluetooth's, for a sealing key named `bluetooth.*` alone, and since version 12 keyring.wifi's, for one named `wifi.*` (WRONG_KIND for another kind) - or a sign key named `wifi.eap.*` (k218-eap-1; Ed25519, or since version 15 P-256). Answered Answer, with its kind as the data.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | name | text |

Handles, in order: answer, key.

## List (request 4)

keyring.admin's: the kept keys' names, a line each. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |

Handles, in order: answer.

## Forget (request 5)

keyring.admin's: the kept key `name` removed. Channels to it already given keep working until closed. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | name | text |

Handles, in order: answer.

## Unlock (request 6)

keyring.admin's: the ring unlocked with `passphrase` - or, if there is none yet, made with it (answered MADE). Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | passphrase | bytes (secret: never formatted) |

Handles, in order: answer.

## Lock (request 7)

keyring.admin's: the master key forgotten, and every channel to a kept key, or one derived from it, closed. Since keyd-lock-1 (no new layout, version unchanged) also a user's session channel's: their own ring locked so while the session lives - the log-in asks on its copy when the screen locks and before a suspend - its keys' channels closed, its waits answered LOCKED, and WaitUnlocked on its session channels answered LOCKED at once; the session's channels stay, and only Session (their password, which the log-in sends once it has checked it at the screen lock) unlocks it again. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |

Handles, in order: answer.

## State (request 8)

Whether the ring is unlocked: answered Answer with OK and `locked` or `unlocked`.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |

Handles, in order: answer.

## Hibernate (request 9)

On keyring.hibernate only, the channel init alone holds the sending end of and hands one `hibernate` run (keyd-hibernate-1, K245): the key a hibernation image is sealed with, for its 16-byte `salt` - derived from the master key as Derive derives (HKDF-SHA256, kind seal, "taaj hibernate v1" then the salt). Answered Answer with its 32 bytes, or LOCKED; the answer channel is closed after.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 9 |
| 1 | salt | bytes8 |

Handles, in order: answer.

## HibernateUser (request 31)

Since version 4 (k245-keyd-1). On keyring.hibernate only: as Hibernate, but from user `user`'s own ring (users-4) - the key an image of their session is sealed with, so that only their log-in opens it. Answered Answer with its 32 bytes, or LOCKED if their ring is not unlocked (no session of theirs); the answer channel is closed after. Since keyd-lock-1 (no new layout): while their ring is locked with their screen, the key keyd kept at that lock for a salt of its own - the 16-byte salt, then the 32-byte key - which the image is then written with (its header carries that salt); never the master key, and the resume still needs their password.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 31 |
| 1 | salt | bytes8 |
| after | user | u32 |

Handles, in order: answer.

## WaitUser (request 32)

Since version 4 (k245-keyd-1). On keyring.hibernate only: answered Answer with OK once user `user`'s own ring is unlocked - when they log in - and at once if it is already. keyd keeps `answer` until then: what a resume waits on, so that another user's log-in never opens the image.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 32 |
| 1 | user | u32 |

Handles, in order: answer.

## Seal (request 16)

On a seal key's channel: `data` sealed, bound to `aad`. Answered Answer with the sealed bytes (24 of nonce, the data, 16 of tag).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 16 |
| 1 | aad | bytes8 |
| after | data | bytes |

Handles, in order: answer.

## Unseal (request 17)

On a seal key's channel: what Seal made, opened. Answered Answer with the data, or FORGED.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 17 |
| 1 | aad | bytes8 |
| after | sealed | bytes |

Handles, in order: answer.

## Sign (request 18)

On a sign key's channel (kind 2): an Ed25519 signature of `data`. Answered Answer with its 64 bytes. Since version 14, on a sign-p256 key's channel (kind 5): ECDSA on P-256 over SHA-256(`data`), r then s, 32 bytes each, as computed (s not made low), with RFC 6979's deterministic nonce - the same signature each time for the same data. A sign-hybrid key answers WRONG_KIND: its halves sign together, in blocks (SignBlock). A key had on keyring.host (version 8) signs at most 64 bytes (else LENGTH), and keyd records them for Fresh. Since version 15 a client certificate's key had on keyring.wifi (`wifi.eap.*`) signs a TLS 1.3 client CertificateVerify's content alone, REFUSED for other data.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 18 |
| 1 | data | bytes |

Handles, in order: answer.

## Public (request 19)

On a sign key's channel: answered Answer with its public key as its `.pub` file holds it (docs/signatures.md): 32 bytes, or a sign-hybrid key's 1984 (Ed25519's, then ML-DSA-65's), or since version 14 a sign-p256 key's 65 (0x04, then x and y: SEC 1's uncompressed point).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 19 |

Handles, in order: answer.

## Derive (request 20)

On a derive key's channel: the key of `kind` derived for `context` - the same each time - its channel `key`. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 20 |
| 1 | kind | u8 |
| 2 | context | bytes |

Handles, in order: answer, key.

## Describe (request 21)

On a key's channel: answered Answer with its kind, one byte, and whether it is kept or comes from one (1) or not (0). A key had on keyring.bluetooth (version 10) or keyring.wifi (version 12) answers its kind alone.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 21 |

Handles, in order: answer.

## SignBlock (request 22)

Since version 2 (keyring-pq-1). On a sign or sign-hybrid key's channel: the signature block of docs/signatures.md for `context` (1 to 64 printable ASCII bytes: what is signed, as "TheTaaJ package 1") over bytes whose SHA-256 is `digest` (32 bytes) - version 1 for a sign key, version 2 (both signatures over the same message) for a sign-hybrid one, what pkg checks. Answered Answer with the block, or LENGTH.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 22 |
| 1 | context | text8 |
| after | digest | bytes |

Handles, in order: answer.

## Import (request 23)

Since version 2 (K184). keyring.admin's: `secret` (32 bytes) kept as `name`, a key of `kind`, sealed as Make's kept keys are - a key made elsewhere (an encrypted volume's, made with tfstool) taken into the ring, so that the file it came in can go. The ring unlocked; EXISTS if a key has that name. Since version 14 a sign-p256 key's `secret` is its private scalar, big-endian: LENGTH unless it is in 1 to n - 1. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 23 |
| 1 | kind | u8 |
| 2 | name | text8 |
| after | secret | bytes (secret: never formatted) |

Handles, in order: answer.

## Session (request 25)

Since version 3 (users-4). keyring.admin's - the log-in's: user `user`'s own ring (`/var/keys/users/USER`) unlocked with their `password`, or made with it if they have none yet (answered MADE), and `ring` made a channel to it: "keyring" for that user's session alone. On it, Make with a name, Open, List, Forget, Import, State and WaitUnlocked are about that user's ring, and nothing else's; Lock locks that ring while the session lives (keyd-lock-1, at Lock); Unlock and Hibernate are refused. The ring is locked, and every channel to a key from it closed, when the last channel to it is let go of. A wrong password: FORGED, then refused for a while that doubles (per user). Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 25 |
| 1 | user | u32 |
| 5 | password | bytes (secret: never formatted) |

Handles, in order: answer, ring.

## Rewrap (request 26)

Since version 3 (users-4). keyring.admin's: user `user`'s ring wrapped again under a new `password` (theirs changed): one write of the ring's file, every kept key as it was. Only while keyd holds it unlocked - a session of theirs is open - else LOCKED; NO_SUCH if they have no ring. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 26 |
| 1 | user | u32 |
| 5 | password | bytes (secret: never formatted) |

Handles, in order: answer.

## Retire (request 27)

Since version 3 (users-4). keyring.admin's: user `user`'s ring set aside - its directory renamed `USER.retired` (one kept; an older one is removed), not deleted - when the user is removed, or their password reset with their ring locked. Their channels are closed first. NO_SUCH if they have no ring. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 27 |
| 1 | user | u32 |

Handles, in order: answer.

## TpmSeal (request 28)

Since version 4 (k182-3). keyring.admin's, the system ring unlocked: its master key kept a second time, in /var/keys/ring.tpm - wrapped under a new random key that the TPM seals to PCRs 0, 4, 7 and 9 as they are now (the firmware, the loader, Secure Boot's state, TheTaaJ's kernel; PCR 4 since version 13) and, since version 13, to the TPM's epoch counter at most two above its value - keyd defines the counter the first time (under the owner hierarchy, whose authorization must be empty), increments it once before sealing and once after, so every copy sealed before no longer unseals. From then on keyd unlocks the ring at its start, without the passphrase, while those PCRs are the same and no newer copy was sealed; the passphrase still unlocks it, and after a passphrase unlock the TPM's copy is sealed again if it would not unseal. Replaces an older copy (and a copy for the next start, which the counter's increment ends). REFUSED with why if there is no TPM, it would not seal, the counter cannot be made, or (since version 13) PCR 9 is zero - no loader measured this start's kernel: every BIOS start - or says the loader could not measure it. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 28 |

Handles, in order: answer.

## TpmForget (request 29)

Since version 4 (k182-3). keyring.admin's: /var/keys/ring.tpm removed - the ring unlocked by its passphrase alone from then on. NO_SUCH if there is none. The copy for the next start goes too (since version 11), and the staged ones (since version 13, j102-kernel-1); and since version 13 the TPM's epoch counter, where there is one, is moved two on - past every copy keyd could have sealed, wherever kept - with NO_SUCH too. Since version 13 (tpm-forget-2) the answer says what became of the counter: OK (a copy removed) or NO_SUCH (none was), each with the data "moved" (the counter moved two on) or "uncounted" (no TPM, or no counter: no copy with an epoch unseals); and NOT_MOVED, never OK or NO_SUCH, when there is a counter and it could not be moved there, its data "removed " (a copy was removed from /var/keys) or "none " (none was), followed by why - a copy kept elsewhere may still unseal: ask again. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 29 |

Handles, in order: answer.

## TpmUnlock (request 30)

Since version 4 (k182-3). keyring.admin's: the system ring unlocked by the TPM's copy, as keyd's start does. NO_SUCH if there is none; FORGED if the TPM would not unseal it (the PCRs are not what they were); REFUSED with why if no TPM answers. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 30 |

Handles, in order: answer.

## VolumeKey (request 33)

Since version 5 (k184-2, K184). keyring.admin's - the log-in's, which hands it to the file service and wipes it: the key user `user`'s files on the TaajFS volume `volume` (its 16-byte id) are sealed with, derived from their ring's master key (HKDF-SHA256, kind derive, "TaajFS user key" then the id). Only while keyd holds their ring unlocked - a session of theirs is open - else LOCKED; NO_SUCH if they have no ring; LENGTH if `volume` is not 16 bytes. Answered Answer with its 32 bytes.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 33 |
| 1 | user | u32 |
| 5 | volume | bytes8 |

Handles, in order: answer.

## WrapVolume (request 34)

Since version 6 (k184-rest-2, K184). keyring.admin's - mkvol's: `master` (32 bytes, a new encrypted TaajFS volume's master key, wiped after) wrapped for the volume `volume` (its 16-byte id) under the system ring's key derived for it (HKDF-SHA256, kind seal, "TaajFS volume key" then the id), bound to "TaajFS master key" and the id - a key slot named `keyd-volume`. The derived key is made for the request and never kept. LOCKED while the ring is locked; LENGTH if either is the wrong length. Answered Answer with the 72 wrapped bytes.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 34 |
| 1 | volume | bytes8 |
| after | master | bytes8 |

Handles, in order: answer.

## UnwrapVolume (request 35)

Since version 6 (k184-rest-2, K184). keyring.admin's and keyring.volumes's - mnt's: a `keyd-volume` slot's `wrapped` (72 bytes) opened for the volume `volume` (16 bytes) with the same derived key. FORGED if it does not open (another machine's ring, another volume, a changed byte); LOCKED while the ring is locked; LENGTH as WrapVolume. Answered Answer with the master key's 32 bytes.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 35 |
| 1 | volume | bytes8 |
| after | wrapped | bytes8 |

Handles, in order: answer.

## Join (request 36)

Since version 7 (logind-2, K185 step 6). keyring.admin's - logind's: `ring` made one more session channel to user `user`'s own ring, as Session makes one, but without a password - only while keyd holds that ring unlocked (a session of theirs is open, at the PC or over SSH), else LOCKED; NO_SUCH if they have no ring. The ring stays unlocked while any channel to it is held, so a session joined this way keeps it unlocked after the one that unlocked it ends, as two log-ins would. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 36 |
| 1 | user | u32 |

Handles, in order: answer, ring.

## Fresh (request 37)

Since version 8 (keyhost-1, K185 step 7). keyring.admin's - logind's: answered OK once if a key opened or made on keyring.host signed exactly `h` (1 to 64 bytes: an SSH session id, the first exchange hash H) in the last 2 minutes, and that record is used up - asked again, the same bytes are NO_SUCH. NO_SUCH too if it was never signed, was signed longer ago, or was dropped (keyd keeps 256 records, the oldest dropped first); LENGTH for an empty or longer `h`. keyd keeps the records in its memory alone: after a restart every one is NO_SUCH, so a check fails closed. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 37 |
| 1 | h | bytes |

Handles, in order: answer.

## SignMemory (request 38)

Since version 9 (kernel-keyring-1, M4: the kernel signed through the keyring). On a sign key's channel - a key kept in the system ring under a name starting `kernel.`, opened or made on keyring.admin: an Ed25519 signature (RFC 8032, plain, as kernel-sign writes) of the first `length` bytes of `memory`, a memory object the client gives with READ - for what is longer than Sign carries (a kernel). keyd copies those bytes into memory of its own before it signs, and signs the copy: Ed25519 reads the message twice, and a message the client changed in between would give two signatures with one nonce, which give the key away. `memory` is closed whatever the answer. Answered Answer with the 64 bytes; LENGTH if `length` is 0, over 64 MiB (keyring::SIGN_MEMORY_MAX), or past the object's end; REFUSED for any other key, or a handle that is not readable memory; WRONG_KIND for a key that does not sign.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 38 |
| 1 | length | u64 |

Handles, in order: answer, memory.

## TpmNext (request 39)

Since version 11 (j102-reseal-1, J102); changed in version 13 (j102-kernel-1): the copies sealed to PCR 4 too and to the TPM's epoch counter, none to an unmeasured PCR 9 (REFUSED), NOT_YET while keyd's start is still trying the TPM's copy, and the answer "next" followed by the PCR 9 sealed to - version 11's was "next" alone, and sealed to PCRs 0, 7 and 9. keyring.admin's and keyring.kernels's - `kernels try`'s, once an update's kernel is in place to be tried at the next start: `kernel` is the SHA-256 of that kernel's file (32 bytes). keyd seals the TPM's copy again to PCRs 0, 4, 7 and 9 as they are now - so the kernel running, the one an update falls back to, still unlocks the ring - and keeps a second copy, /var/keys/ring.tpm.next, sealed to the PCRs the next start will have: PCR 9 SHA-256(32 zeros, `kernel`), what TheTaaJBoot measures for that kernel; both for two above the epoch counter, which keyd moves on once before sealing and once after. If those PCRs are this start's (`kernel` is the kernel running) the copies are settled as KernelSettle does instead. REFUSED with why, nothing sealed, if this start's PCR 9 is zero or the loader's "not measured" value. At its start keyd tries the copy for the next start after the first. NO_SUCH if no TPM copy is kept (`keyring tpm seal` was never asked: nothing to seal again); LOCKED while the ring is locked; NOT_YET while keyd's start is still trying the TPM's copy; LENGTH if `kernel` is not 32 bytes; REFUSED with why if no TPM answers. Answered Answer, its data "next" followed by the 32 bytes of the PCR 9 the copy for the next start is sealed to (j102-kernel-1: `kernels` checks it against SHA-256(32 zeros, SHA-256 of the bytes it put on the EFI system partition), puts the kernel up only if they are the same, and has keyd remove that copy, TpmForgetNext, if it does not put it up), or "same" if the next start's PCRs are this one's.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 39 |
| 1 | kernel | bytes |

Handles, in order: answer.

## KernelUp (request 40)

Since version 13 (j102-kernel-1, J102). keyring.admin's and keyring.kernels's - `kernels good`'s, which init runs once a start is up: the kernel running is slot `slot` (a or b, "slot=" on the command line), whose file's SHA-256 is `kernel` (32 bytes). Neither is trusted: the command line is not measured and the EFI system partition is not authenticated. keyd checks PCR 9: it must be SHA-256(32 zeros, `kernel`), else FORGED with why, and nothing is done. Then the kernel running is recorded as slot `slot`'s (/var/keys/kernels, sealed under the master key, bound to the epoch counter and the system volume's id - what KernelBack is checked against); while the ring is locked, once it is unlocked. Nothing is sealed or removed: `kernels` writes boot.state, then asks KernelSettle (a crash between leaves every copy as it was). NO_SUCH if no TPM copy is kept (then the TPM is not asked, and nothing is checked or recorded); NOT_YET while keyd's start is still trying the TPM's copy; REFUSED with why if no TPM answers; LENGTH, BAD_NAME for a `kernel` or `slot` out of range. Answered Answer, its data "up", or "unmeasured" if PCR 9 is zero (no loader measured this start: nothing can be checked, nothing is recorded).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 40 |
| 1 | slot | u8 |
| 2 | kernel | bytes |

Handles, in order: answer.

## KernelBack (request 41)

Since version 13 (j102-kernel-1, J102). keyring.admin's and keyring.kernels's - `kernels back`'s: as TpmNext for `kernel`, the SHA-256 of slot `slot`'s file (the kernel before, to be tried again), but only if that is what /var/keys/kernels recorded for the slot when a start of it last came up (KernelUp), and the record names the other slot's kernel as the one running now (its measurement is PCR 9); else FORGED with why - the slot's file changed since (the EFI system partition is not authenticated), no start of it came up, or the record is not this start's. A record sealed before the epoch counter last moved, or on another volume, is none. LOCKED while the ring is locked (the record cannot be read). Answered as TpmNext.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 41 |
| 1 | slot | u8 |
| 2 | kernel | bytes |

Handles, in order: answer.

## TpmForgetNext (request 42)

Since version 13 (j102-kernel-1, J102). keyring.admin's and keyring.kernels's - `kernels try`'s and `kernels back`'s, when a copy keyd sealed for the next start is not used (the check after TpmNext refused it, or boot.state could not be written): as KernelSettle without its check - the first copy sealed again for this start, the epoch counter moved on (the copy for the next start no longer unseals, wherever a copy of its file was kept) and /var/keys/ring.tpm.next removed. LOCKED while the ring is locked. NOT_YET while keyd's start is still trying the TPM's copy. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 42 |

Handles, in order: answer.

## KernelSettle (request 43)

Since version 13 (j102-kernel-1, J102, second review). keyring.admin's and keyring.kernels's - `kernels good`'s, after KernelUp and after it wrote boot.state: slot `slot`, its file's SHA-256 `kernel`, checked against PCR 9 again as KernelUp does (FORGED with why if it is not the kernel running). Then the copies are brought in step with it: unless the first copy unsealed at this start and no copy for the next start is kept, the first copy is sealed again to the PCRs as they are, for two above the epoch counter, the counter moved on once before and once after - every copy sealed before, the kernel before's and a failed try's among them, no longer unseals - and /var/keys/ring.tpm.next removed. While the ring is locked keyd does it once it is unlocked and answers LOCKED. keyd never does it by itself (third review): a start that never came up - a try that hung - settles nothing, and the start after falls back on the first copy; a start booted by its file's name settles through `kernels good` too. Nothing is done when a copy for the next start was sealed at this start (`kernels try`): the first copy was sealed to it then. NO_SUCH if no TPM copy is kept; NOT_YET while keyd's start is still trying the TPM's copy; REFUSED with why if no TPM answers or the copy cannot be sealed (PCR 9 zero, or not measured); LENGTH, BAD_NAME as KernelUp. Answered Answer, its data "settled", or "unmeasured" if PCR 9 is zero (nothing done).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 43 |
| 1 | slot | u8 |
| 2 | kernel | bytes |

Handles, in order: answer.

## Leave (request 44)

Since version 16 (login-followups-1, K108). On a user's session channel only (Session's, Join's): this session is over. keyd answers OK, then closes that session channel - every copy of it, wherever a program sent one, stops working - and locks the ring if it was the user's last session (another session of theirs, at the PC or over SSH, keeps it unlocked: it locks when the last of them ends). What the log-in sends at a Log off and logind at an SSH session's end, so that the ring does not stay unlocked behind a copy handed elsewhere. REFUSED on any other channel. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 44 |

Handles, in order: answer.

## WaitUnlocked (request 24)

Since version 2 (K184). Answered Answer with OK once the ring is unlocked and, if `name` is not empty, a key is kept by that name - at once if that is so already. keyd keeps `answer` until then: what mnt waits on before it mounts a volume whose key is in the ring. On "keyring" `name` must be empty (REFUSED): which keys are kept is keyring.admin's to know.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 24 |
| 1 | name | text8 |

Handles, in order: answer.

## Answer (a reply)

What a request is answered: its status, and what it asked for.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | data | bytes |

