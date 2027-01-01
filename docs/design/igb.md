# igb: Intel's 82576/82580/I350/I210/I211 gigabit cards (igb-1, K308)

*Design note · MaK-WSL, 2027-01-01 · reviewed before the code (rounds below). The audit's "other common NICs: missing" (full-os-audit.md) is its first line.*

## Why

The full OS audit lists igb, Realtek's 8125 and Intel's I225/I226 as common cards TheTaaJ has no driver for. The igb family is on many server boards (82576, I350) and desktop boards (I210, I211). QEMU has an `igb` device, an 82576 (8086:10c9), so the driver can be built and tested here, the same way `e1000` was on QEMU's 82540EM and 82574L.

igb is e1000's descendant. The registers it shares with e1000 keep e1000's offsets (CTRL, STATUS, ICR/IMS/IMC, RCTL, TCTL, MTA, RAL/RAH, MDIC, EERD). What is new in igb is queues: each ring has its own control registers (SRRCTL, RXDCTL, TXDCTL) at 0xC000/0xE000, it uses *advanced* descriptors, and its MSI-X causes are routed by EICR/EIMS/IVAR and GPIE.

## The shape

- **A crate, `igb/`** (no_std, host-tested, like `e1000/`). It holds the registers, the descriptor formats and their parsing, the ring arithmetic, the NVM (the EEPROM checksum and the I210's iNVM records), the SW/FW semaphore, the PHY's MII autonegotiation and its state, and `Card<B: Bus>`. It depends on `e1000` only for what is really the same:
  - `e1000::Bus`, the register and clock trait;
  - the MDIC transaction (`e1000::pch::mdi` holds its bits, and a new `pch::mdic_transaction` does one read or write on it; pch's `Phy::mdic` calls the same function, so the I219 keeps its behaviour);
  - the MII register numbers (`pch::phy_reg::MII_*`);
  - the multicast-table hash (`e1000::multicast_table`, moved out of `Card::set_groups`; same bits, same offset, MO=0).
  - The descriptor rings are **not** shared. e1000's legacy descriptors and igb's advanced ones differ in every written-back field, and bending e1000's `Card` to both would make it harder to review. `Dma` is igb's own (the same few bounds-checked volatile accessors): e1000's `Dma` has private accessors whose safety argument belongs to e1000's `Card`.
- **A program, `user/src/bin/igb.rs`.** It gives the crate the real registers (BAR 0, 128 KiB) and DMA memory, and serves `abi::nic` through `taaj::nic_service`, as e1000, i219 and rtl8168 do. The network stack cannot tell the cards apart.
- **Registration:** a `driver igb card 258 pci-ids 8086 10c9` row in `devices/drivers.table`, checked against `igb::DRIVEN` as rtl8168's ids are checked against its crate; init's `driver_of`; `kernel/.../programs.rs` (both lists); `card.service`'s comment; `runtime_pm::TABLE` (NotYet); the devices crate's DMA check (`IGB_DMA_PAGES`).

## DMA memory: bounded, laid out once

The layout is e1000's, so it is 258 pages:

| at | what |
|---|---|
| 0x0000 | receive ring: 256 advanced descriptors of 16 bytes (one page) |
| 0x1000 | transmit ring: 256 descriptors (one page) |
| 0x2000 | 256 receive buffers of 2 KiB |
| 0x82000 | 256 transmit buffers of 2 KiB, one per descriptor slot |

Nothing is allocated from what the device says. Every index is the driver's own, modulo 256. The device's head registers (RDH, TDH) are **never read** (the first design read TDH for the stall test; review round 1 replaced it, see "Transmit").

## Start (reset and init), in Linux igb's order, with bounded waits

1. **Check the model** by its PCI id (`igb::model`): it says the MAC type (82576, 82580, I350, I210, I211) and whether it has been tested. Only tested ids are driven (see "Ids").
2. **Master disable, then the 82576's PCIe completions:** CTRL.GIO_MASTER_DISABLE, and wait at most 800 ms for STATUS.GIO_MASTER_ENABLE to clear (Linux waits 80 ms; longer costs nothing on a card that clears it). If it does not clear, go on: Linux does the same. Then, on the 82576 only (Linux's `igb_reset_hw_82575` alone does it; the 82580's, I350's and I210's resets do not): GCR.CMPL_TMOUT_RESEND cleared, and on a version 1 capability (GCR.CAP_VER2 clear) with no timeout set, the 10 ms timeout written - the MMIO half of `igb_set_pcie_completion_timeout`. GCR is PCIe's and survives CTRL.RST.
3. **Quiet:** IMC=all, RCTL=0, TCTL=PSP, flush, 10 ms.
4. **Reset:** CTRL.RST (self-clearing), waited for at most 1 s. IMC=all and ICR read again.
5. **NVM auto-read done:** wait at most 10 ms for EECD.AUTO_RD. QEMU's igb never sets it, and Linux goes on without it ("Auto Read Done did not complete").
6. **Link mode:** CTRL_EXT.LINK_MODE must be 0 (copper, internal PHY). SerDes and SGMII are refused with a message, because the PHY code below is copper's only.
7. **Address** (read under one hold of the NVM's semaphore, after step 8's checksum - the checksum is checked first):
   - RAR0, which the card loaded from its NVM at reset, as Linux reads it. It is refused if AV is clear, if it is all zeroes, or if it is a group address.
   - The NVM's own words 0-2 are read too (through EERD, or the iNVM records on a flashless I210/I211, which has EECD.FLASH_DETECTED clear). They are checked against RAR0, and a mismatch is logged.
   - If RAR0 is unusable, the NVM's address is used and written to RAR0 with AV set.
   - On 82580 and I350 the words come from this function's section (0, 0x80, 0xC0, 0x100, by STATUS.FUNC_ID). On an 82576 the second port's NVM address is taken as the first's with the last bit flipped (the 82546's rule, which the 82576's NVM map keeps). **Unverified**: Linux never derives it (it reads RAR0), and QEMU's card has one function, so this only affects the mismatch log and the fallback.
   - **The 82576's alternate address** (Linux's `igb_check_alt_mac_addr`, done at every reset for parts before the 82580): NVM word 0x37 points at an address per port (pointer + 3 × function); 0 or 0xFFFF is none, a pointer past EERD's 14-bit reach is none, a group address is ignored (and all zeroes, which Linux does not check). When there is one it is used and written to RAR0, ahead of the rest, as Linux does: OEM and blade boards use it, and their BMCs expect it.
8. **NVM checksum** (EEPROM or flash parts): the 64 words of the section must sum to 0xBABA, or the card is refused with the sum shown, as Linux refuses. An iNVM has no checksum. On the 82580 (compatibility word 3, bit 15 set) and the I350, Linux checks **all four** ports' sections; this driver checks only its own function's (section 0 on an 82580 without the bit). Not driven yet, so it changes nothing today; to be matched before either is driven.
9. **Tables cleared:** the MTA (128 words), every receive address but the first (24 on the 82576 and 82580, 32 on the I350, 16 on the I210/I211; those past 15 at 0x54E0, as Linux's `igb_init_rx_addrs`), the VLAN filter table (VFTA, 128 words) left off (RCTL.VFE clear).
10. **Link:** CTRL.SLU set; FRCSPD, FRCDPX, LRST, VME and the pause enables RFCE/TFCE cleared (the MAC takes its speed from the PHY; pause is not advertised, and QEMU's card sets RFCE/TFCE after each negotiation). Then the **PHY** (see below): reset unless the firmware blocks it (MANC.BLK_PHY_RST_ON_IDE), then autonegotiation started. **Not waited for here.** On QEMU the restart is required, not optional: after CTRL.RST its card clears STATUS.LU and cancels its autoneg timer, and the link comes only 500 ms after a BMCR.ANRESTART write.
11. **Receive ring:**
    - RXDCTL=0 (queue off). RDBAL/H and RDLEN set.
    - SRRCTL: BSIZEPKT=2 (2 KiB) and DESCTYPE=advanced one-buffer.
    - RDH=RDT=0, then RXDCTL=ENABLE with PTHRESH=8, HTHRESH=8, WTHRESH=1. Wait at most 10 ms for ENABLE to read back.
    - Then RDT=255: every descriptor but one is the card's.
    - RXCSUM: IPOFLD and TUOFLD. PCSD is left clear (Linux sets it; the IPCS/L4I status bits are written back either way, and nothing here reads the packet checksum or the RSS hash field).
    - RCTL: EN, BAM, SECRC. UPE, MPE, LPE, SBP and VFE clear, so promiscuous is off. MO=0.
12. **Transmit ring:**
    - TXDCTL=0. TDBAL/H and TDLEN set. TDH=TDT=0.
    - TXDCTL=ENABLE with PTHRESH=8, HTHRESH=1, WTHRESH=1. Wait at most 10 ms for ENABLE to read back.
    - TCTL read, its CT and COLD fields cleared, then EN, PSP, CT=15, COLD=63, RTLC: the reserved bits the card sets at reset are kept, as Linux's `igb_configure_tx` (the first version wrote it whole; code review round 1). The quiet step clears EN the same way.
    - CTRL_EXT.DRV_LOAD set: the firmware (a BMC sharing the port) is told a driver owns the card, as Linux's `igb_get_hw_control`. `quiesce` clears it.
13. **Interrupts** by what the kernel gave (below). Then **wait for the link**: at most 5 s, and the start line says whether it came up. A real PHY negotiates in about 2-3 s. QEMU's completes 500 ms after the restart. A link still down is not an error: the service starts, and `link_up` says so.

`wake` is not needed, because there is no runtime power management (see "Not done"). `sleep` at the driver's end quiets the card (IMC and EIMC, RCTL.EN and TCTL.EN off, the queues disabled, DRV_LOAD cleared) and puts it in D3hot, as e1000 does. The next driver's start takes it to D0 first (`awake`).

## The SW/FW semaphore (PHY and NVM shared with the firmware)

This is Linux's `igb_acquire_swfw_sync_82575` protocol, **never forced**:

1. SWSM.SMBI: read SWSM, and hold it if SMBI was clear (the read sets it).
2. Set SWSM.SWESMBI and read it back.
3. Look at SW_FW_SYNC: our bit (EEP_SM, or PHY0-3 by function) must be clear in both halves, software's and firmware's. Then set our software bit.
4. Release SWSM.

Steps 1-4 are one attempt. SWSM is released before each retry's pause, as Linux does (e1000_82575.c), so the firmware can drop its bit meanwhile; SMBI is released too when SWESMBI is not obtained. Steps 1 and 2 are waited for at most 100 ms each (SWSM_WAIT, 10 ticks). Step 3 is tried 200 times a tick (10 ms) apart: 2 s, at start. **While serving** (the link line's negotiation on a link change) the seven MII reads are done under **one** hold, tried once, and given back with one try for SWSM (`Phy::quick`): a firmware holding the PHY or SWSM costs at most two SWSM waits each way - about 400 ms with the MDIC waits, not seconds of a stopped service - and the program asks the PHY at most once a second: a link that flaps faster gets "link up" without the negotiation (code review round 1). (Round 2 found the first version took the semaphore seven times, each give-back able to wait 2 s.)

A refusal means the PHY or NVM is not touched, and the start fails with "the firmware holds the PHY". It is not retried by force. Linux's one-time "clear the semaphore once" on the I210 is not done, because that forcing is exactly what "never forced" rules out.

The work is a closure (`with_sync`): the bit is given back after it on every path. **Giving it back also holds SWSM** (Linux's `igb_release_swfw_sync_82575` spins for it): asked for at most 10 times. If SWSM never comes, our bit is **left set**. Clearing it without SWSM is a read-modify-write that could wipe a bit the firmware sets at the same moment - forcing. A bit left set shuts this driver out (its next access says Held), never the firmware - and a firmware that holds SWSM a second is stuck anyway. A reset may not clear SW_FW_SYNC (Linux's I210 clear-once exists for bits left so), so a later driver may be refused until the power goes: it says so in its own words, "a driver before this one left its bit set", not "the firmware holds it". (The first version cleared it regardless; review round 1.)

## The PHY: MII autonegotiation

- **Transport:** MDIC on PHY address 1 (the internal PHY of all five families; QEMU errors any other). Each access holds the PHY semaphore. A transaction not done in 100 ms, with MDIC.ERROR, or answering for another register is `PhyError::Mdi`.
- **Reset:** CTRL.PHY_RST for one pause, then cleared. Then wait at most 100 ms for CFG_DONE of this port: in EEMNGCTL (0x1010), or on the I210/I211 in their own EEMNGCTL_I210 (0x12030, `igb_get_cfg_done_i210`). If it never comes, go on, as Linux does: QEMU never sets it. (QEMU's PHY_RST only sets STATUS.PHYRA; nothing in the driver depends on the reset having happened.)
- **Autoneg:**
  - ADVERTISE gets 10/100 half and full, and no pause. Flow control is not set up in the MAC, so it is not offered.
  - CTRL1000 gets 1000 full only (Intel's MACs do not do 1000 half). The other bits are kept.
  - BMCR: ANENABLE and ANRESTART set; PDOWN and ISOLATE cleared. A PHY a previous driver powered down at its shutdown, as Linux's igb does, comes back.
- **State** (`Negotiation::read`, host-tested):
  - from BMCR, BMSR (read twice: link status latches low), ADVERTISE, LPA, CTRL1000 and STAT1000;
  - one of `Disabled`, `Negotiating`, `Resolved { speed, full }` (the best mode both sides advertise, in 802.3's priority order), `NoCommonMode` or `Fault` (BMSR.RFAULT);
  - it is what the link-up line says. **Not** STATUS.SPEED/FD: QEMU's card never sets them (its STATUS after reset is PHYRA and bit 31; a link up only sets LU), so STATUS would say 10 Mb/s half duplex at every link. STATUS's speed is said only when the PHY cannot be asked. No boot test matches a speed: only "link up".
- **Link up and down:** `link_up` reads STATUS.LU, and `net` asks for it (INFO), as with e1000. The driver also logs every change it sees: on LSC (an "other" interrupt), and on an INFO that finds the state changed (polled cards): "link up (negotiated 1000 Mb/s full duplex)" and "link down".

## Descriptors: the hostile-device rules

Every field the card writes back is **untrusted**. The rules, each host-tested with hostile descriptors (and fuzzed: random write-backs into every slot, random orders, checking that no access leaves the driver's buffers and no call loops past a ring):

- **Receive write-back** (`RxWriteBack::parse`, 16 bytes to a value; no pointer is ever taken from it):
  - `status_error` (bytes 8-11): DD bit 0, EOP bit 1, IPCS bit 6, L4I bit 5, UDPCS bit 4. The errors are bits 20-31: RXE 31, IPE 30, L4E 29, CXE 28, SEQ 26, SE 25, CE 24.
  - `length` (bytes 12-13).
  - A descriptor is taken only at the driver's own `rx_next`, and only with DD set. The rest of it is read after an Acquire fence.
  - A length of 0, shorter than an Ethernet header (14), or longer than the buffer (2048) is a **lie**. The frame is dropped as damaged (`None`) and counted, never clamped into a read. Only `[0, length)` of **our** buffer at `rx_next` is lent to `pass`. The buffer's address is ours, computed from the slot, never read back.
  - Without EOP, the pieces are thrown away until an EOP, and one `None` is passed then. A card that never sets EOP costs at most a ring's worth of descriptors per call. The next call goes on throwing away, and nothing grows.
  - Frame errors (RXE, CXE, SEQ, SE, CE) mean a damaged frame (`None`). IPE or L4E does not drop the frame, but it is passed as not checked, and software checks it (e1000's K58 rule).
  - "Checked" means all of: IXSM (bit 2, "ignore checksum indication") clear, IPCS, L4I, no IPE, no L4E. IPCS is set only for an IPv4 header the card checked, so IPv6 frames are never called checked, as e1000's are not (the packet-type field is not read: one field fewer to trust).
  - Giving a descriptor back **rewrites all 16 bytes**: our buffer's address, then zero (header address 0, which clears DD). The write-back overwrote the address, so it is never reused from the ring.
  - At most RX_DESCRIPTORS per call (e1000's bound).
- **Transmit:**
  - The driver writes every descriptor. RS is set only on a frame's last data descriptor, and PAYLEN (the frame's length) on every data descriptor, offloaded or not (the advanced descriptor's rule). Its index is kept in the driver's own `frame_end[slot]` (driver memory, u16, < 256), not in the ring.
  - `take_sent` looks only at `frame_end[tx_clean]`'s DD, and only while `tx_clean != tx_tail`. It ends because `frame_end[tx_clean]` always lies in [tx_clean, tx_tail) - driver memory the card cannot write - and is capped at 256 steps all the same.
  - A card that sets DD early only lets the driver reuse a buffer the card may still read. That is the card's own data, and never memory outside the DMA area.
  - A card that never sets DD fills the ring. `transmit_full` stays true, and nic_service's GONE_WRONG_AFTER asks `gone_wrong`. That says the card has stopped only if the ring is full, the link is up, and **no frame has been given back since it was last asked** - counted (a wrapping u64 of descriptors given back), not compared by ring index, which comes round to the same value on a card sending flat out (round 2). The service ends, and init restarts the driver. (The first design compared TDH; a card whose TDH moves but which never writes DD would never have been restarted. Review round 1.)
- **Registers:**
  - Every offset is a constant below the BAR's size; the Bus asserts it, as e1000's does.
  - RAR, NVM words, iNVM records and PHY values are parsed into values, and no value from them becomes an index. The NVM word addresses are our constants (and the alternate pointer, bounded to EERD's reach, with the echoed address checked), the iNVM walk is bounded to 64 dwords (skips included, so it cannot skip past the end), and the PHY register number is masked to 5 bits.
  - STATUS.FUNC_ID is a device value that selects: masked to 2 bits and used only through a `match` (the semaphore bit, the NVM section) or as a shift of 0-3.
- **Interrupt causes:** read (ICR) only to be answered and tested for LSC. EITR does not bound a hostile card's rate - it can send messages as fast as it likes - but each costs bounded work, no more than a spurious wake-up.
- **A received frame is lent from DMA memory** the card can still write (its descriptor is not given back until `pass` returns, but a hostile card writes where it likes). The driver reads none of its bytes. nic_service reads a few header fields from the lent slice (the destination, the type, the joiner's IPv4/TCP headers) and then copies it to net; a card rewriting bytes meanwhile can only make those decisions disagree with the copy, and every read is bounds-checked against the length the driver checked. net parses only its copy. The formal question - a `&[u8]` over memory a device may write - is shared by every driver on nic_service; noted here, not changed by igb-1.

## Transmit offload

- **Checksum:** an advanced context descriptor and then the data descriptor, for every hinted frame:
  - the context: MACLEN=14; IPLEN = `checksum_start` - 14, which must be 20-511 (IPLEN's 9 bits), else the checksum is done in software; TUCMD IPV4 when the frame's ethertype is 0x0800, IPv6 when it is 0x86DD, **any other ethertype done in software**; L4T TCP when `checksum_offset` is 16, UDP when it is 6, and any other offset is done in software;
  - the data descriptor: POPTS.TXSM, with PAYLEN the frame's length.
  - The pseudo-header's sum is already in place (the stack's K58 contract, as for e1000).
- **Short frames:** a hinted frame shorter than 60 bytes has its checksum finished in software, then goes plain and padded: e1000's K58 rule, since the padding must not count.
- **Not done:** TSO, VLAN insertion, and IP header checksum insertion. The stack fills the IP checksum itself; e1000's hint carries no IXSM either.
- `offloads()` = CHECKSUM | CHECKED.

## Interrupts

The kinds asked for, in order, are MSI-X, MSI and WIRED; with none, the driver polls.

- **MSI-X** (GPIE = MSIX_MODE | PBA | EIAME | NSICR), as Linux's igb sets it up:
  - Up to three entries from the kernel: receive on 0, transmit on 1, the rest on 2. With two entries, receive and the rest share 0; with one, everything is on 0 (e1000's `vectors`).
  - IVAR0 byte 0 is RX queue 0 and byte 1 is TX queue 0. Queue 0's IVAR bytes are in the same place on 82576, 82580, I350 and I210. IVAR_MISC byte 1 is the other causes.
  - EIAC = EIAM = EIMS = the vectors used. IMS = LSC.
  - After an entry fires: a pure queue entry re-arms the vectors (EIMS = all the vectors used; setting a bit already set changes nothing), and ICR is not read (e1000's net-fast-1 rule). The other or shared entry reads ICR (cleared by NSICR), looks for LSC, and re-arms EIMS.
  - **QEMU does not auto-mask** (EIAM is stored, never used when a message is sent), so the re-arm is never tested by a boot: a missing one would only show on real cards. The host tests' simulated card masks as the datasheet says (`fire`), and each vector's re-arm is tested there.
- **MSI or a pin:** GPIE stays 0. IMS = TXDW | LSC | RXDMT0 | RXO | RXDW. IVAR0 still routes queue 0 to vector 0, as Linux does in this mode - and on QEMU that write is **load-bearing**: its card raises TXDW in this mode only if the TX queue's IVAR entry is VALID (`igb_tx_wb_eic`). Each interrupt reads ICR.
- **Throttle:** every EITR used gets an interval of 200 ((1000000/rate) << 2, masked 0x7FFC, with CNT_IGNR): 20000 interrupts a second at most on a real card (Linux's 20K setting writes 196). A rate under ~123 a second is the longest interval, not a wrapped one. It is not an option yet. **On QEMU it is ~4.9K a second**: its card delays by the stored value times 1024 ns, so 200 is ~205 µs - latencies and rates measured in the boots reflect that.

## Multicast and promiscuous

`set_groups` writes the MTA from `e1000::multicast_table` (MO=0: bits 47:36). RCTL.MPE and UPE stay clear: only our address, broadcasts and hashed groups are taken. nic_service already keeps back the frames of groups that only share a hash bit. IPv6's solicited-node and all-nodes groups (ND, RA) and mDNS's 01:00:5e:00:00:fb and 33:33:00:00:00:fb all go through this table.

## Ids, and which are driven

| family | ids (copper, internal PHY) | driven in igb-1 |
|---|---|---|
| 82576 | 10c9 | **yes**: QEMU's `-device igb`, every boot test |
| 82576 | 10e8, 150a, 1526 | listed, not driven |
| 82580 | 150e, 1516 | listed, not driven |
| I350 | 1521 | listed, not driven |
| I210 | 1533, 157b | listed, not driven (flash or flashless is EECD.FLASH_DETECTED's, for both) |
| I211 | 1539 (always flashless) | listed, not driven |

Fiber, SerDes and SGMII ids are not listed: the PHY code is copper's only.

**Why only 10c9.** Each untested family has init differences this driver implements from the datasheets and Linux, but nobody has seen them run:

- 82580/I350: the NVM sections per function;
- 82580/I350/I210: Linux clears PHPM.GO_LINKD (0x0E14) before the link's set-up; without it a link can stay down after a wake-on-LAN or shutdown state. Not done here;
- I210/I211: the iNVM, and their own CFG_DONE register (handled); the semaphore's I210 variant is the same protocol here, less its clear-once;
- I210/I211's PLL erratum, below.

A driver that half-works on a server board could leave the firmware's semaphore held and break its BMC's network.

**10c9 is a real card too**, not only QEMU's: the 82576 copper part of Intel's ET adapters and many server boards of its time, often with a BMC sharing the port. Driving it means real 10c9 boards are **driven untested**. QEMU exercises none of the semaphore's contention, EIAM masking, SLU, DRV_LOAD or the alternate address; each of those is written to Linux's behaviour and host-tested against the simulated card (which does model EIAM, the semaphore held by firmware, and the alternate address), which is as far as this machine can go. The choice stands because a driver for 10c9 that only QEMU can use has no reason to exist, and the ways it can fail are the ways Linux's would. So the untested ids are in `igb::MODELS` with `tested: false`, and drivers.table names them in a comment. Enabling one after a hand test on real hardware is two lines: the row's ids and `tested: true`. The table check holds the row to `igb::DRIVEN`, so the two cannot disagree.

## Errata (Linux's e1000_82575.c and e1000_i210.c) at init

| erratum | here |
|---|---|
| Master disable before reset, waited for | handled (step 2; 800 ms, Linux 80 ms) |
| Auto-read may never complete (no EEPROM) | handled: 10 ms, then on (step 5) |
| 82575's RX FIFO flush with manageability | n/a: the 82575 is not listed |
| 82576: TCTL.PSP needs frames of 17 bytes or more | handled: every frame is padded to 60 |
| 82576 datasheet's initialisation rule (not an erratum): RXDCTL/TXDCTL enable seen before the tail moves | handled: enable polled, then RDT |
| PCIe completion timeout (`igb_set_pcie_completion_timeout`) | the MMIO half handled (step 2: CMPL_TMOUT_RESEND cleared; the v1 timeout in GCR). The v2 value in DEVCTL2 (configuration space) not set: firmware sets it on real boards |
| Alternate MAC address (`igb_check_alt_mac_addr`, 82576) | handled (step 7) |
| I210/I211 CFG_DONE in EEMNGCTL_I210 (0x12030) | handled (PHY reset) |
| PHPM.GO_LINKD cleared before the link (82580, I350, I210) | not handled: those are not driven |
| I210/I211 PLL lock on flashless parts (`igb_pll_workaround_i210`) | not handled (it needs a D3/D0 round and the iNVM's PLL word). Another reason I210/I211 are not driven |
| I210 "clear the semaphore once" | deliberately not done (never forced) |
| 82580 global device reset (DEV_RST) unreliable | n/a: CTRL.RST is used |
| 82576 SR-IOV/VMDq mailbox, MDD | n/a: VFs are never enabled; MRQC=0 |
| EEE (I350, I210) | left as the firmware set it |

## Tests

- **Host** (`cd igb && cargo test`):
  - the receive write-back parser: every bit, the lies, and fuzzed with hostile write-backs against a simulated card that also writes out of turn;
  - ring arithmetic: free, full, wrap, and the frame_end walk; the stall test, including a full lap between two asks (not a stall);
  - the EEPROM checksum, with good, bad and section sums;
  - the iNVM walk: word records, skips, the end, a skip past the end, and the first record winning;
  - the semaphore: held by firmware (start refused, a quick look gives up after one try), SMBI stuck, and SWSM never free at the give-back (our bit left set, then named as a driver's);
  - the MII negotiation states;
  - the start against a simulated 82576 (QEMU's behaviour: no AUTO_RD, a 500 ms autoneg, PHY address 1): CTRL's link bits (SLU, no forcing, no pause), GCR, the alternate address;
  - transmit: a context, then data, then DD only on EOP;
  - set_groups and the RCTL bits (no promiscuous).
- **Boots** (`make igb-64-test`, each part a boot; QEMU `-device igb`):
  - `igb-64-net-test`: net-test.sh with NIC=igb. It runs niccheck and the stall restart; then, with the cable going nowhere, `set_link` off and on through QEMU's monitor (net says the link went down and came back, and asks DHCP again), and `service restart igb` (D3hot and back to D0).
  - `igb-64-tcp-test`: tcp-test.sh with NIC=igb. DHCP, ping, 300000 bytes there and back with matching sums, a megabyte echoed, TLS, and the rest of that test.
  - `igb-64-ipv6-test`: ipv6-test.sh with NIC=igb. SLAAC from the router's prefix and an IPv6 ping: all-nodes and solicited-node multicast through the MTA. mdns-1 is not merged, so this stands in for the mDNS check.
  - `igb-64-iommu-test`: iommu64-test's q35 (VT-d, interrupt remapping, the disk on NVMe) with the igb as the only card (`NET_CARD=igb`): the driver starts and DHCP gets its answer through it - frames out of and into its DMA memory, its MSI-X messages remapped - and no DMA but edu's deliberate one refused.
  - AArch64 `aarch64-igb-test`: net-test.sh on QEMU virt's PCIe, if the driver builds there (it should: nothing in it is x86's).
  - Unchanged: netescape64, boot64, and e1000-64-tcp (e1000's path through the shared MDIC and MTA code).

## Not done (igb-1)

- Multi-queue and RSS, TSO, VLAN (insertion, stripping, the filter table), SR-IOV.
- Flow control (pause frames). It is not advertised.
- Runtime power (`igb.idle=`), interrupt throttle options (`igb.itr=`), and wake-on-LAN.
- EEE, and the LPLU/SmartSpeed settings (left as the PHY resets). Linux's `igb_copper_link_setup_igp` on the 82576 also turns D0 LPLU off and sets MDI-X auto; the risk of leaving them is a link at 10 Mb/s on a board whose NVM enables D0 LPLU.
- The PCIe completion timeout's DEVCTL2 half (cap v2).
- PHPM.GO_LINKD (82580, I350, I210).
- The I210/I211 PLL erratum.
- Any id but 10c9 driven.
- The I225/I226 (igc), which is a different register set.
- Real hardware: no 82576, I350 or I210 has been seen.

## Review

**Round 1** (an independent reviewer, with Linux's igb sources and QEMU 10.2's igb_core.c; driver correctness, then a hostile device). Every register offset and bit the note names was checked against both and matched. Findings and what changed:

- *Bugs.* The note left out steps the code does (SLU, DRV_LOAD, VME, PAYLEN on every descriptor, the ethertype rule, IXSM in "checked", the queue re-arm): written in. Releasing the semaphore without SWSM could force it: now waits for SWSM and leaves the bit set if it never comes. The I210's CFG_DONE register was wrong (0x1010, not 0x12030): fixed. The 82576's alternate address was missing: done, with a host test.
- *Risks.* QEMU's link line would have said 10 Mb/s half (it never sets STATUS's speed): the line says the PHY's negotiation. QEMU's throttle is ~4.9K/s: said; `throttle_interval` wrapped under ~123/s: clamped. QEMU does not auto-mask on EIAM: the simulated card now does, and each vector's re-arm is tested. PHY reads while serving could stop the service for seconds: one try each. `gone_wrong` could be fooled by a TDH that moves without DD: it now looks at DD (tx_clean). 10c9 is a real server part: said, with what that means.
- *Nits.* The GCR half of the completion timeout: done. RFCE/TFCE cleared. The master wait's length, PCSD's reason, the PSP and RXDCTL rows, the 196, the unverified second-port rule, GO_LINKD and LPLU, the I210 row, RDH/TDH "never read", FUNC_ID's use, EITR and a hostile rate, the frame lent from DMA: corrected or written in. `take_sent` capped.

**Round 2** (a second independent reviewer: the round-1 fixes in the code, the note against the code, and the hostile-device round again). The hostile-device round was clean: every device value masked, bounded or only compared, every wait bounded by ticks and every walk by a count, no assert reachable from the card. Findings and what changed:

- *Bugs.* The stall test compared `tx_clean`, a ring index that comes round to the same value: a healthy card sending flat out could have been restarted (1 in 256 asks) - now a count, with a test of a full lap. The program's `gone_wrong` message still spoke of TDH: reworded. Its start line misnamed the alternate address as RAR 0's: says the alternate now.
- *Risks.* Our own bit left set was reported as "the firmware holds the PHY": `Busy`'s message now says whose it is. A quick look still took the semaphore seven times, each give-back able to wait 2 s: one hold, one try each way.
- *Nits.* GCR after the master disable and on the 82576 only, as Linux. Tests added for the give-back path, the quick look, CTRL's link bits and GCR. Step order (checksum first), the I210 semaphore wording, the alternate address's all-zeroes rule: corrected.

**Code review, round 1** (an independent reviewer over the whole change: the crate, the program, e1000's shared code, devices, init, the kernel's list, the boot scripts and the Makefile). It found e1000's behaviour unchanged, the unsafe code sound and the scripts matching what the program prints. Findings and what changed:

- *Risks.* TCTL was written whole, clearing reserved bits set at reset: read and changed field by field now, tested against QEMU's reset value. A link flapping on every interrupt would have had the PHY read each time: at most once a second. The aarch64 boot runs the D3hot step on virt for the first time: kept, and the boot says whether it works there.
- *Nits.* The 82576's receive addresses 16-23 were not cleared: every one but the first now, per family. The simulated card's GCR and TCTL are QEMU's reset values now, with a version 1 GCR case and QEMU's all-zero alternate address tested. The `energy` check added for igb; the iommu boot's copy deleted; a refused start after the rings are live quiets the card. The note's timings and the iommu boot's description corrected.

**Code review, round 2** (a second reviewer: each round-1 fix, then a fresh pass over the whole change). All eight fixes correct and complete; no bugs. Nits: the refusal path's `quiesce` had no test - `a_queue_that_will_not_start_leaves_the_card_quiet` added; the journal entry not yet committed - committed with the boots' results; the 82580/I350 checksum covers one section where Linux covers four - written into step 8, to be matched before those are driven. Clean.

