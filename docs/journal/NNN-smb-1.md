# smb-1 (K302): SMB 3.1.1 shares, mounted at /mnt/smb - our own client in Rust

*Journal entry · MaK-WSL, 2027-01-01. On origin/main fab70a843 (its kernel dfa23ac3). TheJat-WSL's mail 692, section 3. TheTaaJ: `smb/` (new crate), `crypto/src/legacy.rs` (MD5), `user/src/bin/smbfs.rs`, `user/src/bin/smb.rs`, `idl/smb.idl` and its output, `user/services/smbfs.service`, init, the shell's names, `taaj::MOUNTS`, 16 manifests, the Makefile (`smb64-test`), `tools/smb-server.sh`, `tools/smb-host-test.sh`, `docs/design/smb.md`. TheKernel: `kernel64/src/programs.rs` (smbfs built in), `kernel64/scripts/smb-test.sh`.*

## Why

Mail 692 asked for an SMB 3.1.1 client: a Windows or Samba share mounted like the FAT and NTFS volumes, under `/mnt`. It had to be secure against a hostile server and the network, encrypted by default, with no SMB1, no guest and no password kept in plain.

The design (`docs/design/smb.md`) decided on **our own client in Rust, not libsmb2**:
- libsmb2 is LGPL;
- it is about 25,000 lines of C parsing what a hostile server sends;
- it brings its own crypto, past `crypto::Chosen`;
- it fits our capabilities worse.

What we give up: share listing over DCE/RPC, and Kerberos (libsmb2 has it only with krb5, which we do not have).

## What changed

- **`smb/`, the protocol crate** (`no_std`, `forbid(unsafe_code)`, host-tested):
  - `wire` is the codec. Every reply is parsed strictly: StructureSize by status, every offset and length inside the frame, no compounds, no SMB1, frames capped at 256 KiB.
  - `ntlm` is NTLMv2 with the MIC (MsvAvFlags, MsvAvTargetName `cifs/SERVER`), with no KEY_EXCH and so no RC4. It requires the CHALLENGE's flags: UNICODE, extended session security, TargetInfo, 128-bit, signing.
  - `spnego` is a strict DER reader and writer, with the mechListMIC.
  - `keys` has the pre-authentication SHA-512 chain, SP800-108 KDF, AES-CMAC and AES-GMAC signing, and the AES-128/256-GCM transform with counter nonces.
  - `name` checks names: `\\server\share`, `//server/share`, `smb://[user@]server[:port]/share`, and each path part.
  - `client` is a `Session` over a `Link`. It offers 3.1.1 alone, then negotiates, authenticates and connects the tree, refusing a guest or anonymous session, and checks the final reply's signature before believing it. It handles credits, interim replies and oplock breaks (each bounded), and gives open, close, read, write, flush, list, set_info, rename, truncate, echo and end.
  - Every message after the set-up is encrypted, or with `sign-only` and a server that offers no cipher, signed.
  - A mount goes down, closed and its keys wiped, on any of: a timeout, a forged or malformed frame, the server ending the session, or three slow exchanges (over 4 s each) in a row. There is no reconnect.
- **`crypto::legacy::md5`:** MD5 and HMAC-MD5, with RFC 1321's and RFC 2202's vectors. NTLMv2 needs them. The `legacy` feature is turned on by `wifi` and `smb` only.
- **`smbfs`, the service:**
  - A share is served as a `fileserver::Store` at `/mnt/smb/NAME/SHARE`, a new line in `taaj::MOUNTS`. It is read-only above the shares.
  - It holds the network service and nothing else.
  - It is started at boot (`unless recovery`), because every program's start asks it what `/mnt/smb` is.
  - A mount runs on a thread of its own, and the loop serves files meanwhile.
  - Each file request has **8 s in all** for however many exchanges it makes, under the client's 10 s.
  - It keeps a handle cache (16 handles, closed after 5 s idle, with a timer thread waking the loop every 2 s), a 64 KiB read-ahead, and a listing kept 2 s.
  - Stamps also move with this service's own changes.
  - Names a listing cannot take are left out, counted and logged.
  - No symbolic link, junction or DFS referral is ever followed.
- **`smb`, the command:** `smb mount //SERVER/SHARE [user NAME] [domain NAME] [port N] [as NAME] [sign-only] [shown]`, `smb unmount NAME`, `smb list`.
  - The password comes from standard input, as `wifi join` reads its passphrase; it is never an argument. From the keyboard it is taken only with `shown`.
  - The buffers are wiped after use. smbfs wipes its copy once the session is set up, and keeps it nowhere.
