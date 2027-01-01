# USB sticks moving data in the client's memory (usb-dma-1)

*Journal entry #1046 · MaK-WSL/sched (the devices lane's K80), 2026-12-18. The overnight list agreed with TheJat-WSL (mails 294, 398). On main 63ee58680.*

## Why

K80 is "DMA into a program's own memory, instead of copying through one fixed region". `iommu-2` did it for blk, nvme and ahci, and `sdhci-k80-1` did it for the SD card. Each of those drivers maps the client's memory object for its own controller (`DMA_MAP`, through the IOMMU) and gives the controller that address.

USB sticks still copied every request twice. fs's memory went into usbstorage's buffer, and from there to the stick; a read went the other way. That is up to 128 KiB copied per request, and the item row listed usb storage as left.

The other drivers' way does not fit here. usbstorage does not have the controller: `usb`, the bus driver, does, and usbstorage only asks it for bulk transfers in a buffer usb handed it. So usbstorage cannot map anything for the controller. It also must not get the controller's device handle: a class driver holds "nothing else of the controller's" (its header).

## What changed

**The protocol (`usb/src/class.rs`): three new messages from usbstorage to usb, numbered 19-21.** No branch on origin used those numbers.

- **`Lend { seq, slot, length, write }`** carries the client's memory object.
  - usb maps it for the controller (`dma_map_for`, below 4 GiB) and keeps only the mapping. The mapping holds the memory itself, as the kernel's `DmaMapping` holds an `Arc` of it.
  - It gives the object back with its `Done`, whatever the answer:
    - Ok(1): mapped;
    - Ok(0): never here - no IOMMU (`NotFound`), or a controller whose DMA does not see the caches (`device::coherent`, K164; usb could not sync memory that is not its own);
    - an error: not for this request.
  - Refused:
    - a slot that is not one of usbstorage's sticks;
    - a length of 0, past the buffer's 128 KiB (what `storage::transfer` refuses too), or past the object's end;
    - a disk read into memory lent read-only.
- **`BulkLent { seq, slot, dci, at, length }`** is `Bulk` in the mapped memory. It is checked by `lent_bulk_allowed`:
  - the stick that lent it;
  - one of its two bulk endpoints;
  - inside the lent bytes, with no wrapping;
  - an IN endpoint (the device writes the memory) only if the memory was lent writable for a disk read.
- **`Unlend { seq, slot }`** closes the mapping. The kernel flushes the IOMMU in the close, so the controller reaches the client's pages no more.

One lend is held at a time. usb drops it on a new `Lend`, on usbstorage's `Hello` (it restarted), and when the stick's slot is let go.

**`usb/src/storage.rs`:**
- `Storage::transfer_lent`: as `transfer`, with the data step in the lent memory.
- `Data::InLent` and `Data::OutLent` name that data step.
- `Transport::bulk_lent` defaults to failing, so `OnController`, the controller's own program, lends nothing.
- The CBW, the CSW and REQUEST SENSE's data still go through the buffer. A failed lent read therefore never writes sense bytes into the client's memory.

**`user/src/bin/usb.rs`:**
- The `Lend` handle is taken from the message, not closed with the rest.
- `lend`, `unlend` and the two other requests are handled in `from_class`.
- `lends_through` holds the device handle, and only if the controller is coherent. After the first `NotFound` it is None, and the log says once: "no IOMMU for the controller: sticks' requests copied through the buffer".

**`user/src/bin/usbstorage.rs`:** `block_service::Device::transfer_lent`.
1. Lend: `Bus::ask_giving` sends the handle and takes back the one the `Done` carries.
2. The command, with `transfer_lent`.
3. Unlend, before the answer.

usb's Ok(0) stops the asking (`Bus::lends`) until usb starts again.

**`user/src/block_service.rs`:**
- The unqueued `Device` trait gains `transfer_lent`, defaulting to "copy". `transfer_many` tries it after `direct()`'s way.
- Sending a handle moves it, and it comes back under a new number. So `lent` is threaded down as `&mut Handle`: `serve_one` closes the handle the driver holds afterwards, not the number that came in. Closing the old number could close an unrelated handle that took it.
- The request is checked against the disk (`refused`) once, before any direct way, instead of only before `direct()`'s.
- `serve_queued`'s `OneAtATime` lends nothing, so its handle never changes.

**`user/src/bin/usbhid.rs`:** the three messages join the requests it ignores.

## Bugs

None found in the code before this branch. Bugs avoided in this design, each checked:

- **A handle closed twice, or someone else's closed.**
  - Cause: the kernel moves a sent handle out of the sender's table. usbstorage gets it back under whatever number the receive gives. `serve_one` closed `handles[1]`, the number the request came with.
  - Fix: the number is threaded down as `&mut Handle` and the one held afterwards is closed. If the memory is lost (usb restarted mid-request, or its answer timed out), it is set to 0. The request is then answered IO_ERROR: nothing is left to copy from or into.
- **A failed send losing the client's memory.** The kernel's `send_lending` checks everything before it moves a handle (its comment: "after this point nothing fails"). So `ask_giving` returns `give` as still held when the send fails.
- **A Lend from another class driver leaking its handle in usb** (found in my second review, before any test). `main` took a Lend's handle aside whatever class sent it. `from_class` handles Lend only from usbstorage, so a Lend from usbhid, say, would have left the handle in usb's table, held by nothing and closed by no one. A class driver could fill usb's table that way. Fixed: the handle is taken aside only from usbstorage's channel; from any other it is closed with the rest.
- **A Lend that cannot be mapped after the CBW is sent.** That would leave the stick waiting for a data step that never comes. So `Lend` is its own round trip before the command starts.

