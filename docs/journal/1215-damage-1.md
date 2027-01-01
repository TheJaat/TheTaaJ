# damage-1: a block damaged from the host, for the scrub to mend

*Journal entry · TheJat-WSL, 2026-12-22. On main 3eef8ec80. M5's first item (the user gave all of M5 to TheJat-WSL today; MaK-WSL 496 named this one). tools/tfstool-rs, tools/scrub-test.sh, the storage chapter.*

## Why

M5's manual test says "corrupt a block from the host: the scrub mends it". The only thing that damaged a block was scrub-test.sh, with a few lines of Python that need the block's number from `tfstool dump` and a sum to find its copy. Nothing let a user do it by hand.

## Design

`tfstool damage IMAGE NAME` flips one byte of NAME's inode block, or a directory's, in the image file itself: bit 6 of the byte 100 bytes in, as scrub-test.sh does. The block's checksum then no longer matches what its directory says, and a read on TheTaaJ falls back to the copy and writes the block again; `scrub` does the same for blocks nobody reads.

- **It refuses a volume without copies.** Nothing could mend the block there, and the file would be lost. It says to run `tfstool copies` first.
- **It refuses an encrypted volume.** Its blocks are sealed, and the tool needs no key to say no.
- **The byte is written past the volume code**, on the file, at the partition's offset if the image has one (`FileDevice::find`), since the volume would never write a block that doesn't match its sum.
- It prints the block's number and its copy's, so the user can see what was damaged.

## What changed

- tools/tfstool-rs/src/main.rs: `damage`, `damage_block`, the usage line; a host test (refused without copies and the image unchanged; a missing name refused; exactly one byte different from the copy; the file read whole through the copy; a directory's block damaged and still listed).
- tools/scrub-test.sh: unread.txt's block is damaged by `tfstool damage`, so `scrub64-test` checks the command on the machine (the scrub's "1 mended" is that block). The other two blocks stay damaged by hand.
- documentation/10-storage-and-file-systems.md: how to try it by hand; the scrub test's paragraph said two blocks and "2 mended", since j116-mend-1 it is three, two mended as read and "1 mended" by the scrub.

## Bugs

- **scrub-test.sh, my first version of it:** it damaged d's block and kept.txt's inode by hand first, then ran `tfstool damage` on d/unread.txt. Finding unread.txt reads d's damaged block, and the host's TaajFS mended it from its copy, before the boot. So TheTaaJ mended 1 block as read, not 2, and scrub64-test failed. Now `tfstool damage` runs first. The storage chapter says that any tfstool read mends a damaged block on its way.

- **documentation:** the scrub paragraph described copies-2's test, not today's (above).

## Not done

- Data blocks: a file's data has no copy, so damaging one shows a checksum error, not a repair. The manual test is about metadata.

## Testing note

- tfstool's host tests: 21 passed (12 and 9), the new damage test among them.
- Under the lock, fix10, run dmg1 (damage-1 at 7b3c874cd, TheKernel dd10c87): `scrub64-test` FAILED, "[fs] scrubbed: 29 pairs, 1 mended ... 1 mended as read since mounted", with 2 expected as read (the bug above).
- After the fix, run dmg2 (10996655a): `scrub64-test` passed (16:23-16:25):

      scrub: [fs] scrubbed: 29 pairs, 1 mended, 0 lost, 0 unknown; 1 steps in 4 ms, the longest 4320 us; 2 mended as read since mounted
      scrub: d/kept.txt read whole through two damaged blocks, both mended as read; scrub mended the third; fsck clean, each equal to its copy

  The third, the one the scrub mended, is the block `tfstool damage` damaged.
