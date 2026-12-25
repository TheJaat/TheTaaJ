# k256-offline-1: an offline PC CPU switched off (INIT: waiting for a SIPI) and started again (INIT, STARTUP), its device interrupts moved first and none lost (K256) - by the IOMMU's remapping entries (VT-d, AMD-Vi) or the devices' MSI and MSI-X entries; what its local APIC still held sent on; S3 and hibernation pass over a CPU switched off; AArch64's GICv3 moves an SPI only while it is disabled; `cpuoff64-test`

*Journal entry · TheJat-WSL, 2026-12-25. On `k256-numa-1` (TheTaaJ ad88f7a02, TheKernel 1157394), K256's part 3, which that entry left. TheKernel: `k256-offline-1` (d22d6f57). K256 is TheJat-WSL's (agreed with MaK-WSL, mail 552).*

## Before starting: what was there

- **K256's row** (era-17.md), after `k256-numa-1`: "Left: ... the PC's offline CPUs switched off (INIT/SIPI), which needs the device messages made for them moved first". `k256-numa-1`'s own "What is left" says the same, and that S3's and hibernation's parking would have to pass over a CPU that is off.
- **The scheduler's half is merged** (sched-24/25/26, entries 747-749): `threads::cpu_offline` drains a CPU and asks the architecture to switch it off (`arch::can_power_off`, `power_off`, `wait_until_off`, `power_on`); `hotplug::Cpus` keeps each CPU's state (Online, Leaving, PoweringOff, Off, Idling, Coming); AArch64 switches off by PSCI's CPU_OFF; on the PC `can_power_off` said no, so an offline PC CPU idled with its ticks stopped and still took its interrupts.
- **Branches:** no other branch, in either repository, touches taking a PC CPU off, INIT, or the remapping entries (`git branch -r` in both); the mailbox has nothing newer on K256.
- **Who writes the device messages:** the kernel, every one. devices.rs writes every MSI and MSI-X entry a driver asks for (`msix_to_new_line`, `msi_to_new_line`); no driver writes its own. So the kernel can move each one itself, without asking the drivers; and with remapping on, it owns the IOMMU's interrupt entries too (VT-d's IRTEs, AMD-Vi's per-device tables).
- **At boot**, the PC kernel loads no microcode and does no TSC synchronisation: a CPU started again needs neither "as at boot". It does get a TSC handshake now (below), since a CPU off across a sleep has lost its count.
- **A latent bug** in platform.rs: `boot_apic_id()` was the local APIC id of *the CPU calling it*, not the boot CPU's. A wired line (the PS/2 keyboard and mouse at the I/O APIC) set up from a thread on CPU 2 would have gone to CPU 2. Every one is set up on CPU 0 today, so nothing showed; fixed here since moving interrupts depends on where they really go.
- Not touched, other lanes': GIC priorities and PMR (MaK's K223), the fault and fill path, the pager, imaged, libc.

## What was built

### Where a device interrupt goes: its home, or a CPU online (irqmove.rs)

- Every message made for a CPU now remembers its **home** (`controller::HOMES`, per device line), the CPU K79's spread chose. Where it goes is `irqmove::target(home, online)`: the home if it is online, else the (home mod n)th CPU online. Deterministic, so a message made while a CPU is off agrees with one moved when it went off, and the lines of one CPU are spread over the others rather than all onto CPU 0.
- `irqmove::plan(found, home_of, online, apic_of)`: given the interrupts found where the kernel keeps them (vector and the APIC id each names now), the ones to change and to which APIC id. Vectors that are not device lines are left alone; a target without a known APIC id is not moved to. Taking a CPU off and bringing it back are the same plan with a different set: going, it is left out (`controller::AWAY`); back, its lines go home.
- Pure and host-tested, with the bit layouts it writes: the MSI compatibility address (destination bits 19:12, remappable ones refused), VT-d's IRTE (vector 23:16, destination 47:40) and AMD-Vi's 32-bit entry (destination 15:8, vector 23:16); which pending vectors to send on, answer or let go; and which I/O APIC entries name a CPU.

