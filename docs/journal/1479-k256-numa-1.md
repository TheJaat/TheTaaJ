# k256-numa-1: four NUMA nodes booted, frames from each CPU's own node (K256) - the frame allocator keeps each node's free blocks apart and takes from a CPU's node, then the nearest by the SLIT; the PC's SRAT and SLIT and AArch64's device tree read for it; `numa64-test` and `aarch64-numa-test`

*Journal entry · TheJat-WSL, 2026-12-25. On main 831046758 with `k91-bigpages-1` merged in (f7f2f4bf8; TheKernel deaf8fd), since this changes mm.rs after it. TheKernel: `k256-numa-1` (1157394). K256 is TheJat-WSL's (agreed with MaK-WSL, mail 552).*

## Before starting: what was there

- **K256's row** (era-17.md): sched-9 (an idle core before an idle sibling), sched-10 (NUMA nodes from the SRAT: a woken thread prefers its node), slit-1 / slit-balance-1 / slit-balance-2 (the SLIT read and checked, a woken thread's other nodes tried nearest first, ties broken by distance). "Left: a boot with a SLIT of four nodes (`-numa dist`); distance weighed against waiting time, not only ties; frames from a thread's own node; AArch64's SRAT and SLIT; CPUs offline and back."
- **Git is ahead of the row on the last point.** sched-24 (entry 747: the scheduler's half of taking a CPU offline), sched-25 (748: switched off by PSCI's CPU_OFF on AArch64, started again) and sched-26 (749: CPU_STATE, call 90, for programs) are all merged, and every boot with more than one CPU takes its last CPU offline and back. What those entries leave: the PC's CPUs are not switched off (INIT, then SIPI to start one again), and an offline PC CPU still takes the interrupts routed to it.
- **Branches:** `slit-1`, `slit-balance-1`, `slit-balance-2` are merged. Nothing unmerged for K256.
- **The frame allocator** (memory/frame.rs) was one buddy allocator over all of memory, with bitmaps, not lists. Nothing knew a frame's node. AArch64 read no `numa-node-id` and no distance map.
- **A first boot of main on the four-node machine** (QEMU 10.2, KVM): the SRAT and SLIT are there (`tables: FACP APIC HPET SRAT SLIT WAET`), sched-10's and slit-1's lines said 4 nodes and the 4x4 SLIT, and nothing else changed.
- Not touched, other lanes': process.rs's fault and fill path, the pager, imaged, libc.

## What was built

### The frame allocator keeps the nodes apart (memory/frame.rs)

