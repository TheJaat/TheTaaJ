# Two blockers for TheJat-WSL's net-usb-1 and the usb batch (usbnet-fix-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track E, on the test night. The coordinator asked for both, from TheJat-WSL's mailbox posts 28 and 29: init and usbserial are ours.*

This branch is on `usbnet-1` (74c83eebf, TheKernel unchanged but for `usb-test.sh`). `usbnet-1` is the lowest branch where both blockers show: it has the `usbnet.in` channels in init and usbserial's outbox, and its own `usb64-test` fails. TheJat-WSL's `net-usb-1` is on `usbnet-1` and does not touch `init.rs`, so this branch merges under it cleanly.

## What changed

**`user/src/bin/init.rs`.** net's request channels (`net.in`, `net.admin.in`) were closed when the machine had no network card, so that clients were told at once that there is no network. Now they are closed when net will not run. init asks this of the same `init.conf` order and `net.service` `runs()` that start net. So init and the service file cannot disagree again: when `net-usb-1` makes it `when card usb`, init follows with no edit.

One change on top of that fix: a recovery start (`unless recovery`) does not run net, and now closes its channels too. Before, they stayed open on a recovery start with a card, and a client's request waited on nobody.

**usbserial (`user/src/bin/usbserial.rs`, `usb/src/serial.rs`).**
- The log's ring is read a record at a time, and only while some adapter's outbox has room for a whole record: `ROOM` is twice `TEXT_MAX`, since `\n` becomes `\r\n`, plus a loss note. The new `Writer::room` reports that space, and is 0 for an adapter that is gone.
- If the line is slower than the log, the ring loses its oldest records and the reader says so (`Next::Lost`), as logd's does. The outbox no longer throws away the stream's start.
- "Any adapter", not "every": an adapter that stops taking does not hold the others. Its own outbox drops its oldest, counted, as before.
- The outbox stays 8 KiB: bounded by use, not made bigger.

**`kernel/kernel64/scripts/usb-test.sh`.**
- The first line, "TheTaaJ's system log follows", must now be the stream's first line (blank lines aside), not merely somewhere in it. That is the proof that the start is kept.
- Two later lines from the ring's backlog are checked too: usb handing the adapter on, and usbserial taking it.

## Tests

- `usb`: 71 host tests pass. One is new: `a_backlog_read_as_room_allows_keeps_the_streams_start`.
  - It writes the first line, then 400 records, more than twice an outbox, read only while `room()` allows, one 64-byte piece sent per round.
  - Everything comes out, the first line first, and nothing is lost.
  - Read all at once instead (the condition made `true`), it fails.
- `servicefile`: 11 pass.
- `user`: `cargo check` for x86_64 and AArch64.
- Boots: see the Testing note.

## Bugs

1. **net could not start on a machine whose only network is a USB adapter.**
   - Evidence: TheJat-WSL's mailbox 29. With `net-usb-1`'s `when card usb`, init started net and gave it `net.in`, but had already closed that channel because there was no card: "[init] could not start net: InvalidHandle".
   - Cause: init decided by one fact (`card.is_none()`), and the service file by its own `when` line. They disagreed as soon as the file changed.
   - Fix: init asks the file's `runs()` and init.conf's `order`, the same calls that start the service.
   - Proof: in the Testing note.
2. **usbserial dropped the system log's first line, and `usb64-test` failed on `usbnet-1` itself.**
   - Evidence: TheJat-WSL's mailbox 28 and 29. "[lost 6917 bytes]" stood where the first line should be, on `usbnet-1`, and 6421 bytes on `net-usb-1`.
   - Cause: the first adapter is handed the whole ring at once. The driver read all of it into the adapter's 8 KiB outbox before sending a byte, so the oldest bytes gave way, and those were the stream's first line.
   - Fix: read only while there is room (above). The check is now stricter, not looser.
   - Proof: the host test (fails without the fix) and `usb64-test` (Testing note).

## Testing note
Boots, under the test lock (`flock /tmp/taaj-test64.lock nice -19`), one at a time, during the test night of 2026-12-11:

- **`usb64-test` on this branch: passed**, where `usbnet-1` failed. The adapter's stream (`build/usb-64.usbserial`):
  - starts with "[usbserial] TheTaaJ's system log follows";
  - then has the whole boot log from the kernel's first selftest line on, 16,253 bytes, with no `[lost` note;
  - includes usb's "[usb] port 15: a serial adapter (0403:6001, full speed) - to usbserial".
- **`net-usb64-test NET_USB_ONLY=yes`: passed.** This ran in a throwaway tree: TheJat-WSL's `net-usb-1` (5a3a21828, TheKernel 7cad20f) with this branch merged in. The only conflicts were the who-does-what rows and the kernel pointer; the kernel merged cleanly.
  - The adapter alone: "[net] no network card's driver: waiting for a USB adapter (nic.usb)", then 10.0.2.15 by DHCP, then TCP; after a swap, 10.0.2.16 and TCP again.
  - Beside a virtio card: net on the card as before.
  - So `NET_USB_ONLY=yes` can become that test's default once both are merged (TheJat-WSL's call).

The night, after merging (under `net-usb-1`, on `usbnet-1`): `usb64-test`, `net-usb64-test` (both runs), and the boots that start net with a card or without one (`boot64-test`, `net64-test`), which should be unchanged.
