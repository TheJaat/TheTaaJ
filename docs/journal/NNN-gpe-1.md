# General-purpose events by the SCI (gpe-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C's wave 7. Stacked on `ec-1`. The kernel hands the FADT's GPE blocks to the power service, inside the 8-handle budget. `power` enables each GPE that has a handler: the firmware's `\_GPE._Lxx`/`_Exx` methods, and the EC's (its `_GPE`). On each SCI it runs them in the right order for their kind. So the EC's queries now come by interrupt; the 2 s poll stays only as the fallback, and says so when it catches what the SCI missed. Host-tested and built today. The boot tests run tonight (the user's rule: develop by day, test at night).*

## Why

ec-1 polled the EC's SCI_EVT every 2 s: a lid closed, a hot key or an AC plug was seen up to 2 s late, and only while `power` had something to watch. On a laptop those events come as a GPE: a bit in the chipset's GPE block that raises the SCI. The power button already came by the SCI (K15), but as PM1's fixed event, not a GPE. Nothing read the GPE blocks, so the firmware's own GPE methods (`_Lxx`/`_Exx`: hotplug, thermal notifications, docks) never ran.

## The design

- **The kernel** reads the GPE blocks from the FADT (`Fadt::parse`):
  - X_GPE0_BLK/X_GPE1_BLK (offsets 220/232), else GPE0_BLK/GPE1_BLK (80/84);
  - the lengths (92/93) and GPE1's base (94);
  - only I/O space; a block in memory is not taken.

  It hands them over when the SCI is routed: `PowerInfo` gains `gpe0_block`, `gpe0_length`, `gpe1_block`, `gpe1_length` and `gpe1_base` (SIZE 44). The blocks are in `port_ranges`, so they are merged with whatever ports they touch.
