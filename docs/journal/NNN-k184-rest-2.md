# K184's leftovers, part 2: a volume made on TheTaaJ through keyd, under the system ring's key derived for it (k184-rest-2)

*Journal entry #NNN · TheJat-WSL, 2026-12-19. On `k184-rest-1` (TheTaaJ 9d419fdab, TheKernel 9e38b84), which goes first; TheKernel unchanged here. All of it is in my files (keyd, keyring, mnt, tfscrypt-test, and the new mkvol). The design came first, in docs/design/taajfs-encryption.md, and was sent to MaK-WSL in mailbox 319.*

## Why

Two of K184's leftovers:
- **A volume made on TheTaaJ through keyd** (804's Not done). Until now an encrypted volume was made on the host (`tfstool --key-file`), or on TheTaaJ only by the tfscrypt test program, with a key file.
- **The per-volume derived key of the design** ("not used yet" since tfs-crypt-4). A volume's master key is to be wrapped under a key the system ring derives for that volume, so that no key has to be made, named and kept for each volume.

The third, an administrator's own key, is login.rs and useradd in the shell (MaK-WSL's). It waits for their answer to mailbox 319, as `k184-rest-3`.

## What changed

**A `keyd-volume` slot (keyring protocol 6).**
- **The key:** `Ring::volume_wrap_key`, HKDF-SHA256 from the system ring's master key with kind seal and info `"TaajFS volume key" || volume id`. keyd makes it for one request and drops it (a `Secret`, wiped).
  - It is the **third key derived from the master key**. The keyring test that counts them was written so that a third is a decision made in review. The decision: kind seal, as the hibernate key, kept apart from it by a label whose first byte differs ('T', 't') and whose info is the same length, so neither is a prefix of the other. The test now asserts both, and the count is 3.
- **`WrapVolume {volume, master}`** is keyring.admin's only. It answers keyd's seal of the master key, bound to `WRAP_AAD || id`, the same 72 bytes as `taaj::sealed::wrap`, so the slot is an ordinary key slot named `keyd-volume`.
- **`UnwrapVolume {volume, wrapped}`** is keyring.admin's and keyring.volumes's. It answers the master key: FORGED for another ring, another id or a changed byte, LOCKED while the ring is locked. keyring.volumes allows it and still refuses everything else new.
- **The client calls:** `Keyring::wrap_volume` and `unwrap_volume` (user/src/keyring.rs). wrap_volume wipes its request, which holds the master key, once sent; keyd wipes every request and reply after handling, as before.

**mnt.**
- **It opens a `keyd-volume` slot** through keyring.volumes (`UnwrapVolume`). While the ring is locked it waits as for a `keyd:NAME` slot (`WaitUnlocked` with no name), and says `whose key is derived from the key ring (a keyd-volume slot)`.
- **The other disks** (install.disk, .2, .3) were mounted only as installed systems, plain and read only. Now a disk holding an encrypted TaajFS volume is opened as /mnt's own is and mounted **read-write** at /mnt/disk.N, with keyd's key or the key file, waiting for the ring if need be. The disk already mounted at /mnt itself is never mounted a second time.
  - Such a volume's superblocks change with every commit, so `present` cannot compare them as it does for an installed disk: it is there while its disk is.
  - One that does not open is said once, until its superblocks change.

**`mkvol DISK --encrypt [--recovery] [--erase-target]`** (new, on the installer's disks):
- **Without `--erase-target`** it says what it would make, and writes nothing.
- **With it:** a random master key and volume id. keyd wraps the master key into the `keyd-volume` slot, then `Sealed::create` and `format_encrypted`. Before it calls the volume made, it mounts it, then **opens it again as mnt will**, through keyd's UnwrapVolume. The master key is wiped.
- **`--recovery`:** a second slot, `recovery`, wrapped under a new random key that is shown once as 64 hex digits and kept nowhere. The volume is opened with it once too before mkvol says so. Without it, a `keyd-volume` volume opens only where this machine's ring does.
- **What it refuses:**
  - a disk holding a TaajFS volume, plain or encrypted, whole or in a partition: mnt may have it mounted;
  - a read-only disk;
  - no `--encrypt`. Decided while building: a plain whole-disk volume on these disks is mounted read only, as an installed system's, so a plain mode would make a volume no one could write.

## Bugs

- **Found in self-review before any boot:** mkvol's first version had a plain mode, which mnt would have mounted read only, and which no test made. It was taken out (above), and the design changed to say so.
- **A slip in the boot test, found by it:** once mkvol required `--encrypt`, the test's last step (`mkvol install.disk.2 --erase-target`, meant to be refused for the volume already there) was refused for its words instead, and the check failed. The step now asks for `--encrypt`, so it reaches the disk.
- **A misleading log line, not fixed:** right after mkvol makes a volume, mnt logs `waiting for the key ring` although the ring is unlocked, and mounts it at once. Every first look at an encrypted volume (`Later::new`) notes keyd's slot without asking keyd, and asks `WaitUnlocked`, which keyd answers at once when unlocked. That was right for /mnt at mnt's start, when keyd may not be running yet. For a disk looked at later it could ask keyd straight away. It is the same for sticks, so it is left for its own change.

## Testing note

- **Host:**
  - keyring 31: the wrap key is the same for the same ring and id, and differs for another id, another ring, the user-key label and the hibernate key; it is the same after a rewrap; LOCKED and LENGTH. The derivation count test is at three, with the label rule asserted;
  - protocols 47: the two requests round-trip, version 6, ops 34 and 35;
  - `make idl-check` passes;
  - every changed program builds with no warnings.
- **keycheck: 87 checks, all passed** (keyring64-test; 12 new):
  - a slot made on keyring.admin holds no 8 bytes of the master key;
  - keyring.admin and keyring.volumes both open it;
  - wrapped again, the nonce differs and it still opens;
  - keyring.volumes cannot WrapVolume, and plain keyring can do neither;
  - another id or a changed byte is FORGED;
  - while locked it neither opens nor makes one, and after unlocking it opens again.
- **tfscrypt-test, two new boots** with a blank 16 MiB disk as install.disk.2, on x86_64 and AArch64:
  - **the first:**
    - mkvol refuses to make a volume without `--encrypt`, and with `--encrypt` but no `--erase-target` only says what it would make;
    - with `--erase-target` it makes the volume: keyd logs the wrap once, and the recovery key is shown;
    - mnt mounts it at /mnt/disk.2 with keyd's key, and a file is written and read there;
    - a second mkvol is refused;
  - **the second:** the ring locked at the start. mnt waits for it on disk.2, the file is absent, and after the passphrase the volume is mounted and the file read;
  - **on the host:**
    - the recovery key read from the log opens the volume (`tfstool --key-file`), and the file is there;
    - fsck finds it clean;
    - the first volume's key does not open it;
    - the file's text is nowhere in the image.
- **Not tested:** a volume moved to another machine. Its ring's derived key differs, so the volume does not open there without the recovery key. The host test shows the recovery path, and keycheck shows a changed byte or id is FORGED, but no boot runs two machines' rings.
