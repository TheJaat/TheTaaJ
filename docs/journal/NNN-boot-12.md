# The boot for use's 0.2 s stall: init waited on two scans of all 256 PCI buses, and the whole system waited on init (boot-12, K259)

*Journal entry · TheJat-WSL/boot, 2026-12-24. On night-r5-1 (52db4d22b); TheKernel boot-12 (0ab224d), from night-r5-1's (12bad40). TheKernel: kernel64/src/pci.rs (`bridges`, `bridge_above`, `pin_at_root`, `path_to_root`), kernel64/src/devices.rs (`BRIDGES`). TheTaaJ: docs/items/era-21.md (K259's row). No ABI, .service or .manifest change.*

## Why

K259 wants the desktop in about a second under KVM. Measured on night-r5-1, the boot for use (UEFI, `selftest=quick`, from a virtio disk, KVM, 4 CPUs) reached `boot done` at 1.04 s and the desktop only at 1.31 s. The biggest gap of the whole boot after OVMF's was 170-175 ms in the middle of the services' start: from power's `P-states: 4 of 4 processors have no _PSS` to init's `started: ...` line. init's own chart said every service was launched by 461 ms since the system started, but `end@665.5`; and every other service's first `ready` line (fs, display, term, shell, settings, keyd, logd, swapd) came in one burst after init's line, though they had been running for 0.2 s.

## What was measured

Timing lines put into init for one boot (not kept) around what init does after its last launch: the launches ended at 463.7 ms, the questions to power (`Routes::ask`) were sent at 671.4 ms, the pressure handle made 30 us later. So **208 ms went in `Routes::ask`**, before power was even asked anything.

