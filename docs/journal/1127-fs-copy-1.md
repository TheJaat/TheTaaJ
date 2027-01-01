# A client's lent memory copied rather than mapped, measured: no faster, so not taken (fs-copy-1)

*Journal entry #1127 · TheJat-WSL, 2026-12-19. On mak-1222 (7017f0010); TheKernel unchanged. memrw-2's two proposals for TheJat-WSL's files (mailbox 412, said yes to then): copy (MEMORY_READ, MEMORY_WRITE; memrw-1) instead of mapping, in fs's READ_INTO/WRITE_FROM and in Files' write through memory. Promised: measured before and after, the gain shown, not assumed. It was measured, and there is none.*

## What was tried

- **fileserver:** READ_INTO and WRITE_FROM take the client's lent object as a trait, mapped or reached by copies.
  - Copied: the store is still asked once per request, through one buffer the size of the request's window.
  - Only what was read is copied in.
  - A copy that fails is answered BadRequest, and nothing is written.
  - The host tests ran every READ_INTO and WRITE_FROM case both ways, and two mutations were caught.
- **fs (common/serve.rs):** a lent object up to 128 KiB (one copy call) is copied; a bigger one is mapped as before.
- **Files' write through memory:** a write's new object is filled with one MEMORY_WRITE when it fits, not a map and an unmap.

## Measured

- **The test:** `SIZES="4096 32768 131072" QUICK=1 make smallfiles64-test SMALLFILES_LINUX=` on KVM (PC, one CPU, virtio-blk), 1000 files each, µs per file.
  - Run four times alternately: before, after, before, after. The first two ran while other builds kept the machine busy; the last two on a quiet machine.
  - "Before" is this branch's first commit, the test's `SIZES` alone.
  - Files up to 16 KiB never reach this path: a message carries them. 4 KiB is the control.

| Size | | Made | Looked up | Read |
|---|---|---|---|---|
| 4 KiB | before | 528 / 527 | 16 / 14 | 38 / 35 |
| | after | 549 / 539 | 14 / 15 | 35 / 35 |
| 32 KiB | before | 695 / 719 | 64 / 72 | 446 / 403 |
| | after | 697 / 698 | 62 / 60 | 410 / 437 |
| 128 KiB | before | 1118 / 1136 | 90 / 79 | 645 / 614 |
| | after | 1171 / 1214 | 80 / 91 | 720 / 758 |

- **32 KiB:** no difference beyond the runs' own spread. A map and its unmap (~10 µs, memrw-1) are small next to the ~400 µs a 32 KiB file's read takes.
- **128 KiB:** slower by 15-20% to read, and about 5% to make. A copied request goes over its bytes three times (the buffer zeroed, the store's read into it, the kernel's copy into the client's object), against the one read in place and one unmap when mapped.

So neither proposal is taken. The code is kept on a local branch for reference (`fs-copy-1-tried`, TheJat-WSL's tree), not pushed. This branch keeps only the test's `SIZES`, so that a file past a message can be timed again.

## Bugs

- **Found in self-review before the first build:** a first draft of the mapped WRITE_FROM path copied the whole mapped object (up to 1 MiB) to satisfy the trait's mutable borrow. The trait was split into read-only and writable access before anything ran.
- **Found by measuring, not fixed here:** reading a 32 KiB file on TheTaaJ takes about 400 µs, against 35 µs for a 4 KiB one, and 32 KiB is only twice what one message carries. Each read past a message makes a STAT, a new memory object, a mapping of it in the client, and READ_INTO_AT exchanges (Files' `read_through_window`). Where those 400 µs go is a lead for J115: a file of a few messages may be faster read by READs alone.

## Testing note

- **Host:** fileserver 214 passed with the copied path, and 2 mutations were caught (copying in more than was read; writing when the copy out failed). The tried code was then left out, so the branch changes no code.
- **Boots:** the four smallfiles64-test runs above, all passed.
- **The branch as pushed:** tools/smallfiles/smallfiles-test.sh takes `SIZES` (default `0 100 4096`, as before); `sh -n` passes, and all four runs used it.
- **Not measured:** AArch64 (QUICK=1 runs the PC only). The result is the same kind of cost on both, so it was not repeated there.