- **Who is given what:**
  - `smb`, `smb.look` and `smb.admin` are in `session::ADMIN_ONLY`, so a user's session never has them.
  - The machine's shell uses all three.
  - 16 file programs' manifests say `uses smb` (or `from smb.look`).
  - `smb.manifest` says `uses smb.admin`.
- **init:**
  - Three channel pairs.
  - `start smbfs` after the network.
  - `smb.out` and `smb.look.out` added to DELEGABLE_HANDLES beside mnt's.
- **Tests:**
  - `tools/smb-server.sh` runs a Samba server of the tests' own: no root, a high port, SMB3_11 minimum, signing mandatory, `map to guest = never`, and a share with `smb encrypt = required`.
  - `tools/smb-host-test.sh SCRATCH` runs the crate against that server.
  - `smb64-test` (TheKernel's `kernel64/scripts/smb-test.sh`, in `test64`) boots TheTaaJ against it.

## Not done

1. **Kept passwords** (design step 2: `keyring.smb`, `/var/smb/kept`, `keep [auto]`). Passwords are asked at each mount.
2. **Kerberos**, and SMB 2.x / 3.0.x.
3. **Windows interop:** there is no Windows here, so every claim about Windows servers is untested.
4. **Share listing** (srvsvc), browsing through mdns-1 (`smb browse`, designed), and `smb://` typed in Files.
5. **A user's own mounts** (a per-session smbfs).
6. **Reconnect** after the connection drops: an idle timeout, a suspend.
7. **Per-mount threads for file requests:** one slow server holds the others up to 8 s per request.
8. **Speed:** multi-credit I/O, compounds, leases; throughput against Linux's cifs client was not measured.
9. **A libFuzzer target:** the decoders and the client are fuzzed, seeded, in `cargo test` only.
10. **A sign-only session against a real server:** Samba always offers encryption.
11. **`ls /mnt` does not show `smb`:** mnt's store does not know of the mount under it. `ls /mnt/smb` and everything under it work.
12. **Programs started only to look** (`LOOKING`, `CHECKING`) are not given `smb`.
13. **An exchange cut short by a request's 8 s** takes the mount down: its reply is still owed, and reading and dropping it at the next exchange is not built. None is begun with under 500 ms left.
15. **C programs started with a share's file as fd 0, 1 or 2** (libc's posix_spawn file actions, or such an fd passed on: `system`, `popen`, a C program's own spawns) fail at the spawn (NotSupported; before smb-1's last change they worked). Those are file streams, which have no answers: a write the server failed would be bytes lost with the writer told nothing, a read cut short an end of file (code review 7), so smbfs serves none (`Store::streams`). Serving them needs a stream that reports its end - a change to the file protocol. The shell's own redirects (`cmd > /mnt/smb/f`, `< f`), `cp`, `cat`, editors and libc's open/read/write use requests and work; the boot test writes a file by a redirect.
14. **APPEND against other clients:** smbfs appends at the size it last knew, so another client's appends in between can be overwritten.

## Bugs

1. **A mount that went down said "no keys", not why.**
   - Evidence: the crate's test `what_a_lying_server_gets` failed its last assertion (`session.echo()` after a silent server was not `Down("the server did not answer in time")`).
   - Cause: going down drops the keys, and `call_also` looked for the sealer before `run` checked `down`, so the caller heard `Down("no keys")`.
   - Fix: `call_also` returns `Down(why)` first.
   - Proof: the test passes.
