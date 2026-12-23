# virtio-zero-1: QEMU's "zero sized buffers are not allowed" - a disk left running by the self-test's blk - and a blk that never gives up on a broken disk

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1 (c6de8b49f, TheKernel bfb1242). TheTaaJ: `user/src/bin/blk.rs` (`Transport::status`, `Transport::reset`, `Disk::give_up_if_dead`, `Disk::request`, `main`), `user/src/device.rs` (`DEVICE_BROKEN`), `virtio/src/modern.rs` (`NEEDS_RESET`, `needs_reset`, its test), `virtio/src/lib.rs` (`Queue::submit` refuses a buffer of length 0, its test). Follows m5-boot-1's bug 11.*

## Why

aarch64-tfscrypt-test failed in the full test of M5, and before that on main (TheJat-WSL's full-1222): mkvol's FLUSH on the third disk never came back, and from then on every request to that disk hung (m5-boot-1, bug 11). QEMU's stderr for the boot said `virtio: zero sized buffers are not allowed`, and the same line was in many boots that passed (aarch64-mnt, -snapshot, -shrink, tfscrypt's other boots, hibernate64's third boot, TheTaaJ-sched's AArch64 logs since 2026-12-16). Which request carried a descriptor of length 0 was not known.

## Bugs

1. **The system disk read a ring that was no longer one: "zero sized buffers are not allowed" in most AArch64 boots.**
   - Evidence: one aarch64-tfscrypt-test boot with QEMU's virtio trace (`TAAJ_QEMU_TRACE`, a temporary hook in aarch64-boot.sh, removed; `-msg timestamp=on` puts a time on QEMU's error line). `build/aarch64/tfscrypt.log.trace`, the devices by their `vdev`: 0x…5970 the system disk (virtio-mmio, legacy), 0x…8f50 the volume (PCI 00:01.0), 0x…3f30 the third disk (PCI 00:02.0).
     - 41.698-41.710 s: the kernel self-test's blk sets the system disk up (status 0, 1, 3, the queue, 7) and reads sector 0 for blkcheck. blkcheck finds it is not the test's disk and ends; blk ends (`exited with code 0`); the self-test drops the DMA memory.
     - 41.828621: the volume's blk (init's) sets DRIVER_OK on 00:01.0.
     - 41.828749: `virtio_queue_notify vdev 0x…5970` - the **system disk** is kicked, and no `virtqueue_pop` follows (the trace names only pops that succeed).
     - 41.828766: QEMU's `virtio: zero sized buffers are not allowed`.
     - 41.828805: 00:01.0 kicked, with nothing in its ring. 41.844550: when 00:02.0 is started, 00:01.0 is kicked again, again with no request. Starting one virtio device kicks the others: QEMU kicks a device's queues when their notifiers are set up ("Kick right away to begin processing requests already in vring", `virtio_device_start_ioeventfd_impl`), and the trace shows it for devices nobody had told anything.
     - 42.002: init's blk resets the system disk (status 0) and drives it as before: QEMU's reset clears the broken mark, so the boot goes on as if nothing had happened.
   - Cause: blk ended without resetting its device. The system disk stayed running - DRIVER_OK, its queue's addresses those of the self-test's DMA memory - for the 0.3 s until init's blk reset it, while that memory was free and handed out again. A running device may look at its available ring whenever it likes; QEMU did, at the kick above, and took whatever now lay where its ring had been for a descriptor. A length of 0 is what it found that time. It could as well have found a "read" into any address and written a disk sector there.
   - Fix (`blk.rs`, `main`): blk resets the device after `serve_queued` returns, before it ends, so a device whose driver ended normally reads and writes nothing more. (A driver that is killed cannot; see Not done.)
   - Also (`virtio/src/lib.rs`, `Queue::submit`): a request with a buffer of length 0 is refused (None, nothing offered), for every virtio driver. None was found building one - every length is 16, 1, 16 or count x 512, the counts checked - so this is a guard, not this bug's fix: such a buffer would break the device for good.
   - Proof: see Tests.
