# Intel's igb family: the 82576 driven, its successors listed (igb-1: K308)

*Journal entry #NNN · MaK-WSL/devices, 2027-01-01. The design note is `docs/design/igb.md`: it was reviewed before the code, twice, and the code twice after, the last round clean (its "Review" section says what each round found and changed). Kernel: TheKernel `igb-1`, 51c1928c and e482dadf (the program built in, the boot scripts).*

## Why

The full OS audit names Intel's igb family among the common network cards TheTaaJ has no driver for: the 82576 and I350 on server boards, the I210 and I211 on desktop ones. QEMU has an `igb` device, an 82576 (8086:10c9), so the driver can be built and tested here, as `e1000` was on QEMU's 82540EM and 82574L.

## What changed

- **The `igb` crate** (`igb/`, no_std, host-tested):
  - the registers (`reg.rs`), checked against Linux's igb (`e1000_regs.h`, `e1000_defines.h`) and QEMU 10.2's `igb_core.c`;
  - the advanced descriptors (`desc.rs`): the receive write-back parsed into a value, every field untrusted; the transmit data and context descriptors;
  - the NVM (`nvm.rs`): EERD reads with the echoed address checked, the 0xBABA checksum, the 82580/I350 sections per function, the 82576's alternate address (word 0x37), the I210/I211 iNVM's records (a bounded walk);
  - the SW/FW semaphore and the PHY (`phy.rs`): Linux's `igb_acquire_swfw_sync_82575` protocol, never forced, the give-back holding SWSM too; the MII autonegotiation started and its state read (`Negotiation`);
  - `Card` (`lib.rs`): the start in Linux's order with every wait bounded, one receive and one transmit ring of 256, MSI-X (receive, transmit and the rest on entries of their own) or MSI or the pin, the throttle, checksum offload both ways, the multicast table, link changes, the stall test and `quiesce`.
