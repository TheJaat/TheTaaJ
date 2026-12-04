# /mnt: a FAT volume on a second disk

*Journal entry #320 · J67 and J68's service, in a branch (`files-1`) stacked on `net-7`. Begun on 2026-11-29 (`j67-mnt`: finding FAT partitions, the `mnt` program) and then waiting for the desktop lane's shell work; finished on TheJat-WSL/ci, 2026-12-03, at the user's word ("start building files-1").*

## Why

J68 (entry 248) gave the system a FAT file system - the `fat` crate and `FatStore`, held to mtools and fsck.fat - and nothing that served one. A stick or a card made on another machine, a disk with a FAT partition: all of it unreachable. J67 is the service, and the place in every program's namespace: `/mnt`.

## What it is

- **`mnt`** (`user/src/bin/mnt.rs`): the request loop every file service shares (`common/serve.rs`), on a `FatStore` over the disk's sectors through a window of shared memory. It looks at the disks besides the system's - by the names init serves them by for the installer, `install.disk`, `.2`, `.3` (K76) - and mounts the first with a FAT volume: the whole disk (as sticks and cards are made), or a FAT partition found in its MBR or GPT (`taajfs::partition::find_fat`). With none, `/mnt` is an empty directory that cannot be changed. It says which: `[mnt] ready: install.disk's Fat32 at sectors 0 to 131071, ... at /mnt`.
- **Started by init** from its own file (`user/services/mnt.service`, K143): its two channels (changing, and reading only), its crash record and its hold (K148, K146), watched as fs is (K145).
- **In the namespace**: the shell is given `mnt` and `mnt.look`; every program whose manifest gives it `/tmp` gets `/mnt` the same way - read-only where `/tmp` is (`ls`, `cat`, `wc`...), changing where it changes (`cp`, `write`, `rm`, `mkdir`...).
- **The installer writes the same disks.** A volume mounted and then installed over would have `mnt`'s idea of it written onto the new system. So before each write `mnt` reads the volume's boot sector again; if it is not the one mounted, nothing is written, and it says so.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which disks | The other disks, by the installer's names | The system disk's EFI partition: `kernels` writes it (K132) through another channel, and two writers that do not know of each other is how a FAT is damaged |
| Which volume | The first FAT volume found | One mount point per volume (`/mnt/2`...): nothing yet has more than one; the namespace (J62) can take more later |
| The installer and `mnt` on one disk | `mnt` checks the boot sector before each write | The installer asking `mnt` to let go: a protocol between them for a case a check covers |
| Who gets `/mnt` | Whoever gets `/tmp` | Every program: the manifests (K105) say what each may reach, and `/mnt` is files like the others |

## Bugs

- **The registry did not start, and nothing after it worked.** With `mnt` and `mnt.look` in the shell's namespace, init's message telling the registry that namespace was 263 bytes, and init wrote it into 256: `InvalidArgument`, and no registry. Fixed: a message's room. Nothing at all ran - the boot's own log said why in one line.
- **`mnt` is not a program init could start**, at first: services are started from the programs the kernel carries (`programs.rs`), and `mnt` was not among them.
- **The test's disk was its own log** (the image and the boot's log had one name): the second disk had 0 sectors.

## How I checked it

- **`mnt64-test`** (new, in test64): two boots of the PC with a second disk made on the host - one FAT32 volume throughout on virtio, and an MBR with a FAT16 partition at sector 2048 on NVMe - with `hello.txt`, a long name and `dir/note.txt` put there by mkfs.fat and mcopy. At the machine's shell: `ls /mnt`, `cat` of both files, `write`, `mkdir`, `cp` into the new directory, `rm`. Then on the host: mtype finds what was written and copied, mdir finds the removed file gone, and `fsck.fat -n` finds both volumes clean.
- `servicefile`'s tests (the delegable handles); the whole of `make test64` (see the night's report).

## Not done

- **A second TaajFS disk** at `/mnt`: `mnt` serves FAT only. `fs` could serve another TaajFS disk the same way - a store over another disk.
- **A USB stick that is not the system's disk**: the USB driver serves a stick only as the system disk; the other disks are PCI's.
- **The system disk's EFI partition** (see the decisions), **more than one volume**, and **the boot-sector check** is not driven by a test (an install over a mounted volume, in one boot).

## What I learned

The work that waited three days for the desktop lane needed none of it in the end: services described in files (K143) and manifests (K105) moved init's and the shell's lists out of the code meanwhile, and a new service became a file and a line. What broke was a buffer sized for the namespaces of the day.

## Testing note

Start: `make run64` with a second disk that is FAT (e.g. `mkfs.fat -C stick.img 65536` and `-drive file=stick.img,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0`)

| Type | You should see |
|---|---|
| (at boot, in the log) | `[mnt] ready: install.disk's Fat32 at sectors 0 to ..., at /mnt` |
| `ls /mnt` | the volume's files |
| `write /mnt/note.txt hello`, then `cat /mnt/note.txt` | `hello` |

Automated: `make mnt64-test`.
