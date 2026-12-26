# K225's review fixed: the gdb stubs' memory, steps and breakpoints, a failed card given back, RISC-V's dma-noncoherent, no stub under Secure Boot, gdb's authenticated session (k225-rest-2: K225)

*Journal entry #NNN · TheJat-WSL, 2026-12-26. On `k225-rest-1` (64bcb7a32, TheKernel 59a39d35), unmerged. An independent review of k225-rest-1 found twelve faults; this entry fixes each, with a test that fails without the fix wherever one can be written. A second review of this branch found three more and five weaker ones, fixed in its second TheKernel commit ("Bugs found by second review"). A third review found three more, and asked for the rest of the FLR work; they are fixed in a third TheKernel commit and a commit in the bootloader ("Bugs found by third review"). A fourth review confirmed the session's cryptography and found two more real bugs, a hang and netdebug.py dropping a live gdb, and asked for smaller changes; they are in a fourth TheKernel commit ("Bugs found by fourth review"). A fifth review found nothing blocking; its last small round is a fifth TheKernel commit ("Bugs found by fifth review").*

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
- Third round: `tools/netdebug.py` does the host's half of the authenticated session, reads the token from a file or `TAAJ_GDB_TOKEN`, and listens for gdb on a 0600 Unix socket (`--gdb-socket`) or on a TCP port whose client gives the token first (`--gdb`); `--insecure` for a kernel booted with `netdebug=...,insecure`. Stopped by SIGTERM as by Ctrl-C, so its socket is removed and its last line (with the sessions and refusals counted) is said. The Makefile gives `aarch64-netdebug-test` the loader's partition and the signing key for its seventh boot. Chapter 18: the session, the masked line, AArch64's Secure Boot question, FLR's restore; the tests.

## What changed (bootloader)

- Third round, branch `k225-rest-2` of the bootloader: `src/boot/uefi/aarch64.c` always walks the firmware's tree and always writes an empty `taaj,uefi` property in /chosen (`PutUefi`), after the other properties; where the tree cannot be walked and is copied as it is, a node `taaj,uefi` goes last in the root instead (`PutUefiNode`, needing only the block's last two tokens). The tree's room grows by 42 bytes for it.
- `headers/boot/masktoken.h` (new): `MaskToken`, a line with each `token=`'s value written `(hidden)`. The BIOS menu (`bootmenu.h`) and the UEFI menu (`uefi/menu.h`) list each entry's line through it; the kernel is given the line whole. `tests/bootmenu_test.c`'s `mask_tests`.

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

### Bugs found by second review

The second review confirmed several parts of the first round right:

- packet parsing;
- the RAM table, the memory checks and the PAR mask;
- AArch64's breakpoints and the trap order;
- per-CPU steps and the refused registers;
- that a refused stub does nothing;
- the order in which a card is given back.

It found three real bugs and five weaker ones. Each is fixed in a commit of its own, after the first (no amend), with a test that fails without the fix. The mutants named are in the table below.

