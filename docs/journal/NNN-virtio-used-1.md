# virtio queues: what the device gives back, checked (virtio-used-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. From `main` (c0a3b1f37). TheKernel: unchanged.*

## Merge order

From main, alone: it can go in at any time. **`vsound-2`** (vsound-1 with this branch merged in) makes vsound call `check_queue` too, so it goes in after both. Order: virtio-used-1 whenever it's ready; sound-8, vsound-1, then vsound-2.

## Why

I found it while writing `vsound`'s transport (vsound-1), where the coordinator's condition is that everything the device says is untrusted. `Queue::take_used`, which every virtio driver uses (`blk`, `nic`, `hid`, `gpu`, and `vsound` to come), trusted the used ring, and the device writes that ring.

The coordinator called it a security bug: a malicious or buggy device, or a hostile hypervisor, could corrupt the driver's memory. It's fixed here, on its own branch from main, before vsound's program.

## What changed

**`virtio/src/lib.rs`, `Queue`:**

- **A driver-private `Shadow`,** as Linux keeps (`desc_state`, `desc_extra`):
  - per descriptor: the free list's and the chain's links, the buffer's physical address and length, and whether the device writes it;
  - per chain, by its head: its descriptor count, and whether it's with the device.
  - It holds up to `QUEUE_MAX` = 1024 descriptors. Every driver's queue area is at most 32 KiB (`Layout::legacy(1024).total`), so no queue is bigger, and a construction asserts it.
  - About 16 KiB per queue, in the driver's own memory. Programs' stacks are 8 MiB by default.
- **`submit`** builds each chain from the private free list. It writes the descriptor table for the device and never reads it back.
- **`take_used`:** only two values come from the device, and both are checked.
  - **The id** must be below the size (all 32 bits, not cast to u16 first) and the head of a chain that's with the device. Otherwise the entry is skipped and counted. That covers an id out of range, one never given, a non-head descriptor, and the same id twice.
  - **The length** is at most what the chain lets the device write (the sum of its writable buffers). A larger one is cut to that and counted. A chain the device may only read gives 0.
  - **The used index** more than a ring ahead of what was taken breaks the queue (`broken()`): nothing more is taken from it, as Linux's BAD_RING does. So a lying index can't make the driver loop for ever.
  - **Freeing** walks the shadow chain for exactly its count. The K164 cache syncs for a non-coherent device use the shadow's addresses too, where they used to read them from the descriptor table.
  - `lies()` gives the count. API: `Queue::new`, `modern`, `submit`, `take_used` and `free` are unchanged, so no driver changes.

**The drivers** (step 2, the coordinator's follow-up): a queue that is broken will never give anything back again, so a driver must not wait on it for ever.

- `taaj::device::check_queue(program, queue name, queue)` is called after each driver takes from a queue:
  - `blk`: in `finished` when nothing came, and in the one-request wait loop;
  - `nic`: after taking received frames and sent buffers;
  - `hid`: after taking events;
  - `gpu`: in the command wait loop.
- **The first lie** is logged once per driver: `[blk] the device gave back on its request queue what it was not given, or said it wrote more than it could: passed over (said once)`.
- **A broken queue** is logged, `[nic] the device broke its receive queue (its used index ran more than a ring ahead): ending, to be started afresh`, and the driver exits with code 9 (`QUEUE_BROKEN`).
  - init restarts a driver that ends, with fresh copies of the same handles, and the driver's start resets the device (status 0) before it builds new queues.
  - init gives up after its restart limit (5 in 30 s), so a device that keeps breaking doesn't loop for ever.

## How I checked it

`cd virtio && cargo test`: 31 pass, 5 of them new. The 26 that were there pass unchanged, including the simulated disk's.

- **`an_id_outside_the_ring_or_not_with_the_device_is_skipped_and_counted`:**
  - ids 8, 0xFFFF and `0x1_0000 | a` (which the old `as u16` cast made `a`);
  - a's second descriptor; a free descriptor never given;
  - then a true one, which is taken.
  - Five lies, and the free count is exact.
  - The same id twice: the second is skipped, and the free count never passes the size.
- **`a_length_over_what_the_chain_lets_the_device_write_is_cut_to_it`:** 1 000 000 is cut to 513, 2 to 1, and a read-only chain's 16 to 0.
- **`a_device_that_rewrites_the_descriptor_table_cannot_change_what_is_freed`:** 50 rounds. After each request the device overwrites every descriptor: addresses `u64::MAX`, lengths `u32::MAX`, all flags, random links. Freeing is unaffected and the free count is back to 8.
- **`a_used_index_more_than_a_ring_ahead_breaks_the_queue`:** an index of 9 on a queue of 8 breaks it, and a true entry after that isn't taken.
- **`random_used_rings_never_free_what_is_not_with_the_device`:** 40 000 steps for each size (2, 8, 64), mixing requests given, used entries written at random, the used index moved by the device, and entries taken.
  - Every id taken was a chain with the device and taken once, and its length was at most what it could write.
  - The descriptors not free are exactly those of the chains with the device.
  - A broken queue is set up afresh and the run goes on. Over 1000 true entries taken and over 1000 lies for each size, so the run reaches both.
  - My first version broke the small queues within 14 and 53 steps and tested little. I measured that before trusting it; the restart fixed it.
- **`blk`, `nic`, `hid`, `gpu`** build for x86_64 with no warnings, with the checks. Nothing on the host can break a real device's queue, so the exit-and-restart path will first be seen in a boot. No test boots a lying device yet; that would need a patched QEMU.
- **Boot tests:** for the night (every virtio boot: `boot64-test`, the AArch64 tests with their virtio-mmio disks, cards and inputs).

## Bugs

- **`take_used` trusted the device's used ring** (older than this work).
  - **Evidence:**
    - `let (id, length) = (self.read32(entry) as u16, ...)` took the id from the ring, cut to 16 bits, unchecked.
    - The free walk then read `flags` and `next` from `id * 16` in the descriptor table, which the device can write.
    - `read16`, `write16` and `read32` have no bounds of their own.
  - **What a device could do:**
    - an id at or above the size: the driver reads and writes past the queue's memory;
    - a rewritten `next`: an endless walk, or one past the table;
    - an id given back twice: the free list corrupted and the free count above the size, so two requests get the same descriptors;
    - a used length larger than the buffer: believed by every reader.
  - **Cause:** the queue kept its free list and chains in the descriptor table, shared with the device, and read them back.
  - **Fix:** the driver-private shadow, and the two checks above.
  - **Proof:** the five tests above, against the new code. They weren't run against the old code: they use `lies()` and `broken()`, which it doesn't have. What the old code would do is read from its source above, not measured.

## Testing note

Two new log lines, both seen only with a device that lies: `[<driver>] the device gave back on its <queue> queue what it was not given ... (said once)`, and `[<driver>] the device broke its <queue> queue ...: ending, to be started afresh` (exit code 9, then init's restart). A normal boot shows neither; if a night log has one, the device or the hypervisor lied.