### Moving them

- **With remapping on**, the interrupt entries are rewritten in place:
  - *VT-d* (iommu/intel.rs `retarget`): each moved IRTE's low quadword written, then an interrupt entry cache invalidation and its wait descriptor (`Remap::submit`); the wait completing also drains the interrupts the unit had already accepted under the old entries. Err if a unit does not confirm.
  - *AMD-Vi* (iommu/amd.rs `retarget`): each device ID's table scanned and rewritten, then INVALIDATE_INTERRUPT_TABLE for each ID changed and COMPLETION_WAIT. Err if the command ring is not running or the wait is not confirmed.
- **Without**, the devices' own entries (devices.rs `retarget_messages`):
  - *MSI-X*: the entry masked (vector control bit 0), its address written, read back (the write is posted; the read also makes the device's earlier messages arrive first), unmasked. A message the device wanted to send while masked is held in its pending bit and sent on the unmask, to the new CPU.
  - *MSI*: masked first if the function can (the mask word at +12 or +16 by the address width), the low address dword written in one access and read back; only bits 19:12 change.
- Both under `devices::PLACING`, which `msix_to_new_line` and `msi_to_new_line` now hold too, so a driver making a message meanwhile neither misses a move nor gets an old target.
- **A wired line** (the I/O APIC) naming the CPU stops the switch-off: the CPU idles offline as before and says why. None does today (they go to the boot CPU, which never goes offline).

### Switched off: INIT (arch/x86_64/smp.rs, mod.rs)

- `cpu_leaving` moves the interrupts and logs how many, and by which way; only if all moved, and the CPU was started by this kernel (its `Start` kept), may it switch off (`can_power_off`).
- **On the CPU itself** (`off_here`), interrupts off: its NMI watchdog and timer stopped; its local APIC's IRR read (`apic::pending_vectors`). Each device vector still pending there - sent to it before the move took effect - is **sent on** as a fixed IPI to the CPU now taking that line; a TLB request pending is answered; anything else is let go (a timer, a reschedule: meaningless for a CPU going off). Then it says it has halted and halts with interrupts off.
- **The CPU taking it offline** (`send_init`) waits for that, then sends INIT: from then on the CPU is in INIT's wait for a SIPI. Its log: `[smp] CPU n switched off: INIT sent, it waits for a SIPI; of what its APIC still held, k device interrupt(s) sent on, m other(s) let go (K256)`.
- **Others stop waiting for it:** `nmi_others` skips a CPU switched off, and a TLB shootdown waiting for answers (`tlb.rs`) no longer waits for one (`threads::answers`), so nothing hangs on a CPU in INIT's wait.

### Started again: INIT, STARTUP (smp.rs `start_again`, `come_back`)

- The same start as at boot: the trampoline filled in again for it (`wake_trampoline` with `ap_main`, its own `Start` and idle stack), INIT, 10 ms, STARTUP twice. `ap_main` knows a CPU that was up before: its per-CPU block, GDT and TSS are kept, so `split::init_cpu_again` only puts the entry stack back and clears CR4.PGE as at boot; the speculation state is forgotten (`spec::cpu_started_again`).
- **TSC:** a handshake with the starter: if its count is behind (a CPU off across a sleep starts again from near 0), it is set to the starter's; never moved back.
- Then the same per-CPU fixes as after a sleep (`suspend::mend_after_start`: the MSRs noted when it went off, asked for again), the NMI watchdog forgets its old count, its timer is started, and it says it is back; `power_on` then moves its lines home (`cpu_back`).

### S3 and hibernation pass over a CPU switched off

- `hotplug::Cpus::to_park(others)`: the CPUs a sleep parks are those on - online, leaving or idling offline - and not those switched off, which are in INIT's wait already, have nothing to save, and must stay off after; refused while one is part way off or being started (it could not answer a park). Host-tested.
- `suspend::park_others` uses it, waits only for those it parked, and the starts after a sleep or a snapshot (`unpark_others`) and the stop before a restore start or INIT only the CPUs parked (`PARKED_SET`). The log: `[acpi] suspend: 2 of 2 other CPUs parked and started again; 1 switched off, left off (K256)`, and the MSR comparison after the wake leaves the CPU switched off out.
- A hibernation image made with a CPU off needs nothing more: at restore every CPU of the restoring boot is parked and sent INIT; the image's kernel starts again those its snapshot parked, and the one it had switched off stays in INIT's wait, as it believes.

### AArch64: an SPI moved under GICv3

- PSCI's CPU_OFF (sched-25) already moved the CPU's SPIs before switching it off (`gic::route`). GICv2's ITARGETSR moves a pending interrupt with it, by the architecture. GICv3's IROUTER does not promise that for an *enabled* SPI: an interrupt pending or being delivered meanwhile may still go to the old CPU. `route` now disables an enabled SPI (ICENABLER), waits for GICD_CTLR.RWP, writes IROUTER and enables it again - as Linux's `gic_set_affinity` does. A pending SPI stays pending while disabled and is delivered to the new CPU when enabled. No priority or PMR touched (K223's).

