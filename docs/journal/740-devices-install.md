# The installer: not built, and why

*Journal entry #740 · K12 (MaK-WSL/devices), looked at overnight on 2026-11-30 on MaK-WSL/sched's session (the user's order: build the lanes, nothing merged). Nothing is built. This entry says what K12 waits for.*

## What K12 needs

An installer copies a running TheTaaJ onto the machine's own disk, so that it boots from there:
1. **A GPT** on the disk, with TaajFS's partition (K11: done, entry 236, `tfstool gpt` on the host).
2. **The files**, copied into that partition.
3. **Something the firmware starts**, and a kernel it finds.

Step 3 is K134's question: *where kernels live and how they are updated*. There are two answers:
- **On an EFI system partition** (FAT), written from TheTaaJ. The `fat` crate already reads and writes FAT (J68, entry 248); its service is not finished.
- **Read from TaajFS** by a loader that understands it. This needs a TaajFS reader in both loaders, BIOS and UEFI.

The user put K134 aside on 2026-11-30, to decide later. Whichever is chosen decides most of K12: which partitions the installer makes, what it writes into them, and how a kernel is replaced later.

## Also needed, either way

- **Writing a whole disk from a program.** Today only `fs` is given the disk's writing channel ("disk"); the shell has the read-only one. An installer needs a raw disk that is not the one the system runs from, and the right to write it. Who may have that is a policy decision (init's namespaces).
- **The boot files themselves.** A system booted from the ISO cannot read the CD (there is no ATAPI or ISO 9660 driver in the system). The loader and kernel would have to come with the files on TaajFS, or the CD be made readable.

## Bugs

None: nothing was built.

## What is still missing

All of K12, after K134's answer. Once that is decided, the installer's steps are listed above.

## Testing note

Nothing to test: nothing was built here. The installer that came later has `make install64-test`.
