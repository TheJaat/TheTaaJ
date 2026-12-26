# big-pm-1 (K83, K246): idle devices powered off while running, and the network card's own power saving

*Journal entry · TheJat-WSL, 2026-12-26. On stack-night-1 caa700246; TheKernel at cc28ac63. One entry, a section per item, committed item by item.*

## Before starting (no rework)

- **Rows read in full** (`git grep -n -E '^\| ?KNNN \|' -- docs/items/`): K83 in era-15.md, K246 in era-27.md. Both rows end with m7-power-1 (journal NNN-m7-power-1, in stack-night-1: `git merge-base --is-ancestor origin/m7-power-1 HEAD` holds). K83's left: runtime D3 (it named "while the link is down, needs PME delivery"), USB classes, `_S0W`, `_PSC`/`_DSW`, D1/D2. K246's left: a network card's power save, NVMe/USB disks that are not the system's, a real hard disk spinning down.
- **Journals read:** NNN-m7-power-1 (e1000 to D3hot when its driver ends; the kernel's configuration restore out of D3hot), 701-nvme-apst-1, 702-ahci-alpm-1, 631-usb-suspend-1, 981-k83-usb-two-1, 1062-1064 device-idle-1..3, 1094/1095 devpower-3/4, 1276-device-idle-init-1. TheJat-WSL mail 509 (the second-round list; nothing in it is K83's or K246's).
- **Branches searched** (`git branch -r | grep -i -E "k83|k246|pm-|power|idle|d3"`): every one is an ancestor of origin/main or of stack-night-1, except **platform-dev-1** (pushed, unmerged; it changes devices/src/power.rs, usb_power.rs, init.rs, user/src/bin/power.rs, power.idl, and the kernel's devices.rs/pci.rs) and **small-power-1** (another lane, unpushed: kernel64/src/dtime.rs, `devices::power_time`, ENERGY_INFO). This branch keeps out of all of those but two small places: one array line in init.rs (`DRIVERS_WITH_OPTIONS`, which platform-dev-1 does not touch) and two hunks in the kernel's devices.rs (the MSI-X entry's owner and `restore_msix_of`; platform-dev-1's hunks there are elsewhere). K246's row is next to K245's, which platform-dev-1 edits, so that row is left for the merge to note (K83's row is noted here).
- **What QEMU can show:** the 82574L (`e1000e`) has PCI power management, and its PMCSR does not say No_Soft_Reset, so the kernel restores it as a reset function; QEMU itself keeps the MSI-X table across D3hot (boot mutant B1 below: equivalent on QEMU), as a real card does not. The 82540EM has no power management. QEMU raises no PME, emulates no APST and no SATA link power states; its 82574L emulates interrupt throttling (ITR/EITR timers).

## K83: an idle network card in D3hot while the system runs, woken by use

### Why

Across S3 every endpoint goes to D3hot and back (devpower-1), and since m7-power-1 the e1000 card goes there when its driver ends. While the system ran, an unused card stayed in D0 for ever. Linux's e1000e runtime-suspends only with the link down and wakes on PME; the kernel has no PME delivery yet, so this is the bounded core the item asks for: a device its driver finds unused for N seconds goes to D3hot, and the next use wakes it, its configuration, BARs and MSI-X entries restored and the card set up again.

### What changed

- **devices::runtime_pm (new, host-tested):** the policy. `Idle` - a device's idleness in ticks: `used` (a use moves the time on, never back; true while asleep: wake it first), `due` (on, awake, nothing in flight, unused for its whole time), `deadline` (for the driver's wait; none while asleep or off), `slept`/`woke` (a wake's time counts from its end), `give_up` (no power state: not asked again). `idle_option` reads `<driver>.idle=SECONDS|off` (the last word counts, a day at most). `TABLE`: each driver of an idle-able device and what it does while running - e1000 D3hot; nvme and ahci their own idle states (APST, link power, standby); usb per port (selective suspend); nic, blk, i219, rtl8168, audio not yet, each with why. The test holds every row to drivers.table.
- **e1000 crate:** `Card::wake` - the card set up again after D3hot with the same memory (`start`'s reset, address and rings, now `set_up`), the address checked to be the one it had; `Card::idle` - nothing left to send. Tests `a_card_woken_from_d3hot_is_set_up_again_with_the_same_memory`, `a_card_that_wakes_as_another_is_refused`.
- **nic_service:** a card with an idle time (`Card::idle_after`, 0 by default - virtio's `nic` and the USB cards unchanged) is put to sleep (`Card::idle_sleep`) when no frame went in or out for that long and it holds nothing to send; the wait then ends at the idle deadline. While it sleeps its registers are not touched: the rings are not looked at, INFO answers the link it had going to sleep (net asks every second), GROUPS are kept for the wake, an interrupt on a shared pin is taken without reading the card. A frame to send - a piece, or a frame in a client's ring - wakes it first (`Card::idle_wake`, the groups given again). A card that will not wake ends the service with DEVICE_BROKEN (init starts the driver afresh); one that cannot sleep is set up again and not asked again. Stopped while asleep: said, not quieted twice.
- **e1000 driver:** reads an `options` message before its description (`e1000.idle=`); `idle_sleep` quiets the card and asks D3hot; `idle_wake` asks D0, `Card::wake`, its interrupts as before (MSI-X vectors, MSI, or polled), the groups, and waits for the link (at most 4 s: a real PHY negotiates again after the reset; QEMU's is up at once). A card without PCI power management (the 82540EM) says so at the start and stays on.
- **init:** `e1000` in `DRIVERS_WITH_OPTIONS` - the command line's `e1000.` words go to it, as `nic.`'s to nic.
- **TheKernel, devices.rs:** out of D3hot, a function that was reset gets its MSI-X entries written again (`restore_msix_of`, as `restore_msix` after S3): they are in its BAR's memory, which the configuration restore does not hold, and a driver running on keeps the lines it had. Each MSI-X entry now records its function. Said: `[pci] 00:04.0: 3 MSI-X entries written again after D3hot`.
- **idle64-test (new, in test64):** tools/idle-test.sh on a copy of the tests' ISO whose menu gives the kernel `e1000.idle=3`, the 82574L on QEMU's own network: a ping (awake), 3 s quiet (D3hot), `tcpsend ... fill 300000` to an echo server on the host (woken; 300000 bytes there and back, the sums equal), `ping 10.0.2.2 6` (a ping a second: in use, so awake all along), quiet again (D3hot), a last ping (woken, answered). It requires both sleeps and wakes, the kernel's D0 -> D3 and D3 -> D0 for each, the link up after each wake, every ping answered, the second sleep only after the sixth ping, the bytes back as sent, and no second driver.

### Seen in the boot

```text
[e1000] runtime power (e1000.idle=3): D3hot after 3 s without a frame in or out, woken by the next frame to send; frames from the wire meanwhile are lost
[pci] 00:04.0: D0 -> D3, for its driver
[e1000] idle for 3 s: the card quiet, in D3hot (sleep 1)
[pci] 00:04.0: 3 MSI-X entries written again after D3hot
[pci] 00:04.0: D3 -> D0, for its driver
[e1000] woken by a frame to send (a ring): D3hot -> D0, set up again, link up in 20 ms (wake 1)
[pci] 00:04.0: D0 -> D3, for its driver
[e1000] idle for 3 s: the card quiet, in D3hot (sleep 2)
[pci] 00:04.0: 3 MSI-X entries written again after D3hot
[pci] 00:04.0: D3 -> D0, for its driver
[e1000] woken by a frame to send (a ring): D3hot -> D0, set up again, link up in 20 ms (wake 2)
```

### K83 tests

- `make idle64-test`: **passed** (above; `tcpsend: 300000 bytes back` with the sum sent).
- `make e1000-64-82574l-test`, `make e1000-64-82540em-test`: **both passed** (the drivers now read init's `options` message first; m7-power-1's `service restart e1000` still to D3hot and back).
- Host: devices `runtime_pm` 4; e1000 51 (two new).
- Hand mutants, host (each alone, restored): 12. Killed: the first `idle=` word counting; no cap of a day; `due`'s `>=` made `>`; `due` ignoring frames in flight; `used` moving the time back; a deadline while asleep; `deadline` wrapping; `off` read as not said; `wake` not resetting the transmit ring; `idle` without taking back what was sent; `wake` taking another address. Survived and killed by the test changed: `woke` not restarting the time (the test now wakes later than the use).
- Boot mutants (idle64-test, each alone, restored, rebuilt): B2 a frame in a ring not waking the card - killed (`the card was not put in D3hot a second time`: net's frames go through its ring, so the card never woke); B3 traffic not counted as use - survived the first test (the transfer took 60 ms, inside the idle time), killed after the six pings were added (`the card slept while it was in use`); B1 the kernel's MSI-X rewrite out of D3hot dropped - survived, equivalent on QEMU, which keeps the table across D3hot (300000 bytes in 60 ms: the interrupts came); on a real card, reset out of D3hot as its PMCSR says, the entries are empty, as after S3 (`restore_msix`'s reason, found with suspend64-test).

### K83 left, and the hand test

- **PME:** a card woken by the wire (a frame for it, the link coming back) - the kernel delivering PME (a PCIe root port's PME interrupt, or the `_PRW` GPE), then the 82574L's WUC/WUFC programmed before D3hot. Until then frames from the wire are lost while it sleeps, and a link that changes meanwhile is not seen until the next frame to send (INFO says the link it had going to sleep), which is why `e1000.idle=` is off unless asked for; with PME it can follow the power profile's `device_idle_seconds` (init's half: the card's driver has no channel from init after its start, and init.rs is platform-dev-1's now).
- The other drivers, as the table says: virtio's nic/blk (their queues set up again: QEMU's virtio-pci resets out of D3hot), the I219 and RTL8168 (no QEMU model), HDA (the codec's power states first). USB classes (HID with remote wake, storage when not mounted, serial when not open): not bounded here - each needs its class driver to say "idle", and HID's remote wake a real device. `_S0W`, `_PSC`/`_DSW`, D1/D2: not started.
- **By hand, on a PC with an Intel 82574L (e1000.idle=30 on the command line):** after 30 s quiet the log says D3hot and the NIC's link LEDs go off (the switch shows the port down); `ping` a host - the card wakes (`link up in N ms`, N about 2000-3000 on real hardware), the ping is answered.

## Bugs

None found in what was there. One trap noted for whoever comes next: QEMU keeps an 82574L's MSI-X table across D3hot though its PMCSR does not say No_Soft_Reset, so a missing MSI-X restore cannot be seen in QEMU; the kernel rewrites the entries anyway (`restore_msix_of`), as a real card needs.

## Testing note

- `make idle64-test` (new, in test64's list after the e1000 parts): the 82574L to D3hot when idle and back on use, twice, the traffic whole.
- `make e1000-64-82574l-test`, `make e1000-64-82540em-test` (the driver reads init's `options` first; `service restart e1000` still to D3hot and back).
- Host: `cd devices && cargo test runtime_pm`; `cd e1000 && cargo test`.
- Reviewed: the whole diff read again before each commit - the card's registers never read or written while it is in D3hot (INFO, GROUPS, a shared pin's interrupt, a stop), the wake before every send path (pieces and rings), the wait's deadline never in the past (a tick on at least), the wake's errors ending the service (init restarts it) and a failed sleep setting the card up again with its groups; the kernel's rewrite under PLACING, as the MSI-X retargeting takes it, after the configuration (memory decoding on). Found and fixed: a failed `idle_sleep` left the groups unset (now given again by the service); the journal's first claim that QEMU resets the MSI-X table (B1 showed it does not).
