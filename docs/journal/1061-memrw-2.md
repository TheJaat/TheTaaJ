# K281: the other services' per-request mappings (memrw-2)

## Why

K281's row, as memrw-1 left it: "**A disk request without mapping the client's window** ... Left: the doorbell (virtio's event index, once fs sends several at once - J78); **other services that map lent objects per request**". memrw-1 measured the cost on a disk write: the driver mapped fs's whole 128 KiB window, copied 4.8 KB and unmapped it, and the unmap flushed 32 pages (9.6 µs, six times the copy). `MEMORY_READ`/`MEMORY_WRITE` (calls 95, 96) copy with no mapping. This step looks at every other place a service maps a memory object for one request only to copy from it or into it. (The doorbell part is doorbell-1 and doorbell-2, branches of their own.)

## What changed

- **`taaj::memory_read_or_map` and `taaj::memory_write_or_map`** (user/src/lib.rs): the copy call, or - for an object it does not take (a paged one, a device's: WrongType) - map, copy, unmap, as before. They check the object's size before mapping, and give the call's or the map's error otherwise. block_service's own fallback (memrw-1) was this, written twice. It now calls them, with the same BAD_REQUEST on any error.
- **The display's drag** (`dragged`): the dragged text (at most `CLIPBOARD_MAX`, 64 KiB) was mapped twice per drag, once to check it and once to label it. Now it is copied: one MEMORY_READ each time.
- **The terminal's paste** (`paste`): the paste's text was mapped, sent as keys and unmapped. Now it is copied, at most `CLIPBOARD_MAX` bytes (what the display gives; the clamp keeps the copy within one call).
- **A window's copy, drag and paste** (user/src/window.rs):
  - `copy` and `drag` made a fresh object, mapped it and wrote the text. Now they write it with one MEMORY_WRITE, before the seal for a drag.
  - `pasted` mapped the pasted object to read it. Now it copies it.

## Every place a service maps an object, looked at

| Service | What it maps | Per request or kept | Size | Changed? Why |
|---|---|---|---|---|
| block_service (blk, ahci, nvme, sdhci, usbstorage's disk) | the client's lent window | per request | up to 128 KiB | memrw-1 already copies; now through the shared helpers |
| display `dragged` | a drag's text | per drag (twice) | ≤ 64 KiB | **yes**: copied |
| display `open`/`resized`/`restore_windows` | a window's pixels | kept for the window's life | the window | no: drawn from on every frame |
| display `set_wallpaper`/`restore_wallpaper` | the wallpaper | kept while it is the wallpaper | the screen | no: drawn from |
| display `main` | the screen's frame buffer | kept | the screen | no |
| term `paste` | a paste's text | per paste | ≤ 64 KiB | **yes**: copied |
| window.rs `copy`, `drag` | a fresh object for the text | per copy/drag | ≤ 64 KiB | **yes**: written |
| window.rs `pasted` | the pasted text | per paste | ≤ 64 KiB | **yes**: copied |
| window.rs `wallpaper` | a fresh object for the pixels | once per change | MBs | no: past `MEMORY_COPY_MAX` (128 KiB); a mapping copies it in one pass, and a wallpaper is set rarely |
| window.rs `open_with`/`resize` | the window's pixels | kept | the window | no |
| usbstorage `message` | usb's transfer buffer | kept until usb sends another | `storage::BUFFER` | no |
| usbstorage `boot_record` | the first sector's page | once per disk | 1 page | no: once |
| usb `descriptor_memory` | a device's descriptors | once per device | 1 page | no: once |
| usb `map` | registers, DMA memory | kept | | no |
| usbhid `read_descriptor` | the report descriptor | once per device | 1 page | no: once |
| imaged `sealed`/`prepare`/`images_of` | images and their files | per image build, and kept while in use | a program's size | no: whole files parsed in place; once per image |
| hibernate | the image | once | all memory | no |
| disk.rs `Window`, swap.rs | a client's own window | kept for its life | 128 KiB | no: mapped once |
| echod, echoc, race, threadcheck, maplate, bigobj, signcheck, pagecheck, viewescape | test programs | | | no: tests of mapping itself |
| **common/serve.rs** (fs, dev, proc, mnt) `read_into`, `write_from` | the client's whole object | **per request** | up to `READ_INTO_MAX` | **TheJat-WSL's (fs)**: a proposal, below |
| **files.rs** `write_through_memory` | a fresh object for the data | per file write | the write's size | **fs's client, TheJat-WSL's lane**: a proposal, below |
| files.rs `read_through_window` | its own window | kept for one file read's loop | up to `READ_INTO_MAX` | no: mapped once per read, used for all its requests |
| net.rs, nic.rs, nic_service.rs, logd, tpmd, init | | | | TheJat-WSL's: not looked at in detail; nic_service maps each lent buffer once per client |

**Proposals for TheJat-WSL (their files, not changed here):**
1. **fs's `read_into`/`write_from`** (common/serve.rs) map the client's whole object for every READ_INTO and WRITE_FROM, the same pattern memrw-1 measured: a small read into a large window pays the whole window's unmap. `memory_read_or_map`/`memory_write_or_map` work there once the store's `serve_into`/`serve_from` can read and write in pieces up to `MEMORY_COPY_MAX`, or take a bounce buffer. This is probably the largest gain of the lot, because every file read and write goes through it.
2. **files.rs `write_through_memory`**: fills a fresh object through a mapping. For data up to `MEMORY_COPY_MAX`, a `memory_write` saves the map and the unmap's flush.

## Bugs

- **`Window::pasted` returned bytes it never copied.** When the map failed it still returned `&out[..n]`, the caller's buffer as it was: old bytes as a paste. Evidence: reading the code for this step. Cause: the length was worked out before the copy and not cut when the copy failed. Fix: an empty paste when nothing was copied. Proof: by reading; no host test can map memory.

## Tests

- clippy (release, x86-64) on display, term, blk, nvme and ahci: 38 warnings before and 38 after, none in the changed lines.
- `cargo check --release --target aarch64-unknown-none` on display, term and blk: no errors.
- No host test: the changed code is system calls. The calls themselves are proven by echoc's part 10b (memrw-1).

## What is still missing

- The two proposals above (TheJat-WSL's).
- No measurement: a paste or a drag happens at the user's pace, so the gain is per event, not per second. The point is the pattern, one way for every service: copy what one request needs, map only what is kept.

## The goals

Faster than Linux where it counts (no page-table work and TLB flushes for a copy), and one way to do a thing across services.

## Testing note

- Boots: smp64 (echoc), blk and the disk tests that cover block_service (ahci64, nvme64, usb64's usbstorage, fstools64), and desktop64 / the clipboard and drag checks (term's paste, the display's drag: K120, K233's tests), aarch64-test.
- Host: none new.