2. **A broken disk hung blk for ever, and every client with it.**
   - Evidence: m5-boot-1 bug 11's mkvol boot - the FLUSH unanswered, then INFO too: `the disk driver is not answering`.
   - Cause: `Disk::request` (FLUSH and DISCARD) waited for the device's answer with no limit, and the queued transfers likewise (`serve_queued` wakes once a second while any is in flight, but `finished` only looked at the used ring). blk never read virtio's DEVICE_NEEDS_RESET, which QEMU sets on a modern device when it gives up on its queue.
   - Fix (`blk.rs`, `Disk::give_up_if_dead`): when a request has been with the device for a second (LATE) blk reads the device's status. NEEDS_RESET (a modern device), or a request older than 30 s (REQUEST_LIMIT, Linux's default; a legacy device has no such bit), and blk says why, resets the device and ends with `DEVICE_BROKEN` (10). What was in flight is failed (each client's answer channel closes: "the driver stopped"); init starts the system disk's driver afresh, and the new one starts the device over. `Disk::request` waits for the interrupt at most LATE at a time, and asks the same each time; `finished` asks it when nothing has come back. The status byte of a modern PCI disk is kept in `Transport::Notify` (`status`, inside its common structure, its length checked). `virtio::modern::needs_reset` reads the bit, and is host-tested.
   - Not changed: the status is never read while requests come back within a second, so no register read (an exit to the hypervisor) is added to a request that goes well.
   - Proof: host checks (below). A boot that breaks a disk on purpose is not written (Not done).

## Tests

- Host: `cargo check --release --bin blk` for x86-64 and `aarch64-unknown-none`, no warnings. `cargo test` in `virtio/`: 56 passed, `a_device_that_needs_a_reset_is_known_by_its_status` among them.
- aarch64-tfscrypt-test with QEMU's virtio trace, alone under the test lock, before the fix of bug 1 (with bug 2's): it failed at its first boot for another reason - init killed by a page fault five times, keeper giving up (m5-boot-1's bug 13, from the tree's base) - but its trace is bug 1's evidence above.
- The same test, traced again, with bug 1's and bug 2's fixes (and m5-boot-1's bug 13 fix for init, from the coordinator's tree, so the boots run): **passed**, all six boots, including mkvol's (`mkvol: install.disk.2: an encrypted TaajFS volume ... 3964 blocks`). No `zero sized` line in any of the six `*.qemu` files. In the trace the self-test's blk now sets the system disk's status to 0 as it ends (17:18:08.991787), before init's blk starts it (09.0955). Before the fix the line was in four of the six boots of each failing run.
- Not shown by one pass: that mkvol's hung FLUSH (m5-boot-1 bug 11) was this bug. Its run had one `zero sized` line, and no time on it to say which device it hit. The FLUSH passed here; mkvol failed in two full runs and TheJat-WSL's, and passed alone in TheJat-WSL's, so one pass is evidence, not proof. If it hangs again, blk now ends after 30 s (bug 2) and says why.
- Not run with the last change (the guard in `Queue::submit`): host test only (`virtio` 57 passed). The temporary diagnostics of the traced boots (an audit of the in-flight descriptors in `check_queue`, the trace hook in aarch64-boot.sh) are removed; no DIAG line was printed in either boot.

## Not done

- A driver that is killed (a fault, init's SIGKILL) cannot reset its device. On PCI the kernel switches bus mastering off when the driver's last handle closes (K77), and QEMU then stops the device; a virtio place in memory (virtio-mmio) has no such switch, and stays running until the next driver resets it. The kernel could reset a virtio-mmio device (STATUS = 0) when its last driver's handle closes.
- The other virtio drivers (nic, gpu, hid, vsound, vconsole, logd's console) do not reset their device when they end, and none reads NEEDS_RESET. Only blk ends normally today (the self-test's).
- A target disk's driver (install.disk.N) is started unwatched (`start_target`): when blk gives up on such a disk it stays gone until the next boot, rather than hung.
- No test breaks a disk on purpose to prove bug 2's path (a descriptor of length 0, the easy way, is now refused by `Queue::submit`; a test would need another, or a QEMU fault injection).

## The goals

Reliability: a device is never left reading memory its driver gave back, and a broken disk ends its driver, to be started afresh, instead of hanging every program that uses the disk.

## Testing note

Start: `make run-aarch64` (or any AArch64 boot), and look at QEMU's stderr.

| Type | You should see |
|---|---|
| (nothing: watch the boot) | no `virtio: zero sized buffers are not allowed` from QEMU |
| `ls /` | the system disk answers as before |

Automated: `make aarch64-tfscrypt-test` (the self-test's blk, then init's; mkvol's FLUSH on the third disk); its `*.qemu` files have no `zero sized` line.
