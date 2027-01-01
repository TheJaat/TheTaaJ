# installer-gui-1: the installer in a window - the disk chosen and confirmed by name, the first user made, the disk encrypted by default (K12, K108, K109's k109-3)

*Journal entry · MaK-WSL, 2027-01-01. Branch `installer-gui-1` in TheTaaJ and in TheKernel, from origin/main fab70a843 (TheKernel dfa23ac). K12 (the installer), K109's third step (`k109-3`, the installer half of "installs are encrypted by default"), K108 (the first user is an administrator).*

## Why

Until now TheTaaJ was installed by a command, `install --disk N --erase-target` (entries 257, 291, 316). It erased the whole disk with no second question - "so that a script and a test can run it" - made a plain TaajFS, copied every file of the running system, users and keys included, and asked for no user. A person installing TheTaaJ on a PC needs:

- a window, with each step said (the screen reader), and nothing done by the keyboard alone that a mouse is needed for;
- to see which disk is which - its size, its model, what is on it - before anything is written;
- a confirmation that cannot be given by accident;
- the first user made at install, an administrator (K108): the installed system then starts at the log-in, never with the open "no users yet" session;
- the disk encrypted by default (the user's decision 3 for K109, 2026-12-15), the password the first user's log-in password ("unlocked at the log-in", decision 1). `docs/design/disk-encryption.md` planned `k109-3` and `install --plain`; neither was built (the audit's section 16: "K109 Built - the installer half its design plans was never built").

An installer destroys data when it is wrong. This step is built around that: every rule below says what keeps a wrong disk from being erased, and what keeps a disk from being left plain, or half written, without the person knowing.

## The design (reviewed before any code)

### What the pieces are

| Piece | What | Where |
|---|---|---|
| **`install` crate** (new, host-tested, `no_std` + `alloc`) | Everything an installer decides: the partition plan, which disk a command line means, what is on a disk (its table and file systems, read from sectors given to it), the disk's identity and the confirmation phrase, the first user's name and password checks and strength, the encryption's parameters, which files of the running system are not copied, and the window's steps as a state machine | `install/src/*.rs` |
| **The engine** | The writing: the disk's identity checked again, the old table erased, TaajFS made (encrypted or plain), every file copied, the first user written, the EFI system partition, then the partition table - last. Used by both programs: `#[path]` included, as `common/` is | `user/src/bin/common/install_engine.rs` |
| **`install`** (the command, kept) | `--list`, `--disk N`, `--erase-target` as before, now with `--plain`: on the command line only a plain disk is written (below) | `user/src/bin/install.rs` |
| **`installer`** (new, the window) | The steps below, on the toolkit's stable interface (v3.x: `Form`, `TextField`, `List`, `Button`, `Label`); the engine in a thread of its own so the window answers during the copy | `user/src/bin/installer.rs` |
| **The disk's model** | block protocol version 5: `Model` (request 14) answered with the disk's model text by nvme and ahci (from their identify data), usbstorage (INQUIRY's vendor and product); blk (virtio has none) and older drivers answer BAD_REQUEST, and the installer shows the kind it knows nothing of as "disk" | `kernel/abi` (TheKernel), `idl/block.idl`, `user/src/block_service.rs`, drivers |

### The window's steps

1. **Welcome.** What the installer does, that the disk chosen will be erased, Tab and Enter to move, Escape to leave at any step before the copy starts (nothing has been written by then).
2. **The disk.** A list: each disk besides the system's (init's `install.disk`, `.2`, `.3`), as "Disk N: MODEL, SIZE", and under the list what is on the selected one:
   - its table (GPT, MBR, none) and each partition: its size, its kind (EFI system partition, TaajFS, TaajFS encrypted, FAT, exFAT, NTFS, ext4, Linux swap, other) and its name where GPT has one;
   - "blank" when the first and last MiB hold only zeros;
   - a read-only disk is listed but cannot be chosen ("read-only"); a disk too small says the least it needs.
   With no disk: "There is no other disk to install on - only the one TheTaaJ is running from." and only Close.
3. **The first user.** Name, password, password again. As typed: the name's rule (users::valid_name: 1 to 32 of a-z 0-9 - _, a letter or _ first), the password's strength (weak, fair, strong) and what is wrong (fewer than 8 characters, more than 256, the two differ, not plain printable ASCII, contains the name). Next only when the name is valid, the two passwords match and the password passes the checks. The password fields show one `*` a character; the screen reader says "password, N characters", never the text. They become user 1000, an administrator (K108).
4. **Encryption.** "Encrypt the disk (recommended)" is chosen when the step opens. Its text: the password of step 3 unlocks the disk at each start; a lost password loses every file, there is no recovery key. The other choice, "Do not encrypt", shows a warning ("anyone who has the disk can read every file on it, without a password") and needs a second press on "I understand: a plain disk" before Next is allowed. Going back and forth keeps the choice; nothing but those two presses makes it plain.
5. **Confirm.** A summary: the disk (number, model, size, what is on it now - the survey again, read fresh), encrypted or plain, the user's name. Then: "Everything on disk N will be erased. To go on, type: erase disk N" and a field. **Install** is pressed only when the field holds exactly that phrase; Back clears it. Any other text, a prefix, another disk's number, an empty field: Install says why and does nothing.
6. **Installing.** Progress: erasing the old table, preparing the encryption (Argon2id, some seconds), making TaajFS, copying files (N of M, a bar), the first user, the EFI partition, the partition table, writing it all to the disk. No Cancel once started (a stop in the middle leaves an unusable disk; the Confirm step is the last way back). Escape and the close box are refused while it runs, said once.
7. **Done:** "TheTaaJ is installed on disk N. Take out the installation medium, then restart: the menu's Restart, or `reboot` in the terminal." and Close. The installer does not restart the machine itself: switching off and resetting are asked on `init.power`, which the shell keeps and "gives to no program" (K28, init.rs; askoff tests it) - an installer holding it would be the first program to. **Failed:** what failed, and what the disk is now (below); only Close.

Keyboard: Tab and Shift+Tab move, Enter presses or goes on, Space presses a button, the arrows move in the disk list, Escape is Back (Welcome: leave). Every step says its title and its first line to the screen reader when it opens (`app.say`), then the focused widget as the toolkit says it (`app.read`), the password fields excepted (above). Colours are the theme's roles only (`Role::Alert` for the warnings), redrawn on `AppEvent::Theme`.

### Safety: which disks can be written

1. **Only the installer's disks.** The programs reach disks only by the names init registers for disks besides the system's: `install.disk`, `install.disk.2`, `install.disk.3`. The system's disk - the one TheTaaJ was started from since boot-stick-1 (entry 821), the stick or the disk - is never among them: init gives it to fs as `boot.disk`, and starts a driver per other disk under those names (`init.rs`, `start_target`). So the disk TheTaaJ runs from, and everything on it (its swap file, its hibernation image, its log), cannot be written by the installer: there is no handle to it. The CD is no block disk at all. The host test `the_system_disk_is_not_a_target` holds `devices::target_name` to those three names, and the boot test checks the system disk is untouched by hash.
2. **Who may run it.** Both programs' manifests name `install.disk*`, which only init's shell and an administrator's session hold (the shell's `USER_NAMES` has none of them): a user's session starts `installer` with no disks, and it says "only an administrator can install".
3. **One disk, chosen, never guessed.** The command with several disks and no `--disk N` writes nothing (as entry 291). The window has no default: the list starts with no disk selected, and Next is refused until one is.
4. **The identity checked before the first write.** When a disk is chosen, the installer keeps its identity: its number, its size in sectors, its model, and a BLAKE2b-256 of its first and last 1 MiB. The engine reads all of it again as its first act; anything different - another stick put in the same port, a disk written by something else since (mnt) - and nothing is written: "disk N changed since it was chosen: choose it again". The summary of step 5 is also made from a fresh read.
5. **Disks in use besides the system's.** mnt may have mounted a volume of an installer's disk at /mnt (a FAT stick, a Windows NTFS partition; TheTaaJ's own at /mnt/disk.N). That is the person's data, not the running system: the survey names it ("mounted at /mnt", where the disk is the one mnt found) and the phrase confirms erasing it. mnt's own guard (J67, entry 58e07f15f's "mnt writes nothing once the volume on the disk is not the one it mounted") stops mnt writing over the new system afterwards. Refusing such disks would refuse every PC whose only other disk is Windows' - the one case an installer erases on purpose.
6. **The confirmation phrase** is `erase disk N`, N the chosen disk's number, typed exactly (spaces at the ends ignored, nothing else). It names the disk, so a phrase typed for disk 1 never confirms disk 2, and it cannot come from Enter pressed repeatedly. The phrase is checked by the engine's caller against the disk the engine is given, not only by the window (`install::confirm::Confirmed`, made only by `confirm(phrase, &chosen)`, is what `run` takes).
7. **The command line** keeps `--erase-target`, the script's confirmation (the flag's name says what it does), and now writes only with `--plain`. Without it: "install: an encrypted install makes its first user - run `installer` (the window), or give --plain for a disk that is not encrypted; nothing written". So no command line leaves a disk plain that did not say `--plain`, and none is encrypted without a user to unlock it. (The install tests and the stick tests gain `--plain`.)