- **A disk write's memory mapped writable at the IOMMU** (found by an independent review of the pushed branch, before any boot).
  - Evidence: usb's `lend` mapped the handle as it came, and DMA_MAP maps for the device to write whenever the handle holds WRITE (`kernel64/src/device.rs`, `dma_map`). So a client lending a disk write with READ and WRITE got a writable mapping, and only `Lent.writable`'s check in software kept the controller from writing it. `class::lent_bulk_allowed`'s comment said "a disk write's memory is mapped read-only", which was true only for the disk client in `disk.rs`, which lends writes READ only.
  - Cause: the guarantee rested on what the client sent.
  - Fix: in `lend`, a write whose mapping comes back writable is mapped again through a READ-only copy (`taaj::duplicate(memory, READ)`). The copy is closed at once, since the mapping holds the memory itself, and the client's own handle goes back in the `Done` with its rights unchanged. A handle without DUPLICATE is refused for that request and copied. The comment now says how it holds. The disk client's usual READ-only writes take no extra step.
  - Proof: a READ-only handle maps read-only (`dma_map`'s `write` is the handle's WRITE right), so the IOMMU now refuses the controller's writes whatever the client sent. Built for x86_64 and AArch64; usb's 130 host tests pass. The path is a system call, so its run comes with the IOMMU boot (`DISK_ON=usb`, usb-dma-2).
- **A Lend that timed out leaving the client's memory mapped** (the same review).
  - Evidence: `transfer_lent` returned IO_ERROR with `*lent = 0` after an unanswered Lend and sent no Unlend. If usb did the Lend later, the client's memory stayed pinned and mapped for the controller until the next Lend, a detach or a restart. No transfer could use it, since `BulkLent` only follows a new Lend, which unlends first.
  - Fix: after a Lend that timed out, usbstorage sends `Unlend` without waiting for its answer. usb handles a channel's messages in order, so a late Lend is closed by the Unlend behind it, and an Unlend with nothing lent changes nothing (`from_class`). The late `Done`s are closed by `ask_giving`, which passes over answers of before. It is not waited for because usb may be stuck, and the client is waiting already. The other failures lent nothing (not sent, refused, or usb restarted, which takes its mappings with it), so they send none.
  - Proof: usb's code read through for every order of Lend, Unlend and Done. Built; a boot can't time a Lend out on purpose, so this rests on the reading.

## Tests

`usb`'s host tests: 130 pass (125 before), five of them new:

- `a_disk_request_moves_its_data_in_lent_memory_and_leaves_the_buffer_alone`:
  - The sim's memory runs past the controller's own, so the "client's memory" sits at an address the driver never uses. It starts 0x3000 into a 64 KiB stretch, so 128 KiB is three TRBs.
  - 256 sectors are written from it and read back into it after zeroing, one lent data step each.
  - The buffer's data part, filled with 0xEE first, is untouched.
- `a_failed_lent_read_asks_its_reason_through_the_buffer`:
  - A read past the end comes back as the device's "illegal request".
  - Only one step was lent, and the client's memory is as it was: no sense bytes in it.
  - The stick works on, lent or not.
- `a_transport_that_cannot_lend_fails_the_request_and_the_stick_works_on`.
- `a_stick_reaches_only_the_memory_it_lent_and_fills_it_only_if_writable`: endpoint 0, another endpoint, another slot, past the end, wrapping, and IN into read-only memory are all refused.
- `a_lend_with_a_direction_that_is_not_one_is_not_a_message`. The round-trip test also carries the three messages, the second controller's slot numbers included.

Each rule was seen failing when broken:
- with `InLent` sent through the buffer, both storage tests fail;
- with `lent_bulk_allowed` ignoring writability, the class test fails.

`user`: `cargo check` of every program for x86_64, and of usb, usbstorage and usbhid for AArch64. Clippy has nothing new; its warning count for `usb` is the same before and after.

## What is still missing

- **No boot has run this.**
  - `usb64-test` has no IOMMU, so it covers only the fallback: one Lend answered Ok(0), then copies.
  - The lent path in a boot needs a stick behind VT-d: an `iommu-test.sh` variant with `DISK_ON=usb`, as `sdhci-k80-1` added `DISK_ON=sdhci`. That script is TheJat-WSL's; it is asked of them in the mail.
- **The network drivers** are K80's last part.
- **Three asks of usb per request instead of one.** That costs two IPC round trips and an IOMMU flush, against copying up to 128 KiB twice. For 4 KiB requests the two may come out even; the USB transfer itself takes far longer than either. Not measured.

## The goals

Fewer copies on the disk path, without giving a class driver anything of the controller's. usbstorage still names only its own sticks' endpoints, and only memory it was lent. The bus driver checks every transfer against what was lent: its length, and whether it may be written. The IOMMU confines the controller to that memory until the mapping closes, and it closes before the client hears back.

## Testing note

The night's tests, after this branch is merged:

- `usb64-test` and `usbtwo64-test` (no IOMMU): the sticks work as before, and the log has once per usb "[usb] no IOMMU for the controller: sticks' requests copied through the buffer" and "[usbstorage] usb cannot map clients' memory for its controller: requests copied". There should be no IO_ERROR and no "refused".
- With an IOMMU (a stick behind VT-d, once a `DISK_ON=usb` boot exists): "[block] clients' memory mapped for the device through the IOMMU (K80): no copies" from usbstorage, the disk check and files written and read back, and no refused DMA but edu's.
