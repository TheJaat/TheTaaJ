# Swap, encrypted

*Journal entry #313 · K183, in a branch (`crypto-2`) stacked on `net-6b`. Written on TheJat-WSL/ci, the night of 2026-12-02 (the user asleep: built the recommended way); this entry added on 2026-12-03, when the night test found the branch had none.*

## Why

E5 (entry 307) gave the system swap: when memory is short, the kernel sends pages to swapd, which keeps them in `/var/swap`. Whatever a program had in memory - a passphrase as it was typed, a key, a document - went to the disk as it was, and stayed there after the machine was switched off, for whoever takes the disk. K183 is the Era's smallest item, and the first real secret the crypto library (entries 189-196) is used for.

## What it is

- **swapd seals every page before it is written.** ChaCha20-Poly1305 from the audited library (`crypto::Audited`, Monocypher - the Era's rule: real secrets use the audited library until ours takes over, K180).
- **The key is made at each boot** (`taaj::random`), kept only in swapd's memory, and wiped when swapd ends (`crypto::ct::wipe`). Swap does not outlive a boot, so the key need not either. No key, no swap: swapd says so and stops, rather than write pages as they are.
- **A nonce never used twice:** a count of the pages sealed with this key.
- **The page's place in the file** (its offset) is the associated data, and each page's nonce and tag stay in swapd's memory (24 bytes a page). A page in the file changed, moved to another place, or put back as an older copy fails its check when it is read: swapd gives zeros and says so, as for a page a disk cannot read.
- **swapd's ready line says it:** "each page encrypted with a key made at boot".
- **swap-test reads the disk afterwards** (`tfstool`): `/var/swap` holds pages, and none of swapcheck's markers as they were written - on both CPUs.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which library | The audited one (Monocypher) | Ours: the Era's rule is that real secrets wait for K180 |
| Cipher | ChaCha20-Poly1305 | AES-GCM: without the CPU's instructions (K181) it is slower, and constant time only by masking |
| Where nonces and tags are kept | swapd's memory | In the file beside the page: then a page and its tag could be put back together as they were |
| Associated data | The page's place in the file | None: a page could be moved to another place and still open |
| A page that fails its check | Zeros, and a line saying so | Stopping the program: a page that fails is a page lost, as a disk's unreadable block is, and the same answer |

## Bugs

- **"Disk full" building the ISO** (`iso64`): with the audited library in swapd, the kernel and the programs it carries came to 4.2 MB, and the ISO's EFI system partition was 4 MiB. It is 8 MiB now, as the big disk's and AArch64's already were. net-6b met the same at 4.1 MB on the night test (with the NIC rings) and has the same fix; the merge kept one line, both reasons in its comment.
- **No journal entry**: the night test's ready check stopped the branch before its test. This entry.

## How I checked it

- **Boot tests, on main with this branch, all passed:** boot64, boot64-uefi, swap64 and aarch64-swap: swapd's ready line; 160 MiB of swap memory, 40,960 pages written and read back as written; afterwards `/var/swap` on the disk held 40,939 pages (x86_64) and 40,065 (AArch64), and none of swapcheck's markers as they were written.
- **The check fails when it should:** run before this branch (the control), swap-test stops at the ready line - it no longer says the pages are encrypted.
- The library itself: the vectors, Wycheproof and the differential tests of entries 189-195, unchanged.

## Not done

- **The key service (K182)** and per-file encryption (K184) are other items. This key never leaves swapd and has nothing to do with them.
- **Hibernation**, if it ever comes, would need a key that outlives a boot - a key from the key service, sealed to the TPM.

## What I learned

The encryption was the easy part: one call each way. What makes it right is what is *not* in the file - the nonce and the tag. Kept beside each page they would have let an old page be put back unnoticed. And a test that reads the disk afterwards is the only one that can tell encrypted swap from swap that says it is.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| (at boot, in the log) | `[swapd] ready: memory swapped to /var/swap, up to 1024 MiB, each page encrypted with a key made at boot` |
| `swapcheck` | `swapcheck: ... every page as written` |

Automated: `make swap64-test`, `make aarch64-swap-test` (both read `/var/swap` from the disk afterwards).
