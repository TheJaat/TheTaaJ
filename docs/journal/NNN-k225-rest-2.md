# K225's review fixed: the gdb stubs' memory, steps and breakpoints, a failed card given back, RISC-V's dma-noncoherent, no stub under Secure Boot (k225-rest-2: K225)

*Journal entry #NNN · TheJat-WSL, 2026-12-26. On `k225-rest-1` (64bcb7a32, TheKernel 59a39d35), unmerged. An independent review of k225-rest-1 found twelve faults; this entry fixes each, with a test that fails without the fix wherever one can be written.*

## Searched first

- **Branches:** `git branch -r | grep -i 'k225\|netdebug'`: `netdebug-1`, `netdebug-2` (merged, entries 837, 838), `netdebug-aarch64-1` (taken into `k225-netdebug-1`), `k225-netdebug-1` and `k225-rest-1`, both unmerged. This branch starts from `k225-rest-1` in each repository.
- **K225's row** (`docs/items/era-22.md`) and the journals NNN-k225-netdebug-1 and NNN-k225-rest-1. The findings are the review's, given with this branch; none was already fixed on any branch.

## What changed (TheKernel)

### The stubs' memory (findings 1 and 9)

- **AArch64.** An address is translated by the CPU (`at s1e1r`), as before, and PAR_EL1 is read by a new host-tested function, `gdbstub::aarch64_par`:
  - a fault (F, bit 0) is `None`, as before;
  - so is any Device memory: ATTR (bits 56-63) with its high half 0. A cached read of a device's register through the direct map may hang the machine, and any read of one can change the device;
  - the physical address is bits 12 to 51. The old mask dropped 48-51, which a machine with 52-bit addresses (FEAT_LPA) uses.
- **Then, on both CPUs,** the physical address must be the machine's memory, and the direct map must map it cached at the same place:
  - `kernel64::memory::ram::Ram` (new, host-tested): sorted ranges, neighbours merged, at most 128. A range there is no room for is left out, so it is refused later and never wrongly allowed.
  - `mm::init` fills it once with the memory map's usable and ACPI regions (what it puts in the direct map as memory), the kernel's image and what the loader handed over. Not `also_mapped`: on a PC that is all of the first 4 GiB, devices' registers among them.
  - `mm::is_ram` reads it without a lock, since the stub may have stopped the kernel anywhere.
- **x86's page walk** refuses an entry with PCD or PWT (device registers, the screen), and checks the same two things.

### Breakpoints (findings 2, 4 and 7)

- **One aligned store.** AArch64's `Kernel::write` writes four bytes at a multiple of four as one 32-bit store: another CPU fetching it sees the old instruction or the `brk`, never half of each. `Stub::insert` refuses an address that is not a multiple of `Machine::BREAKPOINT_ALIGN` (4 on AArch64, 1 on x86) with `E14`.
- **`Stub::trap`** (new, host-tested) decides what a trap gdb may want is:
  - `Here`: one of gdb's breakpoints; the stop stays on it.
  - `Past`: the stub's own stop; reported past it.
  - `Again`: gdb removed it while this CPU was on its way to the stub's lock; the instruction now there runs, no stop.
  - `Deliver`: not gdb's; the kernel's usual way.
  
  It is asked with the stub's lock held, with the bytes now at the address (`Machine::is_trap`: any `brk #imm16`, `int3`).
- **A removed breakpoint.** Before, a CPU that took a breakpoint while gdb, stopped on another CPU, removed it, found it not the stub's and went on past it (AArch64) or from its second byte (x86): the original instruction was skipped. Now it runs again: elr unchanged, rip one byte back. The other way offered, stopping every other CPU while gdb is attached, is more machinery for the same safety.
- **Other `brk`s.** The stub's own stops (the boot's wait, a panic's) are now `brk #0x4744` (`AARCH64_STUB_COMMENT`, "GD"; `arch::gdb::stop`). A `brk` of any other number that gdb did not set goes on to the exception handler's usual path, as it would without gdb. Before, every `brk` stopped for gdb and was then skipped. `vectors.rs` passes the `brk`'s number (ESR's ISS) to `gdb::enter`, which now says whether it took the trap.

### Steps (findings 3 and 8)