- **Shared with e1000, behaviour unchanged:** the MDIC transaction (`e1000::pch::mdic_transaction`, which pch's `Phy::mdic` now calls) and the multicast hash (`e1000::multicast_table`, which `Card::set_groups` now calls). e1000's 58 host tests pass as before, and `e1000-64-tcp-test` and `boot64-test` boot unchanged.
- **The program, `user/src/bin/igb.rs`**, serves `abi::nic` through `taaj::nic_service`, as `e1000`, `i219` and `rtl8168` do: BAR 0's registers, init's DMA memory (258 pages, e1000's layout), MSI-X with up to three entries, the card put in D3hot when it ends and back in D0 when the next driver starts (K83). The link line says what the PHY negotiated - not STATUS's speed bits, which QEMU's card never sets - at most once a second.
- **Which ids are driven:** only 8086:10c9. The 82576's other copper ids (10e8, 150a, 1526), the 82580 (150e, 1516), I350 (1521), I210 (1533, 157b) and I211 (1539) are in `igb::MODELS` and named in drivers.table's comment, not driven: each has start-up differences written from Linux and the datasheets that nobody has seen run (the NVM sections, the iNVM, PHPM.GO_LINKD, the I210's PLL erratum), and a driver that half-works on a server board can leave the firmware's semaphore held and cut its BMC off the network. `devices` holds the row to `igb::DRIVEN`, as it holds rtl8168's to its crate: driving another id after a test on its card is both lines or neither. 10c9 is a real card as well as QEMU's: real 82576 boards are driven untested (the note says what that means).
- **Errata and Linux's quirks** (`e1000_82575.c`, `e1000_i210.c`): the master disabled before the reset, waited for; the auto-read that never completes; the 82576's PCIe completion timeout and resend (GCR, its MMIO half); the alternate address; the queue enables seen before the tails move; the I210's CFG_DONE register; TCTL.PSP's 17-byte minimum (every frame is padded to 60). Not handled: the I210/I211 PLL erratum and PHPM.GO_LINKD (those are not driven), the completion timeout's DEVCTL2 half, EEE and LPLU. The I210's "clear the semaphore once" is deliberately not done: it is forcing.
- **Registered:** `devices/drivers.table` (the row and its check, `IGB_DMA_PAGES`, the tests), `runtime_pm::TABLE` (NotYet), init's `driver_of`, `card.service`'s comment, `kernel64/src/programs.rs` (both lists), the workspace's exclude list, the Makefile's host tests, `tools/unsafe-check.sh`, `tools/coverage.py` and `tools/coverage-floor` (igb 92).
- **Boots:** `make igb-64-test` - `igb-64-net-test`, `-tcp-test`, `-ipv6-test` and `-iommu-test` (each a part, in test64's list) - and `aarch64-igb-test`. net-test.sh knows `NIC=igb` (the driver's name, and the D3hot step with its `energy` line); iommu-test.sh takes `NET_CARD=igb`.

## Not done

- Multi-queue and RSS, TSO, VLAN (insertion, stripping, the filter table), SR-IOV.
- Flow control (not advertised; the MAC's pause enables cleared).
- Runtime power (`igb.idle=`), throttle options (`igb.itr=`), wake-on-LAN.
- EEE, LPLU and SmartSpeed (left as the PHY resets), the completion timeout's DEVCTL2 half, PHPM.GO_LINKD, the I210/I211 PLL erratum.
- Any id but 10c9 driven.
- The I225/I226 (`igc`), a different register set.
- Real hardware: no 82576, I350 or I210 has been seen.

## Bugs

Found by the reviews before any boot (the design note's "Review" section has each round in full):

1. **The semaphore could have been forced on its give-back** (design round 1). *Evidence:* `phy::release` wrote SW_FW_SYNC even when SWSM could not be had. *Cause:* the give-back was written as "always clear our bit", so that a dead driver would not leave it set; without SWSM that read-modify-write can wipe a bit the firmware sets in the same moment. *Fix:* the give-back holds SWSM as Linux's does, tries a bounded number of times, and leaves our bit set if SWSM never comes; a later driver names such a bit as a driver's, not the firmware's. *Proof:* `the_semaphore_given_back_never_forced_and_quick_looks` (SWSM taken by the firmware during the PHY reads: our bit is left set, then named).
2. **The I210's CFG_DONE was read at the 82576's address** (design round 1). *Cause:* one EEMNGCTL for all. *Fix:* 0x12030 for the I210/I211. *Proof:* the register against Linux's `igb_get_cfg_done_i210`; not driven yet.
3. **The 82576's alternate address was missing** (design round 1). *Cause:* the start took RAR 0 or words 0-2 only. *Fix:* word 0x37's address used and written to RAR 0, as Linux. *Proof:* `an_82576s_alternate_address` (used; a group address, a pointer past the NVM, none, and QEMU's pointer to zeroes ignored).
4. **The link line would have said 10 Mb/s half duplex on QEMU** (design round 1). *Cause:* QEMU's card never sets STATUS's speed and duplex bits. *Fix:* the line says the PHY's negotiation. *Proof:* `igb-64-net-test`'s log: "[igb] link up (negotiated 1000 Mb/s full duplex)".
5. **The stall test could be fooled, then could misfire** (design rounds 1 and 2). *Evidence:* first it compared TDH, which a card can move without ever writing DD back; then it compared `tx_clean`, a ring index that comes round to the same value on a card sending flat out, so a healthy card had 1 chance in 256 per ask of being restarted. *Fix:* a wrapping count of descriptors given back. *Proof:* `the_transmit_ring_fills_and_empties_round_and_round` (a full lap between two asks is not a stall; nothing at all is).
6. **A quick look at the PHY could hold the service for seconds** (design rounds 1 and 2). *Cause:* seven reads, each taking the semaphore with up to 200 tries and giving it back with up to ten SWSM waits. *Fix:* one hold for the seven reads, one try each way while serving, and the program asks the PHY at most once a second. *Proof:* the same semaphore test times a look with the firmware holding the PHY: one try.
7. **TCTL was written whole** (code review round 1). *Cause:* the reserved bits the card sets at reset (QEMU's value has bit 26 and 0xA in 31:28, the datasheet's default) were not kept. *Fix:* read, CT and COLD cleared, then set, as Linux's `igb_configure_tx`. *Proof:* `starts_as_qemus_82576` against QEMU's reset value. (The first fix cleared only COLD's value, 63, not its ten-bit field; the test caught it.)
8. **Receive addresses 16-23 were left as found** (code review round 1). *Cause:* the loop cleared 16, e1000's count. *Fix:* every one but the first, per family (24 on the 82576). *Proof:* `starts_as_qemus_82576` counts them.
9. **`throttle_interval` wrapped under ~123 interrupts a second** (design round 1): clamped to the field's longest interval; `throttle_values`.
10. **aarch64-igb-test failed on a line that was there** (the boot). *Evidence:* "FAIL: the stopped driver did not put the 82576 in D3hot (K83)", with "[igb] stopping (SIGTERM): the card quiet, in D3hot" in `igb.log.alone`. *Cause:* AArch64's log ends each line with CR LF, and the check ends in `$`; e1000e's same checks had only ever run on x86_64. *Fix:* net-test.sh's igb checks read the log through `tr -d '\r'` (TheKernel e482dadf). *Proof:* the checks run by hand on both logs, then `aarch64-igb-test` passed.

## Tests

- **Host:** `cd igb && cargo test` - 27 tests against a simulated 82576 with QEMU's behaviour (no AUTO_RD, autonegotiation 500 ms after its restart, the PHY at address 1 only, QEMU's GCR and TCTL reset values, an EEPROM with its checksum, the semaphore's bits), plus what QEMU does not do (EIAM's auto-mask, a firmware that holds the semaphore or SWSM): fuzzed hostile receive and transmit write-backs, lies about lengths, pieces without an end, the ring round and round, the checksum, the iNVM records, the negotiation states, the interrupts as Linux sets them. Coverage 92.9% of lines. `cd e1000 && cargo test` (58, unchanged), `cd devices && cargo test` (356), clippy clean, the unsafe lints clean.
- **Boots** (QEMU `-device igb`, one at a time, each passed the first time unless said):
  - `igb-64-net-test`: niccheck through the card (every frame counted at both ends), the driver made to hang and restarted by init, then with the cable going nowhere: `set_link` off and on through QEMU's monitor ("[igb] link down", "[igb] link up (negotiated 1000 Mb/s full duplex)"; net noticed both and asked DHCP again), and `service restart igb` (D3hot, then D0, `energy` saying the card's time in D3hot). Passed twice: on the first build, and on the final one after the reviews' fixes.
  - `igb-64-tcp-test`: DHCP, the name service, 300029 bytes there and back with matching sums, a megabyte echoed, TLS and the rest of tcp-test.sh, through the card's MSI-X and its checksum offload (and nic_service's segment joining, GRO).
  - `igb-64-ipv6-test`: SLAAC from QEMU's router ("this machine is fec0::5054:ff:fe12:3456/64, from a router's prefix") - the all-nodes and solicited-node groups through the card's multicast table - and 200040 bytes over IPv6 TCP and a UDP datagram. (mdns-1 is not merged: IPv6's ND stands in for the multicast check.)
  - `igb-64-iommu-test`: iommu64-test's q35 with VT-d and interrupt remapping, the 82576 the only card: it started ("MSI-X interrupts"), DHCP answered through it, and the IOMMU confined every device (only edu's deliberate write refused).
  - `aarch64-igb-test`: the same card test on virt's PCI Express (237 frames, every one counted; D3hot and back, the first time that step ran on AArch64). Failed once on the test's own check - see bug 10 - then passed.
  - Unchanged: `e1000-64-tcp-test` (e1000's path through the shared MDIC and multicast code), `netescape64-test` and `boot64-test` (with its `smp64-test`) passed.

## Testing note

`make igb-64-test` boots the 82576 four ways (the card test with its link pulled and put back and its D3hot, TCP, IPv6 through its multicast filter, and behind VT-d with interrupt remapping); `make aarch64-igb-test` the card test on virt. On a real PC with an 82576 (10c9) the start line names the address's source and the link; `[igb] link up (negotiated ...)` follows each link change. Any other igb-family card is not started: its id is listed, not driven, until tried by hand.
