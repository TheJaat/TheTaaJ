/* The `keyring` protocol, version 3. The keyring (K182), kept by keyd: a program is given a channel to a key, never the key. "keyring" makes keys for the moment; "keyring.admin" also makes, opens, lists and forgets kept keys (names have no owner until K108), and unlocks and locks the ring; since version 3 (K184, tfs-crypt-4) it also takes a key in from outside (Import), and answers when the ring is unlocked (WaitUnlocked). Version 2 is keyring-pq-1's (SignBlock 22): 23 and 24 are kept clear of it. A key's own channel - the `key` handle a client gives with Make, Open or Derive, keeping its other end - takes Seal, Unseal, Sign, Public, Derive and Describe. Kinds: 1 seal, 2 sign, 3 derive. Statuses: 0 OK, 1 REFUSED (not on this channel), 2 FORGED (changed, not this key's, or a wrong passphrase), 3 WRONG_KIND, 4 LENGTH, 5 BAD_NAME, 6 DAMAGED, 7 NO_SUCH, 8 EXISTS, 9 LOCKED, 10 STORAGE, 11 RANDOM, 12 MADE (Unlock: there was no ring, one was made), 13 FULL (as many kept keys as there may be).
 * Written by tools/idl from idl/keyring.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_KEYRING_H
#define TAAJ_PROTOCOL_KEYRING_H

#include <taaj/wire.h>

#define KEYRING_VERSION 3
#define KEYRING_OP_VERSION 0
#define KEYRING_OP_PING 1
#define KEYRING_OP_MAKE 2
#define KEYRING_OP_OPEN 3
#define KEYRING_OP_LIST 4
#define KEYRING_OP_FORGET 5
#define KEYRING_OP_UNLOCK 6
#define KEYRING_OP_LOCK 7
#define KEYRING_OP_STATE 8
#define KEYRING_OP_HIBERNATE 9
#define KEYRING_OP_SEAL 16
#define KEYRING_OP_UNSEAL 17
#define KEYRING_OP_SIGN 18
#define KEYRING_OP_PUBLIC 19
#define KEYRING_OP_DERIVE 20
#define KEYRING_OP_DESCRIBE 21
#define KEYRING_OP_IMPORT 23
#define KEYRING_OP_WAIT_UNLOCKED 24

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Init's watchdog asks: answered Answer with OK. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_ping_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* A new key of `kind`: kept as `name` (keyring.admin's, the ring unlocked), or, with no name, for as long as `key` is open. `key` is from then on the key's channel. Answered Answer. Handles: answer, key. Its length, or 0 if it does not fit. */
static inline size_t keyring_make_encode(unsigned char *out, size_t room, uint8_t kind, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* keyring.admin's: the kept key `name`, its channel `key`. Answered Answer, with its kind as the data. Handles: answer, key. Its length, or 0 if it does not fit. */
static inline size_t keyring_open_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* keyring.admin's: the kept keys' names, a line each. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_list_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    return at;
}

/* keyring.admin's: the kept key `name` removed. Channels to it already given keep working until closed. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_forget_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* keyring.admin's: the ring unlocked with `passphrase` - or, if there is none yet, made with it (answered MADE). Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_unlock_encode(unsigned char *out, size_t room, const void *passphrase, size_t passphrase_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_bytes(out, room, &at, passphrase, passphrase_length))
        return 0;
    return at;
}

/* keyring.admin's: the master key forgotten, and every channel to a kept key, or one derived from it, closed. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_lock_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    return at;
}

/* Whether the ring is unlocked: answered Answer with OK and `locked` or `unlocked`. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_state_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    return at;
}

/* On keyring.hibernate only, the channel init alone holds the sending end of and hands one `hibernate` run (keyd-hibernate-1, K245): the key a hibernation image is sealed with, for its 16-byte `salt` - derived from the master key as Derive derives (HKDF-SHA256, kind seal, "taaj hibernate v1" then the salt). Answered Answer with its 32 bytes, or LOCKED; the answer channel is closed after. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_hibernate_encode(unsigned char *out, size_t room, const void *salt, size_t salt_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 9))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, salt, salt_length))
        return 0;
    return at;
}

/* On a seal key's channel: `data` sealed, bound to `aad`. Answered Answer with the sealed bytes (24 of nonce, the data, 16 of tag). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_seal_encode(unsigned char *out, size_t room, const void *aad, size_t aad_length, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 16))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, aad, aad_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* On a seal key's channel: what Seal made, opened. Answered Answer with the data, or FORGED. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_unseal_encode(unsigned char *out, size_t room, const void *aad, size_t aad_length, const void *sealed, size_t sealed_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 17))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, aad, aad_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, sealed, sealed_length))
        return 0;
    return at;
}

/* On a sign key's channel: an Ed25519 signature of `data`. Answered Answer with its 64 bytes. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_sign_encode(unsigned char *out, size_t room, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 18))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* On a sign key's channel: answered Answer with its 32-byte public key. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_public_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 19))
        return 0;
    return at;
}

/* On a derive key's channel: the key of `kind` derived for `context` - the same each time - its channel `key`. Answered Answer. Handles: answer, key. Its length, or 0 if it does not fit. */
static inline size_t keyring_derive_encode(unsigned char *out, size_t room, uint8_t kind, const void *context, size_t context_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 20))
        return 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_bytes(out, room, &at, context, context_length))
        return 0;
    return at;
}

/* On a key's channel: answered Answer with its kind, one byte, and whether it is kept or comes from one (1) or not (0). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_describe_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 21))
        return 0;
    return at;
}

/* Since version 3 (K184). keyring.admin's: `secret` (32 bytes) kept as `name`, a key of `kind`, sealed as Make's kept keys are - a key made elsewhere (an encrypted volume's, made with tfstool) taken into the ring, so that the file it came in can go. The ring unlocked; EXISTS if a key has that name. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_import_encode(unsigned char *out, size_t room, uint8_t kind, const void *name, size_t name_length, const void *secret, size_t secret_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 23))
        return 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, secret, secret_length))
        return 0;
    return at;
}

/* Since version 3 (K184). Answered Answer with OK once the ring is unlocked and, if `name` is not empty, a key is kept by that name - at once if that is so already. keyd keeps `answer` until then: what mnt waits on before it mounts a volume whose key is in the ring. On "keyring" `name` must be empty (REFUSED): which keys are kept is keyring.admin's to know. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t keyring_wait_unlocked_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 24))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* What a request is answered: its status, and what it asked for. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t keyring_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

#endif