### Safety: what a failure leaves

The engine writes in this order, each step flushed (the disk's FLUSH) before the next:
1. the identity checked (above); the boot files read; the first user's hash and, encrypted, the slot's Argon2id run - **all before any write**, so a missing loader, no memory for Argon2id (`taaj::sealed::derive` None) or bad input leave the disk as it was;
2. **the old table erased**: the first MiB (protective MBR, GPT, the BIOS loader's gap, and any whole-disk TaajFS or FAT boot sector) and the last 33 sectors (the GPT's copy) written with zeros. From here the disk has no table: no firmware boots it, no fs finds a volume on it, mnt mounts nothing of it;
3. TaajFS made in the second partition's place and every file copied, then the first user;
4. the EFI system partition: FAT, the kernel and its signature, the menu, `boot.state`, the loader `EFI/BOOT/BOOTX64.EFI` last;
5. **the partition table and the BIOS loader, last**; then a final FLUSH.

So a failure at 3 or 4 - a write error, the disk gone, a file that cannot be read - leaves a disk with no table: not bootable, nothing mounted from it. The window and the command say so: "The installation did not finish (WHY). Disk N now has no partition table: it does not start and holds nothing usable. Its old contents are lost. Install again." A failure at 2 says the old contents may be partly lost. A failure at 5 (the table half written) leaves both copies' CRCs to decide: a table whose CRC holds describes complete contents, since everything it points at was flushed before it. Nothing before step 5 can look like an installed system.

### The first user (K108)

Written into the new TaajFS by the engine, as `useradd` writes them (login.rs), with the `users` crate's own functions:
- `/etc/private` (`users::private_list("")`), then `/etc/users` (`users::add` of the name as an administrator with a new salt and `users::NEW_PARAMS`, `users::format`), then `/etc/users.made`;
- `/home` and `/home/NAME`, owner and group the user's number (1000), mode 0700.
The installed system then finds users at its first start (`users::start`: Login), so it asks for a name and password at once - no open session, no "useradd makes the first" line - and the user logs in as an administrator. Key rings are made by keyd at the first log-in as for any user (users-4).

**Not copied from the running system** (`install::copy::left_out`, host-tested): the user list and its mark (`etc/users`, `etc/users.old`, `etc/users.made`, `etc/private`), key rings and host keys (`var/keys`), SSH keys (`etc/ssh/authorized`), homes (`home`), who is logged in (`var/session`), hibernation (`var/hibernate`, `var/hibernate.used`), swap (`var/swap`), the log (`var/log`), the key of a /mnt volume kept in the clear (`etc/mnt/key`), the update state (`var/sysupdate`), services kept on (`etc/init/enabled`, as before), and the half-written `*.new` files of settingsd and init. A live medium's users and secrets never reach the installed disk. Before, `install` copied them all: an installer run from a machine with users made the new machine open to them with their passwords, and gave it the old machine's host keys (Bugs, below).

### Encryption (K109's `k109-3`, the design's "Making an encrypted system disk")

- The TaajFS partition is made with `taajfs::seal::Sealed::create_with_users` and `taajfs::format_encrypted`, as `tfstool mkfs --encrypt=users` makes crypt-root64-test's disk: a new random 32-byte master key (the kernel's random bytes), a random volume id (never zero), the first user's slot - its name's tag, a random 16-byte salt, `taajfs::slots::NEW_COSTS` (Argon2id, 64 MiB, 3 passes, 1 lane: within the slot's bounds, checked by `Costs::bounded`), the master key wrapped under Argon2id(password). The master key is wiped after the volume is made; the password and the derived key are wiped as soon as the slot and the hash are made.
- The user list's hash is a second, separate Argon2id with its own salt (as useradd's slot and list are): the slot decides the unlock and the list the log-in (the design's point 4).
- At the first start the file service finds the volume locked and the log-in asks for a name: that user's password unlocks the disk and logs them in, in one typing (k109-2). No separate disk passphrase.
- **Plain** only by the two presses of step 4, or `install --plain`. The summary says "NOT encrypted" in `Role::Alert`, and the log says `[installer] plain install: the disk is not encrypted (chosen)`.
- Host tests (`install::encryption`): the costs a new slot gets are NEW_COSTS and bounded; a volume id of zeros, costs out of bounds and an empty name are refused; a plan is encrypted unless plain was acknowledged; an encrypted volume made by the engine's own function on a memory device opens with the user's password, not with another, and holds the copied file and `/etc/users` (through `taajfs`'s test crypto).
- The AArch64 test of the design's step 3 is not in this step (Not done).

### What is not there to set

The brief asked for the time zone, the keyboard layout and the language "if those settings exist". settingsd keeps `keyboard.layout` and `time.zone` (the review, R2), but nothing applies them at start: the time zone is libc's `TZ` per program (J103), the display's layout is set only while it runs (`display layout`, the Settings window), and on an encrypted disk settingsd starts only after the log-in; there is no language setting. So the installer sets none of them (Not done). It says on the user step that the first start's log-in uses the US layout, and accepts only plain ASCII passwords: a password typed in another layout here would not be typed the same at a log-in in the US layout, and on an encrypted disk that would lock the owner out.

### Testing (planned)

- **Host:** `cd install && cargo test` (in kernel64-test): the plan (sizes, a disk too small, the cap on TaajFS's size, encrypted and plain); the command line (`--plain`, `--list` alone, a number out of range, a flag twice); the choice (none, one, several, a number not there, read-only); the survey (blank, MBR with FAT/NTFS, GPT with ESP/TaajFS/Linux, a damaged primary GPT, a table that lies about sizes - fuzzed: any sectors give a survey, never a panic); the identity (a changed byte in the first or last MiB, a changed size); the phrase (exact, trimmed, other numbers, prefixes, empty - fuzzed); the name and password checks and the strength (fuzzed: never a panic, never a password accepted that the log-in's reader could not type); the encryption parameters; `left_out`; the wizard's steps (no path to Installing without a Confirmed for the chosen disk; Back clears the phrase; changing the disk clears it; plain only after the acknowledgement).
- **Boot: `installer-gui64-test`** (new): the live PC from the ISO with its test disk (/boot and `installer` on it) and two blank NVMe disks; the installer started from the terminal and driven by keys (the gui tests' way), screenshots at each step:
  1. **cancel:** to the Confirm step for disk 1, a wrong phrase (refused), then Escape back to Welcome and out: both target disks' SHA-256 the same before and after, and the system disk's;
  2. **encrypted:** disk 1, user `ada`, encrypted, the phrase, Install, Done; disk 2 untouched (hash); the host reads disk 1: no plain text of a known file (as crypt-root64's check), `tfstool` opens it with ada's password and finds `/etc/users` (ada, administrator) and the copied files, and no `var/keys` or `home` but `home/ada`;
  3. **the installed disk boots alone, by UEFI:** the disk locked, the log-in asks, a wrong password refused, ada's password unlocks and logs in as an administrator (no "no users" session); a file written and read back, then `ls /home`; screenshots; then **by SeaBIOS** the same disk, logged in again;
  4. **plain:** disk 2 installed plain by the window (the two presses), booted by UEFI: the log-in asks for the user (users exist), and the host reads `/etc/users` in the clear.
- **The boots this touches:** installer-gui64-test, install64-test (gains `--plain`), stickinstall64-test and satainstall64-test (`--plain`), boot64-test, users64-test, crypt-root64-test, crypt-restart64-test, tfscrypt64-test, devmgr64-test and ahci64-test (`install --list`'s lines), nvme64-test (Model), gui64-test.

## The design review, round 1 (an independent reviewer, with an adversarial round on data loss and security)

Verdict: **not clean** - three blockers and a set of should-fixes. What held: the system disk is never reachable under an installer's name (`start_target`, init.rs:1976, and the SATA extras, init.rs:2916-2950; target drivers start once, so disk N is the same disk all boot; USB disks get only `usb.disk.N`, init.rs:3418); a user's session and logind's have no `install.disk*`; the encryption parameters; the first MiB's erase hides any table and a whole-disk TaajFS from fs and mnt; no path to a plain disk but the two presses or `--plain`.

Blockers, and what the design now says:
- **B1. mnt keeps writing into the new install.** mnt's guard re-reads only its own volume's boot sector or superblocks (mnt.rs:112-119, 952). A FAT, NTFS or ext4 partition past the first MiB keeps its boot sector through the erase, inside the new TaajFS's region, so the guard passes and mnt's later writes land in the new system. **Change:** a mnt request "release disk N" (flush, unmount, refuse to mount it again this boot), sent by the engine before the first write, which does not go on without mnt's answer; the erase also zeroes the first 64 KiB of every partition the survey found; the survey learns "mounted at /mnt" from that same service.
- **B2. The toolkit has no password field.** `Form::spoken` reads a field's text aloud (gui/src/widgets.rs:667), `App::read` sends it after each event, and `TextField` draws the text, copies a selection and makes unwiped Strings. **Change:** a secret field in gui's stable interface (a minor version): one `*` a character, spoken "password, N characters", no selection or copy, its room reserved once and wiped on drop, compared in place; the input method off while it has the focus; host-tested.
- **B3. ASCII alone does not prevent the lock-out.** A password typed in AZERTY or Dvorak is still ASCII, and the live display may be in another layout (`display layout`, Alt+Shift). **Change:** the password steps switch the display to US and say so (on screen and aloud), or refuse while another layout is on; and the password is asked once more after the encryption step, as a rehearsal of the first log-in.

Should-fix, taken into the design:
- **S1** the identity gains the disk's serial number (NVMe identify SN, ATA IDENTIFY words 10-19) beside the model (block request 14 answers both); `Confirmed` is not Clone, is moved into `run`, and is checked against an identity read at the Confirm step; the command line's constructor is accepted only for a plain plan.
- **S2** one installer per disk: Install moves to Installing before the thread starts, and the engine takes an exclusive claim on the disk.
- **S3** a target holding a TaajFS with the running system's volume id is refused.
- **S4** before the table is written, the new volume is opened as the installed system will open it (encrypted: with the user's password) and `/etc/users` read back, the user an administrator; only then the table.
- **S5** the old data is not erased by the install: DISCARD of the whole disk where the driver takes it, and the encryption step says an old plain disk's data may still be read until overwritten; tested with a target pre-filled with a marker.
- **S6** `left_out` adds `var/wifi`; `etc/settings` is copied without `servicefile::settings::GUARDED_PREFIXES`; an allowlist considered.
- **S7** the table's order: BIOS stage1 and stage2, the backup entries and header, the primary entries and header, FLUSH, then sector 0 (the protective MBR) last, FLUSH - without sector 0 nothing reads either GPT.
- **S8** power: a warning on battery; Restart from the menu asks while an install runs.
- **R2, R3** wrong claims corrected: settingsd keeps `keyboard.layout` and `time.zone`, but nothing applies them at start; USB disks are never installer targets (so no usbstorage model, and installing to a USB disk is Not done).
- **R4** 4Kn NVMe disks: the GPT and FAT are written in 512-byte sectors, which a 4Kn disk's firmware does not read (today's installer too): refused, with a message, until the engine writes 4 KiB sectors.
- **R5** the cancel test cannot hash the running system disk (it is written all the time): it checks the target disks by hash, and the system disk's table and volume id.
- **R6** `/home` stays root's, 0755; only `/home/NAME` is 1000, 0700. Per-user keys (FEATURE_USER_KEYS, `home_keyed`) are not turned on at install, as crypt-root64's disk has none (Not done).
- **R7** `install.disk`, `.2`, `.3` added to `taaj::session::ADMIN_ONLY`, so the compile-time checks hold it; NotFound on all three names is "not an administrator", a name whose channel is closed "no disk there".
- **R8** the command line needs `--disk N` with `--erase-target` even when one disk is there.
- **R9** tests added to the plan: a Windows-like target mounted by mnt with a write during the install; failure injection (the block protocol's FAIL, CRASH_AT) in the copy and in the table; Install pressed twice; `left_out` checked on the installed disk.
- **R10** the model and serial from the disk shown as printable ASCII, trimmed, capped; the survey names BitLocker (done) and a hibernated Windows; Done mentions the firmware's boot menu (no NVRAM entry is written).

Round 2 of the review waits for these changes.

## What changed

(Written as it is built.) So far, in this branch:
- `taajfs::partition::table` (host-tested, fuzzed): a disk's whole table - every GPT entry with its type and name, or the MBR's entries in use - for the survey; `partitions_of` (fs's and mnt's) reads through the same code, its results unchanged.
- The `install` crate begun: `plan` (moved from install.rs), `command`, `identity`, `confirm`, `survey`.

## Not done

- **Installing beside another system** (resizing its partitions): not in this step. Nor installing into free space beside other partitions without resizing: looked at, and left - the plan would have to pick a gap among partitions it does not own and the BIOS loader's gap before the first partition would be another system's; an installer that erases a whole disk is the safe first step.
- **A Microsoft-signed shim** for Secure Boot with the PC's own keys: the user has not decided (K107).
- **The time zone, keyboard layout and language**: none is a machine setting read at start (above).
- **The AArch64 test** of an encrypted install (the design's k109-3 names one).
- **The graphical log-in screen** (`login-screen-1`, unmerged): the installed system's first start asks for the log-in in its first terminal, as main does today; with login-screen-1 merged it is that screen, the same user list.
- **A recovery key** for an encrypted install: none; a lost password loses the disk (said in step 4).

## Bugs

(As found.)

## Tests

(Only what ran.)

## Testing note

`make installer-gui64-test` (new) boots the live ISO with two blank NVMe disks, drives the installer window by keys - a cancelled install (disks hashed before and after), an encrypted install with the first user, a plain one - and boots each installed disk alone by UEFI (and the encrypted one by SeaBIOS), logging in with the user made. `install64-test` and the stick install tests now pass `--plain`.
