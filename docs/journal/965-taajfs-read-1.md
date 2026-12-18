# taajfs-read-1: a file's whole blocks read straight into the reader's buffer

*Journal entry #965 · TheJat-WSL, 2026-12-18. On full-1218-fix-1 (96e0168f8). K212's read path, fix 1 of 3. TheTaaJ: taajfs/src/volume.rs (`read_file`, two tests).*

## Why

MaK-WSL stamped one READ_INTO of schedbench, a 308 KiB start from TaajFS's cache (mailbox 367). The read took 230-290 us:
- **`run.resize`: 75-100 us**, a third. Each run of neighbouring blocks (up to READ_RUN_MAX, 64) made a new `Vec` of up to 256 KiB and zero-filled it, and `read_blocks` then wrote over every byte. A buffer that large was fresh memory from the heap each time, so the zero-fill also faulted its pages in.
- **The check: 95-120 us.** CRC-32 slicing-16, about 0.9 cycles a byte. That is fix 2.
- **The copy into the reader's buffer: 25-40 us.**

## What changed

- **A run of whole blocks** is read from the device straight into the reader's buffer and checked there. A whole block is one wanted from its first byte to its last: every block of a read but its first and last, and those too when the read is aligned. There is no run buffer, no zero-fill and no copy.
- **A block only partly wanted** (a read's first or last, when not aligned) is read whole into one block's buffer, made once per read, checked whole, and only its piece is copied. As before, a block that is not what was written is not read from at all.
- **A run that fails** has its part of the reader's buffer zeroed before the error returns. That covers a block that is not what was written, or a device error part-way through.
  - Before, nothing of a run reached the reader until every block had been checked.
  - Now the device writes into the reader's buffer first. A block that fails its check may be another file's (a write that went astray), so it must not be left there for the reader.
- **Compressed clusters and holes** are read as before.

## Bugs

1. **My first damage test checked nothing.**
   - Evidence: the read of a flipped block returned Ok.
   - Cause: `fresh()` makes a volume without checksums (before version 8), so `verify` passes every block. The block was also still in the cache as written.
   - Fix: the tests use `checked()` (version 8) and mount the device again after writing, as the other damage tests do.
2. **The same test would have failed for the wrong reason.**
   - Cause: it asked that the buffer hold only zeros or its fill byte. Blocks before the damaged one, if they formed a run of their own, are rightly left in the buffer.
   - Fix: block k is all 0x10 + k, and the test asks that no byte of the damaged block (0x12, or 0x52 where `flip` changed it) is in the buffer.

## Testing note

- taajfs's 380 host tests pass, two of them new:
  - **reads_at_every_alignment_give_the_files_bytes**: a checksummed file of READ_RUN_MAX + 5 blocks and 123 bytes, read at 7 offsets × 8 lengths (1 byte to longer than a run), each compared with what was written.
  - **a_damaged_blocks_bytes_never_reach_the_reader**: a whole read, a read from inside the damaged block (through one block, then the next straight), and a read of the blocks before it.
- **Planted faults:** without the zero-fill, the damage test fails ("a byte of the damaged block reached the reader"). With the buffer's place off by one after a run, the alignment test fails ("offset 0, length 4097").
- **Host time** (a scratch benchmark, not kept: 308 KiB read 2000 times from a checksummed MemDevice): 112 us before, 103 us after. The host's malloc reuses memory, so there the zero-fill cost no page faults. On TheTaaJ it did (MaK-WSL's 75-100 us), so the gain there is larger; MaK-WSL's stamps will say how much. On the host the CRC is now most of the read: fix 2.
- **On TheTaaJ** (fsbench64-test, an 8 MiB file read into memory, PC under KVM):
  - 1 CPU: 1538 MB/s before; 2067 and 2073 after (+35%);
  - 2 CPUs: 1775 before; 2038 and 2121 after (about +17%).

  The other columns do not touch the read path, and moved both ways between the three runs: the run-to-run noise.
- Passed: boot64-test (library 517 checks, files 48, fscheck), aarch64-test, riscv64-disk-test, diskfail64-test, tfscrypt64-test, scrub64-test, fsbench64-test, bigendian-taajfs.
