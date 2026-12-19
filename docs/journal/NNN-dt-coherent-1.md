# dt-coherent-1: a device's DMA coherence as the devicetree reads it - from the device's node or a bus above it (K206's rest)

*MaK-WSL/devices, 2026-12-18. On `main` (63ee58680); the kernel at TheKernel's 23a7965.*

## Why

K206 (entry 346, part 4, `dma-noncoherent`) maps a device's DMA memory uncached when the device tree does not call it coherent. Its "What is still missing" said:

> The tree's `dma-coherent` is read on the device's own node (or the PCI bridge's). The devicetree specification lets a parent bus say it for all its children; QEMU's virt machine has it on the root node as well. A board that says it only on a parent is now treated as not coherent: slower, never wrong.

A board whose device tree writes `dma-coherent` once on its `soc` bus (as many do) had every device's DMA memory uncached: correct, but every descriptor and buffer access slower than it needs to be. And a tree that writes `dma-noncoherent` on a bus (the property the specification added for buses under a coherent parent) was not read at all.

## What changed

### The kernel (TheKernel, `kernel64/src/devicetree.rs`)

- `Tree::dma_coherent(node) -> Option<bool>`: the nearest of the node itself and the nodes above it that says `dma-coherent` (true) or `dma-noncoherent` (false); None if none on the way says either. This is the specification's rule and Linux's `of_dma_is_coherent` (which walks up from the device and looks for `dma-coherent` first; a node that says both counts as coherent, as there).
- How: one walk from the root to the node, keeping for each depth what the nearest node above said. Nodes come in order, each after its parent, so the entry one depth up is always the node's own parent's answer. No parent pointers are needed in the flattened tree. A node deeper than `DEPTH_MAX` (16) is not met by the walk; then its own properties are all there is to go by.
- `Node::own_dma_coherent`: what one node says alone.
- The two places that decide coherence use it: each `virtio,mmio` slot and the PCI host bridge (for every PCI device). Not said anywhere: not coherent, as before (the safe default: synced and uncached, never stale).
- The cost: one walk of the tree per virtio slot (32 at most) and one for the bridge, at boot only.

### The tests' trees (TheKernel, `kernel64/scripts/`)

QEMU's `virt` writes `dma-coherent` on the root as well as on each device and the bridge. With the kernel now taking a bus's word for its children, a tree with only the device's (or bridge's) `dma-coherent` taken away would still make the device coherent, and the three non-coherent tests would test nothing (and fail their checks for the "does not see the caches" lines). So:

- `dtb-without.py` takes several `NODE PROPERTY` pairs, and `/` for the root (whose name is empty). Each pair must still name exactly one property.
- `aarch64-test.sh` (the `disk-noncoherent` boot, K164), `aarch64-pci-test.sh` and `net-test.sh` (`NONCOHERENT=1`, K206's `aarch64-noncoherent-test`) leave out the root's `dma-coherent` too: `... pcie@10000000 dma-coherent / dma-coherent`. The other devices keep their own `dma-coherent`, so they stay coherent, as before.
- These are the non-coherent lines MaK-WSL wrote for K164 and K206; nothing else in those scripts changed.

### RISC-V and LoongArch

RISC-V's QEMU `virt` writes `dma-coherent` only on `/soc/pci` and fw-cfg, not on the root or `/soc`, so nothing changes there (checked with `dumpdtb`). RISC-V's `dma_sync` is a fence either way. LoongArch boots by UEFI and ACPI, not this code.

## Bugs

None found in this step.

## Tests

- **Kernel host tests:** 663 pass, 3 ignored (`cargo test --lib --target x86_64-unknown-linux-gnu`), 2 of them new:
  - `dma_coherence_is_the_nearest_node_that_says_it`: the node's own word; its parent's; two levels up; a nearer bus's `dma-noncoherent` beating a coherent one further up; the node's own beating its parent's; none on the way giving None; a sibling's word not inherited.
  - `the_roots_dma_coherent_covers_the_devices`: as QEMU writes it (on the root only, for these two), a virtio slot and the PCI bridge are coherent; without the root's, not.
  - Mutation: ignoring the nodes above (`or(above)` made to give nothing) fails both; restored.
- **`cargo check`:** x86_64-unknown-none, aarch64-unknown-none and loongarch64-unknown-none-softfloat: 0 errors, 0 warnings. riscv64 not checked here: this fresh tree has no `build/c-riscv64/ctls` (an `include_bytes!` of a built program); the changed code is shared and compiled on the others.
- **`dtb-without.py`** on QEMU's own aarch64 `virt` tree (`dumpdtb`): `pcie@10000000 dma-coherent / dma-coherent` leaves only fw-cfg's and the virtio devices' own `dma-coherent`; the one-pair form as before; a missing property and an odd number of arguments refused.

## What is still missing

- A bus's `dma-ranges` (where DMA addresses differ from the CPU's) is still not read: devices are assumed to see memory at the CPU's addresses, as QEMU's do.
- K206's other two leftovers stand: only the rings uncached with the data buffers synced (faster, when a board needs it and it can be measured); K164's syncs on virtio's uncached memory kept until measured.

## The goals

Correct on every board the specification describes, never stale, and no slower than it must be: a board that says once, on its bus, that its devices see the caches gets cached DMA memory for all of them.

## Testing note

- **Host tests:** `kernel64-test`'s kernel host tests (the 2 new ones above). No Makefile change.
- **`aarch64-noncoherent-test`** (`aarch64-pci-test.sh` and `net-test.sh` with `NONCOHERENT=1`): must pass as before, with its "devices do NOT see the caches: their DMA memory uncached" and "[dma] ... mapped uncached (K206)" lines - now from a tree without the root's `dma-coherent` as well as the bridge's.
- **`aarch64-test`**: its `disk-noncoherent` boot must still log "[blk] its DMA does not see the caches: memory synced around every request (K164)"; every other boot (QEMU's tree as written: coherent on the root and on each device) unchanged.
- `aarch64-pci-test` (coherent, the bridge's "device memory coherent with the caches") unchanged.
