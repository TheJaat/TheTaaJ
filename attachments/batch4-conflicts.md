# Batch 4: what merging main into the TaajFS chain conflicts on

From TheJat-WSL's session, 2026-12-12. It was tried at snap-3 (whose base is the
chain's tip: block-arena-1 → … → tfs-crypt-4 → snap-2) against TheTaaJ main
656febcd and TheKernel main 494834f, then aborted (nothing was pushed). The
same hunks should come up once, at block-arena-1 / tfs-crypt-*. Main was 362
commits ahead. No TaajFS format-version conflict came up; if one does, keep
the chain's (main stops well below 21).

## TheKernel (86788af + main 494834f): 5 files, all test disk sizes

usb-test.sh, ahci-test.sh, nvme-test.sh, aarch64-pci-test.sh, ab-test.sh.
The chain hard-coded 32768 sectors (16 MiB) in the size checks (trim-1's
39d30d5) and set ab-test's EFI system partition to 24 MiB. Main's night-b3
(141857e) reads the size from the image (SECTORS, KIB and MIB from
`stat -c %s`) and makes the EFI partition 32 MiB. **Take main's side in all
five.** The chain changed nothing else in those files (checked against the
merge base).

## TheTaaJ (656febcd): 12 files

| File | The chain's side | Main's side | Resolution |
|---|---|---|---|
| idl/abi.lock | files v2 lines up to Rollback 111 | init 2 Version/Run/RunWithEnvironment/Answer, display Theme/Monitors, window Light/InputMethod/Commit/Caret/InputMethodOn | keep both (append-only), then `make idl-check` |
| kernel | 86788af | 494834f | the kernel merge above |
| Makefile (4 hunks) | `C_PROGRAMS += df` (K227); DISK_PROGRAMS query index, scrub, tfscrypt, snapcheck (snap at snap-3), fstrim quota growfs | `cexec` in C_PROGRAMS (J57) and its comment; DISK_PROGRAMS sysinfo, lsdev; APP_PROGRAMS player, ime | keep both sides' lines |
| user/src/lib.rs | `pub mod sealed;` (K184) | `pub mod machine;` | keep both |
| libc/src/status.rs | DT_DIR, DT_REG made `pub(crate)` | DT_LNK added (private) | all three, DT_DIR/DT_REG `pub(crate)` |
| libc/c/users.c | a comment | a comment (statvfs not known yet) | merge the words; check that statvfs isn't now known on the chain's side (df, K227) |
| libc/programs/clib.c (3 hunks) | J112/J113 queries test (rated, names_of, queries) | other new tests | keep both; check both are called from main() and their EXPECT lines are in the Makefile |
| ahci/src/tests.rs | J117 `a_discard_is_a_trim_of_ranges` | iommu-2 `one_prd_entry_says_only_even_runs_up_to_4_mib` | keep both tests |
| user/src/bin/ahci.rs | the "[ahci] takes discards: TRIM…" line before `Ok(Sata { disk, interrupt, flight })` | `direct: None` in Sata | both: the trim line, then `Ok(Sata { …, direct: None })` |
| **user/src/bin/blk.rs (6 hunks)** | blk-discard-1 (9207bec4): a `discard` field; `FEATURE_DISCARD` wanted | iommu-2 (e78dd7ec): a `translated` field; `FEATURE_ACCESS_PLATFORM` wanted (modern) | **a semantic merge**, see below |
| documentation/01-overview.md (1), 10-storage-and-file-systems.md (4) | the chain's storage prose (scrub, trim, encryption, snapshots…) | main's | merge the text; keep both |

### blk.rs

Both sides changed the same three places, on the legacy path and on the
modern path (6 hunks):

1. **The features wanted.** Ours:
   `FEATURE_FLUSH | FEATURE_READ_ONLY | FEATURE_DISCARD`.
   Main's: `u64::from(FEATURE_FLUSH | FEATURE_READ_ONLY) | virtio::modern::FEATURE_ACCESS_PLATFORM`.
   Merged: `u64::from(FEATURE_FLUSH | FEATURE_READ_ONLY | FEATURE_DISCARD)`, plus
   `| virtio::modern::FEATURE_ACCESS_PLATFORM` where main has it (modern).
   Keep main's u64 widening; ACCESS_PLATFORM is bit 33.
2. **The struct literal on each path** needs both fields: `discard` (as the
   chain worked it out from what was accepted) and
   `translated: accepted & virtio::modern::FEATURE_ACCESS_PLATFORM != 0`
   (modern) or `translated: false` (legacy).
3. Check that the discard request's buffers go through iommu-2's DMA_MAP path
   like READ_MANY/WRITE_MANY when `translated` is set. Otherwise a
   DISCARD's segment table is copied or given as a physical address that
   the IOMMU won't translate. This is the one place where the two features
   meet at run time.

Tests for the merged head, beyond the batch's usual ones:
discard64-test (DISCARD through virtio-blk, NVMe and AHCI),
iommu64-amd-test (AMD-Vi with ahci and blk), aarch64-smmu-test, and
trim/fstools' fstrim boot, since it sends discards through the same drivers.
