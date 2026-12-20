# K281: a doorbell only when the disk asks for one - virtio-blk's EVENT_IDX (doorbell-1)

*Journal entry #1059 · MaK-WSL/sched, the night of 2026-12-18/19. On `main` (63ee58680). K281's row left "the doorbell": memrw-1 (entry 944) measured one disk write's ~130 µs as ~100 of QEMU's device, ~12 of mapping (taken away by memrw-1) and **10 µs for starting the device and its doorbell - one exit to QEMU per request**.*

## Why

Every request the virtio disk driver (`blk`) gives the device is followed by a write to the queue's notify register, and under KVM that write is an exit to QEMU: about 10 µs each (memrw-1's table). A device that is still taking requests off the ring does not need to be told about the next one - it will see it anyway. Virtio has said so since 0.9.5 with VIRTIO_F_EVENT_IDX (bit 29): each side writes up to which entry it wants to hear, and the other side notifies (or interrupts) only once an index passes that mark. QEMU offers it on every virtio-blk device (`event_idx=on` by default), Linux has used it for years, and the driver never asked for it. Searched before starting (`git log --all -i --grep` for doorbell, EVENT_IDX, event idx, notification suppression, shadow doorbell, dbbuf, in TheTaaJ and TheKernel): nothing built; only the ring layout already left room for the two event words.

## What changed

- **`virtio::ring`** (new module in `virtio/src/lib.rs`): `FEATURE_EVENT_IDX` (bit 29, the same for legacy and modern devices) and `need_event(event, new, old)`, the spec's `vring_need_event`: whether moving an index from `old` to `new` passed `event`, all three wrapping u16 counters (event in [old, new) exactly when `new - event - 1 < new - old`).
- **`virtio::Queue`**, opt-in (`use_event_idx`, off by default - nic, gpu, hid, vsound, vconsole and the kernel's users are unchanged):
  - `should_notify()`, called after `submit`s: without EVENT_IDX always true, as before; with it, true only if the available index passed the device's `avail_event` (the used ring's last word) since the last call. `submit` publishes the index with a full fence before this reads the word, and the device writes `avail_event` before it reads the index, so one of the two always sees the other.
  - `take_used()`, on finding nothing new: writes `used_event` (the available ring's last word) as "interrupt me at the next entry", fences, and **looks once more** - an entry the device wrote before it could see the new word was judged by the old one and may have raised no interrupt; seen on the second look, it is taken now. Without this, a request could finish with no interrupt and the driver would wait for ever.
  - `quiet(true)` with EVENT_IDX (the device ignores the flags word then): `used_event` set one behind what was taken - an event already passed, so no interrupt until the index wraps round to it (one stray interrupt in 65536, harmless) - and `take_used` stops moving it on; `quiet(false)` sets it to the next entry.
  - Both event words are synced for a device that does not see the CPUs' caches (K164), and read and written in the device's byte order (K163).
- **`blk`**: asks for EVENT_IDX on all four ways it starts a device (legacy PCI, legacy MMIO, modern MMIO, modern PCI), and turns it on in its queue only if the device accepted it; both doorbells (a slot's request, and the one-at-a-time request for flush and discard) ring only when `should_notify` says so. A line of its own after the start line (which tests match whole): `[blk] event index: a doorbell only when the disk asks for one (EVENT_IDX)`, or `[blk] no event index offered: a doorbell after every request`.

## Bugs

None found in the code by the two reviews (before and after writing it). Two mistakes in my first tests, both fixed before committing: two requests submitted as "writes" with a zeroed header, which the simulated disk reads as a read (it asserts the data buffer's direction), and three 3-descriptor requests in an 8-entry queue (only two fit). One test comment first claimed to test the narrow race (an entry written between `take_used`'s first look and its arming); one thread cannot place a write inside that call, so the comment now says what the test does check and that the second look is argued in the code, not tested.

## Tests

- `virtio`: 46 host tests, 5 new:
  - `need_event_is_the_spec_s_formula_across_the_wrap`: hand cases across 65535 -> 0, and every event within 400 of `new` for five `old`s and four steps, against the plain definition (the event is one of old..new);
  - `without_event_idx_every_submit_is_notified_and_used_event_left_alone`;
  - `with_event_idx_the_doorbell_rings_only_when_the_device_asked` (the device's `avail_event` ahead: no doorbell; passed, inside a batch too: rung);
  - `with_event_idx_taking_everything_asks_for_the_next_interrupt` (and quiet's word, and quiet left alone);
  - `with_event_idx_an_entry_given_back_meanwhile_is_still_taken`.
- Mutations, each restored: `need_event` without its `- 1` fails 2 tests; `take_used` not writing `used_event` fails 2.
- `blk`: clippy release for x86-64 (no warning on the new lines; the ones shown were there before) and `cargo check` for AArch64 (virtio-blk is AArch64's disk); `nic` still builds; the kernel (which uses the crate) checks for x86-64 and AArch64 with no error; `devices` 97 tests.
- Not booted (the night tests are TheJat-WSL's).

## What is still missing

- **NVMe's shadow doorbells** (Doorbell Buffer Config, NVMe 1.3; QEMU's nvme has it): the driver writes its doorbells to memory and touches the register only when the controller's EventIdx asks - the same idea for the PC's other disk. Next.
- **Batching**: `block_service`'s queued path starts each request with its own `start_on`; with EVENT_IDX a busy device already asks for fewer doorbells, but giving several queued requests and asking once would save more. With NVMe's step.
- **The measure**: memrw-1's A/B (`QUICK=1 make smallfiles64-test SMALLFILES_LINUX=`, KVM, two runs each side) repeated, to see how many of the 10 µs per write are gone; and a count of doorbells rung against requests, if the boot shows less than hoped.
- The network driver (`nic`, TheJat-WSL's) could take the same with one call each queue, if they want it.

## The goals

Faster than Linux where it can be (K281's measure against Linux's ~245 µs a file), with nothing given up: the device's words are still only hints - a device that never asks for a doorbell after the first is a broken device, the same as one that never answers - and the queue's checks on what the device gives back (virtio-used-1) are untouched.

## Testing note

- Host: `cd virtio && cargo test` (46), `cd devices && cargo test` (97); `blk` built for x86-64 and AArch64.
- Boots to run: blk64 (the legacy PCI disk: its start line and `[blk] event index: ...`), virtio-modern64 (modern PCI), the AArch64 boots on virtio-mmio (aarch64-test with blkcheck; aarch64-uefi), riscv64-disk-test, trimdisk64 (discard through the one-at-a-time request), fsbench64 and smallfiles64 (many requests in flight - the queued path), iommu64 (the direct path), and nvme64 (unchanged here; it shows nothing moved there).
- Measure: `QUICK=1 make smallfiles64-test SMALLFILES_LINUX=` on KVM, two runs on main and two on this branch, µs per file, as entry 944 did.
