# The SSH server's protocol, in the `ssh` crate (sshd-1, K185)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-17. On `rows-true-4`. Kernel unchanged. M4's manual test begins "`ssh` in from the host": this is the first step, the protocol, with the program on TheTaaJ after it. Told to MaK-WSL first (mailbox 240): the pty and the shell, when they come, are its terminal's.*

## What it is

**`ssh::Server` (ssh/src/server.rs):** the server's side of what the client speaks. It works as bytes in and bytes out, as the client does: no sockets, clock or randomness of its own. Whoever uses it gives it:
- the host key and 32 random bytes;
- what the client sent.

It sends what it has, and answers the server's questions.

**The crate decides nothing about who may do what.** It stops and asks:

- **`Question::Login { user, key, signed }`:** may this user log in with this key? The question is asked twice:
  - first when the client only asks whether a key would do (the answer then is PK_OK);
  - again once the client has signed with that key.

  The signature is checked before the second question, over the session id and the request (RFC 4252 7). A bad signature is refused without asking.
- **`Question::Run { command }`:** run this for the user who logged in?

Until a question is answered, nothing more of what came is read. That's the client's own pattern: `host_key`, then `trust_host_key`.

**What it speaks, the client's set from the other side:**
- **Key exchange:** mlkem768x25519-sha256, curve25519-sha256 (and its libssh name). The client's order of preference wins (RFC 4253 7.1): `kex::negotiate_server`, beside the client's `negotiate`, the same lists read once (`Lists`, `agree`).
- **The strict key exchange:** the server's marker in its KEXINIT. Sequence numbers reset at each NEWKEYS, and anything stray before a strict KEXINIT ends the connection.
- **Ciphers:** chacha20-poly1305 and aes256-gcm. Host key: ssh-ed25519.
- **The server's share** (`kex::server_share`): ML-KEM-768's encapsulation to the client's key, and X25519. A key that isn't one, or a share of the wrong length, is BadShare.
- **A new exchange whenever the client asks:**
  - our KEXINIT goes out with a new cookie, and strictness stays the first exchange's;
  - H is signed with the same host key, and the keys come from the first session id;
  - what we have to send waits until our NEWKEYS.
- **Authentication:**
  - publickey with ssh-ed25519; "none" and every other method get FAILURE "publickey".
  - **The sixth refused attempt ends it** (OpenSSH's MaxAuthTries). "none" doesn't count.
  - **The user may not change** between attempts (as OpenSSH).
  - Any service other than ssh-userauth and ssh-connection ends it.
- **One session channel, and only `exec`:**
  - env, pty-req, shell, subsystem and a second exec get FAILURE;
  - other channel types and a second session get OPEN_FAILURE;
  - global requests get REQUEST_FAILURE.
- **The command's side:** input from `take_input`, which gives the client its window back; `input_closed` after EOF; output to `write` and `write_error`; `exit(status)`. EOF, the exit status and the close follow the last of the output. A refused command closes the channel too, since a client that wanted no reply would otherwise wait. A client's DISCONNECT ends it without an error.

**`AHEAD`: no more than 64 KiB of the command's output is sealed before the caller takes it.**
- The first version sealed the client's whole window at once, 2 MiB from OpenSSH. Against OpenSSH's client with `RekeyLimit=64K`, its answer to the client's KEXINIT came about 2 MB late. Only 1-2 new exchanges happened in 3 MB, and every one logged "rekeying in progress" for a long time; the client's -vv log showed it.
- Now the rest waits unsealed. None of it is sealed during an exchange; it goes in the new keys. The same run had 24 exchanges.
- **For the program on TheTaaJ:** call `take_output` again once its bytes are sent, and read what came in between.

`server::describe` words the errors from the server's side; lib.rs's `describe` speaks of "the server". Two errors are new: `TooManyAttempts` and `ServiceRefused`. Reader gained `position`.

## Not done (next steps)

- **The program on TheTaaJ (`sshd`).** It will:
  - listen; take the host key from a file or from keyd;
  - decide who may log in with which key: ~/.ssh/authorized_keys and the users of K108;
  - start the command as that user, with pipes;
  - feed the server's take_input/write/exit.

  Starting programs as another user and their pipes touch init and the shell's side (MaK-WSL's), so it comes after asking.
