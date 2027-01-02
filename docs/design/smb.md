# An SMB 3.1.1 client (smb-1, K302): the design

*Written on MaK-WSL, 2027-01-01, before any code (branch `smb-1`). The user's assignment: TheJat-WSL's mail 692, section 3. Revised after the first independent review (below, "Reviews").*

## What it is for

Windows PCs, NAS boxes and Linux servers running Samba share folders over SMB. A TheTaaJ machine should open those shares as files: `ls /mnt/smb/nas/photos`, `cp`, the Files app, anything that reads and writes files. It should do so without making the machine easier to attack than it is today.

## The decision: our own client in Rust, not libsmb2

**Our own client, in a new `smb` crate (`no_std` + `alloc`), strictly parsed.** This is what 692 prefers for security. It is not much bigger work, because most of it already exists here.

| | libsmb2 (LGPL 2.1, C) | our own (Rust) |
|---|---|---|
| **Licence** | LGPL 2.1. Every TheTaaJ program is static, so shipping it means shipping our objects for relinking, as with Qt (ports/). A second such obligation. | Ours (TheTaaJ's licence). |
| **Attack surface** | About 25,000 lines of C parsing what a hostile server sends: PDUs, DCE/RPC, NTLM, and Kerberos if built with krb5. Memory-unsafe: a parsing bug can be code execution in whatever holds the socket and the password. | About 3,000 lines of Rust with `forbid(unsafe_code)`. Every reply goes through one bounds-checked reader. A bug is a refused reply or, at worst, a panic that ends the service (init restarts it). |
| **Crypto** | Its own MD4, MD5, HMAC, AES-CMAC and AES-CCM/GCM in C, or OpenSSL/GnuTLS, which we don't have. Neither is our `crypto` crate (K176-K180). | `crypto`'s SHA-512, HMAC-SHA256 and AES-GCM: the `Chosen` suite's algorithms, ours since K180.<br>**Two exceptions, said here:**<br>- AES-CMAC (`crypto::cmac`), which `Chosen` does not list. wifi and bluetooth use it the same way. It is needed only for a server that offers no AES-GMAC signing (Windows 10 and Samba before 4.15).<br>- MD4, MD5 and HMAC-MD5 (`crypto::legacy`), without which NTLMv2 can't be done. MD5 is added there, with RFC 1321's and RFC 2202's vectors. |
| **Fit with capabilities** | It wants POSIX sockets, `poll` and `getaddrinfo`, through libc. | It takes a `Link` trait. The service gives it `taaj::net`'s TCP stream with a deadline on every read and write. The host tests give it a scripted hostile server, and a real Samba. |
| **Features** | More: DCE/RPC share listing, Kerberos, multi-credit, compounds. | Only what 692 asks for. Share listing is Not done. |

What is given up is Kerberos, which libsmb2 would bring only if built with krb5 (we have no krb5). It is Not done either way.

## The threat model

**Protected:**
1. **The machine, from a hostile or compromised server, or anyone on the path to it:** every byte that comes back is parsed strictly and capped (below). Nothing a server says can make the service read or write outside a buffer, allocate without bound, or wait past a deadline. It also can't make another program on this machine follow a link to a local file: the share never shows a symbolic link (below). The worst a server can do is refuse, give wrong file contents (it owns them), or be slow until the deadline.
2. **The password, on this machine:**
   - It is never an argument (the shell logs its lines).
   - It is never written in the clear by us.
   - `smbfs` holds it only while a session is being set up, then wipes it.

   The user's own choices can still expose it:
   - typing it with `shown` puts it on the screen, and so in the system log (as `wifi join ... shown` does, until J85's termios can hide it);
   - `< FILE` reads it from a file the user made.
3. **The traffic, from anyone on the network:**
   - **By default every message after the session is set up is encrypted** (AES-128-GCM or AES-256-GCM, the transform's tag its integrity). A server that can't encrypt is refused, unless the mount says `sign-only`.
   - `sign-only` admits a server that offers no cipher at all (NEGOTIATE's cipher 0). A server that offers one is encrypted with it whatever the mount says, so `sign-only` never turns encryption off. Every unencrypted message is signed (AES-GMAC, or AES-CMAC), and an unsigned or badly signed reply is refused.
   - A man in the middle can't downgrade the dialect, the cipher or the signing algorithm. SMB 3.1.1's pre-authentication integrity hash covers the negotiation and the session setup, and the keys are derived from it. We offer only 3.1.1.
4. **Other users on this machine:** a share an administrator mounts is not given to ordinary users. Only administrators' sessions are given the `smb` names (below).

**Not protected (said in the user's documentation):**
- **Offline guessing of the password.** Anyone who sees the session setup can guess the password offline from the NTLMv2 exchange:
  - a passive eavesdropper, the server itself, or an impostor answering for the server's name;
  - the exchange also shows the user and domain names.

  And anyone who learns the password or its NT hash later can derive every session key from a recording, and decrypt what was recorded: NTLM has no forward secrecy. Use a strong password, or a password for this share alone. Kerberos (Not done) would not hand out a guessable exchange.
- **NTLM relay.** An impostor can pass our AUTHENTICATE on, in real time, to another service of the real server (or of the domain) that doesn't require signing. We name the service we mean (MsvAvTargetName "cifs/SERVER") and send the MIC, so a server that checks them refuses the relay. One that doesn't may not.
- **A server impostor before the session exists.** NTLMv2 doesn't authenticate the server. An impostor that doesn't know the password can't derive the keys, so it can't sign the final SESSION_SETUP reply, and we refuse it. But it has seen an exchange to guess from (above).
- **Kept shares mounted with nobody watching** (step 2): at each start or unlock, an NTLMv2 exchange goes to whoever answers for the kept server's name (DNS, a hostile Wi-Fi). Auto-mounting is therefore opt-in per share (`keep auto`). A share kept without `auto` is mounted by `smb mount NAME`, with the password unsealed rather than typed.
- **Traffic analysis:** sizes and timing.
- **An administrator:** they can mount and read, as root can.

## What is supported (the protocol profile)

**Sent:**
- **Transport:** direct TCP (port 445 by default, or the one given). The NetBIOS session header is the 4-byte length, its first byte 0. No NetBIOS name service, and no port 139.
- **Dialect:** SMB 3.1.1 (0x0311) alone. Never SMB1: no SMB1 NEGOTIATE is sent, and an SMB1 reply is refused.
  - No 2.x or 3.0.x. Every server since Windows 10 and Samba 4.3 (2015) speaks 3.1.1, and a server that can't is ten years out of date. 692 allows 2.x only if 3 can't be had, so it is left out.
  - Leaving them out leaves no downgrade target. An older dialect would be a step of its own, with signing required (Not done).
- **NEGOTIATE:**
  - SecurityMode SIGNING_ENABLED|SIGNING_REQUIRED;
  - Capabilities: ENCRYPTION alone (no DFS, no leases, no multichannel). MS-SMB2 leaves encryption to the contexts in 3.1.1, but Samba answers no cipher to a client that does not set it (found by the host interop test);
  - a ClientGuid random per start of `smbfs`;
  - three contexts: PREAUTH_INTEGRITY (SHA-512, a 32-byte random salt), ENCRYPTION (AES-256-GCM, AES-128-GCM; no CCM), SIGNING (AES-GMAC, AES-CMAC).
- **CreditCharge 1 on every request;** one request at a time, no compounds. A read or write moves at most 64 KiB (the size one credit covers), and no more than the server's MaxRead/MaxWrite. No oplocks or leases are asked for (OplockLevel NONE), and no create contexts.
- **Authentication:** SPNEGO around NTLMSSP with NTLMv2.
  - **Flags sent:** UNICODE, REQUEST_TARGET, SIGN, NTLM, ALWAYS_SIGN, EXTENDED_SESSIONSECURITY, TARGET_INFO, VERSION, 128, 56. No KEY_EXCH: the exported session key is NTLMv2's session base key (MS-NLMP 3.4.5.1's KXKEY), so RC4 is never used. Samba takes this (the interop tests). Windows servers are not tested here: that claim is untested against Windows.
  - **LmChallengeResponse** is Z(24), as MS-NLMP 3.3.2 says when a timestamp is there; without one, too (no LMv2).
  - **Time:** the server's MsvAvTimestamp when it gave one, else our clock.
  - **The AV pairs sent back:** the server's, with MsvAvFlags' MIC bit set (its other bits kept), MsvAvTargetName "cifs/SERVER" (the server as typed), and MsvAvEOL. The MIC (HMAC-MD5 over the three messages) is in the AUTHENTICATE.
  - **Names:** the user as given (needed: no anonymous session). The domain as given (`domain NAME`), else empty: Samba and Windows then take the server's own accounts.
- **Keys (MS-SMB2 3.2.5.3.1):** SP800-108 counter mode, HMAC-SHA256, one block.
  - **The input:** i = 1 (32 bits big-endian), the label with its terminating NUL ("SMBSigningKey\0", "SMBC2SCipherKey\0", "SMBS2CCipherKey\0"), a 0x00 byte, the context (the session's pre-authentication hash, 64 bytes), and L (32 bits big-endian).
  - **The key:** Ki is NTLM's 16-byte session key.
  - **The lengths:** L = 128 for the signing key and for AES-128-GCM's two cipher keys. L = 256 for AES-256-GCM's two cipher keys alone (the signing key stays 128).
- **GCM nonces:** the 12-byte nonce for the transform is a 64-bit per-session counter, little-endian, then 4 zero bytes. It is never repeated: the session is dropped before the counter wraps. AES-GMAC signing's nonce is MS-SMB2's: the MessageId, then the role bit (and the cancel bit, never used).

**Accepted in the replies:**
- **NEGOTIATE:**
  - The dialect must be 0x0311 (else Unsupported), and SIGNING_ENABLED set.
  - The contexts are read from the offset given, 8-aligned, and each may come once:
    - PREAUTH_INTEGRITY is needed, and must name SHA-512 alone.
    - ENCRYPTION must have CipherCount exactly 1. Its Cipher must be one we offered, or 0 ("none"), which means no encryption: refused unless `sign-only`.
    - SIGNING must have a count of exactly 1 and name AES-GMAC or AES-CMAC. Without it, AES-CMAC (3.2.5.2).
  - Any other context type is refused: we sent no other, so a server may answer no other.
  - The security buffer may be empty. Otherwise it is SPNEGO's NegTokenInit, whose mechanism list must hold NTLMSSP among whatever else it holds.
- **The NTLM CHALLENGE (strict):**
  - It must be type 2, with UNICODE, EXTENDED_SESSIONSECURITY, TARGET_INFO, 128, and SIGN or ALWAYS_SIGN set. Flags we didn't ask for (KEY_EXCH, LM_KEY, DATAGRAM, ...) are dropped: we send our flags ANDed with the server's, and never act on another.
  - TargetInfo must lie inside the message and be at most 2 KiB. Its pairs (at most 32) must end in MsvAvEOL, each id may come once, and MsvAvFlags is exactly 4 bytes and MsvAvTimestamp exactly 8.
- **SPNEGO's NegTokenResp:**
  - It is read strictly: one-byte tags, definite lengths of at most 3 bytes, fields in order, each at most once.
  - A supportedMech that is not NTLMSSP is refused, and so is a negState of reject.
  - **The mechListMIC:** when the server sends one, it must be right (the NTLM signature with the server's signing key, sequence 0, over our mechTypes), or the session is refused. When it sends none, that is accepted: the final SESSION_SETUP reply's SMB signature, under keys made from the whole exchange's hash, already proves the exchange wasn't changed, and we offered one mechanism alone.
- **The pre-authentication hash (3.2.5.2, 3.2.5.3):**
  - The connection's hash starts at zero, then takes our NEGOTIATE request and its reply.
  - The session's starts from the connection's and takes each SESSION_SETUP request and each STATUS_MORE_PROCESSING_REQUIRED reply. It does not take the final SUCCESS reply: that reply is signed with the signing key derived from the hash before it.
  - **Its signature is checked before anything in it is read.** It must be signed; then its SessionFlags are read, and IS_GUEST or IS_NULL is refused (logged off).
- **Every other reply:**
  - **Frames:** at most 256 KiB (a 64 KiB read or listing and its headers, with room), its first byte 0.
  - **The header:** ProtocolId 0xFE 'SMB' (0xFF 'SMB' refused by name), StructureSize 64, SERVER_TO_REDIR set, NextCommand 0 and RELATED clear (we never send a compound). A compression transform (0xFC 'SMB') is refused: we never offered compression.
  - **An encrypted session:** every reply must come as a transform (0xFD 'SMB') with Flags 1, our SessionId, and OriginalMessageSize the length of what follows. Its GCM tag must be right. Its inner message's signature isn't checked (zero, and SIGNED clear: 3.2.5.1.3).
  - **A sign-only session:** every reply must be SIGNED, with a correct signature.
  - **Interim replies and notifications:**
    - **Interim replies** (STATUS_PENDING, ASYNC set) are never signature-checked. They change nothing but two bounded counters: at most 16 per request, and at most 64 credits taken from them.
    - **OPLOCK_BREAK notifications** (MessageId all ones) are never signature-checked either. We asked for no oplocks, so each one is counted and discarded, at most 16 per request.
    - Both are discarded before any other check could drop the session.
  - **Which reply:** its MessageId must be the one outstanding, else the session drops. Its Command must be the request's.
  - **The body, by (command, status):**
    - SUCCESS: that reply's StructureSize as MS-SMB2 fixes it, and every offset and length after the fixed part and inside the frame.
    - Any failure: the ERROR body (StructureSize 9), the status said.
    - STATUS_STOPPED_ON_SYMLINK and STATUS_PATH_NOT_COVERED (DFS): never followed. They are the request's answer (the file service says NotSupported), and the session goes on: one junction on a share is no reason to lose the mount.
  - **The data:** a READ's DataLength no more than asked for, a WRITE's Count no more than sent, a QUERY_DIRECTORY's output no longer than OutputBufferLength. Its entries must lie inside it, 8-aligned, and be linked forward only. No create contexts may come back (none were asked for).
  - **Credits:** the count is kept no higher than 512. A reply granting none when none are left fails the session cleanly (no spin).
- **Names:**
  - **What the server gives** is checked: UTF-16LE that decodes (no lone surrogate), at most 255 bytes once in UTF-8 (the file protocol's COMPONENT_MAX), no C0 control or DEL (no terminal escapes through `ls`), no '/', '\\' or ':', and not "." or ".." (those two are skipped in listings). A C1 control (U+0080-U+009F) or a bidirectional override or isolate is refused too. An entry with a name it refuses is left out of the listing, counted, and the count logged; the rest of the directory is shown.
  - **What we send** is checked the same way, a part at a time. ':' is refused, so alternate data streams can't be named. Wildcards (`*?<>"|`) are refused too: QUERY_DIRECTORY is only ever sent with "*".
  - **Numbers:** sizes over 2^63 are refused; times are only read (saturating).
  - **Caps:** a listing is capped at 65,536 entries and 16 MiB of replies.
- **The transport:**
  - Every **request** to smbfs has **8 s in all** (`Session::limit`), however many exchanges it takes (closing idle handles, a listing's QUERY_DIRECTORYs, a write's pieces): under the 10 s a client of the file protocol waits (ANSWER_WAIT), so the client hears "I/O error" rather than nothing, and the loop is never held longer. Each exchange also has 8 s of its own.
  - A mount whose exchanges took over 4 s three times in a row is marked down ("too slow").
  - The set-up (NEGOTIATE, two SESSION_SETUPs, TREE_CONNECT) has 30 s in all; the TCP connection before it is the network service's.
  - After a timeout, a broken connection, a forged or malformed frame, or the server ending the session (NETWORK_SESSION_EXPIRED, USER_SESSION_DELETED, NETWORK_NAME_DELETED - believed even unsigned, as servers send them, since the session is lost either way), the mount is down: its keys wiped and its connection closed. Every request to it then fails at once with an I/O error, until it is unmounted and mounted again. A request whose 8 s ran out before an exchange began is refused (TimedOut) without taking the session down: nothing is in flight.
  - A reply that is authentic (signed or sealed) but whose body is refused (a CREATE reply with a bad length, say) fails that request only: the session stays up. It came from the server the keys prove, so it is that server's answer, and it is not believed.
  - There is no automatic reconnect (Not done). A Windows server drops an idle session (15 minutes by default), and a suspend or hibernate breaks the connection. So a mount goes down then, and `smb list` says so. (With kept passwords, step 2 and Not done, `smb mount NAME` would unseal the password rather than ask for it.)

## The pieces

### 1. `smb/`: the crate (host-tested, fuzzed)

| Module | What |
|---|---|
| `wire` | The reader (every get bounds-checked), the header, each request's encoding and each reply's strict decoding, the transform header, the frame prefix. |
| `spnego` | NegTokenInit and NegTokenResp, nothing more of DER. |
| `ntlm` | The three NTLMSSP messages, NTOWFv2, NTLMv2's response, the MIC, the session base key, the NTLM signature. |
| `keys` | The pre-authentication hash, the KDF, signing (AES-GMAC, AES-CMAC), encryption (the transform). |
| `client` | The session over `Link` (send with a deadline, receive with a deadline, the clock, randomness): negotiate, authenticate, tree connect; then open, close, read, write, flush, list, rename, delete, truncate, set the write time, make a directory. |
| `name` | `\\server\share[\path]`, `//server/share[/path]` and `smb://[user@]server[:port]/share[/path]`, parsed strictly. A password in the URL (`user:password@`) is refused. |

It depends on `crypto` with `legacy` (MD4, MD5). `crypto::legacy`'s header now says it serves two protocols: MS-CHAPv2, and NTLMv2 inside SMB.

### 2. `smbfs`: the service

`smbfs` is a separate process. It is **started at boot** (`unless recovery`), not `when-asked`, because its names are in every administrator program's mounts (`with_mounts`): a name whose service isn't running would make each of those programs wait 10 s at its start (the review's first blocker). Until a share is mounted it holds nothing but its channels and `net`, and it opens no connection.

Its `.service` file:

```
unless recovery
swap no a mount's thread holds the share's password while its session is set up, and every mount holds its session's keys: a key in swap outlives the boot's key in a hibernate image (keyd's reason)
grant smb.in receive
grant smb.look.in receive
grant names send
grant smb.admin.in receive
uses net
serves smb smb.out send delegable
serves smb.look smb.look.out send delegable
serves smb.admin smb.admin.out send
```

(`user/services/smbfs.service` has it, with its comments.) `smb.out` and `smb.look.out` are in init's DELEGABLE_HANDLES beside `mnt.out`'s: the file channels a shell passes on.

- **init:** the pairs `smb.in`, `smb.look.in` and `smb.admin.in` are made as wlan's are (`keeper.pair`, the handle table), and `start smbfs` goes after `net` in init.conf.
- **Crashes:** init restarts it after a crash as any service (at most 5 times in 30 s). The mounts are gone then, and `smb list` is empty.
- **What it holds:** `net`, to make TCP connections. Step 2 adds `keyring.smb` and `/var/smb` alone: a directory opened and served to it confined (`Files::confined`), never the whole disk. No disk, no `init`, no other keyring channel.
- **What it serves:** the file protocol through `common/serve.rs`, as `mnt` does, on `smb` (read and write) and `smb.look` (read only).
  - The root lists the mounts' names (below), each of which lists its share, and under it are the share's files.
  - Only the shares' files can be changed. The root and the mount levels refuse every change (ReadOnly).
- **The admin channel:** the requests of `idl/smb.idl` on `smb.admin`, served on the same loop as an `Extra` channel (K109's way).
  - **A mount runs on a thread of its own** (connect, NEGOTIATE, two SESSION_SETUPs, TREE_CONNECT: up to about 40 s). The loop goes on serving files meanwhile. The thread leaves its result in a shared place and says so on a channel of the loop's own (the `Extra`'s second), as fs's unlock thread does; the loop then answers the request. `Extra::between` logs, once, each mount that went down in the requests just served.
  - File requests run on the loop itself, one at a time (the serve loop's way). Each is bounded by its 8 s in all and the "too slow" rule. Per-mount threads for file requests are Not done.
- **Where it is mounted:** `/mnt/smb`, a new line in `taaj::MOUNTS`: `("/mnt/smb", "smb", "smb.look")`. `Files` takes the deepest mount (files.rs `route`, `mount_of`), so `/mnt` stays `mnt`'s and `/mnt/smb` is ours. `ls /mnt` doesn't show `smb` (mnt doesn't know it). `ls /mnt/smb` does.
- **A mount's name (the directory under /mnt/smb):** `as NAME` if given, else the server as typed, IPv6's ':' made '-'. It is checked as a path part, and a second mount of the same name is refused. So the path is `/mnt/smb/NAME/SHARE`.

**The share's Store (`fileserver::Store`):**

| Method | What it does |
|---|---|
| `list` | The whole directory is read (capped, as above), sorted by name and without duplicates, then paged from `from`. It is kept 2 s for the next pages. |
| `stat` | CREATE with READ_ATTRIBUTES, then CLOSE. The CREATE reply carries the size, times and attributes. A fresh listing's entries answer without a round trip. `stat_all` is overridden, so one call is one CREATE. |
| `read` | The file is opened, and kept open in a small handle cache. Reads come through a read-ahead buffer of up to 64 KiB (one per mount), dropped on any write to it, and after 1 s (other clients may change the file). |
| `write` | FILE_OPEN_IF: it makes the file. The size it returns is max(the old EndOfFile, offset + count), the old size from the open's reply. APPEND (offset u64::MAX) writes at the size CREATE gave. That is not atomic with another client's writes, as NFS's isn't. |
| `truncate` | SET_INFO FileEndOfFileInformation on the file's cached handle to write (made if need be); the read-ahead and listing dropped. |
| `remove` | CREATE with DELETE, SET_INFO FileDispositionInformation (DeletePending 1), then CLOSE. Not FILE_DELETE_ON_CLOSE: a directory that is not empty is refused by the SET_INFO (NotEmpty), where a CLOSE would say nothing. |
| `rename` | SET_INFO FileRenameInformation with ReplaceIfExists (POSIX's rename). Only inside one share: across shares or mounts it is refused with CrossMount (EXDEV, so `mv` copies). |
| `make_directory` | CREATE with FILE_CREATE and FILE_DIRECTORY_FILE. |
| `touch` | SET_INFO FileBasicInformation, LastWriteTime now. |
| `time` | LastWriteTime as nanoseconds since 1970. |
| `stamp` | max(LastWriteTime, ChangeTime), in 100 ns units: it changes whenever the server's times do (see Stamps below for this service's own changes). |
| `sync` | FLUSH of the open handles, in one request's time across the shares. The serve loop calls it only to hold a commit, which smbfs never does (`holds_changes` is false): each WRITE is answered by the server before its request is, and a handle idle for 5 s is closed. |
| `streams` | No: STREAM_OUT and STREAM_IN are refused at the open with NotSupported, the file untouched. They are what libc's posix_spawn gives a C program as fd 0-2 on a file; they have no answers, so a write the server failed, or one cut short by time, would be lost with its writer told nothing, and a read cut short would look like the end of the file. The shell's redirects use requests and are not affected. |

Also:
- **Case:** `exact_names` is false (SMB folds case).
- **Links:** `read_link`, `find_link` and `symlink` stay at the Store's defaults (refused). The Store never says Symlink or Link, so a server can't point a client at a local file.
- **The handle cache:**
  - At most 16 handles, opened with share access READ|WRITE|DELETE.
  - Every handle at or under a path is closed before that path is removed or renamed.
  - A timer thread wakes the loop every 2 s, so a handle idle over 5 s is closed even when nothing more is asked (a Windows server holds others' deletes of an open file as delete-pending).
- **Stamps:** max(LastWriteTime, ChangeTime), or the time of this service's own last change to that path while smbfs still holds the file open and that time is later. The last keeps a stamp moving when a server holds LastWriteTime back while a handle is open, as Windows does. Once the handle is closed the server's times are the truth again: the stamp can then go back to them, which is still a change a cache sees.

### 3. `smb`: the command

```
smb mount //SERVER/SHARE [user NAME] [domain NAME] [port N] [as NAME] [sign-only] [shown]
smb mount smb://[NAME@]SERVER[:PORT]/SHARE ...          (the same)
smb mount '\\SERVER\SHARE' ...                          (the same)
smb unmount NAME
smb list               the mounts: name, server, share, user, cipher, signing, up or down (and why)
```

- **The password** is read from standard input (a line: `smb mount ... < FILE`), or typed at the keyboard with `shown`, exactly as `wifi join`. It is never an argument. The buffer it was read into is wiped, and it goes to the service in the request's `secret` field.
- **Waiting:** the command waits up to 60 s for a mount's answer, longer than the service's own worst case.
- **Its manifest:** `uses smb.admin`, nothing else.
- **Its exit codes:**
  - 0 done;
  - 1 failed;
  - 2 usage;
  - 3 the user or password refused;
  - 4 no such share, or nothing mounted by that name;
  - 5 the server can't do what is required: no 3.1.1, no encryption without `sign-only`, no NTLMv2, or only a guest session.

### 4. Kept passwords, sealed: step 2

`keyring.wifi` (k218-wifi-1) is the model:
- **The channel:** a sixth narrow keyring channel, `keyring.smb` (keyd's startup handle 11). It serves Open and Make of the system ring's `smb.*` sealing keys alone, such a key sealing and unsealing alone (keyd's general narrow filter, with the prefix `smb.`).
- **The list:** the kept shares (name, server, port, share, user, domain, flags, password, `auto`) are one record, sealed with `smb.kept`, in `/var/smb/kept`.
- **Where the calls run:** on a keeper thread, as `wifi_kept.rs` does, because keyd answers nothing while Argon2id runs. One WaitUnlocked stays open for "mounted once unlocked".
- **The admin requests:** `smb mount ... keep [auto]`, `smb kept`, `smb forget NAME`, and `smb mount NAME` for a kept one.
- **While the ring is locked:** a `keep` holds the password in `smbfs`'s memory until the ring is unlocked and it is written. It is said to the user.

Step 2 touches keyd, init and the keyring protocol, so it comes after the mount works. **It did not fit in smb-1: Not done.** Passwords are asked for at each mount.

### 5. Who is given what

- **`smb`, `smb.look` and `smb.admin`** are added to `session::ADMIN_ONLY`. An ordinary user's session (login.rs's USER_NAMES, logind's REMOTE_NAMES) is never given them, and the const assertions check it.
- **692's rule**, "a share isn't given to non-administrators unless they mount it themselves with their own credentials": its first half holds by construction. Its second half, a user's own `smbfs` in their session, is Not done. It needs a per-session service start.
- **`uses smb`** is added where a program's manifest has `uses mnt` (cat, cp, mv, rm, mkdir, wc, edit, fileman, ...), and **`uses smb from smb.look`** where it has `uses mnt from mnt.look` (ls, view, ...). The shell's `uses` gets `smb smb.look smb.admin`.
- **`servicefile`'s LOOKING and CHECKING stay as they are:** a program started only to look (view, Files' thumbnails) isn't given /mnt/smb. That is conservative, said, and can come later.
- **Recursive tools** (`du /`, `find /`, `cp -r /`) in an administrator's session now walk into mounted shares, as they walk into `/mnt`.

### 6. Discovery: the hook for mdns-1

mdns-1 (another lane, not on origin yet) will browse `_smb._tcp`. The hook:
- `smb browse` will ask mdnsd for `_smb._tcp` instances and print `NAME  HOST:PORT`, which `smb mount` takes.
- `smbfs` never discovers anything itself: it is given names or addresses, and resolves a name through `net` (DNS, `/etc/hosts`; `.local` through mdnsd later).

Not built until mdns-1 is on origin (Not done). Listing a server's shares (srvsvc over IPC$) is Not done: the user names the share, and `/mnt/smb/NAME` shows only the share mounted.

### 7. Files (the app)

- **This branch:** fileman's manifest gets `uses smb`, so a mounted share is browsed and opened in Files as any folder.
- **Later (Not done):** typing `smb://server/share` in Files' path bar to mount, with a password dialog.

## Failure cases

| What happens | What the user sees | What the service does |
|---|---|---|
| Server unreachable, refused | `smb: cannot connect to SERVER:PORT: ...` (exit 1) | nothing kept |
| No 3.1.1, or SMB1 only | `... does not speak SMB 3.1.1` (5) | connection closed |
| No encryption, no `sign-only` | `... offers no encryption (sign-only allows that)` (5) | logged off, closed |
| Wrong password or user | `... refused the user or password` (3) | password wiped; closed |
| Guest or anonymous session given | `... offered only a guest session` (5) | logged off, closed |
| No such share | `... has no share SHARE` (4) | logged off, closed |
| Bad signature or tag, bad reply | the request fails (EIO); `smb list` says down and why | connection closed, keys wiped |
| Server stops answering | the request fails after 8 s; later ones at once | down |
| Server answers, but slowly | three requests over 4 s in a row, then down | down ("too slow") |
| Server closes (killed, idle, a suspend) | the request fails at once | down |
| `smbfs` crashes | the mounts are gone; `smb list` is empty | init starts it again |
| A file request while a mount is being made | served as usual | the mount on its thread |

## Tests

1. **Host, the crate:**
   - The pre-authentication hash over the Open Specifications blog's published exchange ("SMB 3.1.1 Pre-authentication integrity in Windows 10", appendix A.1): every intermediate hash; the session key to the signing key; the final SESSION_SETUP reply's AES-CMAC signature.
   - The encryption blog's AES-128-GCM keys, with its WRITE and READ requests and replies encrypted and decrypted byte for byte.
   - The SMB 3.0 KDF example.
   - NTLMv2 against MS-NLMP 4.2.4's values: NTOWFv2, NTProofStr, the session base key.
   - MD5 (RFC 1321) and HMAC-MD5 (RFC 2202) in `crypto`.
2. **Host, fuzzing:**
   - Every decoder fed mutated valid replies and random bytes, deterministically seeded: no panic.
   - The client against a scripted server that lies: wrong MessageIds, compounds, offsets past the end, huge lengths, credit starvation, endless STATUS_PENDING, unsigned and badly signed replies, a plain reply in an encrypted session, a guest session, cipher 0, a bad mechListMIC.
3. **Host interop: the crate against a real Samba on this host** (smbd 4.23.6 from Ubuntu's .debs, unpacked under `~/opt/samba`, no root, on a high port). It runs in `cargo test` when `SMB_TEST_SERVER` is set:
   - negotiate, authenticate, list, read, write, rename, delete;
   - the cipher and signing algorithm Samba picks;
   - a wrong password refused;
   - `smb encrypt = required`.
4. **Boot test `smb64-test` (TheKernel's `kernel64/scripts/smb-test.sh`, Samba started by `tools/smb-server.sh`):** the same Samba, reached at 10.0.2.2 through QEMU's user network, a proxy between them:
   - `smb mount` (the password from a file put on the disk);
   - `ls`;
   - a 4 MiB file read and its SHA-256 checked;
   - a file written, then read on the host;
   - a rename and a delete, checked on the host;
   - the encrypted-only share;
   - a wrong password refused;
   - the server's connection cut mid-read: a clean error, and the service still answers;
   - a silent server (the proxy stops forwarding): the 8 s timeout, then an immediate error.
5. **The existing tests:** netescape64 and boot64 still pass, and `servicefile`'s `cargo test` for the manifests and the service file.

## Not done (planned)

- **A `fuzz/` target** (libFuzzer, K189): the decoders and the client are fuzzed in `cargo test` (seeded), not under libFuzzer.
- **A sign-only session against a real server:** Samba always offers encryption, so `sign-only` is tested only against the scripted server.
- **Kept passwords (step 2):** `keyring.smb`, `/var/smb/kept`, `keep [auto]`.
- **`ls /mnt` showing `smb`:** mnt's store does not know of the mount under it; `ls /mnt/smb` and every path under it work.
- **Programs started only to look** (`LOOKING`, `CHECKING`) are not given `smb`: their allow-lists are unchanged.
- **Kerberos:** NTLMv2 only.
- **SMB 2.x and 3.0.x.**
- **Interop with a Windows server:** no Windows here; the claims above about Windows are untested.
- **Share listing** (srvsvc), **browsing through mdns-1** (`smb browse`), and **`smb://` typed in Files**.
- **A user's own mounts** (a per-session `smbfs`).
- **Reconnect** after a dropped connection.
- **Per-mount threads for file requests** (one slow server holds the others up to 8 s per request, and at most three times).
- **Speed:** multi-credit reads and writes, compounds, leases.
- **Other transports and features:** DFS, multichannel, RDMA, QUIC.
- **Throughput against Linux's cifs client:** 692 asks for it; only if there is time.

## Reviews

**Design review 1 (independent reviewer, 2027-01-01):** 2 blockers, 21 should-fix items and 7 nits. All were taken into this revision:
- **Blocker 1:** a `when-asked` service in every admin program's mounts stalls each program 10 s. Now started at boot.
- **Blocker 2:** long network work on the serve loop. Mounts now run on a thread, the deadline is 8 s (under ANSWER_WAIT), and the "too slow" rule was added.
- **Should-fix and nits:**
  - the signature rule per case (encrypted, interim, oplock break);
  - the key lengths and labels;
  - cipher 0 and the exact counts;
  - the CHALLENGE's required flags;
  - the mechListMIC made one rule;
  - the pre-authentication hash's coverage, and the final reply checked first;
  - counter nonces;
  - bodies by status;
  - idle and suspend;
  - passive guessing and forward secrecy, NTLM relay, opt-in auto-mount;
  - the password's real exposures;
  - no `files` for `smbfs`, `/var/smb` confined in step 2;
  - no symbolic links shown;
  - names in UTF-8 bytes, C0 and DEL;
  - the Store's contract (order, stamp, APPEND, `stat_all`, `sync`, renames);
  - the handle cache's sharing and subtree closes;
  - the `swap` line's syntax;
  - init's pairs;
  - init does restart crashed services;
  - keyd's calls on a thread;
  - CMAC outside `Chosen`;
  - Windows untested;
  - the command's longer wait;
  - `sign-only`;
  - LOOKING;
  - recursive tools;
  - share listing.

**Review 2 (independent reviewer, the design and the code, 2027-01-01):** 5 blockers, 13 should-fix items and 8 nits. What was done about each:
- **Blockers:**
  - `/mnt/smb` was not in `taaj::MOUNTS`: added.
  - The `smb` command had no manifest, so it would be given nothing: `smb.manifest` (`uses smb.admin`) added.
  - The IDL's output was not generated yet: `make idl` run, and `idl-check` passes.
  - The boot test looked for the wrong text for the wrong password: fixed.
  - One file request could make many exchanges of 8 s each. Now a request has 8 s in all (`Session::limit`), and the set-up 30 s in all.
- **Should-fix:**
  - A symbolic link took the mount down: now it is only that request's answer.
  - A short write was reported whole: now the rest is written, and a write that takes nothing fails (Full).
  - A mount that went down kept its connection: `Link::close` now closes it.
  - The command waited 60 s, less than a mount could take: now 100 s.
  - Idle handles stayed open with nothing asked: a timer thread now wakes the loop every 2 s.
  - Names: a refused name no longer fails its directory; it is left out and counted. Body errors in an authentic reply now fail only that request (said above).
  - An expired or deleted session now takes the mount down.
  - A guest's unsigned final reply now says "guest", not "forged".
  - The password: the serve loop already wipes an Extra message after it is served (serve.rs); the reviewer's point was a thread that could not start, and `Asked` now wipes on drop.
  - A boot test without smbd said it passed: it now says SKIPPED, finds smbd's early end at once, and its last check takes only the output line.
  - The fuzz target and a sign-only interop test: moved to Not done.
  - `smb/.gitignore` added.
  - Stamps: this service's own changes now move them.
- **Nits:**
  - C1 controls and bidi overrides refused in names;
  - NEGOTIATE_128 required;
  - the user name uppercased one unit to one unit;
  - a server or share given to `Mount` must parse back as itself;
  - QUERY_DIRECTORY's buffer within MaxTransactSize;
  - `touch` without a clock refused;
  - the `legacy` feature's comment;
  - the design's wording (times, links, read-ahead, truncate).
  - Not done: the NTLM locals' wiping beyond the session key's.

**Code review 3 (independent reviewer, the committed branch, 2027-01-01):** 1 blocker, 6 should-fix items, 8 nits.
- **Blocker:** the boot test looked for the proxies' words in the machine's log; they are in the proxies' own logs. Fixed, and the quiet proxy is checked too.
- **Should-fix:**
  - The serve loop held a changing request's answer while it served up to 32 others (`holds_changes`'s default): smbfs says false now.
  - Each Store call had its own 8 s: now one budget per client request, set at its first call and cleared in `between`.
  - A budget spent before an exchange began took the mount down: now TimedOut, the session up.
  - Stamps with this service's own time could hide other clients' changes: now kept only while smbfs holds the file open and while later than the server's.
  - The boot test did not check the listings, the second `smb list` or the last `ls /mnt/smb`: it does now.
  - Unit tests for the new rules (symbolic links, the session ended, the budget, the link closed, names left out): `what_ends_a_session_and_what_does_not`. A sign-only session against a real server stays Not done (Samba always encrypts).
- **Nits:**
  - A sync PENDING reply is refused.
  - An unsigned "session deleted" takes the mount down with that reason.
  - The handle cache compares paths without ASCII case.
  - `sync` has one budget across shares.
  - The design's leftovers (the timer line, the refused-body paragraph, kept passwords) are fixed.
  - Not done: APPEND writes at the size last known to this service, so another client's appends in between can be overwritten (MS-SMB2's offset of all ones was not used); the skip of a test without smbd shows as SKIPPED in its output only.

**Code review 4 (independent reviewer, the fixes above, 2027-01-01):** 0 blockers, 4 should-fix items, 7 nits.
- **Should-fix:**
  - A turn's input-stream reads set the budget, and the next request inherited what was left: the serve loop now calls `Extra::request` as each piece of work begins (a request on a channel, a turn of input streams, a ring's turn - its answers all go after it, so it shares one budget), and smbfs clears the budgets there.
  - An exchange begun with a few ms of budget left timed out half-way and took the session down: none is begun with under 500 ms left (`EXCHANGE_MIN_MS`). One cut short by the budget still takes the session down, its reply owed (Not done: reading and dropping an owed reply).
  - A CLOSE refused for time left the handle open on the server: kept in `unclosed` (at most 64; past that, said in the log) and closed at the next timer tick, never out of a client's request's time.
  - The timer gave each share 8 s: now one request's time split across the shares it visits.
- **Nits:** the unsigned "session deleted" and the sync PENDING have their own tests; the boot test's first listing is bounded to its own `ls` and checks `gone.txt`; the read-ahead and `touched` fold case too; `sync` is never called (said in the Store table); the `touched` after a rename is dropped (the handles on it are let go); the module comment says one budget per request. The kernel commit 138ab7b7's message claims a change (smbd's early end seen, SKIPPED) that was in e658499e: noted, not rewritten.

**Code review 5 (independent reviewer, the fixes above, 2027-01-01):** 1 blocker, 2 should-fix items, 5 nits, all fixed: a test pattern that did not compile; each ring request given its own 8 s while the ring's answers all go after its turn (now one budget per turn); owed CLOSEs paid from clients' requests (now the timer's only); `between`'s doc moved back; the timer's split checked at compile time against `EXCHANGE_MIN_MS` (16 mounts at most); an overflow of `unclosed` logged; `unclosed` cleared when a mount goes down; a constant moved.

**Code review 6 (independent reviewer, the fixes above, 2027-01-01):** 0 blockers, 3 should-fix items, 5 nits, all fixed:
- A piece of work touching several mounts gave each its own 8 s: `Shares` now keeps one end (`piece_end`) for the piece, and each mount is limited to what is left of it.
- The timer split 8 s evenly, as little as 500 ms a mount: now one 8 s end for the pass, the first mount moving on each tick; a mount reached with under 500 ms left is refused before any exchange and stays up. `sync` does the same.
- A turn of streams shared one budget, so a stream on a slow server could spend the others' and have them closed (a read cut short, a write lost) by a refusal for time: each output and input stream's turn is now its own piece (`Extra::request` before each), and the request or ring requests after `empty_outputs` get their own.
- Nits: the constant assertion (moot now), out-of-date comments, the sync PENDING test asserts the session down, and the budget's edge (exactly 500 ms left) is tested.

**Code review 7 (independent reviewer, the fixes above, 2027-01-01):** 0 blockers, 2 should-fix items: each stream's turn had its own 8 s, so many streams on slow mounts could hold the loop past 10 s; and a stream that ran out of time mid-turn was closed - a read ended early, a write's gathered bytes dropped, the writer told nothing (the stream protocol has no answers). Both fixed by serving no streams: a new `Store::streams` (default yes, so no other service changes; the fileserver test `a_store_without_streams_refuses_them_at_the_open`), which smbfs answers no. STREAM_OUT and STREAM_IN on a share are refused at the open (NotSupported, nothing made or emptied). The per-stream `Extra::request` calls were taken out again with them. It found every earlier fix in place and no compile, borrow or lifetime error.

**Code review 8 (independent reviewer, the fix above, 2027-01-01):** 1 blocker, 2 should-fix items, 6 nits, all fixed:
- **Blocker:** the shell's redirects are not streams (they use requests); streams are libc posix_spawn's fd 0-2 on a file. The boot test now checks that a shell redirect *writes* its file on the share; the docs say what is refused.
- posix_spawn with O_RDONLY|O_CREAT made the file before the stream was refused: it now asks for the stream first and makes the file only on NotFound.
- The behaviour change (a C program spawned with a share's file as fd 0-2 fails) is written in the journal's Not done 15.
- Nits: no stat for a stream that is refused anyway; `Marked` and mnt's `Later` pass `streams` on; the hook's doc; `piece_end` cleared in `between` too; a write that fails part-way moves the size and stamp for what did land; the table's blank line.

**Code review 9 (independent reviewer, the fixes above, 2027-01-01):** clean.