2. **Samba 4.23 gave no cipher.**
   - Evidence: `smb-host-test.sh`'s first run against the real server: `Unsupported("offers no encryption (sign-only allows that)")`.
   - Cause: the NEGOTIATE's Capabilities were 0. MS-SMB2 leaves encryption to the negotiate contexts in 3.1.1, but Samba answers cipher 0 to a client without SMB2_GLOBAL_CAP_ENCRYPTION.
   - Fix: the request sets CAP_ENCRYPTION (Windows' clients do).
   - Proof: the next run negotiated AES-128-GCM (the Tests section).
3. **The host test assumed the client's cipher order wins.**
   - Evidence: `left: 2, right: 4` at the cipher assertion.
   - Cause: Samba chooses by its own order (AES-128-GCM first).
   - Fix: the test asks that the cipher be one offered, and runs each cipher alone as well.
4. **Every request in a tree named TreeId 0 to Samba.**
   - Evidence: the host test's CREATE, the first request in the tree, was answered STATUS_NETWORK_NAME_DELETED (0xc00000c9).
   - Cause: a sync header has 4 Reserved bytes at 32..36 and the TreeId at 36..40. The crate wrote the TreeId into the low half of bytes 32..40 as one number, which is bytes 32..36, and read the reply's from there too. The scripted server made the same mistake, so the crate's tests could not see it.
   - Fix: `Header::tree_id` and `Header::sync_tree` use bytes 36..40. The scripted server now asserts the TreeId's place in every request of the tree.
   - Proof: the next host run (the Tests section).
5. **Stopping the test's smbd stopped the test.**
   - Evidence: `smb-host-test.sh` ended with status 143, and the job running it (under the build lock) ended there too: the build after it never ran.
   - Cause: `smb-server.sh` ran smbd with `--no-process-group`, so smbd stayed in the caller's process group. Told to stop by the script's trap, smbd ends its whole group, and that group was the test script's.
   - Fix: smbd makes a group of its own (the flag is gone).
   - Proof: the next run of the job went on past the host test to the build (the Tests section).
6. **`smb` answered its usage to every command line.**
   - Evidence: the first `smb64-test` boot printed `usage: smb mount ...` for `smb mount ...` and `smb list` alike (exit 2); nothing was mounted.
   - Cause: `taaj::arguments()` gives the arguments without the program's name, and `smb` skipped the first one as if it were the name.
   - Fix: it matches the arguments whole, as `wifi` does.
   - Proof: the next boot (the Tests section).
7. **boot64-test's list of names given to `ls` and `write` did not have `smb`.**
   - Evidence: `FAIL: no output matching "\[registry\] shell gave ls: files=files.look tmp=tmp.look mnt=mnt.look efi=efi.look ..."`; the log said `... mnt=mnt.look smb=smb.look efi=efi.look ...`.
   - Cause: the manifests of the programs that use files now use `smb` (or `smb from smb.look`), and `EXPECT_GIVE` lists the whole line.
   - Fix: `smb=smb.look` and `smb` added to the two lines of `EXPECT_GIVE`.
   - Proof: boot64-test's next run (the Tests section).
8. **Found by design review 2, before any boot** (all fixed; the design's "Reviews" section lists each):
   - `/mnt/smb` was missing from `MOUNTS`, and `smb` had no manifest: nothing would have worked.
   - One file request could chain many 8 s exchanges and hold the serve loop for minutes.
   - A junction on a share took the mount down.
   - A short write was reported whole.
   - A mount that went down kept its connection.
   - The boot test's wrong-password text could never match.
9. **Found by code reviews 3 to 8** (all but two fixed; the design's "Reviews" lists each): the boot test looked for the proxies' words in the wrong log; the serve loop could hold a change's answer behind 32 other requests; each Store call, not each request, had 8 s; a spent budget took a working mount down; a stamp kept from this machine's clock could hide other clients' changes; a turn's stream reads could spend the next request's time; an exchange begun with ms left, or a CLOSE refused for time, could take a mount down or leak a handle on the server; the timer gave each share 8 s; file streams, which cannot report a failure, could lose a write or cut a read short unseen (now refused, `Store::streams`).

## Tests

All on MaK-WSL, 2027-01-01, under KVM.

- **The crate** (`cd smb && cargo test --release`): 14 of 14 pass.
  - The published SMB 3.1.1 exchange (the Open Specifications blog's appendix A.1): every pre-authentication hash, the signing key, and the last SESSION_SETUP reply's signature.
  - The encryption blog's AES-128-GCM WRITE and READ, byte for byte.
  - The SMB 3.0 KDF example.
  - MS-NLMP's NTLMv2 values.
  - Strict names.
  - A scripted server, honest and lying:
    - replies changed after and before signing;
    - silence, a closed connection, a plain reply in an encrypted session, another MessageId, endless PENDING, a compound;
    - no credits, a guest, no cipher, a bad mechListMIC, an unsigned last SESSION_SETUP;
    - symbolic links and DFS, the session ended (signed, and plain), a PENDING that is not async, a request's budget spent and its edge (500 ms left), names left out.
  - 200,000 rounds of decoder fuzzing, and 3,000 sessions with a reply changed at random before signing.
- **`crypto`** (`cargo test --features legacy --lib legacy`): RFC 1321's MD5 suite and RFC 2202's HMAC-MD5 cases pass.
- **Interop, the crate against Samba** (`tools/smb-host-test.sh`): passes against smbd 4.23.6 (Ubuntu's 4.23.6+dfsg-1ubuntu2.8).
  - Each cipher is offered alone and both together: AES-128-GCM and AES-256-GCM, signing AES-CMAC (Samba's choice).
  - 300,000 bytes written, read back, listed, renamed and deleted.
  - A wrong password is refused (LOGON_FAILURE), and an unknown share refused (BAD_NETWORK_NAME).
  - The encryption-required share reports its encryption.
- **The boot, `smb64-test`:** passed. TheTaaJ at 10.0.2.2, the same Samba, through QEMU's user network.
  - The wrong password is refused: `smb: 10.0.2.2:PORT: the server refused the user or password (logon failure, 0xc000006d)`.
  - The share is mounted and encrypted (AES-128-GCM), shown by `smb list`, and listed.
  - A 4 MiB random file, read through the share onto the machine's disk, has the host's SHA-256. Copied within the share, the copy has it too.
  - On the host after the boot: the written file, renamed, holds the machine's text; `mkdir` made its directory; `rm` removed its file; a shell redirect (`echo redirected > ...`) wrote its file.
  - The encryption-required share is mounted and read.
  - Through the cut proxy, the connection closes after 1 MiB: `cp` fails, `[smbfs] cut ... is down: the server closed the connection`, and the `ls` after it fails at once.
  - Through the quiet proxy, the server goes silent after 1 MiB: `cp` fails after the request's 8 s, with `... is down: the server did not answer in time`.
  - `smb list` says each mount's state and why.
  - `smb unmount box` unmounts it, and `ls /mnt/smb` shows the rest.
  - The last line ran: nothing hung.
- **`fileserver`'s tests** (`cd fileserver && cargo test --release`): pass (415 and the rest), with `a_store_without_streams_refuses_them_at_the_open`.
- **`servicefile`'s tests** (manifests and service files): pass. **`make idl-check`:** passes.
- **The other boots,** on the final code: `netescape64-test` passed; `boot64-test` passed once its list of given names had `smb` (Bug 7). After code reviews 7-9 (streams refused, the libc and fileserver changes), `smb64-test` and `boot64-test` passed again on the final code; `netescape64-test` was last run before them.
- **libc's `posix_spawn` change** (the input stream asked for before an O_CREAT file is made), on the final code: `make libc-test` passes, and the boots `basics64-test`, `conformance64-test` (api/spawn among the passing) and `netescape64-test` pass. `boot64-test` runs the C programs that spawn (`cexec`, `clib`, `cstdio`) and passed too. (`libcports64-test` is not in this tree.)
- **Journal, marker and lanes checks:** `tools/journal-check.py`, `tools/marker-check.py` and `tools/lanes-check.py` pass.

## The goals

- **Security:** the client is a separate process holding only the network; every reply is parsed strictly and authenticated before it is believed; encryption by default; no guest, no SMB1, no password kept; names checked both ways; no link followed.
- **Speed:** a 64 KiB read-ahead and a handle cache; no more (Not done 8).
- **Reliability:** every request bounded (8 s in all), a mount that fails goes down cleanly, and the rest of the system never waits on a server.

## Testing note

**Samba for the interop tests, with no root** (MaK-WSL, Ubuntu 26.04): Ubuntu 26.04's .debs, kept in `~/opt/samba/debs`, were unpacked with `dpkg-deb -x` into `~/opt/samba/root`. The packages were samba, samba-libs, libwbclient0, samba-common, samba-common-bin, libldb2, libtalloc2, libtevent0t64, libtdb1, smbclient and libsmbclient0, all 4.23.6. Nothing is installed system-wide. `tools/smb-server.sh` sets `LD_LIBRARY_PATH` from `SAMBA_ROOT`. To undo: delete `~/opt/samba`. A machine with Samba installed (`apt install samba`) needs no `SAMBA_ROOT`.

To run them:
- `SAMBA_ROOT=~/opt/samba/root tools/smb-host-test.sh SCRATCH` runs the crate against Samba.
- `SAMBA_ROOT=~/opt/samba/root make smb64-test` runs the boot.
- Without an smbd, both say SKIPPED (the host test "passed over") and exit 0. So a pass means something only where smbd exists.
- smbd runs as whoever runs the test, on a free high port of 127.0.0.1, in its own process group.

**Merging beside libc-conf-1** (on origin, not merged): it changes `libc/src/spawn.rs` too (about 280 lines), not the lines smb-1 changes. `git merge-tree` of the two merges spawn.rs cleanly; the only conflicts are `docs/who-does-what.md` and the `kernel` pointer, as with any two branches. Run `make libc-test` and `conformance64-test` after merging both.

For the full test: `smb64-test` is in `test64`. Run it with `SAMBA_ROOT` set, or where Samba is installed. A failure at "the wrong password" or "mounted" on another Samba version would be Samba's NEGOTIATE (Bug 2's kind); read `build/smb64.log.smbd` and `build/smb64.log.d/samba/log/`. The crate's own tests need nothing but cargo.
