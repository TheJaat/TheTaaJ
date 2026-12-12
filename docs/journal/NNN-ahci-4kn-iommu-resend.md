# A queued begin_at resent at the client's memory, host-tested (ahci-4kn-iommu-resend)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on Track E's `ahci-4kn-iommu` (TheTaaJ 11f456e6d, TheKernel 3a2e8fe, unchanged here). Asked for by the coordinator: `ahci-4kn-iommu`'s bug 4 was fixed by reading the code only.*

The ahci crate and its sim are the devices lane's. Track E's journal for `ahci-4kn-iommu` is left as it is. None of TheJat-WSL's files.

## Why

`ahci-ncq-log-1` handles a failed queued command like this:
- it reads the disk's NCQ error log;
- it fails only the command the log names;
- it sends every other aborted one again, rebuilding each with `queue(n)` from what was issued.

`ahci-4kn-iommu` added `begin_at`, a transfer straight to or from a client's memory (K80), and made each slot remember where its data is (`issued_at`). That way a resend goes to the same place, not to the slot's buffer. Its journal (bug 4) says the fix was checked only by reading `queue`. No host test had made a queued `begin_at` transfer fail and be sent again.

## What changed

One host test in `ahci/src/tests.rs`: `a_begin_at_transfer_sent_again_after_a_queued_error_uses_the_clients_memory`. It runs on a 512-byte disk and on a 4Kn one, using the sim's held queued commands (K9):
- **The four commands:** slot 0 writes 8 sectors from the client's memory (`begin_at`), slot 1 reads 8 into it, slot 2 reads through its own slot, and slot 3 reads into the client's memory too.
- **The order:** slot 3 finishes first. Then slot 2 fails (UNC), and the disk aborts 0 and 1.
- **The error path:** slot 2 fails with the log's error, slot 3 is OK, and the log was read. The log is read through slot 0, the lowest failed slot, which overwrites slot 0's command table. So the resend must build it again from `issued` and `issued_at`.
- **The resend:** slots 0 and 1 are sent again, each with exactly one PRD entry at the client's address and length. The sim records each held command's PRD list.
- **The data:** once they finish, the disk holds the client's bytes, and the client's memory holds the disk's.
- **The slots' buffers:** the buffers of slots 0, 1 and 3 still hold the 0xEE they were filled with. No `begin_at` data went through them.

## How I checked it

- ahci's host tests: 51 pass, the new one included.
- **The test catches the bug.** `queue` was changed for a moment to ignore `issued_at` on a resend, as before `ahci-4kn-iommu`. The test then failed: the resent PRD entries were at the slots' buffers (1196032, 1327104), not the client's (1720320, 1724416). The change was put back.
- Boot tests: none needed. No driver code changed; this branch adds only the host test.

## Bugs

None found: `issued_at` does what `ahci-4kn-iommu`'s journal says. This branch is the proof its bug 4 lacked.

## Testing note

- `cargo test` in `ahci/`. The test needs the sim's `hold_queued`, `fail_next` and NCQ log (`ncq_error`).
- If the test fails on the resent PRD list, `queue(n)` rebuilt a command from the slot's buffer. A client's data would then be lost, or the slot's stale bytes written to the disk.