- `STEP_SAVED` is one word for each CPU. MDSCR_EL1 is each CPU's own, and a step's stop comes on the CPU that stepped (it runs with interrupts masked).
- The word keeps MDSCR_EL1's SS and KDE as they were before the step, beside PSTATE.D and I. At the step's stop all four go back. Before, SS was cleared, though a program being stepped by its debugger (K262) may have it on.
- The saved PSTATE.SS is cleared only at the end of the stub's own step. Before, it was cleared at every stop.

### Packets and registers (findings 5 and 6)

- **`Receiver` keeps at most `PACKET_SIZE` (0x1000) bytes.** That is the size gdb is told in `qSupported`, now made from the constant. A longer packet is answered `-`, even with a right checksum. Before, a stream of bytes with no `#` grew the kernel's heap without limit, and the port is anyone's who can send it a datagram.
- **`Machine::accepts`**: `G` and `P` are refused (`E14`) for a register the stop's frame cannot carry back, rather than acknowledged and dropped:
  - AArch64: sp, and cpsr past its condition flags;
  - x86: the segments.
  
  x86's rsp is now written back, since `iretq` pops it from the frame.

### Cards (findings 10 and 11)

- **A failed start gives the card back.** `netcons::Claim` holds a PCI card from `devices::keep` and every page `dma` gave it. Dropped without `keep`, on any error of `open`, it gives back all of it:
  - the card's bus mastering is turned off first (`devices::release`, read back before anything is freed);
  - its pages are taken out of its IOMMU domain (`iommu::unmap`, which drains) and freed;
  - its BARs are forgotten and `pci::Gate::release` lets init have it.
  
  A virtio-mmio card whose start failed is reset (status 0) before its pages go back. Before, the card stayed the kernel's, its pages were lost, and init's driver could not have it.
- **The rule for cached rings** is `netdebug::sees_caches` (host-tested): the tree's `dma-coherent`, or the CPU's default when it says neither, unless it says `dma-noncoherent`. AArch64's default is no; RISC-V's is yes. `DeviceSlot` and `PciHost` now keep `noncoherent`, "dma-noncoherent" said, on the node or above. RISC-V's PCI bus and places are refused when it is said. Before, RISC-V never looked.
- **A refused or failed PCI card** now leads on to a virtio-mmio card (`start_card`: `start_pci`, then `start_mmio`). Before, an AArch64 bus without `dma-coherent` ended the search.

### Secure Boot (finding 12)

The review asked for one of two ways to enforce "gdb-stub builds are for test machines, never a shared network": a `compile_error!` for release or signed images, or a refusal under Secure Boot.

- **The choice: Secure Boot.** Nothing at compile time tells an image for a real machine from a test one. Every kernel here is built with `--release`, and every one is signed (K107), the test kernels too: `netdebug64-test` signs its gdb-stub kernel. A `compile_error!` would have to key on a flag nobody sets.
- **Why Secure Boot is the right test.** It is the machine's own statement that it runs only kernels it trusts. A stub that lets anyone reach the kernel's memory makes any kernel untrustworthy, signed or not.
- **How.** `efi::get_variable` is UEFI's GetVariable, through the same runtime-services call as SetVariable. `efi::call` is now one function for any service with five arguments; the AArch64 assembly already called whatever pointer it was given. `efi::gdb_stub_allowed` asks for `SecureBoot`; the rule is `gdbstub::stub_allowed`:
  - no firmware, or no such variable: allowed;
  - one byte, 0: allowed;
  - anything else, or no answer: refused, and said.
- **Where.** Both `wait_at_boot`s ask before they set up the stub. Refused, there is no stub, gdb is never attached, and a panic does not stop for it.

### Scripts

