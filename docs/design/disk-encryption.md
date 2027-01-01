# The system disk encrypted (K109): the design

*Reviewed by TheJat-WSL (mail 171): agreed in shape; its three holes (unbounded costs, the slot block rolled back, two Argon2id runs) and five smaller points are taken into this text. Written on MaK-WSL, 2026-12-15, before any code (branch `k109-design-1`, on `users-3`). K109 is in the `files` lane. TheJat-WSL, whose lane it is, asked MaK-WSL to write the design and the on-disk format for their review (mail 169); keyd's side is theirs (users-4). Milestone 3: "the disk is encrypted with a key from the login", and the user's test "the disk read from Linux shows no plain text". Decisions marked **(user)** have a recommended default and wait for the user's word.*

## What is there already

- **TaajFS encrypts a whole volume** (K184, `docs/design/taajfs-encryption.md`, merged as entries 802-804). Every block but the superblock is sealed with ChaCha20-Poly1305 under per-block keys, in a seal tree that authenticates the whole volume. A 32-byte master key is kept wrapped in one of two key slots in the superblock.
- **Today a slot is opened by keyd** (`keyd:NAME`, tfs-crypt-4) or by a key file. Only volumes under `/mnt` are encrypted: `mnt` waits for keyd's ring to be unlocked, then mounts them.
- **The system disk (`/`, served by `fs`) is never encrypted.** `fs` starts before anyone has typed anything, and keyd keeps its ring on that disk.
- **Users and the log-in** (K108, users-1 to users-3): the log-in is in the first terminal's shell. It reads `/etc/users` (Argon2id hashes) from the system disk.
- **Everything up to the log-in is built into the kernel:** init, the registry, fs, keyd, the shell, the terminal, the keyboard and disk drivers (`kernel64/src/programs.rs`). So the machine can reach the log-in with the system disk still locked.

