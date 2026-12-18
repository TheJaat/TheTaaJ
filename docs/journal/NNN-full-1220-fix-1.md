# full-1220-fix-1: a sealed object may be sealed again through any handle - a kept program image was "not signed", and started without its names

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1220 (TheTaaJ 4252f6ea3, TheKernel e72122a). TheKernel: kernel64/src/ipc.rs. TheTaaJ: user/src/bin/echoc.rs.*

## Why

full-1220's night run stopped at its first boot. boot64-test failed: `tfstool does not find "kept" in the file "saved" on the disk`. Every program the shell started from the disk said `not signed (its image could not be sealed, so it could change after the check): started with no names` (428 times in the log). `write` started without the file service, so `saved` was never written.

## Bugs

1. **A kept program image could not be sealed again, so every program from the disk was unsigned.**
   - **What images-1 does:** taaj::images (images-1) keeps each sealed program image for the next start. It hands out copies with READ, DUPLICATE and TRANSFER, never WRITE, because the object is shared.
   - **What the signature check does:** `signed::Trust::check` seals the image before it hashes it, so the bytes can't change after the check.
   - **The kernel's rule:** `MEMORY_SEAL` asked for WRITE even when the object was sealed already.
   - **The result:** every image the cache returned failed the check. That includes the first start, which is given the cache's READ copy as well. The program then ran with no names.
   - **Not caught before:** images-1's boot64 was still "to come" in its journal, and nothing else in the batch starts programs through the cache.
   - **The fix (kernel):** an object already sealed is answered Ok through any handle to it, because sealing it again changes nothing. An object not yet sealed still needs WRITE.
   - This fixes all three ways a program's image is sealed and checked: the shell's, taaj::start's and libc's posix_spawn.

## Tests

- echoc's sealed-memory checks:
  - kept: sealing through a handle without WRITE is refused while the object is unsealed;
  - new: once sealed, the same read-only handle seals it again with Ok.
- boot64-test passed on this tree. `could not be sealed` appears 0 times (428 before), `saved` is on the disk, and echoc's checks all pass.

## Testing note

- boot64-test passed (above).
- The full night run of full-1220 is started again on this fix.