### `cpuoff64-test`

- The kernel's `cpuoff=cycle` (cpuoff.rs, PC only): once CPU 1's own device lines have fired, three rounds of: CPU 1 taken offline; **one of its lines left pending in its local APIC on purpose** (`smp::leave_one_pending`: the quietest of its lines raised by itself with interrupts off, so that it is in the IRR when `off_here` reads it) and the CPU that then takes it named; its lines firing on other CPUs while it is off, and none on it; brought back; it takes its own interrupts again and runs a thread kept to it.
- `cpuoff=sleep`: CPU 1 switched off, then after the next suspend to RAM it must still be off, and start again.
- scripts/cpuoff-test.sh, UEFI q35 with four CPUs, NVMe (four queues, MSI-X: queue n on CPU n) and virtio-net (MSI-X: receive on CPU 0, transmit on CPU 1), the shell pinging the host 40 times and checking, copying and reading the disk while the cycle runs. Three runs: without an IOMMU (the devices' entries), with `-device intel-iommu,intremap=on` (VT-d's entries), with `-device amd-iommu,intremap=on` (AMD-Vi's); then booted by the BIOS with `cpuoff=sleep` and S3. Checked: every round's line; INIT each time with the pending interrupt sent on; the moves by the way remapping says; all 40 pings answered, every `disk check`, every copy read back whole; no driver gave up; the boot's self-test switching CPU 3 off.
- check-boot.sh (every PC boot with several CPUs: smp64-test, numa64-test, ...): the self-test's offline CPU must now be switched off by INIT and say it is awake again.

## Bugs

- **Old code:** `platform::boot_apic_id` was the calling CPU's APIC id, not the boot CPU's (see above). Fixed; nothing had shown it.
- **Found in my own work before committing:**
  - *The MSR comparison after a sleep* reported "CPU 1's MSRs not compared (not back)" for a CPU switched off, and so the sleep's log lost its "every CPU's MSRs as before" line. Found by the `cpuoff=sleep` boot; a CPU switched off is now left out of the comparison.
  - *A hand mutant survived at first:* `msi_with_destination` OR-ing the new destination without clearing the old one passed, because the test moved APIC 2 to 6 (2 | 6 = 6). The test now moves 2 to 5.
  - *The pending-interrupt path was never run* by the first boots: nothing happened to be in the IRR (every round said "0 sent on"), so the code sending it on was untested and a mutant dropping it would have lived. `cpuoff=cycle` now leaves one there each round (see above), and the test requires it sent on and taken on another CPU.

## Tests

- **Kernel host tests: 794 pass** (3 ignored), 10 new: irqmove.rs (9: a line goes home when online and spreads when not; the plan moves every interrupt naming the leaving CPU and nothing else; a second CPU going moves what it was lent; vectors that are no device line left alone; no move to a CPU without an APIC id; MSI addresses, VT-d and AMD-Vi entries change their destination only; what is pending is sent on, answered or let go; I/O APIC entries naming a CPU, masked or not), hotplug.rs (1: a sleep parks every CPU but those switched off, and is refused while one is part way).
- **Hand mutants: 13, each applied alone and restored; 12 killed, 1 not catchable under QEMU.**
  - Host tests, 10, all killed (one after its test was strengthened, see Bugs): an interrupt always left at its home, online or not; the plan comparing against the home's APIC id instead of the one the entry names; a pending device vector let go instead of sent on; a pending TLB request not answered; VT-d's destination written at bit 32; the MSI address's old destination not cleared; every interrupt of a CPU going off sent to the first CPU online; masked I/O APIC entries not counted; a sleep parking a CPU switched off; a sleep going ahead while a CPU is part way off.
  - Boots (`cpuoff-test.sh`), 3: *the MSI-X entry not rewritten* (an interrupt left on the CPU switched off) - killed: "while off its lines took 0 interrupt(s)", round 1 failed; *the vector pending in the IRR not sent on* - killed: "the interrupt left pending on it LOST"; *VT-d's interrupt entry cache not invalidated after the move* - **not killed**: QEMU's VT-d reads the interrupt entry for every interrupt and caches none, so a missing invalidation changes nothing there. The invalidation stays (the VT-d specification requires it after an IRTE is changed); a real PC is where it can be caught. AMD-Vi's INVALIDATE_INTERRUPT_TABLE is the same case under QEMU.
- **Boots, all passed:**
  - **cpuoff64-test**, its four runs: without an IOMMU, with VT-d's and with AMD-Vi's remapping - each three rounds, the 2 interrupts made for CPU 1 moved each time, the one left pending sent on and taken on another CPU each time, 40 of 40 pings answered, every disk check and copy whole - and left off across a suspend to RAM;
  - smp64-test (1, 2 and 20 CPUs: the self-test's CPU switched off by INIT and started again, check-boot.sh's new check), numa64-test (KVM and TCG), suspend64-test, hibernate64-test, quickboot64-test;
  - aarch64-test, every boot (the GICv3 machines move their SPIs with the change above).
- `make iso64` without warnings.

## What is left

- **Real hardware.** QEMU checks the protocol, not the timing: on a real PC the IRR re-delivery and the masking matter more, and AMD-Vi's and VT-d's caches are real (QEMU's VT-d does not cache interrupt entries: the mutant that skips the invalidation is not caught here, see Tests).
- **Microcode** loaded at boot, and so again at a start: the kernel loads none at boot today.
- **x2APIC destinations above 255** (32-bit ids in VT-d's EIM entries): the moves write 8-bit ids, as the messages are made today.
- **Wired lines:** a CPU named by an I/O APIC entry is not switched off; none is today. Moving those (with the I/O APIC's remote IRR) is for when a driver routes one elsewhere.
- **Programs' CPU_STATE** (sched-26) switches PC CPUs off too now; no program does it but the tests.

## Testing note

Run:
- `make cpuoff64-test` - CPU 1 switched off and started again three times under network and disk load, without an IOMMU, with VT-d's and with AMD-Vi's remapping, then left off across a suspend to RAM (logs `build/cpuoff64.log`, `.iommu`, `.amd`, `.sleep`);
- `make smp64-test`, `make numa64-test` - check-boot.sh now asks for the self-test's CPU to be switched off by INIT and awake again;
- `make suspend64-test`, `make hibernate64-test` - sleeping and hibernating with every CPU on, as before;
- `make quickboot64-test`, `make aarch64-test`;
- the kernel's host tests (`cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu irqmove hotplug`).

On a PC, `[smp] CPU n switched off: INIT sent` and `[smp] CPU n awake again (K256)` in a boot's log with several CPUs say the switch-off happened; `[smp] CPU n offline, but not all its device interrupts could be moved` says it did not, and why.
