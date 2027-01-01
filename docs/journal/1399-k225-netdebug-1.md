# The boot's first lines, other cards and AArch64 over the network (k225-netdebug-1: K225)

*Journal entry #1399 · MaK-WSL, 2026-12-25. On `main` 831046758 (TheKernel e5ffca9). K225 claimed by MaK-WSL (mail 560). K225's row had "Left: the boot's first lines, other cards, AArch64's gdb stub, a real PC".*

## Why

netdebug-1 (entry 837) and netdebug-2 (838) send the kernel's log, its last words and gdb's packets over a network card the kernel keeps for itself, for a machine with no serial port. Three gaps were left:

- **The boot's first lines.** The card starts well into the boot: after the memory manager, the clock and the IOMMU's tables. Everything said before that was only on the serial port - the kernel's first line, the loader's word on the machine, the memory map, the self-tests. On a machine debugged over the network that is the part nobody could see.
- **One kind of card.** Only Intel's 8254x and the 82574L. QEMU's other cards, the virtio card every cloud and hypervisor offers, and old Realtek cards were left to init.
- **AArch64.** netdebug-aarch64-1 (2026-12-17) built it, tested, but it was never merged. m4-all-1's journal (entry 1206) left out "branches from 2026-12-15 to 12-18 that are in no tip ... superseded or abandoned, not M4" - a sweep by date, not a judgement of the branch. Nothing replaced it: `git log --all --grep netdebug` shows no later AArch64 work, and main's `netcons` was still x86-only. So it is taken in here as it was (its three TheTaaJ commits and its TheKernel commit, cherry-picked), not redone.

## Searched first

- `git log --all -i --grep='K225\|netdebug'` in both repositories: netdebug-1, netdebug-2, netdebug-aarch64-1, m4-all-1's netdebug-test fix (lost pieces said), k135-bios-1's (the kernel's move), symbols-256k-1. Nothing on early lines or other cards.
- `grep -rn '| K225 |' docs/items`: era-22's row only.
- The three journals (837, 838, NNN-netdebug-aarch64-1) and entry 1206.
- QEMU's cards: `qemu-system-x86_64 -device help` offers `e1000e` (82574L), `rtl8139`, `virtio-net-pci` (and `-transitional`, `-non-transitional`).
- The `virtio` crate already has the queues, the legacy registers and the modern start (`virtio::modern::start`), host-tested, used by init's driver (`user/src/bin/nic.rs`). No RTL8139 driver exists anywhere in the tree (`rtl8168` is Realtek's gigabit family, which QEMU does not emulate).

## What changed (TheKernel)

