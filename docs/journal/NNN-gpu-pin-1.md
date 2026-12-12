# The virtio GPU ready for its pin, and the ISR's "not ours" (gpu-pin-1, K14)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `blk-pin-1` (TheTaaJ 86888d169). TheKernel is unchanged (blk-pin-1's 4a5f37f). Approved by the coordinator as K14's leftover: the modern gpu and nic on their pins, reusing `isr_at`, with the shared-pin "not ours" case host-tested. nic is left out: `nic.rs` is the network lane's (TheJat-WSL's), and mailbox 168 asks them.*

None of TheJat-WSL's files: gpu and `virtio::modern` are the `devices` lane's.

## Why

blk-pin-1 put a modern virtio disk without MSI-X on its pin. The modern GPU driver still asked for MSI-X only. It also turned a device away when its ISR was in another BAR from the rest, which it never needs on MSI-X.

A PCI pin is level-triggered and may be shared, so a driver on a pin has to tell its own interrupts from another device's. A virtio device says it raised the line through its ISR byte: bit 0 for a queue, bit 1 for a configuration change. 0 means "not ours".

## What changed

- **`virtio::modern::isr_cause(byte)` and `IsrCause`** (`queue`, `config`, `ours()`): the ISR byte, read. Host-tested in `the_isr_says_queue_config_or_not_ours_on_a_shared_pin`:
  - 0 is not ours;
  - 1 is the queue, 2 is the configuration, 3 is both;
  - reserved bits alone are not ours, and alongside a defined bit they are ignored.
- **gpu:**
  - It claims `[MSIX, WIRED]` on `main_bar`. Before this it asked `[MSIX]` on `one_bar`, so a device whose ISR is in another BAR is now driven too, on MSI-X or polled.
  - On the pin, `start` finds the ISR with `isr_at`, from its capability and the BAR's real size. If it can't, it logs `[gpu] not on its pin: <why> - polled`, closes the line and polls. It asks for no queue vector on the pin.
  - After each interrupt, `command` reads the ISR through `isr_cause` before it looks at the queue.
    - A 0 (another device on the shared pin) changes nothing: the look finds nothing, and the loop waits again.
    - A configuration change is logged: "the display's configuration changed (not acted on yet)".
  - The start line says "its pin's interrupts (wired)" when on the pin.

## How I checked it

- **virtio's host tests:** 28 pass, including the new one.
- **Builds:** gpu and blk build for x86_64 and AArch64 with no warnings.
- **Boot tests:** for the night: `screen64-test`'s GPU boot. That GPU has MSI-X, so it shows nothing broke there. No boot shows the GPU on its pin yet: see below.

## Bugs

1. **A mistaken `git stash pop` in this worktree (my own step, not in the code).**
   - **Evidence:** while switching to k79-nic-msix-1 to write its note, `git stash` found nothing of mine to keep. The `pop` that followed applied an old stash instead: a RISC-V change to `crypto/build.rs`, TheJat-WSL's file.
   - **Cause:** `git stash` with nothing to stash makes no entry, so the `pop` took the next one down.
   - **Fix:** that change was stashed again unchanged ("restored: old riscv crypto/build.rs stash"). Nothing was committed from it.
   - **Proof:** `git stash list`, and this branch's diff has no `crypto/`.

## What is still missing

- **The GPU is not routed yet, so on a real pin it is still polled.** init starts the GPU's driver early and synchronously, before power, because the display needs the screen. K14's held routing (`Held`) covers only the services started after power. So the kernel has no route for the GPU's pin, and its `WIRED` request gets NotFound. This branch makes the driver ready. Routing it needs init to tell the route once power answers (a route-only `Held`), and the driver to ask for `WIRED` again once it is told. That is a next step, gpu-pin-2, awaiting the coordinator's yes. Starting power before the GPU would instead change init's service order, which is TheJat-WSL's.
- **nic:** the same change, TheJat-WSL's to make or to approve (mailbox 168).

## Testing note

- `make screen64-test`: the GPU boot (`build/screen64.log.gpu`) should say `[gpu] virtio GPU at ...: a 800x600 screen, MSI-X interrupts`, as before.
- If it says `not on its pin`, the device came up without MSI-X. Look at QEMU's `virtio-gpu-pci` options.
