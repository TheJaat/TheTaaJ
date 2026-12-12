# The ITS's LPIs spread over the CPUs (k79-a64-its-1, K79-its)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `k79-a64-spread-1` (9618305e9). TheKernel: branch `k79-a64-its-1`, on k79-a64-spread-1's (4b9ac4f).*

## Why

k79-a64-spread-1 spread GICv2m's message interrupts over the CPUs and wrote up the ITS (GICv3) as K79-its, because it wasn't small. The coordinator asked for it now, stacked on that branch:
- collections per CPU;
- MAPTI to the home's collection;
- MOVI and SYNC when a CPU leaves or returns;
- LPI tables on every redistributor;
- the command-queue math and the MOVI sequence host-tested;
- aarch64-its-test checking entries 0-3 on CPUs 0-3.

The instruction was to stop at a clean step if it grew past one evening. It didn't; all of it is here.

## What changed

- **`kernel64::gic::its` (host-tested):**
  - **`move_event`:** MOVI (IHI 0069, 5.3.13): opcode 0x01, the device ID in DW0's bits 32-63, the event in DW1, the collection in DW2's bits 0-15.
  - **`move_sequence`:** MOVI, then a SYNC for the old redistributor (whatever it held of the LPI, pending or being taken, is done with first), then one for the new.
  - **`COLLECTIONS` = 16:** one collection per CPU for the first 16 CPUs, and the collection table is sized for them (it was 16 entries before, for one). A CPU past them takes no LPIs, so its events stay on collection 0.
  - **`collection_for(home, online, mapped)`:** the home's collection if that CPU is online and its collection mapped, else 0.
  - **`advance` and `progress`:** the command queue's arithmetic, which `command` used to do inline. The write offset wraps at the queue's end. `progress` reads GITS_CREADR's offset (bits 5-19) as Done or Waiting, with bit 0 meaning Stalled.
- **`arch/aarch64/gic.rs`:**
  - **`lpis_on(redistributor, properties)`:** sets up any redistributor. All of them share the one configuration table, and each gets a 64 KiB pending table of its own. It refuses a redistributor without LPIs, or one whose LPIs are already on.
  - **`init_its`** uses it for the boot CPU, and maps collection 0 through the new `Its::map_collection`. That function names the redistributor by address or by processor number, as GITS_TYPER.PTA says, then sends a SYNC.
  - **`its_cpu_up(cpu)`,** from each CPU's `init_here` (version 3): that CPU's LPI tables, and its collection mapped. A failure is said (`[irq] ITS: CPU n takes no LPIs (...)`), and that CPU's events go to the boot CPU.
  - **CPUs past the 16th** (the coordinator's add) get no collection. That is said once, at the first of them: `[irq] ITS: CPU 16 and those after it have no collection (only 16 are kept): messages homed on them go to the boot CPU`. A 32-CPU machine doesn't quietly pile everything on CPU 0.
  - **`Its::map(device, home)`:** the event's MAPTI names `collection_for(home)`. The event's home and its current collection are kept per device. INV and SYNC go to that collection's redistributor.
  - **`Its::rehome()`:** every event not in the collection it should be in now is moved by `move_sequence`. It is called by `cpu_back`, `cpu_leaving`, `before_suspend` and `after_resume`, after the shared interrupts have moved.
  - **`disable_lpi`** sends INVALL and SYNC to every mapped collection: the LPI may be in any of them.
- **`controller.rs`:** an ITS message's home is `entry_cpu(entry, started CPUs)`, as for v2m. The log line is `[irq] message interrupt L (ITS), entry E: raised on CPU C`.
- **TheKernel, `aarch64-pci-test.sh`:** the NVMe check now covers both controllers. With `GIC=3` (aarch64-its-test) the lines must say `(ITS)`, with entries 0 to 3 on CPUs 0 to 3, and no CPU may say it takes no LPIs.

## How I checked it

- **Kernel host tests:** 337 pass, 2 of them new.
  - `the_its_queue_wraps_and_its_reading_is_read_right`:
    - 127 advances in a page reach 4064, and the 128th wraps to 0;
    - CREADR's bits above 19 are ignored;
    - Waiting, and Stalled with bit 0.
  - `an_event_moves_by_movi_then_a_sync_for_each_redistributor`:
    - MOVI's words exactly;
    - the sequence: MOVI, the old SYNC, the new SYNC;
    - `collection_for` online, offline, unmapped, and past the kept collections.
- The kernel builds for AArch64 and x86_64 with no warnings, and clippy's unsafe-block lint passes for AArch64.
- `sh -n` passes on aarch64-pci-test.sh.
- **Boot tests:** for the night: `aarch64-its-test` (the new check), `aarch64-pci-test`, `aarch64-noncoherent-test`, `aarch64-test`, `aarch64-uefi-test` (its GICv3 boot).
- **What no boot will exercise yet:** an actual move. Nothing on AArch64 takes a CPU offline or suspends, so `rehome` only finds events already in place. Its commands are the host-tested sequence. Its walk over the devices' events isn't host-tested: it's arch code, and it touches the ITS.

## Bugs

None found in this step.

## Testing note

- On a GICv3 (`aarch64-its-test`, `build/aarch64/pci-its.log.nvme`, or as the Makefile names it), each MSI-X entry's line says `[irq] message interrupt 8192 (ITS), entry 0: raised on CPU 0`, then 8193 on CPU 1, and so on.
- `[irq] ITS: CPU n takes no LPIs (why)` means that CPU's redistributor or collection couldn't be set up. Its devices' messages still work, on the boot CPU.
- `[irq] ITS: CPU 16 and those after it have no collection ...`, once, on a machine of more than 16 CPUs: their MSI-X entries' messages go to the boot CPU. That is expected, not a fault. Raise `its::COLLECTIONS` (at most 32) if it matters.
- `[irq] ITS: events not moved: (why)` means the ITS refused a MOVI or SYNC when a CPU left or came back.
