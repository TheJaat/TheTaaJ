# desktop-8: a display controller's screens' budget given back when freed, and a GPU driver started again on the same screen (K232)

`desktop-7` left a limit: a display controller's screens' budget (`screen_pages`, at most 32 MiB) was counted for the device's whole life and never given back, so a GPU driver started again would have run out after about eight restarts at 1280x800. Nothing actually started one again: init started the GPU's driver once and did not watch it, so a crash left the screen frozen until the next boot.

Both are fixed here: the budget is a resource the memory object holds and gives back, and init watches the GPU's driver and starts it again on the same screen.

## What changed

**The kernel (TheKernel):**
- `MemoryObject` has `on_free`: something it holds of others, given back when it goes, before its frames are freed (`hold_until_freed`).
- `device::dma_pieces` gives its screens a `ScreensGrant`, which holds the device's budget for them and the runs mapped for it in the IOMMU (`iommu::map_own`). When the object is freed - its last handle closed, its last mapping gone - the grant unmaps the runs (`iommu::unmap`, the exact inverse: the same range back to the device's window) and takes the pages off `screen_pages`. Unmapping comes first, so the device can no longer reach the frames once they are free.
- `screen_pages` is an `Arc<AtomicU64>`, shared with the grants.
- `Device::screens_selftest`, run by `devices::offer` for every display controller (PCI class 3) before init has it: a quarter of the budget asked for nine times, each freed before the next. With the budget given back every ask succeeds and nothing is counted after. Without it, the fifth ask is refused. It logs `[selftest] ADDRESS: its screens' memory, a quarter of the budget 9 times, each given back when freed`.

**init:**
- `launch_gpu` starts a driver; `start_gpu` starts the first and waits for its screen, as before.
- Then, when the screens are in pieces, it keeps a `GpuDriver`:
  - the process;
  - the device and DMA handles;
  - a copy of the screens' memory, and where its runs are (the driver now sends `pieces` + (physical, bytes)* after the framebuffer);
  - the layout;
  - the driver's channel to init;
  - **a copy of the flushes channel's receiving end**: with it, the channel outlives the driver, and the display's sending end stays good.
- The process is one more handle in init's main wait (`WATCHED_OWN` 5).
- When it ends, `restart_gpu` reads the layouts the driver told since its start (`layout` after each Ctrl+Alt+P), then starts a new driver. On its description channel the new one gets:
  - `pieces` with a copy of the memory;
  - `layout`;
  - `again` + its number.
- Give-up limit: more than 12 restarts in 10 s, and init gives up on it (it says so, and audits).
- `service restart gpu` (`serve_services`, as `init` has its own case): init kills the driver, and the watch starts it again. This is the test's way to crash it. The GPU's driver is not a service: it has no file.

**The GPU's driver:**
- Given `pieces` and `layout`, it asks the kernel for nothing. It makes the same resource in the same memory (`relayout`, whose turn-off and unref steps fail harmlessly on a freshly reset device), shows the whole of it, and logs `[gpu] started again (N): the screen as before, WxH on K output(s), in the same P pieces`.
- After each Ctrl+Alt+P it tells init the new layout (`layout_bytes`/`monitors_of`).

**Tests:** `screen-test.sh`'s GPU boot:
- runs `service restart gpu` nine times, each waited for by its number;
- requires init's and the driver's lines for each, the same 1280x800, and none of the "not started again" lines;
- then requires a line typed after the restarts to run, and the band on a screendump taken after the last;
- requires the kernel's selftest line;
- its `keys()` is key-names.py, as `gui-test.sh`'s became in `desktop-7`.

## Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the budget is given back | The memory object's own end (`on_free`), kernel side | When the driver's process ends: the display and init still hold the memory, and the device may be given it again - a budget given back while the memory lives could be spent twice |
| A driver started again | Given the same memory, runs and layout by init | New screens for it: the display draws into the old ones and would have to be told of a new framebuffer, which is a flash of black and a protocol change. The old memory could not be freed anyway while the display holds it |
| The flushes channel | init keeps a copy of its receiving end | A new channel for each driver: the display would need telling, as above |
| The test's crash | `service restart gpu` (init's kill) | A key in the display that crashes the driver (as F12 crashes the keyboard's): a key that does that on every machine is a trap. A `display crash gpu` would be in the shell, which is another track's |

## Bugs

None found in the boot test; see Testing.

## Limits

- **An init started again (K147)** takes back the screen it made (keeper), but not the driver's process. Until the next boot that driver is not watched, as before this branch.
- **A driver started again shows the layout init kept.** Only Ctrl+Alt+P changes the layout, and the driver tells init after each. A layout told after the driver's queue to init filled would be lost; the queue holds far more than a person presses.

## Testing note

- Boots (KVM, under the lock): `screen64-test`, `aarch64-screen-test`, `boot64-test`, `aarch64-test` (`tools/touched-parts.py`).