- **netdebug-aarch64-1 taken in** (cherry-picked as f17a008, its one conflict in `console.rs` resolved: the two writers K280 added since, `Held` and `Ringed`, are compiled for AArch64 as well).
- **`kernel64::netdebug::early`** (new, host-tested): `Early<HEAD, TAIL>`, the boot's log before the card. The first HEAD bytes are kept as they came, then a ring of the last TAIL bytes. When the ring goes round, the bytes in between are lost, and `render` says so in their place with one line, `[netdebug] N bytes of the boot's first lines lost here: ...`. The lines on either side of the gap are kept whole or not at all, and a cut line's bytes are counted in N. Every line `render` gives starts with `[late] `. The kernel's sizes are 16 KiB and 48 KiB. A PC's boot says about 5 KiB before the card is up, AArch64's about 4 KiB.
- **`Link::late`**: the closed ring, given as the link is made. `flush` - the host's first answer - sends it first, in full datagrams, then the backlog. It is taken, so it is sent once.
- **`netcons`**:
  - `EARLY`, a static `IrqLock<Boot>` in the kernel's zeroed data. `log` keeps each piece there until the card is up: there is no allocator for the first lines.
  - `start` closes it either way. With no card it lets the lines go. With one, under EARLY's lock, it swaps the ring into a heap copy (`zeroed_boot`: 64 KiB made zeroed on the heap, not on the 64 KiB boot stack), closes it, gives it to the link, sets `ON` and then `EARLY_CLOSED`. A piece said at that moment, on another CPU or in an interrupt, waits for the lock, finds the ring closed, and goes the live way. It is never in both, and never in neither.
  - The card's own line is said after that, so it is the host's first live line, after the late ones.
  - AArch64's boot with no interrupt controller (no card can start) calls `start(None)` to close the ring.
- **Cards behind a trait** (`Wire`: `receive`, `send`, `transmit_full`), in the order of kind Intel, Realtek, virtio, then bus order. Intel's first: a machine with a real card and a virtual one keeps the real one, and the tests give the kernel an e1000 and init a virtio card.
  - Intel: the `e1000` crate as before. The 82574L - QEMU's `e1000e` - was in its list already and is now boot-tested.
  - **`netcons/rtl8139.rs`** (new): the RTL8139, its registers in BAR 1 (memory, so the same on AArch64). It has an 8 KiB receive ring with WRAP, so each frame lies whole in memory, and four transmit buffers taken in turn. Its DMA addresses are 32 bits: memory above 4 GiB is refused, said. A receive header that makes no sense (a length outside 64-1518, or no ROK) restarts the receiver, as Realtek's programming guide says.
  - **`netcons/vnet.rs`** (new): a virtio card with one receive and one transmit queue, `virtio::Queue`, 8 receive buffers and 32 transmit buffers (bug 3). It is modern if the card has the capabilities (`virtio::modern::structures`, `virtio::modern::start`). Otherwise, on a PC, it is legacy over I/O ports (`virtio::legacy`). Only the MAC feature is taken (and VERSION_1), so a frame is one buffer after a fixed note: 10 bytes legacy, 12 modern. The queues ask for no interrupts, and the pin is off.
- **`give`**: a frame waits up to 1 ms for room on the card when it has none. When the host answers, the late lines and the backlog go out at once - 50 datagrams and more - and an RTL8139 has 4 buffers, the virtio card 8. QEMU's e1000 sends a frame as it is given, which is why netdebug-1 never needed this.
- **`devices::keep`** returns every BAR, not BAR 0's memory alone. It turns I/O decoding on too, for the legacy virtio card's ports.
- `arch::port` is exported on x86_64, for those ports. `Cargo.toml`: the `virtio` crate for x86_64 too. It was AArch64's and RISC-V's only, as a PC's kernel needed none of it (K75). It is still only for this card: the devices are still the drivers'.
- **Scripts:**
  - `netdebug-early.py` (new): the check both tests share.
  - `netdebug-test.sh`: boot 1 runs it, and `cards` mode (new) gives one short boot per card.
  - `aarch64-netdebug-test.sh`: boot 1 runs it, and a third boot (new) keeps a virtio card on the PCI bus.

## What changed (TheTaaJ)

- netdebug-aarch64-1's three commits (its Makefile target and test64 part, its journal NNN-netdebug-aarch64-1, chapter 18's section). Its who-does-what row conflicted with today's table and was left out: this entry's row covers it.
- **Makefile:** `netdebug-cards64-test`, in the phony list and in test64's parts after `netdebug64-test`.
- **`tools/netdebug.py`**: its help says what `[late] ` lines are, and its last line counts them.
- **Chapter 18**: the other cards, the `Wire` trait and the boot's first lines; the tests.
- `docs/tier1-tests.md`: netdebug is on AArch64 now.
- K225's row; who-does-what; this entry.

## Bugs

Four, each fixed on this branch:
- 1 was caught by reading the diff before any boot.
- 2 and 3 were found by the card boots.
- 4 was found by the AArch64 boots: netdebug-aarch64-1's own test, stale against main.

### 1. The card's line went out as a late line

- **Evidence:** reading the diff before building. The first version printed `[netdebug] ... kept by the kernel` inside `start_card`, before the ring was closed. That line would have been kept in the ring and sent as `[late] [netdebug] ...`. `netdebug-test.sh` looks for it unmarked (`^\[netdebug\] .* kept by the kernel`), and its comparison counts from it.
- **Cause:** the line was moved with the card's start into the new function, but it belongs after the switch.
- **Fix:** `start_card` returns what the line needs (`Kept`), and `start` says it once `ON` is set and the ring is closed.
- **Proof:** `netdebug-early.py`'s check 4 (the card's line came live, after every late line) passes in every boot below.

### 2. The card boots looked for a CD of their own name

- **Evidence:** the first `netdebug-cards64-test`:
  - `FAIL: e1000e: the kernel did not take the 82574L ()`, with no serial log at all;
  - `e1000e.qemu`: `Could not open 'build/netdebug64-cards/e1000e.iso'`.
- **Cause:** `run NAME` boots `$OUT/NAME.iso`. The three boots before had an ISO each (`iso boot`, `iso ud`, `iso gdb`), but the four card boots share one CD (`iso boot`) under four names.
- **Fix:** `run` boots `${ISO:-$name}.iso`, and `card` gives `ISO=boot`.
- **Proof:** the second run, below.

### 3. The virtio cards lost pieces of the log once the host was known

- **Evidence:** the second `netdebug-cards64-test` passed: every card kept, every line of the boot's start on the host. But the two virtio boots said they had lost bytes, and the e1000e and RTL8139 boots said nothing:
  - modern: `[netdebug] not sent: 0 pieces in all while another CPU was sending, 10 bytes ...`, rising to 135, then 156 bytes;
  - legacy: `1 pieces ..., 209 bytes in all with the backlog or the card's ring full`.