1. **The Secure Boot gate failed open.**
   - Cause: when the kernel could not call the runtime services at all (`efi::ROOT` 0), it took the boot for one with no firmware, and allowed the stub. That is a UEFI boot from an older signed loader that hands over no runtime services, an `efi::init` that failed, or an AArch64 boot with no `taaj,efi-runtime`. An old signed loader plus the signed gdb-stub kernel on a Secure Boot machine then gave the whole LAN the kernel's memory.
   - Fix: fail closed. `stub_allowed(said, uefi)` allows only a BIOS boot, a firmware without the variable, or a read of 0.
     - A PC's boot says what it was (the boot info's method; anything but BIOS counts as UEFI). `efi::UEFI_BOOT` is true until the boot says otherwise.
     - An AArch64 boot is UEFI's if /chosen has any of TheTaaJBoot's UEFI properties or Linux's `linux,uefi-system-table` (`efiruntime::UEFI_CHOSEN`).
   - Also a token: `netdebug=OURS,HOST[:PORT],token=HEX` (8 to 32 bytes; 16 to 32 since the fourth review).
     - Only a datagram that starts `taaj-gdb-token:HEX` and a newline starts gdb's session, compared in constant time. After it only that sender's MAC is gdb (the host's IP was already required).
     - Without a token, the first gdb datagram's MAC is the session's for good, and the stub waits on the network only in a virtual machine: CPUID's hypervisor bit on a PC, QEMU's `virt` (`linux,dummy-virt`) on AArch64 (`netdebug::gdb_over_network_allowed`).
     - `tools/netdebug.py --token HEX` sends the token line first on each gdb connection.
   - Proof:
     - host tests: `a_uefi_boot_that_cannot_ask_the_firmware_does_not_open_the_stub`, `with_a_token_only_its_datagram_starts_gdbs_session`, `without_a_token_the_first_gdb_datagrams_mac_is_the_sessions`, `gdb_over_a_real_machines_network_needs_a_token`, `a_token_on_the_command_line_is_read_and_never_shown`; mutants N1-N9;
     - `netdebug64-test`'s new boot 5: no hypervisor bit (`-cpu max,-hypervisor`) and no token, so the kernel does not wait;
     - boot 3 on x86 and boot 6 on AArch64 now run gdb through a token session.
   - The review's strongest fix, gdb-stub kernels signed with a test-only key that real machines' loaders never accept, is not done (below).
2. **x86's `is_ram` covered device memory below 1 MiB.**
   - Cause: `main.rs` hands `mm::init` all of 0 to 1 MiB as taken (the real-mode table, the loader), and `is_ram` counted every taken range as memory, VGA's 0xA0000-0xBFFFF and the option ROMs included.
   - Fix: on a PC, below 1 MiB only what the firmware's map calls usable, and never 0xA0000 to 1 MiB (`memory::ram::pc_pieces`, `mm::add_ram`).
   - Proof: `a_pcs_first_mib_is_memory_only_where_usable_and_below_the_screen`; N10, N11.
3. **A partly failed IOMMU mapping left the card reaching freed pages.**
   - Cause: `Tables::map` can stop part way when a table cannot be made. `Claim` marked a range as mapped only when `map_own` succeeded, so its `drop` freed the pages without taking out the part that was mapped.
   - Fix, two parts:
     - `iotables::Tables::map_all` maps all or nothing, and `map_one_to_one` uses it;
     - `Claim::drop` always unmaps the whole range given to `map_own`, then frees it.
   - Proof: `a_mapping_that_runs_out_of_tables_part_way_leaves_nothing_mapped`, with a table allocation that fails on purpose part way through a range (N12). The `Claim` side is in the kernel binary and has no host test.

Weaker, also fixed:

- **A card given back is quiesced** (`pci::quiesce`, from `devices::release`).
  - After its bus mastering is off, the kernel waits for PCI Express's Device Status Transactions Pending to clear (up to 100 ms).
  - If Device Capabilities offers a Function Level Reset, the card gets one, then the 100 ms the specification gives it.
  - After the reset its BARs, interrupt line and command (bus mastering off) are written back.
  - A card that cannot reset itself alone is drained only: no driver-specific reset (below).
  - Proof: `a_function_given_back_is_drained_then_reset_and_put_back_where_it_was`; N13-N16.
- **x86's stub reads only write-back pages by the PAT.** The leaf's PAT index (PWT, PCD, and PAT at bit 7 or, in a huge entry, bit 12) chooses a byte of IA32_PAT, which must be type 6 (`gdbstub::x86_write_back`). Proof: `the_x86_stub_reads_only_write_back_pages_by_the_pat`; N17, N18.
- **x86's eflags writes are limited** to CF, PF, AF, ZF, SF, OF, TF and RF (`X86_EFLAGS_GDB`), as AArch64's are to NZCV. Proof: `gdb_changes_only_the_arithmetic_flags_trap_and_resume_in_eflags`; N19, N20.
- **AArch64 code changed while other CPUs run** is now written up in chapter 18 as a known limit: no stop-the-world, only the single aligned store and re-execution.
- The rest is in Not done: x86 `#DB` while attached with K262's watchpoints, the two-byte `int $3`, and the stub's heap use.

### Bugs found by third review

The third review confirmed: the gate's truth table and x86 failing closed; the token's parse and its constant-time compare; `map_all`, the `Claim` order, `pc_pieces`, the PAT and eflags; and the FLR order, with no race with init. It found three real bugs, and asked for more of the reset.

1. **The token was printed in the boot log.**
   - Cause: x86's `report` and AArch64's `report_machine` printed `command line {line}` whole (RISC-V's and LoongArch's tree reports too), and the log goes to the serial port, the system log, and over the network in the clear - the early ring included. init was given the line whole too, and passes it on to drivers and power.
   - Found while fixing: TheTaaJBoot's menus list every entry's command line before the kernel starts, BIOS's and UEFI's, so the token was on the serial port before the kernel's first line (netdebug64-test's boot 3, its new check, failed on it).
   - Fix: `netdebug::masked(line)`, a `Display` that writes each `token=`'s value as `(hidden)`, in every print of the command line (x86, AArch64, RISC-V, LoongArch) and in init's copy on both boots. A line as long as a loader passes (127 bytes, `netdebug::maybe_cut`) says it may have been cut, and a `netdebug=` that ends such a line is refused: a token cut short still parses.
   - The menus: `MaskToken` (bootloader, above) in both listings.
   - Proof: `the_printed_command_line_hides_the_token` (on the printed line itself), the bootloader's `mask_tests` (the listing said through a scripted menu, and `MaskToken` alone; each fails with the old listing or no hiding, 533 checks pass), `a_line_that_may_have_been_cut_does_not_end_in_netdebug`; mutants P12-P15; netdebug64-test boot 3 and aarch64-netdebug-test boots 6 and 7 check `token=(hidden)` on the serial port and that the token is in neither the serial log nor the host's.
2. **AArch64's gate was open when /chosen had none of the UEFI properties** - an older loader, a `Copied == 0` tree, U-Boot's EFI.
   - Fix, two halves:
     - TheTaaJBoot always writes `taaj,uefi` (bootloader, above), the `Copied == 0` path too, as a node.
     - The kernel takes AArch64 for UEFI's unless it is known not to be: QEMU's `virt` with no marker is QEMU's `-kernel`, anything else is UEFI's (`efiruntime::uefi_boot`, `booted_by_uefi`), so its variable must read 0. `UEFI_CHOSEN` is gone.
   - Proof: `only_qemus_kernel_option_is_known_not_to_be_uefi`; P16-P19. The loader's half: its tree functions compiled on the host from `aarch64.c` (a scratch harness, not committed) and their output read by `dtc` - with the old loader, a tree with no line and no records gets no `taaj,uefi`; with the new, every tree has it, and an unwalkable one ends `BEGIN_NODE "taaj,uefi" END_NODE END_NODE END`. aarch64-netdebug-test's new boot 7 boots through AAVMF and the new loader and the kernel asks the firmware (`[gdb] Secure Boot: off`), where boot 6 (`-kernel`) has none to ask.
