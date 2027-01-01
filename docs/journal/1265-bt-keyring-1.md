# bt-keyring-1 (M7, K219): btd keeps its Bluetooth bonds across boots, sealed by the keyring

*Journal entry · TheJat-WSL, 2026-12-23. On bt-classic-1 (d9399ca8a) with bt-bond-1-format (7c9c2cd99) merged. TheTaaJ: bluetooth (bonds.rs and its tests, keep.rs and keep_tests.rs, new; lib.rs), keyring (lib.rs, tests.rs, Cargo.toml), idl/keyring.idl (version 10) and what `make idl` writes from it, protocols' keyring test, user (keyd.rs, btd.rs, init.rs, keyring.rs, bonds_kept.rs new, lib.rs), keyd.service, btd.service, servicefile's tests, fuzz (bt_bonds), tools/fuzz.sh, the Makefile (bt-sim64-test). TheKernel `bt-keyring-1` (from bt-classic-1's 5304782): kernel64/scripts/bt-sim-test.sh. MaK-WSL's terms, mail 519. Not booted.*

## Why

btd kept its bonds for the run only. After a reboot every keyboard had to be paired again, and a keyboard that still held its half of the bond was refused by a host that had lost its own. bt-bond-1-format gave the table a form on disk. This branch writes it there: sealed by the keyring, so that the keys in it are never on the disk in the clear, and read back at btd's start.

btd parses what radios send, so it must never hold keyring.admin, which opens every kept key. It gets a narrow channel of its own, as sshd got keyring.host.

## What changed

- **keyring.bluetooth** (keyring protocol version 10, no request new):
  - keyd serves it on its startup handle 7 (keyd.service's 8th grant; init makes the pair).
  - On it, Open and Make reach only the **system** ring's sealing keys named `bluetooth.*` (`keyring::bluetooth_key_allowed`). Open of such a name that is another kind of key is WRONG_KIND.
  - WaitUnlocked (for the ring, or a Bluetooth key's name) and State, Ping and Version are answered as on keyring.admin. Everything else is refused, with why: a key for the moment, another name or kind, keyring.admin's requests (List, Forget, Unlock, Lock, Import, the TPM's, Fresh, the volumes'), and those that reach a user's ring (Session, Join, Rewrap, Retire, VolumeKey). This is `keyring::bluetooth_refuses(message)`, which decodes the request itself, so the whole filter is host-tested in the keyring crate. The keyring crate now depends on protocols (which depends on nothing).
  - A key opened or made there answers Seal and Unseal only (`keyring::bluetooth_key_refuses`). No Derive, Sign, Public, SignBlock or SignMemory. Describe answers its kind alone, without "kept".
  - keyd marks such a key `bluetooth_only`. Its `add` now takes the scope and sets the three narrow marks (volume, host, Bluetooth) from it.
  - idl/keyring.idl: the version 10 paragraph in the header, and Make, Open and Describe say what keyring.bluetooth does. `make idl` wrote docs/protocols/keyring.md, the C header, the Rust and abi.lock. `make idl-check` passes.
  - user/src/keyring.rs: `Keyring::bluetooth()` and `bluetooth_key(name)`, open or make, like `host_key` (both now share `open_or_make`).
- **The services:**
  - btd.service: `grant names send` (its 7th grant, handle 6) and `uses files keyring.bluetooth`. btd had no file service before. Nothing else is added: no keyring handle is granted to it.
  - servicefile's test: only btd uses keyring.bluetooth; no service but keyd is granted a keyring.bluetooth handle, and keyd only its receiving end; btd's names are exactly `files keyring.bluetooth` and it is granted no keyring handle; keyd serves keyring.bluetooth and its grant is the 8th (handle 7, where keyd looks).
- **The table** (bluetooth/src/bonds.rs, version 2, `TBB\x02`):
  - A classic bond (`classic::Bond {peer, key, authenticated}`) does not fit an LE entry: it has no address type, method, IRK or identity. Version 2 adds classic entries after the LE ones. Header byte 5, zero in version 1, is the classic count (at most `classic::BONDS`, 8). Each classic entry is 24 bytes: the address, a flags byte (bit 0 authenticated, others zero), a zero byte, the 16-byte link key.
  - `encode(le, classic, out)` and `decode(bytes, le_out, classic_out) -> Result<(le, classic), Refused>`. `Refused::Version(v)` is a table with the magic's `TBB` and another version; `Refused::Damaged` is everything else. Two classic entries for one address are refused, by both. A refusal leaves both tables all None, their keys wiped. `ENCODED_MAX` is 648.
  - Version 1 is refused as an unknown version. No btd ever wrote it: bt-bond-1-format only defined it.
- **What btd decides** (bluetooth/src/keep.rs, new, no_std, host-tested; `Keeper`, behind two traits, `Store` for the file service and `Sealer` for the key):
  - The file is `/var/bluetooth/bonds`. It is written to `bonds.new` and renamed over it (made `var` and `var/bluetooth` first). The seal is bound to the AAD "TheTaaJ Bluetooth bonds", with the key `bluetooth.bonds`.
  - **Nothing is written before the file has been read** (or found missing). A bond made while the ring is locked therefore never replaces the table on disk with one that has only it. Once read, the file's bonds are added to the run's (`keep::merge`): a device bonded meanwhile keeps its newer bond. Then both are written.
  - **A locked ring** (at the load, or at a store later): btd says once, for the run, "bonds wait for the keyring to be unlocked", and the keeper waits. btd keeps working unbonded.
  - **A bad file**, said once and renamed `bonds.bad` (an older one replaced), and btd starts with no bonds. A bad file is one that is longer than any sealed table, does not unseal (FORGED: changed, or another machine's keyring), opens to more than a table, or does not decode (damaged, or another version, named in the line). If the rename fails, nothing is written for the run, so the bad file stays as it is.
  - **The file service or keyd failing** (not LOCKED or FORGED): said once, and tried again later. Such a failure is not the file's fault, so the file is not set aside.
  - A table that has not changed is not written again. The plain table is wiped after each use, and no line btd says has a key in it.
- **btd** (user/src/bonds_kept.rs, new, in the taaj library so that btd.rs changes little; and btd.rs):
  - `Kept` gives the keeper the file service and keyd. The key is opened or made when first needed, and opened again once if keyd closed it (the ring locked, or keyd restarted).
  - While the ring is locked, one WaitUnlocked stays open with keyd. Its answer channel is in btd's idle wait, beside the link, pings and requests. In a radio's drive, `due` is asked on each turn, and the drive's loop wakes at least every 50 ticks. If keyd refuses or goes, the load is tried again 2 s later (`AGAIN`). Nothing spins.
  - btd.rs: `Bonds` gains `kept`. `keep_bonds` ends with a store, and so does an idle Forget. `take_kept` reads, merges and writes. In a drive the bonds read are added to the central and the pairer (`keep::new_le`, `new_classic`), and the central watches for them again. An error from the idle wait that is keyd's answer channel closing is not taken as btd's end.
- **The boot test** (TheKernel, bt-sim-test.sh; the Makefile passes TFSTOOL):
  - The passphrase's file is put on the disk from the host.
  - After the existing steps, which run with the ring locked, the test expects btd to have said once that the bonds wait.
  - `keyring unlock < /pass` makes the ring, and btd keeps the bond (`[keyd] made bluetooth.bonds`, `[btd] bonds kept in /var/bluetooth/bonds: 1 LE, 0 classic`). Then `rm /pass`.
  - `service restart btd`: the new btd says `bonds loaded`, reconnects the keyboard with its bond (a second "bonded device is back" and "encrypted with its bond", still one passkey in the whole log), the keyboard types bt-again-ok again, and `bt bonds` lists it.
  - From the host:
    - /pass is gone and the passphrase is not in the log;
    - /var/bluetooth/bonds is 104 bytes (8 + 56 + 40) and has no `TBB` in it;
    - there is no bonds.new.
  - No line says that btd's bonds failed, were set aside, or have no keyring or file service. It is one boot on one disk: btd restarted, not the machine. btsim keeps its keyboard's half of the bond only in its memory, so a reboot would lose that half, not test this one.
- **The fuzz target** bt_bonds now decodes both tables. A `Version` refusal must be the magic's `TBB` with another version. tools/fuzz.sh's seeds are version 2, with a table of one LE and two classic bonds added.

## Bugs

1. **A file gone bad while the keeper waited was not written again** (a mutant found it). After a load, the ring locked again and the file changed meanwhile. It was set aside at the next load, but the keeper still took it to hold the table it had read before, so a store of that same table wrote nothing, and the disk was left with no file. Setting aside now forgets what the file held. There is a test for it.
2. **An error from keyd's wait would have ended btd.** btd's idle wait answers any error with an exit (the link's PeerClosed means the system is going down). With keyd's answer channel in that wait, a keyd that stopped would have stopped btd too. That arm now asks `due` first. It is checked by reading only: it is not reached on the host, and not booted.
3. **A store during someone's unlock could have had btd restarted** (bt-store-1, asked by MaK-WSL in 524). keyd answers nothing while another program's `keyring unlock` runs Argon2id, and `Kept` waits up to keyring.rs's 30 s for its answer, on btd's own loop. btd's ping watch is 2 s, so init would have taken btd for hung and started it again, dropping its links. `Kept` now runs on a thread of its own (`bonds_kept::Keeping`). btd's loop only hands the bonds over (the latest wins; an older one not yet written is wiped) and takes what a load read; the two talk through a lock and a channel each way, whose byte means "look". The keeper thread loads first, so no store can reach the disk before the file was read, as before (the keep crate's phases). If the thread cannot start, or ends, btd says so and keeps its bonds for the run alone; the idle wait's error arm still asks `due` first, which now notices the thread's end. Checked by building (user64, AArch64, clippy clean), not booted.
4. **boot64's expected handle list missed `bluetooth.admin`** (MaK-WSL 526): shell.service gained it (bt-classic-1's pairing admin), but the Makefile's EXPECT_NAMES still listed `tpm.check bluetooth power.watch`, so boot64, boot64-uefi, intremap64 and aarch64-keys would fail. Now `tpm.check bluetooth bluetooth.admin power.watch`; on a tree with k218-sim-1, `wlan` follows `bluetooth.admin`.
5. **btd never found the file service or keyring.bluetooth: no bond was kept across a boot** (MaK-WSL, round 3's full test, bt-sim64-test: `btd did not say once that the bonds wait for the keyring`). The log's first btd line was `[btd] no file service: bonds are kept for this run alone`, though the registry said `btd may ask for: files keyring.bluetooth swap`. `Kept::new` looked both up through `crate::services()`, which reads the SERVICES startup slot; btd is given its registry as a plain grant, startup handle 6 (`grant names send`), as logind and power take theirs. Fix: btd passes `taaj::startup_handle(6)` to `Keeping::new`, and from there to the keeper thread's `Kept::new(names)`, which looks up `files` and `keyring.bluetooth` (`Keyring::bluetooth_in`) through it. `Kept`'s and `Keeping`'s `Default` are gone (meaningless without the handle). Checked: btd for x86-64 and AArch64, and clippy, clean in the files touched. Proof: bt-sim64-test again (Tests).
6. **The keeper thread's stack overflowed at the first sealed store: btd killed, every bond it held lost** (MaK-WSL, round 3's rerun, once bug 5 let btd reach the file service). bt-sim64-test: `btd did not keep the bond once the ring was unlocked`. After `keyring unlock`, keyd said `made bluetooth.bonds, a seal key`, then `[process] 78 "btd" killed: page fault`; init restarted btd, which had nothing in memory and nothing on the disk, and `bt bonds` said `no bonds`. The crash report (/var/log/crashes/...-btd-78, read from the test's disk with tfstool) has RSP `0x19efa8412178`, in the unmapped page just below a 64 KiB stack area (`0x19efa8413000-0x19efa8423000`), RSI near that stack's top, and RIP in a stack probe of a function reserving 32 KiB plus 200 bytes. The bond table is 648 bytes encoded, so that frame is the file client's: files.rs keeps each request and reply on the stack, `[0u8; MESSAGE_MAX]` at 16 KiB, 90 of them, and a write nests two. `KEEPER_STACK` was 64 KiB. Fix: 256 KiB, with the reason in its comment, as init's reader thread got for bug 13 of m5-boot-1. The cure for the cause, the file client's buffers moved to the heap, is a change to every program and gets its own branch and full test (an item, files-heap-1). Proof: bt-sim64-test (Tests).
5. bt-bond-1-format's merge into bt-classic-1 conflicted in bluetooth/src/lib.rs (both added a module) and in tools/fuzz.sh (both added a seed case). Both were kept, with the `;;` between the cases.

## Tests

| What | Result |
|---|---|
| bluetooth, `cargo test --release` (and debug) | 193 passed; keep_tests.rs 15 new, bonds_tests.rs 5 new (classic round trips, the classic layout, what decode refuses of classic entries with every bit flipped, version against damage, encode's refusals) |
| keyring, `cargo test --release` | 38 passed; 3 new: Bluetooth names and kinds; every keyring request on keyring.bluetooth (only Version, Ping, Make, Open, State and WaitUnlocked; admin's and the user-ring ones refused by name; another name, kind or a moment key refused); a key had there (Seal, Unseal, Describe only) |
| protocols, keyring tests | pass (VERSION 10) |
| servicefile, `cargo test --release` | 52 + 4 passed |
| `make idl`, `make idl-check` | done; pass |
| `make user64`, `make user-aarch64` | built, no warnings |
| clippy, bluetooth, the unsafe lints | clean (keep.rs's one `unsafe`, the volatile wipe, has its SAFETY) |
| bt-sim-test.sh against a stub qemu-boot.sh (real tfstool, a 4096-block disk) | a passing log passes; "said twice", a "bonds:" failure line, no "bonds loaded", and an unsealed table on the disk each fail with their message |
| fuzz, bt_bonds (`tools/fuzz.sh run 180 bt_bonds`, 4 jobs, from the new seeds) | 180 s, 348 edges, corpus 113, no crash |

Mutants (a script, each mutation built and tested; the files restored and compared after):

| Where | Caught |
|---|---|
| keyring's filter: any kind, `bluetooth.` alone, no name check, no prefix, WaitUnlocked/Open of any name, Make of any kind, List or Join let through, Derive or Sign on the key | 11 / 11 |
| keep's load: missing not Ready, no length check, locked or failed set aside, the plain bound, version as damage, written forgotten, a failed rename ignored, written kept after a set-aside, a failure Ready, said every time, tables not emptied, Ready read again | 13 / 13 (2 after new tests) |
| keep's store: before a read, unchanged written again, an empty table made, classic ignored, not atomic, no directories, written not noted, locked or absent ignored, a failed write noted | 10 / 10 (1 after a new test) |
| keep's merge: duplicates (LE, classic), the count, new by count | 4 / 4 |
| bonds' classic entries: encode's duplicates and count, flags, padding, decode's duplicates and count, version without the magic, a classic table left partial, header padding, authenticated written | 10 / 10 (1 after a new test) |

48 / 48.

## Testing note

Not booted: this branch was built and host-tested only. The boot steps for MaK-WSL:

1. `make bt-sim64-test` (TheKernel bt-keyring-1). It needs btsim, keyd and the shell's `keyring` and `service`. It checks the bond kept once the ring is unlocked, read back by a restarted btd, and the keyboard reconnected with it without a passkey.
2. `make keyring64-test` and `make sshusers64-test`: keyd changed (a fourth narrow channel, handle 7, and the scope-taking `add`), so keyring.host and keyring.volumes should be seen to work as before.
3. Any boot with `usb`: btd now asks the registry for `files` and `keyring.bluetooth` at its start (its names grant is new). Watch its first lines for "no file service" or "no keyring.bluetooth".

To look at, on a boot:
- A pairing that ends during someone's `keyring unlock`: btd must keep answering pings (no "btd hung" from init), and the bond is written once the unlock is over (bug 3, bt-store-1).
- btd's first lines should not say "no thread for the kept bonds"; it starts one more thread (64 KiB stack).
- btd now holds the file service that can change files, as settingsd and keyd do. The table on disk is sealed, so its confidentiality is keyd's. But a btd taken over through a radio parser could write other files. A file channel narrowed to /var/bluetooth would need the file service's help: there is no such grant today.

**Merged with bt-classic-again-1, on branch bt-k219-1** (K219's one tip, TheKernel bt-k219-1).
- bt-sim-test.sh runs the classic steps before the keyring's. The ring is unlocked with one LE and one classic bond, so the script expects:
  - "1 LE, 1 classic", kept and loaded;
  - /var/bluetooth/bonds = 8 + 56 + 24 + 40 = 128 bytes.
- After btd's restart only the LE keyboard is checked coming back: btsim's classic keyboard pages the host only once, after it goes away.
- A classic keyboard's report descriptor is kept in btd's memory only (bt-classic-again-1). After a restart its channels fall back to the boot protocol if it reconnects.
- On the merge:
  - bluetooth tests: 240 pass (`--features sim`);
  - clippy: nothing in btd, bt or btsim;
  - AArch64 check clean;
  - servicefile, idl-check, journal-check and ready-check pass.

  Not booted.