- **Cause:** the card's transmit ring was full for longer than `give`'s 1 ms.
  - The log is many small datagrams, a piece of `kprintln!` each, in bursts.
  - QEMU's e1000, e1000e and RTL8139 send a frame as its register is written, so their rings never fill.
  - QEMU's virtio card is kicked, and its own thread sends the frames and gives the buffers back later. On this host, loaded with 16 or more queued boots of other sessions, a burst of more than 8 outran it.
  - The backlog cannot have been the cause: 32 KiB, and the host answered within a second.
- **Fix:** 32 transmit buffers for the virtio card, not 8 (`TRANSMIT_BUFFERS`; 64 KiB more DMA memory). The ring has 256 entries, so the queue has room. The loss is still said and counted as before, if a burst ever outruns 32 too.
- **Proof:** the next `netdebug-cards64-test` (TheKernel 1495e24): neither virtio boot, nor any other, said `not sent`. Every line of the boot's start arrived, as before (83 late lines each, 41 kernel lines compared). One run, on the same loaded host.

### 4. netdebug-aarch64-1's non-coherent boot no longer made the bus non-coherent

- **Evidence:** the first `aarch64-netdebug-test`. Its first boot passed: the e1000 was kept, and 58 late lines arrived, 50 kernel lines compared. Its second boot failed with `FAIL: noncoherent: the kernel did not refuse the card on a bus that does not see the caches`. Its log says `[pci] PCI Express: ... device memory coherent with the caches`, then `[netdebug] 00:01.0 82540EM kept by the kernel`.
- **Cause:**
  - netdebug-aarch64-1 (2026-12-17) made its non-coherent tree by taking out the bridge's `dma-coherent` alone.
  - dt-coherent-1 (TheKernel 23a7965, K206's rest) came after it and reads coherence as the devicetree specification does: from the nearest node that says, up to the root. QEMU writes `dma-coherent` on the root too.
  - dt-coherent-1 changed the three non-coherent trees it knew (aarch64-test's disk, aarch64-pci-test.sh, net-test.sh's `NONCOHERENT`) to leave out the root's as well. This script was on an unmerged branch, so it was not changed.
  - Taken in as it was, its tree was still coherent, and the kernel rightly kept the card.
- **Fix:** `aarch64-netdebug-test.sh` takes out both, `pcie@10000000 dma-coherent / dma-coherent`, as net-test.sh does.
- **Proof:** the next `aarch64-netdebug-test` passed (TheKernel f79ac79). Its second boot says `[netdebug] 00:01.0 82540EM: the PCI bus does not see the caches (no dma-coherent) - not used`, and the host received nothing.

## Tests

**Host:**
- `cargo test --lib` in kernel64: 778 passed, 3 ignored. That includes 10 new tests: 7 in `netdebug::early::tests` and 3 in `netdebug::tests` (the late lines go first, marked, once; they fill whole datagrams; an empty ring sends nothing). abi's tests: 103 passed.
- **Hand mutations**, each caught by at least one test, then undone:
  - M1: the ring's start off by one;
  - M2: overwritten bytes not counted;
  - M3: a cut line's bytes not counted;
  - M4: a closed ring still keeping;
  - M5: the mark put mid-line;
  - M6: the head's cut line sent;
  - M8: the late lines never sent;
  - M9: the last partial datagram dropped;
  - M10: the tail's cut line sent;
  - M12: the late lines kept after sending and sent at every answer of the host.
- `netdebug-early.py` against made-up logs: it passes the good one, and catches a missing line, a line sent twice, a line not marked, a line out of order, and a boot whose first line is not the kernel's.
- **Builds:** the x86_64 kernel (and its `fault-ud` and `gdb-stub` builds) and the AArch64 kernel, `cargo check --release`, no warnings.

**Boots** (this machine, KVM for x86_64, one at a time under the test lock):

Each passed, the last run of each on TheKernel f79ac79 (the AArch64 tests) or 1495e24 (the PC's):

- **`netdebug-cards64-test`** (new), 4 boots of about 4 s each under KVM. Each card kept, the host's first line `[late] Hello from TheTaaJ!`, then 81-83 late lines with every one of the boot's 41 kernel lines before the card, and the card's own line live:
  - e1000e: `[netdebug] 00:02.0 82574L kept by the kernel, ...`;
  - rtl8139: `RTL8139`;
  - virtio-net-pci: `virtio-net (modern)`;
  - virtio-net-pci with disable-modern=on: `virtio-net (legacy)`.
  The first run failed on bug 2, the second passed with the losses of bug 3, and the third passed with none.
- **`netdebug64-test`**, its three boots: the log (83 late lines, 41 kernel lines of the start compared, then 249 after the card's line), a CPU exception's last words, and gdb over the card (registers, stack, memory, a breakpoint, detach).
- **`aarch64-netdebug-test`**, three boots of about 10 s each:
  - the e1000: 58 late lines, 50 kernel lines of the start compared, then 196 after;
  - the non-coherent tree: the card left alone;
  - virtio-net-pci kept as `virtio-net (modern)`: 58 late lines, 50 compared, and init's network on its virtio-mmio card.
  The first run failed on bug 4.
- **`boot64-test`** (and `smp64-test`, its order-only prerequisite: 20, 2 and 1 CPUs) passed.
- **`aarch64-test`** passed on its second run. The first failed in 2 of its ~40 parallel boots, on a host loaded with 16-22 waiting boots of other sessions:
  - `unnamed`: `[selftest] serial: 82 bytes[selftest] console: a line of 72 bytes, written polled as a panic writes`. The console self-test's polled line went into the middle of the serial self-test's line, so its pattern did not match. This is the race netdebug-2's bug 1 describes.
  - `reserved-high`: `KERNEL PANIC: ... 5 ticks were counted in 37 ms: more than the 4 periods that passed`, in `selftest_interrupts`.

  Neither is the early ring as far as I can tell. `selftest_interrupts` runs after `netcons::start` has closed the ring, and the panic is a timer count under load. The serial line is split by a polled write that goes straight to the port, which the ring does not touch. Both boots passed in the rerun, with all others. I did not run more rounds to rule out a rare effect, so this is only one rerun.

## What is still missing

- AArch64's gdb stub (none over any wire), as netdebug-aarch64-1 said.
- A virtio card on virtio-mmio (QEMU virt's own places): the kernel keeps only PCI cards. On virt a virtio card on the PCI bus works (boot 3 above).
- Realtek's gigabit cards (`rtl8168` crate) and the I219's PCH steps: what most PCs of the last ten years have. The trait makes each one file.
- A real PC.

## Testing note

- **Automated:** `make netdebug64-test` (boot 1 checks the boot's first lines), `make netdebug-cards64-test` (four short boots: e1000e, rtl8139, virtio modern, virtio legacy), `make aarch64-netdebug-test` (three boots: e1000, a bridge that is not dma-coherent, virtio-net-pci).
- If a card boot fails with "the kernel did not take the ...", the `[netdebug]` line in `build/netdebug64-cards/NAME.log.text` says why ("not used" and the reason).
- If `netdebug-early.py` fails:
  - "lost here" means the boot said more than 64 KiB before the card was up: look at what grew, or raise `early::TAIL`.
  - A missing line means a piece took a path that does not reach `netcons::log`.
- **By hand:**
  1. Boot with `netdebug=10.0.2.15,10.0.2.2:6666` and QEMU's `-netdev user,id=d -device rtl8139,netdev=d` (or `e1000e`, `virtio-net-pci`, `virtio-net-pci,disable-modern=on`).
  2. Run `tools/netdebug.py` on the host.
  3. Its first lines read `[late] Hello from TheTaaJ!` and on, then `[netdebug] ... kept by the kernel` unmarked.
