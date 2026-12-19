# backlight-3: what a refused `_BCM` needed, said exactly - each access noted and named by its AML region and, in Intel's IGD OpRegion, its field; the OpRegion's layout host-tested; the design for serving it (K220)

*Journal entry #1033 · MaK-WSL/devices, 2026-12-18. On `backlight-2` (6f00e5cd8). TheTaaJ: devices/src/acpi_regions.rs (new), devices/src/igd_opregion.rs (new), devices/src/lib.rs, user/src/bin/power.rs. TheKernel unchanged.*

## Why

backlight-1 and backlight-2 drive the panel through `_BCM`, and said why it may fail on a real laptop: power's machine serves only EmbeddedControl regions (`acpi_ec::Board`), and many firmwares' `_BCM` writes somewhere else. On most Intel laptops that is the IGD OpRegion: 8 KiB of memory the firmware shares with the graphics driver, at the physical address in the graphics device's ASLS register (PCI configuration 0xFC of 00:02.0), declared in the AML as `OperationRegion (IGDM, SystemMemory, ASLB, 0x2000)`. `_BCM` writes the level into the ASLE mailbox's BCLP, sets ASLC's "set the backlight" request, and the graphics driver - the system's - sets the panel's PWM and answers. Others write an SMI port (SystemIO, often 0xB2).

The failure said only `Host(0)` - the space, no address. That is not enough to serve it on the day of the real PC (K3). Serving the region needs a kernel memory window: new ABI, so it is designed here, not built (below).

## What changed (TheTaaJ)

- **`devices::acpi_regions` (new):**
  - `Noting`: a machine that passes every access to power's and notes each refused one - space, address, width, the value of a write - once each, `MOST` (8) at most.
  - `region_at(aml, space, address)`: the declared region (`Interpreter::names`' `Region` objects) an access falls in - its path, the offset into it, its length; SystemMemory and SystemIO only (a PCI configuration region's offset is its device's, not an address); the smallest if several hold it.
  - `describe`: one line - `SystemMemory 0x7F8E0310 (32 bits), a write of 0x800000C8 - in \_SB_.PCI0.GFX0.IGDM at +0x310: the ASLE mailbox's BCLP (the level asked for), level 200 of 255 (as Intel's IGD OpRegion is laid out)`. A SystemMemory region of 8 KiB is taken as an OpRegion (how Intel declares it), and said so; otherwise the region and offset alone, or "in no region the tables declare".
- **`devices::igd_opregion` (new):** the OpRegion's layout - the header (signature `IntelGraphicsMem`, size in KiB, version, the mailbox list at 0x58), the mailboxes' places (ACPI 0x100, SWSCI 0x200, ASLE 0x300, VBT 0x400, ASLE extension 0x1C00), ASLE's words (ARDY, ASLC, TCHE, ALSI, BCLP, PFIT, CBLV, BCLM, CPFM, EPFM) and their bits - as Linux's i915 driver (intel_opregion.c) reads it. And the driver's arithmetic: `bclp_level` (the level asked for, only with BCLP's valid bit), `cblv_for` (the percent written back, rounded up as Linux's `DIV_ROUND_UP(level * 100, 255)`, valid), `aslc_answer` (requests cleared, BACKLIGHT_FAILED if the level could not be set), `Header::parse` (only from memory that starts with the signature), `field_at` (each offset's name, for the log).
- **power:** both `_BCM` calls (a brightness key, a source change's default) go through `set_brightness`, which runs `_BCM` on a `Noting` over power's machine; on a failure, after the line it said before, one line per refused access: `[power] backlight: <panel>: the firmware tried <describe>`.

No ABI, protocol or kernel change.

## The design: serving the OpRegion (needs new ABI - for agreement, not built)

1. **A memory window, as prt-2's configuration window:** init, which holds the device handles, finds the graphics device (class 0x03, 00:02.0 on Intel), reads ASLS (configuration 0xFC) and makes a window over exactly `[ASLS, ASLS + 8 KiB)` - a kernel object like `ConfigWindow`, mapping that physical range into power and nothing else. The kernel refuses a range that is RAM the kernel uses (the firmware reserves the OpRegion: it is in the memory map as reserved or ACPI NVS), and logs each window made. power's service file would say `uses device-opregion`.
2. **power's machine serves SystemMemory only inside that window**, checking each access against it (and against the AML region `region_at` finds - the address must be in both); every other SystemMemory access stays refused and is said, as now.
3. **The driver's half:** at start, power (or the graphics driver, if one serves the Intel GPU - none does yet, K217) writes TCHE (the requests it handles: the backlight), then ARDY = 1 - many `_BCM`s check ARDY and do nothing until the driver is ready. On `_BCM`'s interrupt (ASLE's, through the GPU's interrupt or an SCI), read ASLC; for SET_BACKLIGHT, `bclp_level`, set the panel's PWM duty (the GPU's BLC_PWM registers - K217's), write `cblv_for(level)` to CBLV and `aslc_answer` to ASLC.
4. SMI ports (SystemIO 0xB2 and the like): a separate, narrower window of I/O ports, only if a real PC's log (this branch's lines) shows a `_BCM` needs one.