- **pty-req and shell** (an interactive login): with MaK-WSL's terminal.
- **Asking for a new exchange from the server's side;** password and keyboard-interactive; subsystems (sftp); forwarding; more than one channel.
- **Host keys and users' keys kept in keyd** (K185's "keys from the key service").

## Testing note

- **The crate's: 51, all passing, also with `--features audited`.** 22 are new in server/tests.rs and one in kex.rs.
  - **One message at a time,** over plain packets on a server set past the exchange:
    - a signed key, then let in;
    - a key asked about (PK_OK), then signed;
    - bad signatures refused without asking: another key's, another session's, a blob of another type, a byte more;
    - other methods and key types; the sixth refusal; "none" not counted;
    - the user and service fixed; nothing before authentication;
    - one session only; exec once and the rest refused; a refused command closing the channel;
    - output in the window, then EOF, status and close; the window's overflow;
    - input given back, too much input, data after EOF; the client closing first;
    - global requests; DISCONNECT; an unknown kind answered UNIMPLEMENTED;
    - stray messages before a strict KEXINIT and inside a strict exchange; bad version lines;
    - `AHEAD`.
  - **A new exchange done by hand as a client would**, strict and not:
    - our KEXINIT; the output and a window adjustment held;
    - the reply's signature checked; the keys derived from the first session id;
    - the held packets opened in the new keys at the right sequence number (0 under strict, 12 otherwise);
    - the client's packets taken in its new keys.
  - **Our client against our server in memory:** a command's output, errors and status; 6 MiB out and 2 MiB in through both windows; a key refused; a command refused; a client whose signature isn't its key's. With the audited suite on either side as well.
  - kex.rs: the server chooses in the client's order; the server's own marker from a client means nothing; our two KEXINITs agree with each other, strict both ways.
- **OpenSSH 10.2p1's `ssh` against our server** (tests/openssh_server.rs): the server runs in a thread on a free port, with keys from ssh-keygen. The client checks the host key against a known_hosts holding the server's line (`StrictHostKeyChecking=yes`). With our suite and with the audited one, passed:
  - **all three methods with both ciphers;**
  - **an error line and status 7**, as the client shows them;
  - **3 000 000 bytes with `RekeyLimit=64K`**, every byte in place, through 10 or more new exchanges the client asked for (24 in one run);
  - **5 MB of input** echoed back whole;
  - **a key not let in:** "Permission denied (publickey)", status 255;
  - **a host key not the known one:** the client refuses it.

  The server's accept has a deadline, so a client that never comes fails the test and can't hang it. `SSHD1_VERBOSE=1` runs the client with -vv, which is how the late KEXINIT was found.
- **18 mutations, all caught by the crate's own tests:**
  - the signature not checked; the session id not in what is signed;
  - either direction's sequence number not reset;
  - a stray message let through; the user allowed to change;
  - one try more; "none" counted;
  - nothing held during an exchange; a new session id each exchange; strictness from a later KEXINIT;
  - no `AHEAD`; the window not checked; the exit before the output;
  - the server's order chosen; the two directions' keys swapped;
  - a second session allowed; a refused command left open.
- **Fuzzing:** the ssh target now feeds a server from the first byte, and after a good version line. That covers the client's KEXINIT and its share, including an ML-KEM key of its choosing. Seeded with OpenSSH's client's first 1610 bytes. `tools/fuzz.sh run 600 ssh` (FUZZ_JOBS=2): 600 s, coverage 1375, a corpus of 608, no crashes.