- `scripts/dtb-add.py` (new): a device tree with one more empty property on a node.
- `netdebug-test.sh`:
  - boot 4: the gdb-stub kernel under Secure Boot (OVMF's snakeoil firmware, the loader signed with its key by `sbsign`, `SIGN_LOADER`, `FIRMWARE=secure`);
  - boot 3 checks `[gdb] Secure Boot: off` or `the firmware has none`;
  - `cards`: a last boot of a kernel built with `netdebug-fail-start` (a new feature, test kernels only), whose start fails on purpose.
- `aarch64-netdebug-test.sh`: boot 2's tree (no `dma-coherent` on the bridge or the root) has a second virtio-net-device. The kernel must refuse the e1000 and keep a virtio-mmio card instead; the places keep their own `dma-coherent`. Boot 6 checks the Secure Boot line.
- `riscv64-netdebug-test.sh`: boot 3, QEMU's tree with `dma-noncoherent` on its root; the card must be left alone.
- `gdb-client.py`:
  - the boot's stop is past `brk #0x4744` (`80e828d4`);
  - a packet of 5001 bytes is answered `-`;
  - a write of sp is `E14`, and sp reads back unchanged;
  - `Z0` two bytes into an instruction is `E14` and writes nothing;
  - after the step, DAIF is as it was at the breakpoint and PSTATE.SS is clear.

## What changed (TheTaaJ)

- Chapter 18: x86's memory rule, the removed breakpoint, three new "why this way" rows; the PCI excerpt as it now is, the fallback and the card given back; RISC-V's rule; AArch64's breakpoints, steps and memory; "Not under Secure Boot"; the tests.
- K225's row, `docs/tier1-tests.md`, who-does-what, this entry.

## Bugs

### Bugs found by review

The twelve findings, as the review gave them. Each was found by reading k225-rest-1's code; none had shown in a boot.

1. **The stub reached MMIO through the direct map** (`arch/aarch64/gdb.rs:129-149`, and x86's `Kernel::each`).
   - Cause: any address the MMU translated was read through `phys_to_virt`, Device memory too. A cached access to a device's registers can hang an AArch64 machine, and on a PC the direct map covers the first 4 GiB with its devices.
   - Fix: `aarch64_par` refuses Device ATTR; both stubs also want `mm::is_ram` and the direct map's own mapping.
   - Proof: `par_el1_gives_normal_memory_only_with_all_its_address_bits` and the `ram` tests; mutants M11, M13-M15.
2. **Breakpoints were written byte by byte.**
   - Fix: one aligned 32-bit store, and `Z0` refused off an instruction's address.
   - Proof: `an_aarch64_breakpoint_goes_only_on_an_instructions_address` (M3), and gdb-client's live check. The single store has no host test: it is the kernel binary's `Target`.
3. **The step state was global**, MDSCR_EL1 per CPU.
   - Fix: a word for each CPU.
   - Proof: by reading only. One CPU steps per test boot, and no test drives two at once.
4. **A CPU waiting at a breakpoint gdb removed skipped the instruction** (x86 too).
   - Fix: `Stop::Again`, the instruction run again.
   - Proof: `a_trap_is_gdbs_only_if_it_set_it_or_the_stub_stops_there` (M7). No boot makes the race happen.
5. **`Receiver.data` was unbounded.**
   - Fix: capped at PACKET_SIZE, the packet answered `-`.
   - Proof: `a_packet_longer_than_gdb_was_told_is_damaged_and_never_grows_the_buffer` (M1, M2) and gdb-client's 5001-byte packet.
6. **sp writes were acknowledged and never written.**
   - Fix: refused (`Machine::accepts`); x86's rsp now written back.
   - Proof: `a_register_the_kernel_cannot_carry_back_is_refused_not_acknowledged` (M4-M6) and gdb-client's live check.
7. **Other `brk`s were skipped while attached.**
   - Fix: the stub's own `brk #0x4744`; others delivered.
   - Proof: the trap test (M8, M9); gdb-client checks the new stop instruction.
8. **The end of a step cleared a program's SS bit.**
   - Fix: MDSCR_EL1's SS and KDE put back as they were; PSTATE.SS cleared only after the stub's own step.
   - Proof: gdb-client checks cpsr after the step. A program under a debugger and the kernel under gdb at once has no test.
9. **The PAR mask dropped PA[51:48].**
   - Fix: bits 12 to 51.
   - Proof: the PAR test (M10).
10. **A card whose open failed stayed kept.**
    - Fix: `Claim`, `devices::release`, `Gate::release`.
    - Proof: `a_card_whose_start_failed_is_let_go_to_init` (M16), and `netdebug-cards64-test`'s new boot, where init must drive the card.
11. **RISC-V's `dma-noncoherent` was ignored, and AArch64 did not try virtio-mmio after a non-coherent PCI bus.**
    - Fix: `sees_caches`, the `noncoherent` fields, `start_pci` then `start_mmio`.
    - Proof: `rings_go_in_cached_memory_only_where_the_card_sees_the_caches` (M17), the device tree test (M18), and the boots: `riscv64-netdebug-test` boot 3, `aarch64-netdebug-test` boot 2.
12. **"gdb-stub builds are test-only" was not enforced.**
    - Fix: the Secure Boot refusal above.
    - Proof: `a_gdb_stub_kernel_does_not_wait_under_secure_boot` (M12), and `netdebug64-test` boot 4 under Secure Boot.

### Found while fixing

Each of these was in this branch's own tests, found by running them:

- **OVMF's snakeoil key has a pass phrase.** `sbsign` stopped at a prompt with no terminal. The test now reads it with Debian's published phrase ("snakeoil") into a key file of its own, deleted after.
- **QEMU writes `/chosen`'s bootargs** into the tree it dumps (`-machine dumpdtb`) only with `-kernel`; with `-append` alone it refused and wrote nothing. `riscv64-netdebug-test`'s third boot now dumps it with the kernel given.
- **QEMU's AArch64 virt marks every virtio-mmio place `dma-coherent` itself.** With only one virtio card, the fallback would have taken init's only network card in boot 2, so that boot now has a second one.

## Tests

- **Host:** `cargo test --lib --target x86_64-unknown-linux-gnu` in kernel64: **792 passed**, 0 failed, 3 ignored. That is 782 before, plus 10 new: 6 in gdbstub, 2 in `memory::ram`, 1 in pci, 1 in netdebug, and the device tree test extended. `cargo check` was clean, with no warnings, for x86_64 and AArch64 (each with and without `gdb-stub`) and for riscv64imac.
- **Hand mutants: 18 of 18 caught.** Each was applied alone, the tests run, then the file restored (checked by grep):

| # | Mutant | Caught by |
|---|---|---|
| M1 | `Receiver` keeps every byte | `a_packet_longer_than_gdb_was_told_...` |
| M2 | an overlong packet taken as whole | the same |
| M3 | `insert` allows an unaligned `Z0` | `an_aarch64_breakpoint_goes_only_on_...` |
| M4 | AArch64 `accepts` a new sp | `a_register_the_kernel_cannot_carry_back_...` |
| M5 | AArch64 `accepts` any cpsr | the same |
| M6 | `P` written without `accepts` | the same |
| M7 | a removed breakpoint not run again (`Past`) | `a_trap_is_gdbs_only_if_it_set_it_...` |
| M8 | a `brk` gdb did not set stopped at | the same |
| M9 | only `brk #0` a trap | the same |
| M10 | the PAR mask drops PA[51:48] | `par_el1_gives_normal_memory_only_...` |
| M11 | Device memory allowed | the same |
| M12 | an unknown Secure Boot answer allowed | `a_gdb_stub_kernel_does_not_wait_under_secure_boot` |
| M13 | touching ranges not merged | both `ram` tests |
| M14 | `contains` checks the start only | `memory_is_what_was_added_...` |
| M15 | a full `Ram` still adds | `a_range_with_no_room_is_left_out_...` |
| M16 | `Gate::release` does nothing | `a_card_whose_start_failed_is_let_go_to_init` |
| M17 | `dma-noncoherent` ignored | `rings_go_in_cached_memory_only_...` |
| M18 | a place's `noncoherent` not read | `the_roots_dma_coherent_covers_the_devices` |

- **Boots** (each passed):
  - `make netdebug64-test`, four boots. Boot 3: `[gdb] Secure Boot: the firmware has none` (OVMF's normal firmware has no SecureBoot variable), then gdb attached. Boot 4, on the snakeoil firmware: the loader says `Secure Boot: on` and the kernel says `[gdb] Secure Boot is on, or the firmware would not say (Value(1, 1)): ...`, with no wait and the boot finished.
  - `make netdebug-cards64-test`: the new last boot printed `[netdebug] 00:02.0 82540EM: the start failed on purpose (netdebug-fail-start, a test kernel's) - not used, given back to init`, then init's `[e1000] Intel 82540EM at 00:02.0: ... link up` and `[net] this machine is 10.0.2.15/24`.
  - `make aarch64-netdebug-test`, six boots, 926 s. Boot 2: `[netdebug] 00:01.0 82540EM: the PCI bus does not see the caches (no dma-coherent) - not used`, then `[netdebug] 0xa003a00 virtio-net (mmio, legacy) kept by the kernel`. gdb-client:
    - stopped at boot past `brk #0x4744`;
    - a packet past PacketSize refused;
    - a write of sp refused, sp as it was;
    - `Z0` off an instruction refused;
    - one step with cpsr `0x80000345` as before.
  - `make riscv64-netdebug-test`, three boots. Boot 3: `[netdebug] 0x10007000 virtio-net: its place does not see the caches (dma-noncoherent) - not used`.
  - The covering boots, at TheKernel 5f2f4668, one after another: `make boot64-test` (913 s), `make aarch64-test` (522 s), `make riscv64-test` (177 s) and `make quickboot64-test` (the shell in 2.061 s). Each passed.

## Not done

- **Two CPUs at once.** No boot drives findings 3 and 4 (a step on one CPU while another takes a breakpoint, a breakpoint removed under a waiting CPU). They are host-tested as decisions (`Stub::trap`) and read; the per-CPU word has no test.
- **A real machine.** As in k225-rest-1: the I219, the RTL8168, and now the Secure Boot refusal on real firmware (OVMF's snakeoil keys only).
- **x86's `int 3` (two bytes, `cd 03`)** is not recognised as a trap by `Machine::is_trap`. The kernel never uses it; gdb uses `int3`.
- A card given back keeps its BARs where the kernel placed them and the address space `map_mmio` gave its registers (not unmapped: nothing in the kernel unmaps that range yet).

## Testing note

- **Automated:**
  - `make netdebug64-test`: four boots; the fourth under Secure Boot needs `/usr/share/OVMF/OVMF_*_4M.snakeoil.fd`, `/usr/share/ovmf/PkKek-1-snakeoil.{key,pem}` (package `ovmf`) and `sbsign` (`sbsigntool`).
  - `make netdebug-cards64-test`: six boots, the last the card whose start fails.
  - `make aarch64-netdebug-test`: six boots, boot 2 now ending on a virtio-mmio card.
  - `make riscv64-netdebug-test`: three boots.
- **If boot 4 fails** with "did not refuse", look in `build/netdebug64/secure.log.text` for `[gdb] Secure Boot` and the loader's own `Secure Boot: on`/`off` line.
- **By hand, Secure Boot:** boot a gdb-stub ISO on OVMF's snakeoil firmware with the loader signed (`sbsign --key PkKek-1-snakeoil.key --cert PkKek-1-snakeoil.pem`). The log says `[gdb] Secure Boot is on, ...` and the boot goes on without waiting. On OVMF's usual firmware it says `[gdb] Secure Boot: the firmware has none` and waits.
- Reviewed: each repository's whole `git diff --cached` was read again before its commit.
  - The kernel side was checked:
    - every gdb path takes the stub's lock before it reads the trap's bytes;
    - `enter` returns false (so the usual brk path runs) only before it touches the frame;
    - a step's saved MDSCR_EL1/PSTATE word is the stepping CPU's own;
    - the single 32-bit store is used only for 4 aligned bytes;
    - `is_ram` is false until `mm::init` fills it, so nothing is reached early;
    - `Claim::drop` turns off bus mastering before the IOMMU unmap and the frees;
    - the GetVariable size argument is a pointer to a `usize` that lives through the call;
    - no new message text differs from what the boot scripts grep for.
  - Docs: three chapter quotes that this branch's lines shifted were re-pointed (04-memory, 17), and chapter 18's x86 `wait_at_boot` quote, stale since k225-rest-1, now matches. `~/src/doc-check.py` went from 625 to 621 problems; none of the remaining ones is in a file this branch changed and broke.
  - Found: OVMF's snakeoil key needs its pass phrase, and the RISC-V tree dump needs `-kernel` (both test scripts, fixed above). Nothing else.