So K109 is not a second layer of encryption under TaajFS (the item's first wording, "a block service between fs and the disk driver"). It is K184's encryption used for the system disk, with its key opened at the log-in.

## Threat model

**Protected:** a PC that is off, or a disk taken out of it. Nothing on the system disk can be read: no file, name, size, user list or setting. And nothing can be changed undetected (K184's seal tree): the user's test of reading the disk from Linux finds no plain text.

**Not protected:**
- **A running, unlocked machine:** `fs` holds the master key in memory (K184's limit). Users are kept apart by K108's views, not by encryption.
- **A user's files from another user who can log in:** one master key opens the whole disk. Per-user keys are K184's later step (a directory sealed with its user's key).
- **A removed user:** who once logged in could have saved the master key from memory. Removing them removes their slot, not their past access. Changing the master key needs every block written again (K184: later, if ever).
- **The boot chain:** a changed loader or kernel could record the password. That is K107's Secure Boot (done, entry 349) and measured boot. A disk alone, with no PC, is what this protects.
- **A weak password:** each slot is as strong as its password and Argon2id's cost (64 MiB, 3 passes: users-3's).
- **How many users there are:** the slot block's count is in the clear. Their names are not.
- **The whole volume put back** to an older time, slot block and superblock together: an older but valid disk, as K184 says. Its newer files are lost then, so this gains an attacker an old password only by destroying everything since.

## How a start goes

1. **The loader and kernel** start from the EFI partition, which is never encrypted (it holds only the signed loader and kernels).
2. **init starts fs.** fs reads the superblock: the volume is encrypted, and the master key is not known. fs serves nothing yet, and says so on the log: `[fs] the system disk is locked: waiting for a log-in`.
3. **init's shell asks for a name and a password,** as users-3's log-in does. It cannot read `/etc/users` yet, so it hands both to fs, on a request of its own (`UNLOCK`, below), on init's shell's channel only.
4. **fs looks for the name's slot** (below) and runs Argon2id over the password with the slot's salt and costs. The result opens the slot's wrapped master key:
   - **opened:** fs mounts the volume, and everything goes on as on a plain disk. The shell reads `/etc/users`, checks the password again against it (so a slot and the list cannot disagree on who someone is), and starts the session. keyd's ring is on the disk, readable now, and is unlocked with the same password (users-4's step);
   - **not opened, or no such slot:** fs answers "wrong name or password", the same answer and the same time for both (an unknown name runs Argon2id against a dummy slot, as users-3 does). The log-in's waits apply (1 s doubling to 60 s).
5. **Once unlocked, the disk stays unlocked until the machine stops.** Later log-ins check `/etc/users` as users-3 does. Logging out does not lock the disk: the system's own services run from it.

**Before any user, nothing changes** (the user's decision 2 for K108): a plain disk starts as today. Encryption comes with the first user (decision below).

## On disk

**A new feature, `FEATURE_USER_SLOTS`, on an encrypted volume (K184's version 21 and its FEATURE_ENCRYPTED).** The superblock is unchanged, except:
- its key slot 1's name is `users`, meaning "the slots are in the slot block";
- that slot's 72 bytes for a wrapped key, unused then, hold: the slot block's two places, A and B (u64 each); **the current copy's generation (u64) and its BLAKE2b-256 (32 bytes)**; 16 zero bytes. They are covered by the superblock's MAC as they are now, so nothing moves. Older code refuses the volume by its feature, as with every format change.

**Why the superblock names the current copy** (TheJat-WSL's review, mail 171, points 2 and 3):
- **No rollback of the slot block alone.** The block's own MAC is keyed by the superblock key, which never changes, so every copy ever written would stay valid. Someone holding the disk could put back an older block, one with a removed user's slot or a user's old password. With the current copy's generation and hash under the superblock's MAC, which changes at every commit, an older block fails as soon as the disk is unlocked. Only putting the whole volume back to that time would pass, which loses everything written since: K184's limit for a whole-volume rollback.
- **One Argon2id run per log-in.** Before the unlock, the copy used is the one whose generation is the superblock's and whose BLAKE2b (unkeyed, checked before any slot is read) matches. The other copy is never tried. So a known name with a wrong password, an unknown name and a right password each cost exactly one Argon2id run.

**The slot block:** one 4096-byte block, in the clear (it must be read before the key is known), at two places mkfs reserves. It changes only with a commit, by K184's rule for its seal tree's root: the new copy goes to the place **neither** committed superblock names, then the commit writes the superblock naming it. A cut before the commit leaves the older superblock naming the older copy, untouched. So that such a place exists, a change made while the other superblock still names an older copy waits one commit, which writes only the superblock and catches it up (TheJat-WSL, mail 174): every copy either superblock names stays on the disk, and a lost newest superblock falls back to the older state. A newest superblock whose MAC alone went bad (readable, so its slot block was used before the key) is no lockout either: once a slot has unwrapped the master key, the older superblock's copy is checked with it, with no second Argon2id run. The newer copy's slots are kept, since its own MAC holds, so a fallback never brings back a removed slot (TheJat-WSL, mail 177). Up to **32 slots** a block; more users than that is a later step (a chain of blocks).

**The two places** are taken out of the allocator by mkfs, and lie outside the seal tree's region. grow, shrink-2, fsck and `tfstool check` know them: a shrink never moves past them, and a check reports a block of theirs used for anything else (TheJat-WSL's point 7).

**fsck's repair** (k109-repair-1): `tfstool fsck --repair` with a user's password writes the slot block again at both its places, by the slot change rule above - the other superblock caught up first if it names another copy, then a new copy where neither names one - so that both superblocks are rewritten and both copies they name are sound. What it mends: the older superblock's copy damaged, zeroed, or put under another key, and the older superblock's binding unreadable or naming a newer copy than the newest. Without a key it repairs nothing (exit 2): each copy and each superblock carries a MAC under the volume's key. A newest copy damaged under a superblock whose MAC holds is not mended: no password opens such a disk, so nothing can write it (the fallback above covers a newest *superblock* gone bad, not its copy).

**Argon2id's 64 MiB at an unlock** (k109-repair-1): the run's memory is asked for, not assumed (`crypto::Error::Memory`). A run that finds none answers MEMORY (status 11), never WRONG: the log-in says to try again, and nothing is opened, or written in a slot, with a key that was not derived. Before, the memory was taken with `vec!`, whose failure panics: fs ended mid-unlock, and init started it again, locked. And the run's error path gave all zeros, which an unlock took as a wrong password and a slot change (useradd, passwd) would have wrapped the master key under.

| Bytes | What |
|---|---|
| 0 | magic `TaajSlot`, version (u32), generation (u64), slots in use (u32) |
| 24 | 32 slots of 124 bytes: |
| | - **tag** (16): BLAKE2b-128 keyed by the volume id, over `"TaajFS user" \|\| name`. It finds a name's slot without the name being written on the disk. Who knows a name can tell whether it has a slot; nobody can list the names |
| | - **costs** (12): Argon2id's passes, memory (KiB) and lanes, u32 each. **Bounded on read** (point 1): passes 1 to 16, memory 8 MiB to 256 MiB, lanes 1. A slot outside them is taken as no slot (the dummy runs), and the log says the slot block looks changed. Otherwise a changed block could make every start run fs out of memory, or hang it, with no way to log in |
| | - **salt** (16), random |
| | - **wrapped master key** (72): keyd's sealed form, as K184's slots (nonce 24, key 32, tag 16), sealed under the Argon2id output, with the volume id and the tag as associated data |
| | - **spare** (8) |
| 3992 | BLAKE2b-256 keyed by the superblock key, over bytes 0-3991: a second check, after the superblock's binding above, once a slot has opened the master key |
| 4024 | end |

**A slot is added, changed or removed only by fs, which holds the master key,** on requests from an administrator's session (below). Adding one wraps the master key under the new password's Argon2id output. Nothing ever writes the master key itself.

**The dummy slot:** an unknown name's tag matches no slot, so fs runs Argon2id anyway, with the costs of a real slot chosen by the tag (`slots[tag[0] % count]`, TheJat-WSL, mail 174) and a random salt, and the answer is "wrong name or password". Its time is then always some existing user's, whatever costs their slots were made at. A new user's costs (users-3's `NEW_PARAMS`) are only the fallback when there is no slot to take them from. It is not on the disk and takes none of the 32 slots, so it always has the costs a new slot gets (point 8). A real slot kept with lower costs is written again with the new ones at its next log-in, as users-3 does for `/etc/users`; until then its time differs, which tells only that the name is old.

## Requests (fs, on names of their own)

fs cannot tell init's shell from any other holder of `files`: an administrator's every program holds the root's. So the requests come on two names of their own (point 5), as `registry.give` and `settings.change` are given:

| Name | Request | Who has the name | What |
|---|---|---|---|
| `files.unlock` | `UNLOCK name password` | init's shell (the log-in) only | Opens the name's slot and mounts. `NotPermitted` for a wrong name or password, after one Argon2id run either way. Refused once the disk is unlocked |
| `files.slots` | `SLOT_ADD name password` | init's shell and an administrator's session; never handed on by Give or NARROW | A new slot, or a changed password for that name |
| `files.slots` | `SLOT_REMOVE name` | The same | Its slot is cleared. The last slot cannot be removed |

The password crosses one channel, from the shell to fs, both built into the kernel, and is wiped on both sides once used (users-3's `Secret`).

`useradd`, `passwd` and `userdel` (users-3) write `/etc/users` as now, and on an encrypted disk also send `SLOT_ADD` or `SLOT_REMOVE`. The slot is written first, then the list: a cut between them leaves a slot without a list line, which opens nothing the list will log in.

**The slot decides a log-in that unlocked the disk** (point 4). A cut in `passwd` between the slot and the list leaves the slot on the new password and the list on the old one. Then the first log-in after the start opens the slot with the new password and would fail the list's check, and if that user is the only administrator, no one could ever log in. So when `UNLOCK` opened a user's slot, that proves the password. If the list disagrees, the shell writes the list's hash again from the password just used, and logs it.

**What waits for the unlock** (point 6). Until a log-in, fs serves nothing, so whatever reads the disk at start waits: the registry's hold, settingsd, logd's file, net's settings and keyd. On an encrypted disk these start after the unlock. init starts them when fs says it is mounted, so the watchdog never sees them waiting. The system log is kept in logd's memory until then, and written once the disk is there. `crypt-root64-test` checks that nothing is ended while the disk is locked.

## Making an encrypted system disk

- **The installer** (K12, `install --erase-target`) asks for the first user's name and password, makes the target encrypted with `FEATURE_USER_SLOTS`, writes that user's slot, and writes `/etc/users` with them as the administrator. The first boot then asks for a log-in.
- **k109-3, as built (installer-gui-1, 2027-01-01; its journal has the whole design and its review).** What the line above left open:
  - **Where the password is asked:** in the installer's window (`installer`), the first user's step, twice, then once more after the encryption step as a rehearsal of the first log-in; printable ASCII only, 8 to 256 characters, not containing the name. The first start's log-in reads keys in the US layout, and a password typed in another layout here would not be the one typed there - the owner locked out of an encrypted disk. ASCII alone does not prevent that (AZERTY's and Dvorak's letters are ASCII too: the review's B3), so the password steps type in the US layout and say so, with the layout that is active shown. The field is the toolkit's secret field (widgets-1): never spoken, never copied, wiped.
  - **Two Argon2id runs, two salts:** the slot's (NEW_COSTS, `Sealed::create_with_users`) and the user list's hash (`users::NEW_PARAMS`), as `useradd` makes a slot and a list line. Both run before anything is written: no memory for either, and the disk is untouched.
  - **The keys:** the master key and the volume id from the kernel's random bytes (a zero id refused); the master key, the derived key and the password wiped once the volume is made.
  - **The command line** (`install`) writes only with `--plain`: it asks for no password, so it makes no encrypted disk, and it never makes a plain one that was not asked for. Encrypted installs are the window's.
  - **Plain in the window** only after two presses ("Do not encrypt", then "I understand: a plain disk"), with a warning, and "NOT encrypted" in the summary.
  - **No recovery key:** a lost password loses the disk, said before the choice. A recovery slot (as `mkvol --recovery`'s) is a later step.
- **`tfstool mkfs --encrypt=users`**, on the host, for test disks: the first slot's name and password from the command line.
- **An existing plain system disk stays plain (user).** Encrypting it in place is K184's "not in the first slice": every block written again. Default: only new installs are encrypted, and `useradd` on a plain disk says so once.

## Tests

- **Host:** the slot block's format (parse, write, MAC, both copies, a cut write), the tag, the dummy slot's time against a real one, a wrong password, a changed byte anywhere refused. In `taajfs`, and in `users` for the shell's side.
- **Boot (`crypt-root64-test`, new):** a disk made encrypted on the host with two users.
  - First boot: the log on the serial line shows the disk locked; a wrong password is refused; the right one mounts it and starts the session; the second user logs in later without unlocking again.
  - The disk image read on the host afterwards holds none of a dozen known strings (file contents, names, `/etc/users`' lines): the user's own test, made automatic.
  - A slot block changed on the host: the log-in refuses it, and the log says why.
- **The same on AArch64** (`aarch64-crypt-root-test`).

## Decisions for the user

**Decided by the user, 2026-12-15: all three as recommended** - unlocked at the log-in by each user's password; existing plain disks stay plain; installs encrypted by default (`install --plain` for a plain one).

1. **(user) Where the disk is unlocked.** Recommended: **at the log-in, by each user's password** (above). Others: a separate disk passphrase asked at boot before the log-in, as LUKS does (two things to type); or a key sealed to the TPM (no typing, but no protection against someone holding the whole PC, and TheTaaJ has no TPM driver yet: later, as a second way in).
2. **(user) Existing plain disks.** Recommended: **they stay plain; new installs are encrypted.** Other: encrypt an existing disk in place (every block written again; a long step that must survive a cut).
3. **(user) Encrypted by default at install.** Recommended: **yes**, with `install --plain` to choose a plain disk.

## Steps

1. **`k109-1`** (taajfs, tfstool; built 2026-12-15, journal NNN-k109-1 - an encrypted volume is not grown, so "grown" below is shrink only): the slot block, `FEATURE_USER_SLOTS`, `tfstool mkfs --encrypt=users`. Host tests: the format; the bounds on costs; the binding (an older copy put back is refused); one Argon2id run per unlock, whatever the name; a full, a grown and a shrunk volume keeping both places whole; fsck and `tfstool check` knowing them.
2. **`k109-2`** (fs, shell, init): locked start, `files.unlock` and `files.slots`, the log-in unlocking, the slot deciding a log-in, `SLOT_ADD`/`SLOT_REMOVE` from `useradd`, `passwd` and `userdel`, the services that wait started after the unlock; `crypt-root64-test`.
3. **`k109-3`** (installer): encrypted installs; the AArch64 test. Built as `installer-gui-1` (2027-01-01) for x86-64; the AArch64 test not yet.
4. With users-4: keyd's ring unlocked by the same password.

## Alternatives not taken

- **A block layer under TaajFS** (dm-crypt's place, the item's first wording): a second encryption, and no authentication of the tree unless it adds its own. K184's sealing already does both, for every TaajFS volume.
- **Names in the clear beside the slots:** faster to find, but anyone with the disk would learn the users' names. The keyed tag costs one BLAKE2b.
- **Trying every slot with the password:** hides even whether a name exists, but a log-in runs Argon2id once per slot (64 MiB each), which grows with the users.
