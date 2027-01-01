# The kernel's log over the network on AArch64 (netdebug-aarch64-1: K225)

*Journal entry #1398 · MaK-WSL/devices, 2026-12-17, the night list's item 9. On `full-1218` (939df9ff0, TheKernel c7a82d2). K225's row had "Left: the boot's first lines, other cards, AArch64, a real PC".*

## Why

netdebug-1 (entry 837) and netdebug-2 (838) send the kernel's log, its last words and gdb's packets over a network card the kernel keeps for itself. They work on a PC only: `netcons.rs` was compiled for x86_64 alone. Boards and servers with AArch64 CPUs often have no serial port a person can reach, but they have a PCI Express network card. TheTaaJ's AArch64 port has had a PCI Express bus since K167, with the e1000 driver working on it, so only the kernel's own path was missing.

## What changed (TheKernel)

- **`netcons` is compiled for AArch64 too.** So are its five call sites: the log's three writers and the last words in `console.rs`, and the tick's `poll` in `interrupts.rs`. The screen's last words (`lastwords.rs`) stay x86's.
- **AArch64's `kernel_main` starts it** where a PC's does: after the clock (the card's waits need it) and the SMMU's tables (its DMA), before the PCI functions are handed to init. The command line is the tree's `/chosen/bootargs`.
- **`devices::keep`** is compiled for AArch64. It was x86-only only because it came before the port. Its `size_bars` already places a BAR no firmware placed, in the bridge's windows, and gives the CPU's address for it, as for any driver. That is what QEMU virt's `-kernel` boots need.
- **A bus that does not see the caches is refused.** The card's rings are ordinary cached memory (`phys_to_virt` of frames). On a bridge without `dma-coherent` (K206), the card would read stale descriptors from memory while the CPU's writes sat in its cache. The kernel says `[netdebug] ADDRESS 82540EM: the PCI bus does not see the caches (no dma-coherent) - not used` and leaves the card to init, whose driver maps its DMA memory uncached (K206). Mapping the rings uncached on such a bus would also work. It is left for when a board needs it: no machine TheTaaJ boots on has such a bus with an Intel card, and the refusal is said, not silent.
- **`Cargo.toml`:** the `e1000` crate for AArch64 too.
- **`aarch64-netdebug-test.sh`** (new). Two boots of QEMU virt, each with `-append netdebug=10.0.2.15,10.0.2.2:PORT`, an e1000 on the PCI bus on QEMU's user network, and init's disk and network card as virtio-mmio devices:
  1. QEMU's own tree. The kernel keeps the card (`[netdebug] ... 82540EM kept by the kernel`, `[pci] ...: kept by the kernel`). No `[e1000]` driver line appears. The network service gets its address on the virtio card. Every kernel line after the card's own, in the serial log, is also in what `tools/netdebug.py` received (netdebug-test.sh's comparison, at least 20 lines).
  2. The tree without the bridge's `dma-coherent` (`dtb-without.py`, as net-test.sh's NONCOHERENT). The kernel refuses the card with the line above, keeps no PCI function, the network service still gets its address, and the host receives nothing.

## What changed (TheTaaJ)

- **Makefile:** `aarch64-netdebug-test`, in the phony list and in test64's parts after `aarch64-net-test`.
- **Chapter 18**, section 10: "Over the network instead of a serial port (K225)". The chapter had nothing on netdebug-1 or -2; it now covers all three, and its map says where the log and gdb go.
- K225's row; the who-does-what row; this entry.

## How I checked it

- **Builds:** the kernel checks for x86_64 and AArch64 with no warning. The check was run with empty stand-ins for the embedded programs in this scratch worktree, so the whole crate was type-checked and did not stop at the first `include_bytes!`.
- **Origin searched first:** no branch had netdebug on AArch64 (`git log --all --grep netdebug`, and `-S "mod netcons"`).

**Boot tests** (f583412a8, TheKernel a932630; this machine, under the test lock):
- `aarch64-netdebug-test` passed in 117 s. In the first boot, the card says `[netdebug] 00:01.0 82540EM kept by the kernel, 52:54:00:12:34:56 at 10.0.2.15: the log goes to 10.0.2.2:41968 too (UDP)`, and the host's listener has the same lines as the serial log. The second boot's tree has no `dma-coherent`, and its kernel leaves the card alone: `[netdebug] 00:01.0 82540EM: the PCI bus does not see the caches (no dma-coherent) - not used`.
- `netdebug64-test` passed in 66 s: the PC's netdebug is unchanged.
- `aarch64-net-test` passed in 41 s: with no `netdebug=` the e1000 is still init's and the network's.

## Bugs

None found by review or by the tests above.

## What is still missing

- **AArch64's gdb stub.** It has none, over serial or network. It is a port of `arch/x86_64/gdb.rs`: AArch64's registers in gdb's order, the page-table walk for memory, `BRK` for breakpoints, and single steps through MDSCR_EL1.SS. That is its own item.
- A stopping AArch64 kernel's last words over the card are wired, through the same `console.rs` path as a PC's, but not boot-tested: AArch64 has no `fault-ud` kernel like the PC test's.
- Other cards (Realtek, the I219's PCH steps, virtio); the boot's first lines (before the card is up); a real board.

## Testing note

`aarch64-netdebug-test` boots twice. If the first fails with "the kernel did not take the card", look at the `[netdebug]` line in `build/aarch64/netdebug.log.boot`. "does not see the caches" there means QEMU's tree lost the bridge's `dma-coherent`. "No Intel gigabit card" means the e1000 is not on the bus. If the host received nothing, look at `build/aarch64/netdebug.log.boot.host.err`, and check that QEMU's user network still makes 10.0.2.2 the host. The second boot's tree is QEMU's own, dumped with `-machine dumpdtb`. If QEMU's memory or CPUs ever differ from the boot's (aarch64-boot.sh's defaults), the dump must follow.