3. **The token and the MAC binding did not stop an active attacker on the LAN.** The token went in the clear in the first datagram, a MAC is anyone's to send, and after it any datagram from that MAC was gdb's - spoofed, replayed, or a blind `$M`.
   - Fix: real authentication (module docs of `netdebug.rs`).
     - The host says hello with its nonce; the kernel answers with a fresh random nonce (`random::number`, seeded by then: `start_clock` runs before the card); the host proves it has the token with HMAC-SHA256(token, nonce || "taaj-gdb").
     - Every datagram both ways then carries an 8-byte sequence number and 16 bytes of HMAC-SHA256 over (the session's nonce, direction, number, payload), under HMAC-SHA256(token, "taaj-gdb-session" || both nonces). A bad tag, a number not above the last, or a datagram with no session is refused; one answer per challenge; another machine's hello does not end a session.
     - Five minutes with no good datagram end the session; the host sends an empty one each minute.
     - SHA-256 and HMAC: `sha256.rs`, the portable form of the system's `crypto::sha2`/`crypto::hmac` (K176, used for real secrets since K180), without the CPU routines; checked against FIPS 180-4, RFC 4231 cases 1-3, 6, 7, lengths around a block against `hashlib`, and the session's three HMACs against Python's `hmac` (`the_sessions_hmacs_are_the_hosts`).
     - The hypervisor guess is gone (`VIRTUAL_MACHINE`, `set_virtual_machine` and both callers): without a token the stub never waits on the network unless `netdebug=...,insecure` says so; COM2 unchanged.
     - `tools/netdebug.py`: the host's half; the token from a file or the environment, never argv; gdb on a 0600 Unix socket, or a TCP client that must give the token first.
   - Proof: `with_a_token_the_host_proves_it_and_every_datagram_is_tagged`, `a_bad_tag_a_replay_and_an_old_number_are_refused`, `only_the_tokens_answer_to_this_challenge_starts_a_session`, `another_machines_hello_does_not_end_the_session`, `a_quiet_session_ends`, `without_a_token_or_insecure_gdb_is_not_taken_from_the_network`, `insecure_takes_the_first_gdb_datagrams_mac`, `gdb_over_the_network_needs_a_token_or_insecure`, `sha256::tests` (4); P1-P11, P20-P24, P32. netdebug.py against a scratch kernel of Python: the socket made 0600, a TCP client with a wrong token closed, a round trip both ways. The boots: netdebug64-test boot 3 (real gdb through `nc -U` on the socket), aarch64-netdebug-test boots 6 and 7 (gdb-client.py through the TCP port), each with one session and no datagram refused; netdebug64-test boot 5, no token: not waited for.

Also asked, and done:

- **FLR's restore** (`pci::quiesce`): after the reset, Device Control (MPS, MRRS, relaxed ordering, no snoop), the ROM BAR, MSI's address, data, mask and control and MSI-X's control are written back too, before the command. MSI-X's table is in the card's memory: not put back, its next driver writes it.
- **FLR through Advanced Features** (capability 0x13: AF Capabilities TP and FLR, AF Control, AF Status TP), for functions that are not Express, the I219 among them.
- **Linux's no-FLR list** (`pci::NO_FLR`, from `quirk_no_flr` in drivers/pci/quirks.c, read 2026-12-26 through a fetch of the file's text): AMD 1487, 148c, 149c, 7901, 1502, 17f0; Intel 1502, 1503 (the 82579LM, 82579V), 4905; MediaTek 0616, 7925. SolidRun's SNET DPU (revision 1 only) is left out: its vendor number is not confirmed here.
- Proof: `a_function_with_advanced_features_resets_through_them`, `functions_linux_knows_flr_to_hang_are_not_reset`, and the first test's restore checks; P25-P31.
- **Cards without FLR**: every netcons start's refusals were read to come before its receiver and transmitter are on (`open_kept`'s comment names each). Two gaps found and fixed in `vnet.rs`: a modern start refused after `modern::start` (DRIVER_OK given: a queue too big, a notify register outside its area) or by `modern::start` itself, and a legacy start whose second queue failed after the first's page number was given, now reset the card (status 0), on PCI and virtio-mmio alike. One left, written in the comment: the I219's descriptor flush turns its transmitter on before its MAC reset, and a refused reset leaves it so; bus mastering off and the AF reset stop it.
- **`STUB = Some`** moved after `gdb_allowed()`'s return on x86 (AArch64's order was already so).

### Bugs found by fourth review

The fourth review confirmed: SHA-256 and HMAC against FIPS 180-4 and RFC 4231, and the Python cross-check; a key for each session, the direction in every tag, no reflection; strict 64-bit numbers, nothing of gdb's taken without a session; the masking everywhere; the FLR offsets. No way in without the token. Two real bugs:

