# The modern virtio network card on its pin (nic-pin-1, K14 step 7)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `k14-power-route-12` (TheTaaJ d4e356fb2), with `k79-nic-msix-1` (d958bcbbe) merged into it first (6a5ad071e), because both change `nic.rs`. TheKernel: branch `nic-pin-1` (fe17f78), on the merge of the two kernels (61bde7c).*

**TheJat-WSL's files, with their yes:** `user/src/bin/nic.rs` is the network lane's. TheJat-WSL asked for this change (mailbox 30, answering 168): "claim [MSIX, WIRED] on main_bar, map the ISR on the pin and read it before each look at the rings, 'not ours' on a shared pin = nothing to do, ISR unmappable = stay polled and log why". `user/src/nic_service.rs` is not changed.

## Why

K14 put PCI devices without MSI on the pins the firmware's `_PRT` names. The legacy virtio-blk and the e1000 came first, then the modern virtio-blk (`blk-pin-1`) and the GPU (`gpu-pin-1`, `gpu-pin-2`). A modern virtio network card without MSI-X was still polled: its driver claimed only MSI-X. Its ISR, the byte whose read lets the pin down, is a structure of its own that the driver never mapped.

## What changed

- **`virtio::modern::Wiring` and `Structures::wiring(line, msix, bar, bar_size)`.** blk and gpu each make this choice inline; this is the same choice, in one host-tested function. It gives one of:
  - `Msix`;
  - `Pin(offset)`: the ISR's place, as its capability says (`isr_at`);
  - `Unreadable(why)`: a pin was given, but the ISR is in another BAR, empty, or past the mapping's end;
  - `Polled`: no line.
- **`nic.rs`:**
  - A modern card is claimed on `main_bar()`, the BAR the common, notify and device structures share, with `[MSIX, WIRED]`. It was `one_bar()` with MSI-X only.
  - `start_modern_on_pci` asks for `wiring`. `Unreadable` logs `[nic] not on its pin: <why> - polled`, closes the line, and polls.
  - On a pin, the queues are given no MSI-X vectors, and no second entry is asked for. K79's transmit entry is MSI-X only.
  - `Registers::Modern` gains `isr`. `interrupt_seen` reads it; nic_service calls that after each wake, before it looks at the rings, so a frame arriving after the look raises the pin again. Its cause is not needed:
    - "not ours" (0, another device on a shared pin) means nothing to do, and the look finds nothing;
    - a queue's work is found by the look;
    - a configuration change is the link's status, which `link` reads when asked.
  - The legacy path's second entry is also tied to MSI-X (`info.msix`). It claims only MSI-X, so nothing changes there.
  - The log line says `its pin's interrupts (wired)`.
- **init:** nothing new. A card with no MSI is already held as the card driver's service until power answers (`k14-prt-2`). A modern-only virtio-net (1af4:1041) is already `nic` in `devices`' table.
- **`prt-test.sh`:** the second boot adds a modern-only virtio-net (`disable-legacy=on,vectors=0`) in slot 5 behind the bridge. Its INTA# leaves the bridge as INTB#. The test checks:
  - init's route line for it;
  - nic's "modern interface ... its pin's interrupts (wired)";
  - a DHCP address over it.
- **The `k79-nic-msix-1` merge:** `e1000.rs` as devices.md L says: the 82574L claims `[MSIX, MSI, WIRED]`, the others `[MSI, WIRED]`. The who-does-what rows kept both sides. No stray markers.

## How I checked it

- virtio's host tests: 29 pass, the new `a_line_is_msix_a_readable_pin_or_let_go_and_polled` among them. It covers QEMU's layout, a BAR mapped too short, an ISR in another BAR, and MSI-X ignoring all of it. `the_isr_says_queue_config_or_not_ours_on_a_shared_pin` (gpu-pin-1) still holds.
- e1000's host tests: 20 pass.
- `nic` builds for x86_64 and AArch64; `e1000` and `init` build.
- The kernel `cargo check --release` is clean. `prt-test.sh` passes `sh -n`.
- Boot tests: for the night (`prt64-test`).

## Bugs

None found in this step.

One thing to know, not a bug: nic_service answers the line (`interrupt_wait`) before nic reads the ISR. On a level-triggered pin, the line can then fire once more before the read lowers it. That costs one extra wake, whose ISR read says "not ours" and whose look finds nothing. blk and gpu work the same way. Reading the ISR first would mean changing `serve_lines` in nic_service, which is TheJat-WSL's file. Not done.

## Testing note

- `prt64-test`'s second boot must show `[nic] virtio network card at ..:05.0, the modern interface: ..., its pin's interrupts (wired)` and `[net] this machine is ...`.
- `[nic] not on its pin: ... - polled` names why the ISR couldn't be read; the card then works polled.
- If DHCP fails while nic says it is on its pin, look for a pin that stays up, in the kernel's line statistics. That would mean the ISR read did not happen.
