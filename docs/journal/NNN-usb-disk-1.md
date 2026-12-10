# usb-disk-1: sticks besides the system disk, served as disks of their own (K78's rest)

Branch `usb-disk-1`, on `main`. MaK-WSL/devices (Track E), 2026-12-10. Built in small pushed parts; this entry grows with them.

## Why

`usbstorage` (K78, entry 318) serves one stick: the system's disk, when init has no other. Every other stick is started and named in the log, and that is all - `mnt` cannot reach it. The plan of 2026-12-03 named it: a stick that is not the system's disk is served under `usb.disk` (`usb.disk.2`, ...), with a channel that may write and one that only reads, as `disk` and `disk.look` are.

The coordinator's conditions (2026-12-10):

1. `mnt.rs` and the file server are TheJat-WSL's: not changed here; what `mnt` needs is asked in the mailbox.
2. A stick pulled out while mounted: every outstanding and later request fails with an error - never a hang, never a crash of the file server - and its name goes away; a stick put back gets a name again. The remove path host-tested, and boot-tested at night (QEMU's `device_del`).
3. The system disk never taken by mistake: matched by an identity, not by the order sticks are found in.

## Part 1: the names, host-tested

- `usb/src/disks.rs` (new): `Names` - which stick (USB slot) holds which name. `give` hands out the lowest free name (the same one again to a stick that has one); `take_back` frees a pulled-out stick's name; `clear` frees every name (usb started again, every slot gone). `name(n)` and `look_name(n)`: `usb.disk`, `usb.disk.2`, ... and `usb.disk.look`, `usb.disk.2.look`, ... Seven names at most (usbstorage's eight places, one being the system disk's).

## Open: how a name reaches the registry

Only init registers names (registry's admin channel, `Admin::Register`), and there is no withdrawal; a client's namespace (mnt's: `install.disk`, `install.disk.2`, `install.disk.3`) is fixed when init makes it. So a stick that comes and goes needs init (a request from usbstorage, then a register or a withdrawal), the registry (a withdrawal), and mnt's namespace (`usb.disk*`). Those are not the devices lane's files; asked of the coordinator before part 2.

## How I checked it

- `cargo test` in `usb`: 38 passed, 1 new (`sticks_get_the_lowest_free_name_and_give_it_back_when_pulled_out`: the lowest free name, the same name to the same stick, a pulled-out stick's name withdrawn and the other's kept, a stick put back given the lowest free name, all seven held and an eighth refused, every name freed when usb starts again).

## Boot tests: for the night

None yet: part 1 is not called by the driver.

## Bugs

None found in part 1.

## Testing note

Host tests, done: `cargo test` in `usb`, 38 passed (1 new: the names table). Boot tests: none yet.
