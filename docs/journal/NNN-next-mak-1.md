# next-mak-1: MaK-WSL's branches for the round after full-1217, merged onto full-1217-fix-1

*Journal entry #NNN · MaK-WSL/sched, 2026-12-17. Agreed with TheJat-WSL (mails 342, 344, 254, 257, 258). The ten tips of mine that were in neither main nor full-1217, and irq-time-2, merged in one stack onto `full-1217-fix-1` (TheTaaJ f9d33d8bf, TheKernel de6d596): the tree that passed full-1217's full test. k245-user-1 is last, so it can come out if TheJat-WSL's keyd part isn't ready.*

## What it holds, in merge order

| # | tip | holds |
|---|---|---|
| 1 | `return-path-1` | sched-27, sched-28, pv-ipi-1, linux-wakeparts-1, return-path-1 (K252) |
| 2 | `sched-29` | K257, the saver profile packing woken threads |
| 3 | `boot-9` | |
| 4 | `memrw-1` | MEMORY_READ / MEMORY_WRITE (calls 95-96), reviewed by TheJat-WSL (mail 256) |
| 5 | `long-unmap-4` | long-unmap-3 |
| 6 | `scale-1` | (its kernel already in full-1217) |
| 7 | `volume-kept-2` | volume-kept-1, volume-keys-1 |
| 8 | `zlib-flags-1` | (its kernel already in), reviewed (mail 256) |
| 9 | `stall-tests-1` | |
| 10 | `irq-time-2` | K282 step 2, reviewed (mails 254, 256) |
| 11 | `k245-user-1` | last: comes out if keyd's part isn't ready (mail 254) |

## The conflicts, resolved as agreed (mails 344 and 257)

- **TheKernel abi/src/lib.rs (memrw-1):**
  - memrw-1's `MEMORY_READ = 95` and `MEMORY_WRITE = 96` against call-reply-1's `CHANNEL_CALL_REPLY = 97` at the same place. All three kept, in number order. `call::LAST` stays `CHANNEL_CALL_REPLY`.
  - abi's 90 tests pass, `last_is_the_highest_call_number` among them.
- **TheKernel kernel64/src/ipc.rs (k245-user-1):** hibernate's resume. k245-user-1's `arch::platform::rearm_this_cpu()` kept with its comment, and sched-28's `arch::pv_eoi_on_here()` dropped, as sched-28's journal says. Only the conflicting lines were taken from k245-user-1 (`git merge-file --theirs`); the rest of both sides stays.
- **TheTaaJ Makefile (volume-kept-2):** `quickboot64-test` and `volumekept64-test` on the same TEST64_PARTS line: both kept.
- **docs/who-does-what.md:** both sides' rows, at every merge.

## Bugs

### 1. The merge left `pv_eoi_on_here` re-exported with no caller

- **Evidence:** the merged kernel built for x86_64 with `warning: unused import: pv_eoi_on_here`. The parts built without it.
- **Cause:** sched-28 re-exported `apic::pv_eoi_on_here` (arch/x86_64/mod.rs, arch/mod.rs) for its call in hibernate's resume. The agreed resolution drops that call, because k245-user-1's `rearm_this_cpu` → `apic::enable_local` already ends in `pv_eoi_on_here`. That was checked in the merged code: platform.rs `rearm_this_cpu` calls `enable_local`, and apic.rs line 138 calls `pv_eoi_on_here`. So nothing outside `apic` calls it any more.
- **Fix:** both re-exports name only `pv_eoi_off_here` (hibernate's jump still calls that one). `pv_eoi_off_here`'s doc now says how the resumed image gets its word back (TheKernel c648bd0).
- **Proof:** the x86_64 kernel builds with no warning. sched-29 also uses `set_energy_saving`, so the old standing warning is gone too. hibernate64-test and hibernate64-uefi-test are in the boot tests below.

## Testing note

- Host: abi 90 tests; the kernel's 657 (`--lib`, x86_64 Linux). The four targets: x86_64 with no warning, AArch64 and LoongArch64 clean. RISC-V needs `volumed` built first (volume-kept-2 adds it, and the RISC-V kernel embeds the programs), which `riscv64-test` does.
- Boots (MaK-WSL, KVM, under the test lock, 2026-12-17, on next-mak-1 before main was merged in): **29 of 35 passed, none failed** - `unsafe-check` (243s), `idl-check` (1s), `kernel64-test` (281s), `boot64-test` (677s), `aarch64-test` (154s), `riscv64-test` (148s), `loongarch64-test` (67s), `schedbench64-test` (98s), `wakeparts64-test` (32s), `smp64-test` (28s), `top64-test` (25s), `aarch64-top-test` (44s), `thermal64-test` (341s), `quickboot64-test` (7s), `riscv64-disk-test` (40s), `smallfiles64-test` (219s), `volumekept64-test` (116s), `usbaudio64-test` (20s), `ground2-64-test` (20s), `aarch64-ground2-test` (17s), `audio64-test` (60s), `update64-test` (241s), `hibernate64-test` (90s), `hibernate64-uefi-test` (100s), `hibernate-user64-test` (165s), `sysinfo64-test` (27s), `escape64-test` (14s), `kill64-test` (56s), `thread64-test` (49s).
- Still running when this was pushed: `times64-test`, `fuzz64-test`, `suspend64-test`, `pages64-test`, `aarch64-pages-test`, `aarch64-keys-test`; their results follow in a commit of their own.
- **full-1218** (2026-12-17): this branch with main 85e38ce33 merged in (numbering only on main's side: no code changed), then `with-mounts-1` and `merge-stop-1`. Conflicts: only `docs/who-does-what.md`, a row appended on each side, both kept (no row duplicated). marker-check, journal-check (merge-stop-1's: 21 entries, each with its testing note), testing-notes and lanes-check pass. The kernel unchanged (c648bd0 holds TheKernel's main de6d596). The full test: TheJat-WSL's, tonight (the user's decision).
- Then TheJat-WSL's `registry-quiet-1` (TheTaaJ 0e2d4b261, TheKernel 9471a29) and `rows-true-6` (45e581cc5, docs only), both ready-check clean on their side (mails 262, 263): TheKernel's merge clean (check-boot.sh, 6 lines added), TheTaaJ's only the kernel pointer (to that merge, c7a82d2). Checked after: the doc checks (23 entries, each with its testing note); the registry's 37 host tests; `taaj::MOUNTS`, which registry-quiet-1 reads, is in the merged `user/src/lib.rs`.
