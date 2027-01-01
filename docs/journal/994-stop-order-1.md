# stop-order-1: at a shutdown, each service is stopped before the ones whose names it uses; mnt-usb's stick written, then switched off (MaK-WSL's k16-1 ask)

*Journal entry #994 · TheJat-WSL, 2026-12-18. On k16-1 (TheTaaJ d9f0a59b7, TheKernel de6d596). TheTaaJ: servicefile/src/stop.rs, servicefile/src/lib.rs, user/src/bin/init.rs, tools/mnt-usb-test.sh. TheKernel: kernel64/scripts/usb-test.sh.*

## Why

MaK-WSL's k16-1 has the disk drivers catch SIGTERM: each writes what it holds, shuts the disk down, then ends. MaK asked for a test of a stick written and then switched off (mailbox 387). mntusb64 had no boot for it.

## What changed

- **mntusb64: a second boot.**
  - A FAT32 stick is in from the start. The test types `ls /mnt`, then `write /mnt/usb/kept.txt written-before-poweroff`, then `poweroff`.
  - On the host, the stick must pass `fsck.fat -n` and hold kept.txt.
  - QEMU writes a stick's image through at once, so a flush left out loses nothing on the host. The test therefore also requires usbstorage's own `stopping (SIGTERM): every stick flushed`.
  - It also requires that `mnt` was stopped before `usbstorage`.
- **The stop order (init, servicefile::stop).**
  - Services are still taken in the reverse of the order they started in.
  - Before each is stopped, every service still running that uses a name it serves is stopped first, and so on down the chain.
  - Nothing else moves: the registry, used by no service's file, is still stopped last.
  - A cycle is broken where it is met, so a shutdown never waits on an order that cannot be met.
  - `uses_names_of` in init reads the services' files: a `uses` line against the other's `serves` lines. It also counts usbstorage's stick names (`usb.disk`, `usb.disk.2.look` ...), which init registers for it as the sticks come (K78) and no file lists.
- **usb64's stick boot:** the order it requires is now `shell usbhid kbd fs usbstorage usb`. The shell uses names of services started after it (audio, bluetooth), so it is stopped first. Before, it was stopped after the keyboards.

## Bugs

1. **usbstorage was stopped before mnt at every poweroff with a stick mounted.**
   - init stopped services in reverse start order alone. `mnt` starts before `usbstorage`, but uses its `usb.disk` once a stick is in.
   - So usbstorage flushed the stick and ended while mnt still had its volume mounted. Whatever mnt wrote as it was stopped reached no driver.
   - The new boot's first run showed it: `[init] stopped usbstorage` 64 lines before `[init] stopped mnt`.
   - Fixed by the stop order above. The boot's check fails on the old order (it did, before the fix).

## Testing note

- servicefile host tests: `stop_order` has 6. They cover reverse order with no uses, mnt before usbstorage, a chain stopped from its far end, a cycle with the registry still last, a service using its own name, and every service exactly once with each user first.
- The new boot passed with k16-1 and also on k16-1's base (85e38ce33): the file reaches QEMU's image either way, as explained above. That is why the flush line and the order are required. The order check failed on the old init and passes on the new one.
- The round on this branch: mntusb64, power64, aarch64-power, boot64, aarch64 and hibernate64 passed. usb64 failed once on its old expected order, then passed with the order above.