Step 1 is the kernel's and init's (TheJat-WSL's, as prt-2's window was), so it is proposed to them first; steps 2-3 then fit in power with this branch's pieces.

## Bugs

None found. My second reading checked: `Noting` forwards `sleep` (a `_BCM` with a Stall keeps its timing); a refusal is noted once, so a loop in AML retrying one address does not fill the list; `region_at` subtracts only after `address >= offset`, so no wrap; the IGD naming needs both SystemMemory and the 8 KiB length, so an ordinary region is never named as an OpRegion; power's borrow of the machine ends with `into_refused`, before the log.

## Tests

- devices: 111 host tests pass, 7 new:
  - `igd_opregion`: every field `_BCM` touches named (a byte inside a word too), each part of the region, nothing past 8 KiB; BCLP decoded only with its valid bit, only its low byte; CBLV rounded up (1 of 255 is 1%, 128 is 51%); ASLC's answers; a header read only from memory with the signature.
  - `acpi_regions`, on a hand-made table laid out as Intel's (`\_SB.PCI0.GFX0` with `IGDM` in SystemMemory at 0x7F8E0000, 8 KiB, fields from 0x300; `LCD0._BCM` doing `Or (Arg0, 0x80000000, BCLP)` then `Store (2, ASLC)`):
    - refused: exactly one access noted - the write of 0x800000C8 to 0x7F8E0310, 32 bits (an aligned DWord is written with no read first) - and its line names `\_SB_.PCI0.GFX0.IGDM at +0x310`, BCLP, level 200 of 255; ASLC was never reached;
    - served from memory (the design's step 2): `_BCM` runs, nothing refused, and the mailbox reads back as the driver would see it: BCLP level 200, ASLC's backlight request;
    - SystemIO 0xB2 and an address past the region said with "in no region the tables declare"; PCI configuration not matched;
    - `Noting` keeps a repeat once and at most 8.
- Two mutations each fail a test: a write's refusal not noted (2 tests fail), and `region_at` matching nothing (1 test fails).
- power builds with clippy (release): 22 warnings before and after, none in the new lines.

## What is still missing

- The window itself (the design's step 1: kernel and init), then power serving SystemMemory inside it (step 2) and the driver's half (step 3) - ARDY, TCHE, the ASLE interrupt, the PWM (K217).
- An SMI port window, if a real PC's log shows one is needed.
- On the real laptop: this branch's lines say which of these it is.

## The goals

The brightness keys on the user's own laptop (K220) - and, until they work, a log that says exactly why, so the day at the real PC (K3) is spent serving the right thing, not guessing. Nothing given to power beyond what it is given today: the design keeps the microkernel's rule that a service gets only the memory it needs, named and logged.

## Testing note

No boot was run (development day). The boots: power64-test and boot64-test should be unchanged - QEMU's tables have no `_BCL`, so `_BCM` is never called and no new line appears. The new lines can only appear on a laptop whose `_BCM` writes a region power does not serve (K3).
