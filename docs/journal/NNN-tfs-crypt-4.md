# Encrypted TaajFS: the key ring's key, no key file (tfs-crypt-4, K184)

*Journal entry #NNN · tfs-crypt-4, written on TheJat-WSL, 2026-12-12. The coordinator's next step after tfs-crypt-3: take the plaintext key file away. mnt waits when the key ring is locked; keyd says when it is unlocked; keyring protocol 3 gains Import; mnt asks keyd to unwrap the master key. Based on `tfs-crypt-3`; TheKernel unchanged. No file of MaK's (init, the registry) was needed: mnt reaches keyd by a `uses` line in its own service file.*

## Why

tfs-crypt-3 mounted an encrypted volume at /mnt with its key in `/etc/mnt/key`: 32 bytes on the system disk, in the clear. Whoever has the system disk then has the encrypted one too. The key belongs in keyd, which keeps keys sealed under the passphrase and hands out channels to them, never the keys. Two things were in the way. There was no way to put a key made elsewhere (tfstool's, on the host) into the ring. And keyd's ring is locked at boot, after mnt has started and given up.

## What it is

**1. keyring protocol 3 (`idl/keyring.idl`, abi.lock regenerated).**
- **`Import 23`** (keyring.admin's): `kind`, `name`, `secret` (32 bytes). The key is kept as `name`, sealed under the master key exactly as `Make`'s kept keys are (`Ring::import_kept`, sharing `make_kept`'s checks: valid name, unlocked, not there already, room).
- **`WaitUnlocked 24`**: answered OK once the ring is unlocked and, if `name` is given, a key is kept by that name. At once if that is already so. Otherwise keyd keeps the answer channel (up to 32) and answers it after an unlock, a kept Make or an Import. Waiters whose client let go are dropped. On plain "keyring" only an empty name is taken: which keys are kept is keyring.admin's to know.
- **Version 3, not 2:** version 2 is keyring-pq-1's (SignBlock 22, queued). 23 and 24 are clear of it, so the two merge without renumbering; the idl says so.
- **The client** (`taaj::keyring`): `Keyring::import`, and `Keyring::wait_unlocked`, which sends the request and returns a `Waiting` without waiting. `Waiting::answered(deadline)` looks for the answer.
- **The program:** `keyring import seal|sign|derive NAME FILE` reads the 32-byte file (its manifest now gives it the files, read only) into a buffer that never grows, and wipes it.

**2. Key slots that are keyd's (`keyd:NAME`).** A slot whose name starts `keyd:` holds the master key wrapped under the kept key NAME. The wrapping was already keyd's own seal form (tfs-crypt-2 chose it for this), bound to "TaajFS master key" and the volume id. So mnt opens NAME on keyring.admin and sends that key's channel `Unseal` of the slot: keyd gives back the master key. The wrapping key never leaves keyd.

**3. mnt waits (`user/src/bin/mnt.rs`).**
- At start it opens the volume without asking keyd (keyd may not be running yet). A key-file slot is tried with `/etc/mnt/key`. If only a keyd slot could open it, mnt sends `WaitUnlocked NAME` and says `waiting for the key ring (/mnt appears once it is unlocked)`.
- **While waiting, /mnt is absent:** the store behind it (`Later`) answers every request as not there, even the directory itself. `ls /mnt` says "no such file or directory", not an error of the disk.
- **At every request** `Later` looks for keyd's answer without waiting. Once it has come, the volume is opened with keyd's key and mounted, and that request and all after go to it. If keyd was restarted (the answer channel closes), mnt asks again.
- **The fallback:** `/etc/mnt/key` still works, and mnt warns that it is a key kept on the disk in the clear, and how to take it into the ring. The ready line says whose key it was: `key keyd's` or `key from the file`.
- `mnt.service`: `uses keyring.admin`. That is a line in mnt's own service file. init and the registry already handle `uses`, and keyd's names are registered before any service starts, so mnt's lookup works whatever the order.

**4. The host side (tfstool).**
- **`mkfs --encrypt=SLOT`** names the first key slot (`--encrypt` alone is still `key-file`).
- **`rekey IMAGE KEY NAME` with the same key** renames a slot: the master key stays wrapped under the same key, now under the slot name `keyd:NAME`. It goes through `seal::rekey`, so a cut leaves one of the two names opening the volume. Without a name, the same key is still refused.

**The route chosen: seal where the volume is made, import the key once.** The coordinator offered two: export keyd's sealing key for tests, or seal on the machine. I took a third, simpler than both. The key is made where the volume is made (tfstool, from /dev/urandom) and the slot is wrapped under it there, named `keyd:NAME`. Then on TheTaaJ `keyring import seal NAME FILE` takes the key into the ring once, and the file is removed. Nothing of keyd's is ever exported: keys go into the ring, never out. No second sealing step is needed either, because the slot's wrapping already is keyd's seal under that key. The file exists only between the host and the import, which is what the key file in /etc/mnt was before, for the volume's whole life.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How mnt hears that the ring is unlocked | One request, `WaitUnlocked NAME`, kept by keyd and answered later | WATCH-style events: a protocol of its own for one fact; polling State: a request a second for as long as the ring is locked |
| What WaitUnlocked waits for | Unlocked, and the named key kept | Unlocked alone: on the first boot the ring is made before the key is imported, and mnt would wake to NO_SUCH and need another wait |
| When mnt mounts after the answer | At the first request after it (the answer looked for without waiting) | A thread that mounts: the store and its disk window are not `Send`; a change to serve.rs (shared with fs and dev) to wake on another channel |
| /mnt while waiting | Absent: nothing, not even the directory | An empty directory, as with no volume: a program could write into it and lose the files when the volume appears over it |
| Which channel mnt holds | keyring.admin | "keyring": Open of a kept key, and waiting on one by name, are keyring.admin's until kept keys have owners (K108). Noted in Not done |
| Where the key comes from | Made by tfstool, imported once | Exporting keyd's key (a test-only path out of keyd); sealing again on the machine (a second step, the same result) |
| Marking a slot as keyd's | Its name: `keyd:NAME` | A flag byte in the slot: a format change; the name is already "the key's name in keyd" in the design |
| The key file | Kept as a fallback, with a warning at every mount | Removed: the coordinator asked to keep it |
| Version number | 3, numbers 23 and 24 | 2: keyring-pq-1's, queued |

## Bugs

- **`keyring import` started without the file service.** The first run of the third boot failed at "keyd did not take the key in". The program's manifest gave it only keyring.admin, so it couldn't read /disk.key. It now also gets `files from files.look`, read only.
- **The key-file message after the key was wiped.** Drafting `Volume::open`, I tested whether a key file had been read after `take()`-ing it to wipe it, so "no key in /etc/mnt/key" would have been said with a wrong key too. Caught before the first build: the check is made first, and the key wiped in place.

## How I checked it

**Host:**
- `keyring`: 15 tests pass with the audited suite. New: a key from outside is imported (refused while locked, by a bad name, twice, past KEPT_MAX), isn't on the disk in the clear, opens in a new keyd as the same key, and unseals what was sealed with its bytes before the import.
- `protocols`: 41 tests. Import and WaitUnlocked round-trip, and version 3's numbers are pinned.
- `make idl-check`: passed.
- `tfstool`: 13 tests. The encrypted test now renames the slot to `keyd:disk` with the same key, and makes a volume with `--encrypt=keyd:volume`; an empty slot name is refused.
- **Coverage:** keyring 100% (floor 100), protocols 99.7% (floor 96).

**Boots, one at a time under the lock.** `make tfscrypt64-test` now boots four times, and passed:
- Boots one and two (tfs-crypt-3's) pass as before. The second now also checks the warning about /etc/mnt/key.
- **The third, on two CPUs:** the slot renamed `keyd:disk` on the host, /etc/mnt/key removed, the key put on the system disk as disk.key. mnt says it is waiting; `ls /mnt` says no such file or directory. `keyring unlock < pass` makes the ring; `keyring import seal disk /disk.key`; `rm /disk.key`. Then:
  ```
  [keyd] imported disk, a seal key
  [mnt] ready: install.disk's encrypted TaajFS at sectors 0 to 65535, 7932 blocks, TRIM on, key keyd's, at /mnt
  ```
  hello.txt is read and keyd.txt is written through /mnt. The test checks the order of the lines: the refused ls before the import, the mount after.
- **The fourth, on two CPUs, the ring locked at the start:**
  ```
  [mnt] install.disk: an encrypted TaajFS volume whose key is the key ring's disk: waiting for the key ring (/mnt appears once it is unlocked)
  keyring: locked
  ls: /mnt: no such file or directory
  [keyd] unlocked
  keyring: unlocked
  [mnt] ready: install.disk's encrypted TaajFS at sectors 0 to 65535, 7932 blocks, TRIM on, key keyd's, at /mnt
        23  keyd.txt
  ```
  The order is checked, and that no key file was used.
- **Then on the host:** keyd.txt is on the volume, fsck is clean, /disk.key and /pass are gone from the system disk, and /var/keys/disk.key doesn't hold the key's bytes.

- **`make aarch64-tfscrypt-test`** passed all four boots: `fstrim /mnt` discarded 1073 blocks in the second, and the third and fourth mounted with `key keyd's` on two CPUs. On AArch64, mnt's line sometimes lands after the shell's prompt on the same line; the test's pattern isn't anchored, so it still matches.
- **Also passed:** `keyring64-test` and `aarch64-keyring-test` (keyd changed), `mnt64-test`, `aarch64-mnt-test` (FAT at /mnt is unchanged), `boot64-test` (with `-o smp64-test`) and `aarch64-test`. Logs in ~/.cache/tfs-crypt-4.

## Not done

- **mnt holds keyring.admin,** so it could also unlock, lock, list and forget. A narrower channel (a key's own, or a "volumes" name keyd serves) needs owners for kept keys (K108).
- **The blocks of the removed key file aren't wiped.** `rm /disk.key` frees them; the bytes stay on the system disk until written over. TaajFS has no secure delete. The test carries the key the way a person would, and the journal says so rather than claiming the disk is clean.
- **A volume made on TheTaaJ with a keyd slot:** tfscrypt makes volumes with a key file. Making one through keyd (`keyring make seal NAME`, then the slot wrapped by keyd's Seal) is small, and not done.
- **The key ring's per-volume derived key** of the design (`derive(machine key, "TaajFS volume " || id)`) isn't used: an imported seal key is what a volume made on the host needs.
- **Locking the ring doesn't unmount /mnt.** The master key stays in mnt's memory while mounted, as the threat model says of a running system.
- From tfs-crypt-3, still: fs at boot (an encrypted root), a rekey on TheTaaJ, mends as read unreported, resizing.

## Testing note

- **`make tfscrypt64-test` and `aarch64-tfscrypt-test`** now boot four times. The last two run on two CPUs and take a few minutes more (the ring's Argon2id under TCG).
- **To use an encrypted volume with the key ring by hand:** `head -c 32 /dev/urandom > key`, `tfstool --key-file key mkfs vol.img 8192 --encrypt=keyd:disk`, put key on the system disk, then on TheTaaJ `keyring unlock < pass`, `keyring import seal disk /key`, `rm /key`. From then on /mnt appears once the ring is unlocked.