1. **A hello from the LAN could hang a stopped CPU.**
   - Cause: the challenge's nonce called `random::number`, which takes the generator's spinlock. A CPU the stub stopped while it held that lock (a breakpoint in the generator's code, a panic there) would spin for ever on the next hello, from any host on the network.
   - Fix: `Link::new` takes 32 bytes drawn from the generator when the card is started (`netcons::made`, not on the stub's way); a nonce is HMAC-SHA256(those bytes, counter || clock), its first 16 bytes. Nothing in the stub's path takes the generator's lock. x86's stub's docs say which locks it does take: its own, the card's, and the allocator's (the known limit below).
   - Proof: `nonces_come_from_the_links_secret_a_counter_and_the_clock` (Python's value for the first nonce; never the same twice; another secret, another nonce); Q1-Q3. That no lock is taken is by construction: `Link` has no generator to call.
2. **netdebug.py's TCP mode dropped the live gdb on any new connection**, before the new one had given the token: anyone on the host who could reach the port could cut a session.
   - Fix: one gdb at a time. A second connection while one is open is closed, and the live one kept (TCP and the socket alike).
   - Proof: netdebug.py against a kernel of Python's (scratch): a second connection is closed, and the first one's next packet still round-trips.

Asked for, and done:

- **The answer binds both nonces**: HMAC-SHA256(token, the kernel's nonce || the host's || "taaj-gdb"), on both sides. A hello whose nonce was changed on the way gets a challenge the host's answer fails. Proof: `the_answer_binds_the_hosts_nonce`, the new Python value in `the_sessions_hmacs_are_the_hosts`; Q4, Q5. Against the old netdebug.py, the scratch kernel refuses every answer.
- **A wrong answer uses the challenge up**: one try per hello. Proof: `only_the_tokens_answer_to_this_challenge_starts_a_session` (the right answer after a wrong one does not pass); Q6.
- **TOKEN_MIN is 16 bytes** (32 hex digits); netdebug.py the same. Proof: `options_read_from_the_command_line` (15 and 8 bytes refused); Q7.
- **netdebug.py warns** when the token file may be read by its group or others.
- **gdb's bytes kept from an old session are dropped**: `Link::epoch` counts each session's start and end, and netcons empties its ring when it moves (in `work`, and in `gdb_byte` before a byte is given). `gdb_session(now)` checks the time first. Proof: `a_session_begun_or_ended_moves_the_epoch`; Q8-Q10. The ring's emptying is in the kernel binary, read only.
- **Secrets wiped**: `sha256::wipe` (volatile writes); a `Sha256`'s state on drop (an HMAC's holds its key's pads), the HMAC's key block and pads, the nonce's whole MAC, an ended session's key, the drawn bytes after `Link::new`.
- **Device Control 2 put back after an FLR**, in a version 2 Express capability only (version 1's +0x28 is reserved). Proof: in `a_function_given_back_...`; Q11, Q12.
- **Docs**: gdb's traffic is authenticated, not encrypted (what gdb reads of memory crosses the network in the clear); the menus' editors show the token while editing (masking them would put their echo and backspacing out of step - written, not done); a board booted by U-Boot's `booti` fails closed (`... (NoFirmware, a UEFI boot)`, no wait). The stale doc of `efi::set_uefi_boot` and both stubs' `--gdb PORT` mentions corrected.

### Bugs found by fifth review

The fifth review found nothing blocking: the handshake allocates nothing; the nonce counter is the link's own and never reset, its secret drawn after the generator is seeded on all three machines; the answer's order is the same in Rust and Python; the epoch is read and moved under the card's lock; Device Control 2's version check is right. A last small round, so nothing comes back:

- **netdebug.py's TCP place**: a client that has not given the token could hold the one place for ever. It now has 3 seconds to give the token's line (`PROVE_WITHIN`), and a new connection while the one held has not proved itself takes its place; a proven client keeps it. Proof: the scratch kernel - an idle client closed in time, an unproven one replaced and the newcomer answered, a third refused while the proven one is still answered; mutants R3 (no deadline) and R4 (no replacing) each fail it, and so does the committed netdebug.py.
- **The same hello again gets the same challenge**: a hello with the pending challenge's host nonce is answered with that challenge again, not a new one, so the host's answer to it - perhaps on its way while the host says hello again each half second to a kernel polled seldom - still passes. Another hello still replaces it. Proof: `the_same_hello_again_gets_the_same_challenge`; R1, R2.
- **Wipes**: a live session's key is wiped when a good answer replaces it; per datagram the token is no longer copied with the options (`send_to` and `send_log` take the addresses only, `gdb_send` asks `is_some`), and the one copy `authenticated` needs is wiped after; `expire` borrows the session; netcons asks `gdb_options` instead of copying the options. The wipes are best effort: the compiler may keep copies of its own (moves, registers, spills) that no volatile write reaches.
- **`gdb_session(now)`**: the kernel decides "session live" in `received` and `gdb_send`, which both call `expire` first; `gdb_session` is the tests' window on it, and no kernel code calls it. (The fourth round's line "`gdb_session(now)` checks the time" stands, but is not the kernel's decision.)
- **The stub's packet reader starts again** when a session begins or ends: netcons counts each time it drops gdb's kept bytes for that (`gdb_epoch`), and both stubs, after each byte, make a new `Receiver` when the count moved - a half-read packet of the old session is not finished with the new one's bytes. In the kernel binary, read only.
- **The allocator** (asked: make the stop and packet path allocation-free if it is contained): it is not. `Stub::handle` answers with a `Vec`, `breakpoints` is a `Vec` of `Vec`s, the registers are encoded into `Vec`s, `qXfer` and `qSupported` build theirs with `format!`. A fixed-buffer stub is a rewrite of `gdbstub.rs`, not a small change; it is in Not done, and x86's stub's docs already list the allocator's lock as one it takes.
- **The wrong answer's denial** written down (chapter 18): an answer is checked against the challenge's kernel nonce before it can use the challenge up, so a stale or guessed nonce is dropped and the challenge stays; only someone who saw this challenge - on the path, able to drop the host's datagrams anyway - can burn it with a wrong answer, and the host's next hello gets a new one.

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

- **Second review, host:** 802 passed, 0 failed, 3 ignored, both without and with `--features gdb-stub`. That is 792, plus 10: 3 in gdbstub, 4 in netdebug, 1 each in `memory::ram`, iotables and pci. `cargo check` is clean, with no warnings, for x86_64 and AArch64 (each with and without gdb-stub) and for riscv64imac.
- **Second review, hand mutants: 20 of 20 caught.** N5 survived its first run; the token test then gained a token with two more zero bytes, and it was caught.

| # | Mutant | Caught by |
|---|---|---|
| N1 | a UEFI boot that cannot ask allowed | `a_uefi_boot_that_cannot_ask_the_firmware_...` |
| N2 | the UEFI flag ignored | the same |
| N3 | no token needed outside a VM | `gdb_over_a_real_machines_network_needs_a_token` |
| N4 | a wrong token accepted | `with_a_token_only_its_datagram_starts_gdbs_session` |
| N5 | the token's length not compared | the same |
| N6 | the token session not bound to its MAC | the same |
| N7 | plain datagrams taken before the token | the same |
| N8 | without a token, no session MAC | `without_a_token_the_first_gdb_datagrams_mac_...` |
| N9 | a token of 1 byte taken | `options_read_from_the_command_line` |
| N10 | all of the first MiB memory again | `a_pcs_first_mib_is_memory_only_where_usable_...` |
| N11 | usable memory allowed into the hole | the same |
| N12 | `map_all` leaves a partial mapping | `a_mapping_that_runs_out_of_tables_part_way_...` |
| N13 | FLR without the capability | `a_function_given_back_is_drained_then_reset_...` |
| N14 | Transactions Pending not waited for | the same |
| N15 | the header not put back after FLR | the same |
| N16 | bus mastering back on after FLR | the same |
| N17 | the PAT ignored (PCD/PWT only) | `the_x86_stub_reads_only_write_back_pages_by_the_pat` |
| N18 | a huge page's PAT bit read at bit 7 | the same |
| N19 | any eflags accepted | `gdb_changes_only_the_arithmetic_flags_...` |
| N20 | DF allowed to gdb | the same |

- **Second review, boots** (all passed):
  - `make netdebug64-test`, five boots, 406 s. Boot 3: gdb through a token session (`netdebug=...,token=`, `netdebug.py --token`). Boot 4: `[gdb] Secure Boot is on, or the firmware would not say (Value(1, 1), a UEFI boot): ...`. Boot 5 (`-cpu max,-hypervisor`, no token): `[gdb] not a virtual machine, and netdebug= has no token=HEX: gdb is not waited for over this network - anyone on it could be gdb`, then the boot finished.
  - `make netdebug-cards64-test`: its new last boot is the 82574L, a PCI Express function, whose start fails. It was drained, given back, and driven by init (`[e1000] Intel 82574L at ...`, `[net] this machine is ...`). QEMU's 82574L offers no FLR, so the reset path is host-tested only.
  - `make aarch64-netdebug-test`, six boots: gdb-client through a token session, every check as before.
  - `make riscv64-netdebug-test`, three boots.
  - `make boot64-test` (953 s) and `make quickboot64-test`.

- **Third review, host:** 817 passed, 0 failed, 3 ignored, both without and with `--features gdb-stub`; 802 before, 15 more in all: the new `sha256::tests`, the session's and the masking's tests in netdebug (the second round's token tests replaced), two in pci and one in efiruntime. `cargo check` clean, no warnings, for x86_64 and AArch64 (each with and without gdb-stub) and riscv64imac. The bootloader's host tests: 533 checks, 0 failed (`mask_tests` new).
- **Third review, hand mutants: 32 of 32 caught** (a script applied each alone, ran the tests, restored the file). P29 survived its first run: the fake card's MSI-X sat on the MSI's mask dword; moved, with the mask checked, it was caught.

| # | Mutant | Caught by |
|---|---|---|
| P1 | a bad tag accepted | `a_bad_tag_a_replay_and_an_old_number_are_refused` |
| P2 | a replay (the same number) accepted | the same |
| P3 | an old number accepted | the same |
| P4 | no token, no insecure: waits anyway | `gdb_over_the_network_needs_a_token_or_insecure` |
| P5 | no token: datagrams taken | `without_a_token_or_insecure_gdb_is_not_taken_...` |
| P6 | the answer not checked | `only_the_tokens_answer_to_this_challenge_...` |
| P7 | a challenge not used up | the same |
| P8 | the direction ignored | `with_a_token_the_host_proves_it_...` |
| P9 | no timeout | `a_quiet_session_ends` |
| P10 | the timeout one tick early | the same |
| P11 | a good datagram does not renew the session | the same |
| P12 | no masking | `the_printed_command_line_hides_the_token` |
| P13 | the mask runs past a comma | the same |
| P14 | a cut line's `netdebug=` taken | `a_line_that_may_have_been_cut_...` |
| P15 | `maybe_cut` one byte late | the same |
| P16 | only the marker counts (`virt` or not) | `only_qemus_kernel_option_is_known_not_to_be_uefi` |
| P17 | the marker ignored | the same |
| P18 | the marker node not read | the same |
| P19 | no tree taken for `-kernel` | the same |
| P20 | token and insecure both taken | `options_read_from_the_command_line` |
| P21 | the kernel's tags in the host's direction | `with_a_token_the_host_proves_it_...`, `the_sessions_hmacs_are_the_hosts` |
| P22 | the key without the host's nonce | `the_sessions_hmacs_are_the_hosts` |
| P23 | `same` always true | `sha256::tests::same_is_equality`, the session tests |
| P24 | a long HMAC key not hashed | RFC 4231 cases 6 and 7 |
| P25 | the no-FLR list ignored | `functions_linux_knows_flr_to_hang_are_not_reset` |
| P26 | Device Control not put back | `a_function_given_back_...` |
| P27 | the ROM BAR not saved | the same |
| P28 | MSI not put back | the same |
| P29 | MSI-X not put back | the same |
| P30 | Advanced Features not looked for | `a_function_with_advanced_features_resets_through_them` |
| P31 | AF's FLR bit not read | the same |
| P32 | the same nonce every challenge | `only_the_tokens_answer_to_this_challenge_...` |

- **Third review, other checks:**
  - The loader's tree functions (`CopyStructure`, `PutUefi`, `PutUefiNode`, `WriteDeviceTree`) cut out of `aarch64.c` into a host program, their trees read by `dtc`: `taaj,uefi;` in /chosen with a /chosen and without one, a node `taaj,uefi` at the root's end for an unwalkable tree; 0 markers from the old file.
  - `tools/netdebug.py` against a kernel of Python's speaking the protocol: the socket made mode 0600 and removed at the end; a TCP client without the token closed; with it, gdb's bytes both ways; `1 session(s), 0 datagram(s) refused`.
- **Third review, boots** (each passed, at the commits below, the loader rebuilt from this branch):
  - `make netdebug64-test`, five boots, 680 s. Boot 3: the menu lists `TheTaaJ (netdebug=10.0.2.15,10.0.2.2:PORT,token=(hidden))`, the kernel `command line   netdebug=...,token=(hidden)`, `[gdb] Secure Boot: the firmware has none`, then real gdb through `netdebug.py --gdb-socket` and `nc -U`; the host's last line `1 session(s), 0 datagram(s) refused`, the token in neither log. Boot 4 under Secure Boot: `[gdb] Secure Boot is on, or the firmware would not say (Value(1, 1), a UEFI boot): ...`, no wait. Boot 5, no token: `[gdb] netdebug= has no token=HEX (nor insecure): gdb is not waited for over the network - anyone on it could be gdb`, the boot finished.
  - `make netdebug-cards64-test` (91 s), `make riscv64-netdebug-test` (40 s).
  - `make aarch64-netdebug-test`, seven boots. Boot 6 (`-kernel`): `[gdb] Secure Boot: no UEFI firmware to ask`, gdb-client through the session. Boot 7, AAVMF and the new TheTaaJBoot: the menu and the kernel show `token=(hidden)`, `[gdb] Secure Boot: the firmware has none` - the kernel asked the firmware, which it does only for a boot it takes for UEFI's - then gdb-client through netdebug.py's TCP port with the token, `1 session(s), 0 datagram(s) refused`.
  - `make boot64-test` (874 s), `make quickboot64-test` (the shell in 2.669 s).
  - Found by the boots: the menus' listing of the token (bug 1 above), and netdebug.py stopped by the test's `kill` said no last line - SIGTERM is now taken as Ctrl-C.

- **Fourth review, host:** 820 passed, 0 failed, 3 ignored, both without and with `--features gdb-stub` (817, plus 3 new: `the_answer_binds_the_hosts_nonce`, `nonces_come_from_the_links_secret_a_counter_and_the_clock`, `a_session_begun_or_ended_moves_the_epoch`; the answer test, the Python values, the options and the FLR test changed).
- **Fourth review, hand mutants: 12 of 12 caught.** Q8's run also failed `ends::tests::each_old_order_breaks_one_rule`, another lane's test of threads by timing; it passed three times alone after.

| # | Mutant | Caught by |
|---|---|---|
| Q1 | the nonce without the secret | `nonces_come_from_the_links_secret_...` |
| Q2 | the nonce without the counter | the same, `only_the_tokens_answer_...` |
| Q3 | the nonce without the clock | `nonces_come_from_the_links_secret_...` |
| Q4 | the answer without the host's nonce | `the_answer_binds_the_hosts_nonce`, `the_sessions_hmacs_are_the_hosts` |
| Q5 | the kernel checks the answer over its own nonce twice | every session test |
| Q6 | a wrong answer leaves the challenge | `only_the_tokens_answer_to_this_challenge_starts_a_session` |
| Q7 | TOKEN_MIN 8 | `options_read_from_the_command_line` |
| Q8 | the epoch not moved at a session's start | `a_session_begun_or_ended_moves_the_epoch` |
| Q9 | ... nor at its end | the same |
| Q10 | `gdb_session` without the clock | the same |
| Q11 | Device Control 2 not put back | `a_function_given_back_...` |
| Q12 | Device Control 2 written in a version 1 capability | the same |

- **Fourth review, netdebug.py** against a kernel of Python's (scratch): the answer over both nonces taken; a second TCP connection closed while the first's next packet still round-trips; the warning for a 0644 token file; `1 session(s), 0 datagram(s) refused`. The committed netdebug.py against the same kernel: every answer refused.
- **Fourth review, boots** (each passed, at the commits below):
  - `make netdebug64-test`, five boots, 169 s: gdb through the session, `1 session(s), 0 datagram(s) refused`, the token in no log; Secure Boot refusal; no token, no wait.
  - `make aarch64-netdebug-test`, seven boots, 100 s: boots 6 (`-kernel`) and 7 (AAVMF and TheTaaJBoot, `[gdb] Secure Boot: the firmware has none`), each one session, none refused.
  - `make riscv64-netdebug-test`: passed on its second run (40 s). The first's fourth boot had an empty serial log, not even OpenSBI's banner, under the machine's load; nothing of the kernel had run.
  - `make netdebug-cards64-test` (179 s), `make boot64-test` (952 s), `make quickboot64-test` (the shell in 1.537 s).

- **Fifth review, host:** 821 passed, 0 failed, 3 ignored, both without and with `--features gdb-stub` (`the_same_hello_again_gets_the_same_challenge` new). Mutants: R1 (the same hello gets a new nonce) caught by it, R2 (any hello gets the pending nonce) by `nonces_come_from_the_links_secret_...`; netdebug.py's R3 (no deadline) and R4 (no replacing an unproven client) each fail the scratch kernel's check, which the committed netdebug.py fails too and this one passes (5 of 5).
- **Fifth review, boots** (each passed): `make netdebug64-test` (82 s; gdb's session one, none refused), `make aarch64-netdebug-test` (104 s; boots 6 and 7 one session each, none refused), `make riscv64-netdebug-test` (41 s), `make quickboot64-test` (the shell in 2.635 s), `make boot64-test` (716 s) - this last because both stubs' packet loops changed.

## Not done

- **Two CPUs at once.** No boot drives findings 3 and 4 (a step on one CPU while another takes a breakpoint, a breakpoint removed under a waiting CPU). They are host-tested as decisions (`Stub::trap`) and read; the per-CPU word has no test.
- **A real machine.** As in k225-rest-1: the I219, the RTL8168, and now the Secure Boot refusal on real firmware (OVMF's snakeoil keys only).
- **x86's `int 3` (two bytes, `cd 03`)** is not recognised as a trap by `Machine::is_trap`. The kernel never uses it; gdb uses `int3`.
- **A test-only signing key for gdb-stub kernels** (the second review's strongest fix for finding 1): a K107 key id of its own that sign-disk uses only for gdb-stub builds, so real machines' loaders never accept them. Every kernel is signed with the one `build/keys/kernel.key`, and the loader embeds the one public key (`kernel-key.h`). A second key means a loader change in the bootloader repository and a choice of which loaders take it. Raised with the coordinator, not done here.
- **AArch64's UEFI evidence** (third round): QEMU's `virt` booted by a UEFI loader that writes no `taaj,uefi` (any TheTaaJBoot before this branch) is taken for QEMU's `-kernel`, and its stub is not refused for Secure Boot; the token rule still holds there. Every other machine is taken for UEFI's.
- **The loader's half has no committed test**: the bootloader's host tests are for stage 2's i686 code, and `aarch64.c` needs UEFI headers; the scratch harness above is not in the tree. The unwalkable-tree path (`PutUefiNode`) is exercised there only.
- **The SolidRun SNET DPU's no-FLR quirk** (revision 1 only) is not in `NO_FLR`; and the list was read through a fetched copy of the file, not checked line by line in a Linux tree.
- **MSI-X's table after an FLR** is not put back (it lives in the card's BAR memory); the next driver writes its entries, which the reset left masked.
- **The I219's flush before a refused MAC reset** leaves its transmitter on; stopped by bus mastering and the AF reset only (`open_kept`'s comment).
- **The gdb session's clock**: `clock::monotonic` is 0 until the clock is started, so a session begun before then never times out; the network wait comes after `start_clock` on every machine, so none is.
- **The token is still seen**: in the menu's editor (`e`), which shows the line being typed at the console; in QEMU's `-append` argument, on the host's process list, in the `-kernel` tests; and in menu.cfg on the boot partition. A machine's menu.cfg is as secret as the token.
- **A breakpoint inside the allocator hangs the stub**: the stub's stop and packet path allocate (`Stub::handle`'s answers, its breakpoints, the registers' encoding), so a stop with the allocator's lock held - a breakpoint in it, a panic there - waits on that lock for ever. Making the path allocation-free means rewriting `gdbstub.rs` around fixed buffers.
- **A hello from anyone on the LAN replaces a pending challenge**: a stranger who keeps saying hello can keep a host's handshake from finishing (it says hello again every half second). Denial only: no session without the token's answer, and a running session is not touched.
- **Not encrypted**: gdb's session is authenticated only. Memory and registers gdb reads cross the network in the clear; whoever is on it can read them, though not ask for them.
- **The ring's emptying at a session's start or end** (`netcons`, Q8-Q10's other half) and the secrets' wiping are in the kernel binary and read only; the boots run one session each.
- **LoongArch** was not built (no target installed here); its change is the one masked print.
- **gdb's own TCP port with a token**: gdb cannot give the token, so it reaches netdebug.py through `--gdb-socket` (`target remote | nc -U PATH`); `--gdb` is for scripted clients.
- **x86 `#DB` while attached, with K262's watchpoints:** which way a program's hardware watchpoint goes when it fires in the kernel (a copy to or from its memory) while gdb is attached, the stub's step path or the debugger's, was not examined. It is untested and unchanged here.
- **The stub's heap use:** `Stub` and `Receiver` keep `Vec`s and answer with `Vec`s (the allocator line above).
- **The device's own reset** for a card without FLR (conventional PCI's e1000, an RTL8139): it is drained (bus mastering off, then Transactions Pending where there is one), not reset by its driver's own register.
- A card given back keeps its BARs where the kernel placed them and the address space `map_mmio` gave its registers (not unmapped: nothing in the kernel unmaps that range yet).

## Testing note

- **Automated:**
  - `make netdebug64-test`: five boots (the fifth, no token, since the second review; no `-cpu` change since the third); boot 3 needs `nc` with `-U` (netcat-openbsd); the fourth under Secure Boot needs `/usr/share/OVMF/OVMF_*_4M.snakeoil.fd`, `/usr/share/ovmf/PkKek-1-snakeoil.{key,pem}` (package `ovmf`) and `sbsign` (`sbsigntool`).
  - `make netdebug-cards64-test`: seven boots, the last two cards whose start fails (the e1000, then the 82574L).
  - `make aarch64-netdebug-test`: seven boots, boot 2 now ending on a virtio-mmio card; the seventh, through AAVMF and the loader, only where `HAVE_A64_UEFI` is yes (`aarch64-esp` and the signing key are then built first).
- **By hand, the token:** put `netdebug=OURS,HOST[:PORT],token=HEX` (32 to 64 hex digits) first on the line; the token in a file of yours alone, then `tools/netdebug.py --kernel OURS --gdb-socket /tmp/gdb.sock --token-file FILE` and in gdb `target remote | nc -U /tmp/gdb.sock`. The boot log, the menu and init's copy show `token=(hidden)`.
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
  - Second round: the whole TheKernel diff since 5f2f4668 was read again before its commit. Checked:
    - the token is never printed (`Token`'s Debug gives its length only) and is compared in constant time;
    - the gdb session is bound before any datagram reaches the stub;
    - `UEFI_BOOT` starts true, so a kernel that cannot tell is treated as UEFI's;
    - x86 still offers COM2 when there is no `netdebug=`: the token rule is for the network only;
    - `quiesce` runs after bus mastering is off and before the IOMMU unmap and the frees;
    - `Claim::drop` unmaps every range, mapped or not (`iommu::unmap` with no domain does nothing);
    - `pc_pieces` is used on x86 only.

    Found: the Secure Boot line now ends `, a UEFI boot)`, which netdebug-test.sh's grep did not expect (fixed in the script, boot 4 re-run). Three chapter quotes moved again with mm.rs and x86's `wait_at_boot`, and were re-pointed. doc-check is at 621, as before.
  - Third round: each repository's whole staged diff read again before its commit (the bootloader's, TheKernel's since 61de8c48, TheTaaJ's). Checked:
    - the token is the HMAC's key only: never sent, never printed (`Token`'s Debug gives its length, `masked` everywhere the line is shown, the menus' `MaskToken`);
    - every tag and answer is compared with `sha256::same`, and a data datagram's number is checked before its payload is given back;
    - an answer needs the challenge's own kernel nonce, and the challenge is used up by it;
    - the session ends only on a good answer or the timeout: a stranger's hello replaces only a pending challenge;
    - `gdb_allowed` is asked before the stub is made, on x86 and AArch64;
    - `quiesce` saves before the reset and writes the command last, bus mastering off;
    - each vnet refusal after the queues were given writes status 0 before returning;
    - the loader writes `taaj,uefi`'s name in the strings on every path, and the tree's room counts it;
    - every message the scripts grep for is the code's text (the boots above pass).

    Found: the menus' listing and netdebug.py's SIGTERM (above). doc-check: 621 problems, as before; none in a quote this branch moved.
  - Fourth round: TheKernel's and TheTaaJ's diffs read again before their commits (the bootloader is unchanged). Checked:
    - nothing on the stub's way calls `random::number`: `Link` holds its secret and counter, `netcons::made` draws the secret once, before the card is used;
    - the answer is over both nonces on both sides, the kernel's from the challenge it keeps; the challenge is cleared before a wrong answer returns;
    - the epoch moves only at a good answer and at expiry, and netcons empties its ring on either before taking a byte;
    - `wipe` is volatile writes and a compiler fence; `Sha256`'s `Drop` does not change `finish` (the FIPS and RFC tests pass);
    - Device Control 2 is read and written only in a version 2 capability;
    - netdebug.py closes a second connection without touching the live one's state.

    Found: a comment naming a function that is not there (fixed), and x86's stub's docs would have said it takes no allocator's lock - it does (the known limit); they say so.
  - Fifth round: TheKernel's and TheTaaJ's diffs read again before their commits. Checked: the pending challenge is reused only for its own host nonce, and a new one is made otherwise; the old session's key is wiped before the new session is written; no per-datagram path copies `Options` (the one `Token` copy is wiped); the stubs read `gdb_epoch` after each byte, so a byte that began a new session goes to a new reader; netdebug.py drops only an unproven client for a newcomer, and only after its deadline otherwise. Found nothing more.
