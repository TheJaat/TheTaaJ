# Wired pins behind PCI bridges, and the disk drivers on their pins (k14-prt-3, K14)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `k14-prt-2` (TheTaaJ 7a2c0e4bf, TheKernel 42bc319). Approved by the coordinator: the swizzle host-tested two bridges deep, the drivers trying WIRED last, a q35 pci-bridge night check.*

## Why

k14-prt-1 and k14-prt-2 route a PCI function with no MSI to the line the firmware's `_PRT` names: init asks power, then tells the kernel. They left two things:
- **Bridges:** `_PRT` is read for root bridges only (`aml::routing::routes`), so a function behind a PCI-to-PCI bridge found no route. Init's description of a device doesn't carry the bridges above it.
- **Other drivers:** only e1000 asked for `WIRED`, so the other drivers with no MSI ran polled.

## What changed

- **TheKernel, `kernel64::pci` (host-tested):**
  - **`bridge_above(config, bus)`:** the bridge (header type 1) whose secondary bus is `bus`. Every bus is scanned, since firmware's depth-first numbering isn't promised. None means a root bus.
  - **`swizzle(slot, pin)`:** the PCI-to-PCI bridge specification's rotation, pin' = (pin - 1 + slot) mod 4 + 1, with pins 1-4.
  - **`pin_at_root(config, address, pin)`:** follows the pin up bridge by step. It returns the root bus, the slot there, the pin there and the number of bridges crossed. It gives None for a pin outside 1-4, or a chain longer than `BRIDGES_MAX` (8), which would be a loop.
- **TheKernel, abi:**
  - **`device::PIN_AT_ROOT` = 9:** the next free device call; no branch on origin uses 9.
  - **`at_root` and `at_root_of`:** pack and check the answer (slot at most 31, pin 1-4, nothing above 32 bits), with a round-trip test.
- **TheKernel, `devices::pin_at_root` and `device::call`:** serve the new call through the kernel's own config access (`Config`), so on AArch64's ECAM too.
- **`user/src/device.rs`:** `pin_at_root(handle, pin)`.
- **`init.rs`:**
  - `Held` keeps `root`, worked out when power is asked: power is asked about the root bus's slot and pin.
  - When bridges were crossed, the line says so: `[init] card: 01:01.0 has no MSI: INTA# arrives at GSI 17, through 1 bridge as INTB# of 00:08`.
  - With no bridge, the line is the same as before.
- **The drivers:**
  - **`nvme` and `ahci`:** `[MSIX, MSI, WIRED]`. A pin is level and may be shared.
    - NVMe lets it down when the driver rings the completion queue's head doorbell.
    - AHCI lets it down when `look` clears PxIS and IS, as on every wake.
    - A wake that was another device's costs one look.
  - **`blk`, legacy only:** `[MSIX, WIRED]`. `interrupt_seen` now reads ISR for the port transport: reading it lets a legacy device's pin down. With MSI-X it reads 0.
  - **Mode lines and `claim_pci`'s log:** they say "its pin, wired", where `claim_pci` said "no interrupt (polled)" for e1000's `WIRED` since k14-prt-2 (bug 1).
- **TheKernel, `scripts/prt-test.sh`, and the Makefile's `prt64-test`** (in TEST64_PARTS, after power64-test):
  - **The machine:** a q35 with OVMF and a `pcie-pci-bridge` in slot 8. Behind it: an e1000 (82540EM, no MSI) in slot 1, and the system disk as a legacy virtio-blk with `vectors=0` (no MSI-X) in slot 2.
  - **The checks:**
    - init's two lines: slot 1's INTA# as INTB# of 00:08, slot 2's as INTC# of 00:08, each at a q35 GSI (16-23);
    - e1000's and blk's lines saying they're on their pins;
    - an address from DHCP over the card (the disk works, since the machine runs from it);
    - no kernel failure, and no driver given up.

## How I checked it

- **Kernel host tests:** 346 pass, 2 of them new.
  - `a_pin_behind_bridges_is_swizzled_up_to_the_root_bus`:
    - the swizzle's table;
    - a bus with bridge A in slot 2, B in slot 3 behind it, and a device behind each, numbered by `assign_bridges`;
    - `bridge_above` for each bus;
    - a device on the root bus unchanged;
    - one deep: slot 1's INTA# becomes INTB# of A's slot 2;
    - two deep: slot 5's INTC# comes through B (+1) and A (+3) as INTC#, and every pin stays distinct;
    - pins 0 and 5 refused.
  - `a_loop_of_bridges_ends`: two bridges naming each other's bus gives None, with no hang.
- abi's tests pass (63).
- **Builds:** the kernel for x86_64 and AArch64, and init, blk, nvme, ahci and e1000 for both. No warnings, and clippy's unsafe lints pass on the kernel and on those programs.
- `sh -n prt-test.sh` passes, and `make -n prt64-test` parses.
- **Boot tests:** for the night.
  - `prt64-test`.
  - The ones k14-prt-2 listed, which must be unchanged: every QEMU disk controller in them has MSI or MSI-X, so `WIRED` is never reached.
  - `e1000-64-82540em-test`: its init line is unchanged (no bridge). e1000's driver line now ends in "its pin, wired" where it said "no interrupt (polled)"; no check reads that ending.

## Bugs

1. **e1000 on its pin was logged as polled.**
   - **Evidence:** k14-prt-2 made e1000 ask for `[MSI, WIRED]`. `claim_pci`'s log looked only at `info.msix` and `info.msi`, both false for `WIRED`.
   - **Cause:** a driver on its pin was logged as "no interrupt (polled)", while it was in fact woken by its line.
   - **Fix:** `claim_pci` and the drivers' mode lines look at whether an interrupt was given.
   - **Proof:** prt64-test checks "its pin, wired".

## Merging

- **`user/src/bin/e1000.rs`'s `claim_pci` line** is changed by k79-nic-msix-1 too, which asks the 82574L for `[MSIX, MSI]`. Keep both: `[MSIX, MSI, WIRED]` for the 82574L and `[MSI, WIRED]` for the others.
- **abi's device calls:** this branch takes 9. A branch merged first that also takes 9 needs a renumber here.

## What is still missing

- **A modern virtio device's pin.** Its ISR is a structure of its own, which blk doesn't map. Until it does, a modern blk without MSI-X stays polled.
- **`usb`'s pin.** The bus driver is Track E's.
- **Bridges' own `_PRT`s.** Power reads root bridges only, so the swizzle goes all the way up. That is right for a bridge without its own (the q35's pcie-pci-bridge); a board whose bridge has one would be routed by the root's.

## Testing note

- `make prt64-test` (needs OVMF and clang). Its log is `build/prt64.log` (`.clean`, `.out`).
- Look for:
  - `[init] card: XX:01.0 has no MSI: INTA# arrives at GSI N, through 1 bridge as INTB# of 00:08`;
  - the same for the disk's driver at XX:02.0, as INTC#;
  - `[e1000] ...: ..., its pin, wired`.
- **If the init lines name no bridge,** the kernel's `PIN_AT_ROOT` found none above the bus. Check `bridge_above`: the bridge's secondary bus (config 0x19).
- **If they say "power did not say in time",** power's `_PRT` has no entry for the root slot and pin: the swizzle reached the wrong slot.