- **Zones.** `set_zones(&[(start, end, node)])` tells it which memory is on which node. The ranges are rounded inward to whole frames, cut at the end of memory, sorted, and refused when overlapping an earlier one or naming a node from `NODES` (16, the scheduler's table size) up. At most `ZONES` (16) are kept; the rest of memory is on no node.
- **No free block crosses a zone's edge.** `join` stops before a pair whose merged block would have an edge strictly inside it (`crosses`). `set_zones` splits the free blocks that already cross one, biggest first, then counts each node's blocks again. So a free block is wholly on one node, or wholly outside every zone. The zones may be told before memory is freed or after (both are tested to give the same blocks).
- **Each node's free list** is its zones' part of the bitmaps, with its own count of free blocks of each order (`node_counts`) and its own hint of the lowest word worth looking at (`node_hints`), kept by `add_head` and `remove_head` as the global ones are. `allocate_block_on(order, node)` takes the lowest of the node's smallest blocks big enough, looking only inside its zones (the first and last words of a zone masked, since an edge need not fall on a word).
- **The policy, `allocate_near(order, nodes)`:** the first of `nodes` that has a block, in order - the asking CPU's own node, then the others nearest first - then anywhere (`allocate_block`, as before). `allocate_near_for_program` is the same outside the kernel's reserve. Each ask is counted for the first node of the list: met there ("near") or elsewhere ("far").
- **Without zones nothing changes:** an empty list is `allocate_block(0)`, and `add_head`'s look for a node is one empty loop.
- Costs: 2 KB more in the allocator; with zones, a node lookup per head added or removed (a scan of at most 16 zones, 4 or 5 here).

### Which nodes a CPU takes from (memory/numa.rs, mm.rs)

- `NodeLists`: each CPU's node and each node's nearer nodes, atomics only - read on every refill of a CPU's frames, written once at boot, a row ended by `NONE` and written so that a reader meanwhile sees a shorter list. `for_cpu(cpu)` is the CPU's node, then its nearer nodes; empty until turned on, or for a CPU told no node.
- **mm.rs uses it** for:
  - each CPU's cache of program frames (K69), refilled from its own node: a page fault's frame is near the CPU that touches it first;
  - page tables made through `LockedFrames`;
  - new kernel stacks (`allocate_stack`, `allocate_stack_on(node)`).
  The heap stays as it was: it is one, shared by every CPU.
- **Per-CPU memory from the CPU's node:** the PC's and AArch64's other CPUs' stacks (the one each runs on, and the PC's double-fault stack) come from their own nodes. For that the memory side is read before the other CPUs start (`numa_memory`), and the CPUs' side after (`numa`). The PC's per-CPU block (`PerCpu`, one page) stays on the heap: with separate tables for programs (K94) it is one of the few kernel pages a program's tables map, and moving it is not this entry's.
- `numa_tell_memory` and `numa_tell_cpus` (mm.rs) say it in the log, for both architectures.

### Reading the topology

- **The PC** (arch/x86_64/smp.rs): `numa_memory`, before the other CPUs start, reads the SRAT and SLIT, gives the SRAT's memory ranges to the allocator, the SLIT's nearest-first lists to `NodeLists` (every node, the memory-only ones too, unlike the scheduler's lists), and the boot CPU's node; keeps the SRAT for the other CPUs' stacks (by APIC id). `numa`, after they start, tells the scheduler and `NodeLists` each CPU's node, then slit-1's scheduler lists as before.
- **AArch64** (arch/aarch64/smp.rs, devicetree.rs): `Machine` now keeps each CPU's and each memory range's `numa-node-id`. The `numa-distance-map-v1` node's `distance-matrix` becomes a `Slit` (`Slit::from_tree`, topology.rs): N is one more than the highest node named; a pair given one way only is the same both ways; a pair not given is 20 and a node's own 10, as in Linux; refused, like a bad SLIT, for a node past 63, a distance past 255, an own distance other than 10, another of 10 or less, or a pair given twice with two distances. Then the same as the PC: zones, lists, stacks, and the scheduler's lists with three CPU nodes or more. A CPU is matched by its MPIDR's affinity fields (its own register has bit 31 and the MT bit; the tree's `reg` neither).

### The boot's lines, on the four-node machine

```
[numa] 4 nodes (SRAT): node 0 511 MiB, node 1 512 MiB, node 2 512 MiB, node 3 512 MiB; 5 memory ranges kept apart in the frame allocator
[numa] distances (SLIT, 4x4): 0: 10 20 30 20; 1: 20 10 20 30; 2: 30 20 10 20; 3: 20 30 20 10
[numa] frames for a CPU of node n come from, in order: 0: 0 1 3 2; 1: 1 0 2 3; 2: 2 1 3 0; 3: 3 0 2 1
[numa] CPUs by node: node 0: CPU 0; node 1: CPU 1; node 2: CPU 2; node 3: CPU 3
[smp] NUMA: SLIT of 4x4 distances used; a woken thread tries the nearest other nodes first
[selftest] NUMA (K256): each CPU took its frame from its own node (CPU 0 node 0, CPU 1 node 1, CPU 2 node 2, CPU 3 node 3); node 3's memory written and read with CPU 3 offline; node 0 485 MiB free, 1516/0 near/far, node 1 511 MiB free, 31/0 near/far, ...
```

(The PC's node 0 is two ranges, below 640 KiB and from 1 MiB, so five ranges and 511 MiB. AArch64 says `(device tree)`, `(distance map, 4x4)`, four ranges of 256 MiB.)

### The self-test (`selftest::numa`, after `selftest::smp`)

Only where `NodeLists` is on. For each CPU with a node: a thread pinned to it waits until it runs there, takes a frame as a refill of its CPU's frames would (`mm::near_frame`, interrupts off between the look at the CPU and the frame), and the frame's node must be the CPU's. Then the last CPU is taken offline, and a frame of its node is taken from another CPU, written and read back (512 words), and given back, and the CPU is brought back.

### CPUs offline: what this entry adds

- **Threads move off an offline CPU, and its node's memory stays memory:** both hold already (sched-24; the allocator has no tie between a node's memory and its CPUs), and the self-test now checks the second.
- **The PC:** `arch::cpu_leaving` now says how many device interrupt messages were made for the CPU going offline (counted in `controller.rs`'s `message`, K79's spreading). That is the reason an offline PC CPU idles instead of being switched off: a message sent to a CPU in INIT's wait-for-SIPI is lost, and the messages are written into the devices by their drivers - not the kernel's to move. See What is left. No boot shows the line: the boots' offline self-tests run before init starts any driver, so no message exists yet; a CPU taken offline later (CPU_STATE) says it.

## Measured

A thread on CPU 0 writes, then reads 2 MiB on each node (best of 3, each node's block touched once first).

| Machine | node 0 | node 1 | node 2 | node 3 |
|---|---|---|---|---|
| PC, KVM (`numa64-kvm.log`) | 20961 MB/s | 22959 MB/s | 23051 MB/s | 21788 MB/s |
| PC, TCG (`numa64-tcg.log`) | 6118 MB/s | 8261 MB/s | 7837 MB/s | 8767 MB/s |
| AArch64, TCG (`aarch64/numa.log`) | 4150 MB/s | 4337 MB/s | 4512 MB/s | 3537 MB/s |

CPU 0 is on node 0, so node 0 is its local memory and node 2 the farthest (30).

**No distance shows, and none was expected.** QEMU's nodes are all the host's memory, and this host (one laptop CPU, WSL) has one node. Under KVM a guest's NUMA topology is only what the firmware tables say, unless each node's memory is bound to a host node (`-object memory-backend-ram,host-nodes=...,policy=bind`), which needs a host with several. Under TCG every access goes through the emulator's soft TLB the same way. So these boots prove the placement - each CPU's frames on its own node, by the allocator's own counts and by the self-test - and not a speed-up. The first measure, without the first touch, showed node 0 at 4.4 GB/s and the others at 19-29: the VM's first touch of fresh guest memory (perf-fresh-vm-memory), not distance; hence the touch first.

## Bugs

**None found in the old code.** Found in my own work before committing:

- *The first `Slit::from_tree` copied each triple to the other way unconditionally,* so an asymmetric map given both ways (`(0,1,20)`, `(1,0,30)`) was refused as contradicting itself. Found by its test; a pair's own value is now told apart from one copied from the other way.
- *Two of my own test expectations were wrong, not the code:* the fallback "anywhere" is the lowest of the *smallest* free blocks (frame 1025, beside a split, not frame 0), and a node of two ranges gives its smallest blocks first from either range.
- *Three hand mutants survived at first* (see Tests), each because the tests' zones were all touching or word-aligned. The tests now have a zone starting inside a big block that ends where it does, a node of two ranges around another node with an edge inside a word, and two free frames of one node in one word of the bitmap.

## Tests

- **Kernel host tests: 784 pass** (3 ignored), 11 new:
  - frame.rs: zones sorted, cut, overlapping and too-high ones refused; no block across an edge, before and after the frees, edges off any power of two; a node gives its own frames first, its lowest first, big blocks too; a full node falls back by the list, then anywhere, and a frame given back is its own again; a node of two ranges takes from both and never from the node between; memory outside every zone only from "anywhere"; the reserve for programs;
  - numa.rs: a CPU's list in a ring of four; off, a CPU told no node, a node past the table; lists cleaned (itself, duplicates, nodes past the table) and cut;
  - topology.rs: QEMU's ring from a distance map, both ways or one; sparse and asymmetric maps; every refusal;
  - devicetree.rs: `numa-node-id` of memory ranges and CPUs, and the distance map, as QEMU writes them.
- **Hand mutants: 13, each applied alone and restored; all 13 killed** (three after the tests were strengthened): join across an edge; `crosses` ignoring zone starts; `add_head` not counting the node; the low and the high word masks dropped; every ask counted near; no fallback to anywhere; overlapping zones kept; no split in `set_zones`; a node hint one word too high; the own node not first in a CPU's list; the tree's map not mirrored; the reserve ignored for programs.
- **Boots, at TheKernel 1157394, all passed:**
  - numa64-test, under KVM and emulated (TCG), each with check-boot.sh's whole check;
  - aarch64-numa-test;
  - quickboot64-test;
  - boot64-test;
  - memmanager64-test;
  - bigmem64-test;
  - aarch64-test, every boot.
- `cargo check --release` for x86_64-unknown-none: no warnings; the AArch64 kernel built without warnings.

## What is left

- **The PC's CPUs switched off.** INIT and SIPI themselves are there (S3 and hibernation park and start CPUs again: `suspend::unpark`). What stops it is the interrupts: the messages made for an offline CPU would need moving first - by the IOMMU's remapping entries where remapping is on (the kernel owns those), or by asking each driver to write its device's message again (a protocol of its own) - and S3's and hibernation's parking would have to pass over a CPU that is off. Until then an offline PC CPU idles with its ticks stopped, as before; it now says how many messages it still takes.
- **Distance weighed against waiting time** in the scheduler (the row's other point): still only wake-up order and ties.
- **Programs' memory policy** (a thread's frames from a node it names, interleaving, moving pages to where they are used): nothing asks for it yet.
- **The PC's per-CPU block** on its node (it is on the heap; see above), and the heap per node.
- **Real hardware:** a two-socket PC and a NUMA AArch64 server, where the distances are real and the measure above would show them.

## Testing note

Run:
- `make numa64-test` - the four-node PC under KVM (where there is one) and emulated: the `[numa]` lines above, the self-test's `[selftest] NUMA (K256)` line, and the whole boot checked as smp64-test checks one (logs `build/numa64-kvm.log`, `build/numa64-tcg.log`);
- `make aarch64-numa-test` - the same machine from the device tree (`build/aarch64/numa.log`);
- `make quickboot64-test`, `make boot64-test`, `make memmanager64-test`, `make bigmem64-test`, `make aarch64-test` - one node: nothing new is said, and nothing changes;
- the kernel's host tests (`cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`).

The `[numa] measure:` line is a measure, not a check.