`Routes::ask` makes two kernel calls for each held driver (K14: a PCI device with neither MSI-X nor MSI waits for power to say where its pin arrives - e1000 on QEMU's `pc` machine): `PIN_AT_ROOT` and `PCI_PATH`. Both follow the bridges above the device with `kernel64::pci::bridge_above`, which looked for the bridge whose secondary bus is the one asked about by reading **every slot of every bus**: 255 buses x 32 slots = 8160 vendor reads, each two port accesses (0xCF8 then 0xCFC), each a VM exit to QEMU under KVM - about 100 ms, as the boot's own PCI scan (the 0.1 s left in K259's row). For a device on bus 0 there is no bridge, so each call scanned everything once and found nothing: 2 x ~100 ms, init's 208.

Why everything else waited too: the services' first steps ask init. Each one's hold (K146, `taaj::hold`, keeper's protocol) is answered by init, and so is much of what they look up at start; init answers only in its loop, and the loop starts after the `started:` line. The system was not stuck - the kernel's configuration lock is taken per read, interrupts are on in between, power went on loading its AML - but every service that asked init anything waited 0.2 s for an answer. The serial and log paths held nothing back: the lines came when the services printed them.

Power was not slow: its route answer ("the firmware does not say", `\_SB_.PCI0` has no `_PRT` on QEMU's `pc`) goes out once its AML is loaded, about 30 ms after `DSDT loaded`; init was simply not reading.

## What changed

**The bridges are the boot scan's, not a new scan of every bus.** `devices::offer` keeps the boot scan's PCI-to-PCI bridges (header type 1) in `BRIDGES`; `PIN_AT_ROOT` and `PCI_PATH` hand a copy to `kernel64::pci::pin_at_root` and `path_to_root`, and `bridge_above` looks only at those, reading each one's header type and bus numbers again at the time of the question (as before, a bridge's numbers are read live, never cached). On QEMU's `pc` that is no bridge at all and no read; on q35 with a root port, one bridge and two reads.

Nothing found before is missed: every bridge `bridge_above` could have found is a function the boot scan found - the same brute-force scan of all 256 buses (`scan`), done once by `offer` before init runs and before any driver can be asked about. Bridges are numbered (`assign_bridges`) before that scan, and nothing adds a PCI function after it (no PCI hot-plug). The order is kept: the scan's order, bus by bus, as `bridge_above`'s loop went.

`pci::bridges(devices)` is the one place that says what a bridge is; the host tests build the list from a `scan` of their fake bus, and check it.

Init and power are unchanged: init still holds only the pin-only drivers and goes on with its loop while power answers, as its comment always said; it now gets there in microseconds instead of 0.2 s.

## Bugs

- **`bridge_above` scanned every slot of every bus at each call (since K14's bridges):** 8160 configuration reads, ~100 ms under KVM, called twice per held driver by init before its loop - 0.2 s of every boot of a PC with a pin-only device (QEMU's `pc` e1000), and every service that asked init anything at start waited for it. Fixed as above.
- **boot64-test's `dev stopped` and `dev started` checks failed on a joined line (older than this branch):** the restarted dev service's own `[dev] ready: ...` came out on the shell's line, so `^dev started\s*$` did not match `dev started[dev] ready: ...`; the other lines that race on the serial port were unanchored the same way in k168-5. Now `(^|> )dev started(\s*$|\[)` (and `dev stopped` alike) in EXPECT_SERVICE: still the shell's own line - at its start, after the prompt, and ending there or where a system line begins.

## Tests

Booted, on this branch's ISO (TheKernel boot-12):

- `make quickboot64-test`: passed.
- `make prt64-test` (the bridge's `_PRT` through an SSDT, K14's bridges: the path a bridge lookup serves): passed.
- `make e1000-64-test`: passed.
- `make power64-test`: passed.
- `make boot64-test` (smp64-test passed before it): the first run failed one EXPECT_SERVICE line, `^dev started`, the line having come out as `dev started[dev] ready: ...` - the restarted dev service's own line joined to the shell's on the serial port, the race sigqueue-1's journal (entry 1165) met; nothing of the PCI lookup's. Booted again: `boot64-test passed`.
- `make boot64-test` with EXPECT_SERVICE's `dev stopped`/`dev started` unanchored (the bug above): passed.
- Host: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu pci::` - 27 passed, `a_pin_behind_bridges_is_swizzled_up_to_the_root_bus` and `a_loop_of_bridges_ends` with the scan's bridges.

**Before and after**, the same command, 3 boots each, medians (`python3 tools/boot-timeline.py build/boot-timeline/quick.iso --disk build/boot-timeline.disk --runs 3 --uefi --boot-from virtio`):

| Milestone | night-r5-1 | boot-12 |
|---|---|---|
| loader | 0.517 s | 0.525 s |
| kernel | 0.563 s | 0.576 s |
| self-tests | 1.012 s | 1.035 s |
| boot done | 1.038 s | 1.060 s |
| desktop | 1.306 s | **1.152 s** |
| shell | 1.322 s | **1.157 s** |
| boot done to desktop | 268 ms | **92 ms** |
| boot done to shell | 284 ms | **97 ms** |

(The boots before `boot done` differ by OVMF's run-to-run spread; nothing before init changed.)

The biggest gaps, the first boot of each:

| Gap | night-r5-1 | boot-12 |
|---|---|---|
| QEMU start to OVMF's first line | 0.653 s | 0.544 s |
| init's launches to `[init] started:` (`Routes::ask`) | **0.175 s** | gone (< 5 ms) |
| `framebuffer ... handed to init` to the PCI scan's first line | 0.098 s | 0.104 s |
| the quick timer self-test (10 ticks at 100 Hz) | 0.098 s | 0.099 s |
| the interrupt-time self-test | 0.047 s | 0.041 s |
| the late-interrupt self-test | 0.036 s | 0.037 s |
| the interrupt-time-by-kind self-test | 0.026 s | 0.031 s |
| SMP's counting together | 0.021 s | 0.021 s |
| the loader's Ed25519 check of the kernel | 0.021 s | 0.015 s |

e1000 now starts about 20 ms after power's `DSDT loaded` (power's answer), at 1.17 s, beside the desktop's start; before, at 1.31 s with everything else.

## What is still missing

- **The PCI scan's 0.1 s** stays the biggest gap after OVMF: 8192 slot probes, two VM exits each, on QEMU's `pc` (no MCFG, so no ECAM). As K259's row says (MaK-WSL, 2026-12-23), it waits on init taking devices as they come.
- **The quick self-tests' ~0.2 s** (timer, late interrupts, interrupt time, by kind) are their content - ticks counted at 100 Hz - which is the user's choice; none of it is overhead to cut.
- From `boot done` to the desktop is now ~90 ms: init's probe of each virtio disk one after the other for the boot disk (~20 ms, blk started and stopped twice before the services), then ~25 programs starting at once on 4 CPUs. The display's first line comes ~60 ms after its launch (its back buffer and first full compose, while the others start); not looked into further here.
- Power still answers routes after its C- and P-state reads (~30 ms after the DSDT is loaded); off the path to the desktop, so left.
- A real PC's time (K259's step 6).

## Testing note

TheKernel's PCI bridge lookup (PIN_AT_ROOT, PCI_PATH) changed; init and power did not. To check: `make quickboot64-test`, `make prt64-test`, `make e1000-64-test`, `make power64-test`, `make boot64-test`. To measure: `make boot-timeline BOOT_TIMELINE_ARGS="--boot-from virtio"`, or after `make iso64` and quick-iso64's image (`make boot-timeline` makes it), `python3 tools/boot-timeline.py build/boot-timeline/quick.iso --disk build/boot-timeline.disk --runs 3 --uefi --boot-from virtio`: the desktop at about 1.15 s and the shell at about 1.16 s, about 0.1 s after `boot done`; `[init] started:` now comes before power's `DSDT loaded`, and init's `start times` line ends with `end@` within a few ms of the last launch (was ~200 ms after).