- **The 8-handle budget, a third time.** With GPE0, a typical laptop would need 9 handles: the DSDT, the SSDTs' object, PM1, SMI, reset, EC data, EC command, GPE0 and the SCI. So **the DSDT joins the SSDTs in one object**: the firmware's AML, the DSDT from byte 0 and then the SSDTs, read only. A laptop then needs 8:
  - the tables;
  - PM1 events and control (one range);
  - GPE0;
  - SMI;
  - reset;
  - EC data;
  - EC command;
  - the SCI.

  The abi test computes this for an Intel laptop (PMBASE 0x1800, a PCH's GPE0 at 0x1880, 32 bytes) and checks it against `MESSAGE_HANDLES_MAX`. QEMU's q35 also needs 8 with the fake EC, and 6 without it.

  The optional items are added in order while they fit: the EC first (without it nothing on a laptop can be read), then GPE0, then GPE1 (rare on modern chipsets). What does not fit is left out, and the kernel says so.
- **The dispatch: `devices::acpi_gpe`**, host-tested:
  - **`reset`** disables every GPE and clears every status: the firmware may have left some enabled.
  - **`methods`** finds `\_GPE._Lxx` (level) and `_Exx` (edge) within the blocks.
  - **`install`** enables a GPE with its handler. The EC's GPE gets `Handler::Ec`.
  - **`take`, then `finish`.** On an SCI, `take` lists the GPEs that are set and enabled. ACPI 6.5, 5.6.4 decides when each status bit is cleared:
    - an **edge** GPE is cleared in `take`, before its method runs, so an edge that comes while the method runs is kept for the next SCI;
    - a **level** GPE is cleared in `finish`, after its method. Its source holds the level until the method has dealt with it, so clearing it before would set it again at once and run the method twice;
    - the EC's GPE is handled as an edge: SCI_EVT, not the GPE status, says whether more queries wait.

    An enabled GPE with no handler is disabled and cleared.
  - **Storms:** a level GPE whose method never quiets its source would hold the SCI for ever. After `STORM` (100) firings within 1 s it is disabled, and said.
- **`power`:**
  - at start, `enable_gpes` resets the blocks, installs the methods and the EC's `_GPE`, and lists what it enabled;
  - on each SCI (`Ok(Some(1))` in the main loop), after the button check, `on_sci` runs what fired. The SCI is shared: the button's PM1 event and the GPEs are both looked at;
  - every 2 s, the EC is still queried (`query_ec(true)`) as the **fallback**: if it finds an event while the EC's GPE is enabled, the SCI did not bring it, and it says so once. Normally that poll is one status read that finds nothing.

## What changed

- **TheKernel:**
  - `acpi.rs`: `Fadt`'s GPE fields, and their tests;
  - abi: `PowerInfo`'s GPE fields, SIZE 44, GPE blocks in `port_ranges`, `handles()` counting the one tables object, and the budget test;
  - `power.rs`: the AML in one object, and the EC and GPEs added while they fit;
  - `scripts/thermal-test.sh`: boot 5.
- **TheTaaJ:**
  - `devices/src/acpi_gpe.rs` (new), `devices/src/lib.rs`;
  - `user/src/bin/power.rs`: `BytePorts` (was `EcPorts`), the tables read from one object, `enable_gpes`, `on_sci`, `query_ec(polled)`;
  - `user/src/bin/init.rs`: READ on the first handle only again (it holds all the AML);
  - `tools/button-latency.sh` (new): the power button's latency.

## How I checked it (today: no boots, by the user's rule)

- **Host tests:**
  - `devices`: 31 passed, with `acpi_gpe`'s 8:
    - methods found by name and kind;
    - `reset` disables and clears all;
    - an edge is cleared before its method, and one arriving during the method is kept;
    - a level is cleared after its method, and stays clear once its source is quiet;
    - a level that never quiets is stopped as a storm, while 300 firings spread out are not;
    - the EC is handled as an edge, and a stray GPE is turned off;
    - a second block counts from its base.
  - TheKernel: abi 62 (the budget for q35 and for an Intel laptop) and kernel64 345 (the FADT's GPE blocks, wide and narrow) passed.
- **Builds:** the x86_64 ISO and AArch64's kernel and programs build with no warnings.

## Boot tests: for the night

Run under the test lock, in this order:

1. **`make thermal64-test`**: boots 1-4 as before, and **boot 5** (new): the kernel hands GPE0 (`GPE0 0x620 (16 bytes)` on q35).
   - `power` must list `0x02 \_GPE._E02 (edge)` among the GPEs it enabled.
   - A CPU is plugged in through the monitor (`SMP=2,maxcpus=4`, `device_add`). QEMU raises GPE 2, and `power` must say `GPE 0x02: \_GPE._E02 run|failed (...), by the SCI`. The method reads QEMU's CPU hotplug ports, which `power` does not have, so `failed (Host(1))` is expected; the dispatch is what is tested.
   - Then `system_powerdown` on the same shared SCI must switch the machine off.
   - No storm.
2. **`make power64-test`**: the abi and the handles changed (the AML in one object).
3. **`make boot64-test`** and **`make aarch64-power-test`**.
4. **The power button's latency, before and after.** Five boots each:
   ```sh
   flock /tmp/taaj-test64.lock tools/button-latency.sh ~/scratch-taaj/trackC/before.iso build/thermal64.log.disk build/latency-before.txt 5   # ec-1's ISO, built 2026-12-10
   flock /tmp/taaj-test64.lock tools/button-latency.sh build/image64.iso build/thermal64.log.disk build/latency-after.txt 5
   ```
   Each line gives the time from QEMU's `system_powerdown` to power's "pressed" line, to the S5 write, and to QEMU's exit. **Expected: the same before and after.** The button was already SCI-driven (K15). gpe-1 adds a GPE scan to each SCI (a few port reads), and must not slow the button. The EC's events are what become immediate: up to 2 s before, the SCI's latency now. QEMU has no EC to show that on; on hardware it shows in the `_Qxx` lines' timing.

## Bugs

1. **The DSDT's own handle would have taken a laptop to 9 handles with GPE0.** *Evidence:* the budget for the Intel laptop above came to 9. *Cause:* the DSDT was handed in place, as an object of its own, beside the SSDTs' copy. *Fix:* one object holds all the AML (the DSDT copied first); init gives READ on it; `power` reads the DSDT from byte 0. *Proof:* the abi test gives 8 for that laptop. The boots are tonight's.
2. **My first latency measurement hung, holding the test lock.** *Evidence:* `nc: .../m.log.monitor: No such file or directory`, then nothing for minutes, while another track's run waited for the lock. *Cause:* the script waited for power's "pressed" line with no bound, after `nc` had failed to reach the monitor (the socket was not there when it ran). *Fix:* stopped it (no QEMU was left). `tools/button-latency.sh` bounds every wait, checks for the socket before using it, and logs a boot that fails instead of waiting. *Proof:* tonight's run.

## What is still missing

- **GPE wake** (`_PRW`): GPEs that wake the machine from sleep are not set up. There is no S3 yet.
- **GPE block devices** (ACPI0006), and an EC whose `_GPE` is a package naming one, are not handled: the EC is then polled.
- **Notify:** a `_Lxx`/`_Qxx` method that does `Notify (\_TZ.TZ00, 0x80)` or `Notify (BAT0, 0x80)` should make `power` re-read that zone or battery at once. The interpreter's Notify is not routed to `power` yet, so the 2 s look still does it.
- **An SCI with no button,** where arming the button failed: then `power` does not wait on the SCI at all, and GPEs are not dispatched. That is rare; the kernel's log says the button is not armed.

## Testing note

`thermal64-test` gains boot 5, about 30 s, with `SMP=2,maxcpus=4` and `SLOTS=2`.
