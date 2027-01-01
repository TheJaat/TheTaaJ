/* The `login` protocol, version 1. Logging in from another machine (K185 step 4, logind-1; docs/design/k185-terminal-and-login.md, sections 4 and 5). logind serves "login.remote", given by init to the machine's sshd only: sshd carries the bytes and logind decides who a connection may start a session for. A session is started only with a proof - the bytes the client signed (RFC 4252 7: the session id, then the request up to its signature) and the signature, which logind checks again itself - by a key in the user's list, etc/ssh/authorized/NAME, and only once per session id. Every request is answered Answer. Statuses: 0 OK (started, or for Check: the key would do), 1 REFUSED (no such user, the key not listed, the proof not good or used before, an administrator while that is off, no user ever made, as many sessions as may be: which of these is logind's log's, never told), 2 LOCKED (the user's files are locked and there is no terminal to ask their password on: step 6), 3 BAD (not a request of this protocol, or its fields out of bounds), 4 FAILED (the session could not be made: its names, its home or its start; logind's log says which). On a started session's `session` channel logind sends Ended once, when the session's program has ended; sshd closing its end ends the session - a command at once, a shell after its hang-up.
 * Written by tools/idl from idl/login.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_LOGIN_H
#define TAAJ_PROTOCOL_LOGIN_H

#include <taaj/wire.h>

#define LOGIN_VERSION 1
#define LOGIN_OP_VERSION 0
#define LOGIN_OP_CHECK 1
#define LOGIN_OP_SHELL 2
#define LOGIN_OP_EXEC 3

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t login_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Would `key` (an Ed25519 public key, 32 bytes, or an ECDSA P-256 point in SEC 1's uncompressed form, 65 bytes: ssh-ecdsa-1) let `user` in? For the client's question before it signs (USERAUTH_PK_OK). Answered Answer: OK or REFUSED. Limited per name in a minute (users::remote::CHECKS_PER_MINUTE): more are refused. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t login_check_encode(unsigned char *out, size_t room, const void *user, size_t user_length, const void *key, size_t key_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_text8(out, room, &at, user, user_length))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, key, key_length))
        return 0;
    return at;
}

/* `user`'s shell on a terminal: `keys` is its standard input (receive), `screen` its standard output (send) - the pty's shell ends - with TERM `term`. `peer` is the client's address, for logind's log. `proof` (the bytes the client signed) and `signature` (64 bytes: Ed25519's, or ECDSA's r || s over SHA-256 for a P-256 `key`) are the proof, by `key` (32 or 65 bytes, as Check's). Answered Answer; the handles are taken whatever it answers. Handles: answer, keys, screen, session. Its length, or 0 if it does not fit. */
static inline size_t login_shell_encode(unsigned char *out, size_t room, const void *user, size_t user_length, const void *peer, size_t peer_length, const void *key, size_t key_length, const void *signature, size_t signature_length, const void *proof, size_t proof_length, const void *term, size_t term_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_text8(out, room, &at, user, user_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, peer, peer_length))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, key, key_length))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, signature, signature_length))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, proof, proof_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, term, term_length))
        return 0;
    return at;
}

/* `user`'s `command` (`sh -c COMMAND`), with `input` (receive), `output` and `errors` (send) as its standard streams, and no terminal. The rest as Shell. Answered Answer; the handles are taken whatever it answers. Handles: answer, input, output, errors, session. Its length, or 0 if it does not fit. */
static inline size_t login_exec_encode(unsigned char *out, size_t room, const void *user, size_t user_length, const void *peer, size_t peer_length, const void *key, size_t key_length, const void *signature, size_t signature_length, const void *proof, size_t proof_length, const void *command, size_t command_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_text8(out, room, &at, user, user_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, peer, peer_length))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, key, key_length))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, signature, signature_length))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, proof, proof_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, command, command_length))
        return 0;
    return at;
}

/* What every request is answered. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t login_answer_encode(unsigned char *out, size_t room, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

/* On a session's channel, once: its program ended, with this status (0-255 as the program gave it; a signal or a fault as the kernel's code, which sshd sends the client as 255). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t login_ended_encode(unsigned char *out, size_t room, int64_t status)
{
    size_t at = 0;
    if (!taaj_put_i64(out, room, &at, status))
        return 0;
    return at;
}

#endif
