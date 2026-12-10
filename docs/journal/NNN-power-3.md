# Hibernation's first step: an image of memory written, sealed and checked on the next boot (power-3: K245)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, Track C's wave 3, fourth branch. Stacked on `power-2` (syscall 76 follows its 75; nothing else of it is needed).*

## Why

K245 asked for hibernation: the machine's memory written to the disk, the power switched off, and the machine back as it was at the next start. Its first testable part, asked for tonight: a consistent image of memory written, and verified on the next boot - without ever risking the user's disk.

## The design

1. **A consistent snapshot** - the kernel's. Every program, driver and interrupt stopped; every used page copied to free memory; then everything goes on (Linux's "atomic copy": it needs as much free as used, and frees what it can - page cache, swappable memory - first). Built here for one CPU: the copy is made with interrupts off on the only CPU running. With more, the others must first be parked at a safe point (a CPU rendezvous: each takes an IPI, saves its state and spins with interrupts off), which the scheduler does not have yet - so the call says AccessDenied and `hibernate` says why.
2. **Writing it** - user space's, as every disk write is in a microkernel: `hibernate` maps the snapshot and writes it through the file service, after the copy, while the system runs again (what changes now is not in the image, and need not be: the image is of the moment of the copy).
3. **Where:** a file beside the swap file, `/var/hibernate` (TheTaaJ's swap is a file, `/var/swap` - entry 307 - not a partition, so "the swap partition" is a file here). Swap's own pages cannot hold it: their key is made at each boot and never stored (K183, entry 313).
4. **Sealed** as swap is - ChaCha20-Poly1305 by the audited library - but the key must outlive the power being off, so it is made from the user's **passphrase** with Argon2id and a fresh salt each image (`devices::hibernate`). Each page's nonce is its place; its associated data the image's salt, its place, its frame and the count: a page changed, moved, cut off, or taken from another image fails. A TPM-sealed key (no passphrase) is the later choice where the PC has one.
5. **Resuming** (the next step): the loader (TheBootloader) sees a valid image header in `/var/hibernate` on the boot disk, asks the passphrase, loads the **same kernel** (K132's A/B kernels: the image header must name which of A or B made it, and the loader boots that one - a different kernel cannot resume another's memory), and that kernel, early in its start, reads the image into free memory and copies each page back to its frame, then returns to the point after the snapshot as if from the copy (the "restore" trampoline: its own page tables, in frames the image does not use). Devices are then re-initialised: every driver gets a "resumed" message (the same path as K244's display wake), as they cannot trust their device's state.
6. **After a resume** the image is wiped (its header first), so a stale image is never resumed twice.

## What changed (the first part)

**The kernel** (TheKernel):
- `kernel64::hibernate` (host-tested): the snapshot's layout - index pages (a header: "TAAJSNAP", version, the machine's frames, the copies, the index's pages, the page size; then each copied frame's number) then the copies - and its checks.
- `HIBERNATE_SNAPSHOT` (syscall 76): every used frame from 1 MiB up, except the snapshot's own, copied with interrupts off into a new memory object (as many pages as are used, and 1024 more for what becomes used while it is made); refused with more than one CPU running, on AArch64, or without the memory.

**User space** (TheTaaJ):
- `devices::hibernate` (host-tested): the image's file layout, its header (tagged), each page's record (sealed), and the checks - with the cipher passed in (`Sealer`).
- `hibernate image PASSPHRASE` / `hibernate check PASSPHRASE` (new program, `uses system` and `files`).
- **Only on a test disk:** `hibernate` writes nothing to a disk without the file `hibernate-test`, which only the test puts there - the user's own disk image is never written.
- `hibernate64-test` (new, `scripts/hibernate-test.sh`, in test64): boot 1 (one CPU, 256 MiB) writes and checks an image and powers off; boot 2 (two CPUs, the same disk) checks it again after the power was off, refuses a wrong passphrase and a two-CPU snapshot, and with the mark removed leaves the disk alone.

## How I checked it

- **Host tests:** `kernel64::hibernate` (1: the index and its header), `devices::hibernate` (3: an image read back whole; a wrong key, a changed byte, a changed header, two records swapped, a cut, a record from another image - each found; frames in order and in the machine).
- **Builds:** the ISO.
- **`hibernate64-test`, under the test lock** (KVM, from a copy of this branch's ISO and a 256 MiB test disk made by its Makefile): **passed at the first boot** - `hibernate-test: an image of 8656 pages written, and checked again after the power was off`. Boot 1: `hibernate: 8656 pages (33 MiB) of a 255 MiB machine copied in 47 ms with nothing else running, sealed and written to /var/hibernate (34 MiB)`; boot 2 (two CPUs): the image whole, every seal checked; the wrong passphrase refused; the snapshot refused with two CPUs; the disk without its mark left alone.

## Bugs

- **A record from another image opened in this one** (found by the host test `a_wrong_key_a_change_a_move_or_a_cut_is_found` before anything ran). *Evidence:* the test built a second image with the same key and put its record 1 in the first image's place 1: it opened. *Cause:* a record's associated data had its place, frame and the count, but nothing of the image it belongs to; with one passphrase (and, in the test, one key) two images' records at the same place were interchangeable. *Fix:* the image's salt - fresh each image - is in every record's associated data (`hibernate::aad`). *Proof:* the test now builds the other image with another salt and the record fails.

- **A compile error** in the first build of `hibernate_snapshot` (the handle table's lock outlived `process` in the function's last expression): the value bound first, as `memory_create` does. Nothing else: the boot test passed at its first run.

- **Every program that `uses system` could copy all of memory** (found while writing the security review packet, K250). *Evidence:* HIBERNATE_SNAPSHOT checked the system handle with no right at all (`require_system`), and `top`, `ps`, `temp`, `energy`, `sysinfo` are all given that handle: any of them could have asked for a snapshot - every page of memory, keys included - and read it. *Fix:* the call needs the handle **with DEBUG**. init serves it under a new name, `system.debug` (`serves system.debug system.debug debug` in `init.conf`, with a new rights word `debug` in `servicefile`), and keeps `system` without DEBUG; only `hibernate.manifest` says `uses system.debug`, and the shell may lend it. *Proof:* `hibernate64-test` passes with `hibernate` holding only `system.debug`.
- **The first try of that fix made no snapshot at all** (two boots of `hibernate64-test`). *Evidence:* first `[registry] hibernate asked for "system.debug": nothing is registered under that name`; then `hibernate: the kernel made no snapshot (AccessDenied)`. *Cause:* first, init's name table is not what the registry serves - `init.conf`'s `serves` lines are; then, `serves system system none` gives the handle *no* rights (the calls that read the system ask for none), so `none` on the new line could not carry DEBUG. *Fix:* the `serves` line, with the new `debug` word.
- **AArch64's `energy` gave the x86 reason** (`aarch64-top-test`, which `tools/touched-parts.py` picks for this stack). *Evidence:* `energy: no energy counters: this CPU has none the kernel knows (RAPL: ...)` on AArch64. *Cause:* AArch64's boot does not call `energies::init`, so the static's starting value - the x86 reason - stood. *Fix:* the static starts with the reason that is true on the architecture it is built for (TheKernel, `energies.rs`; the same commit on `power-2`). *Proof:* `aarch64-top-test passed`.
- **Every boot test this stack touches**, after these fixes, under the lock: `hibernate64-test`, `boot64-test`, `top64-test`, `aarch64-test`, `aarch64-top-test` all passed.

## What is still missing

- Resume (the loader and the kernel's restore, design point 5) - the next step.
- The CPU rendezvous for SMP snapshots (with sched).
- Freeing memory before the snapshot (it needs as much free as used): the page cache dropped, swappable pages pushed to swap.
- The kernel's choice of A or B recorded in the header (K132).
- A key from a TPM instead of a passphrase.
- AArch64: the same snapshot, once its direct map and page size are checked for it.

**Found by the kernel64-test sweep (Track C, 2026-12-10): the file service's test did not compile.**
- **Evidence:** `make kernel64-test` stopped at `error[E0063]: missing field 'wakeups' in initializer of 'abi::ProcessEntry'` (fileserver's lib test).
- **Cause:** this branch's kernel has power-2's `ProcessEntry::wakeups`, but its TheTaaJ was not stacked on power-2, so it lacked power-2's matching test line.
- **Fix:** that one test-only line (power-2's 475f4cf0f; TheJat-WSL's file, their yes in mailbox 63).
- **Proof:** the sweep's rerun of this branch.

## Testing note

`hibernate64-test`: two boots, about two minutes; it writes as much as the machine uses (about 34 MiB) to its own 256 MiB test disk in `build/`. `hibernate` refuses any disk without `hibernate-test` on it.
