# paged-hang-fix-1: trusted services refuse memory a client's own pager fills, so a client can no longer stop the file service, the display, keyd, a paste or init

*Journal entry · TheJat-WSL, 2026-12-31. On origin/main fab70a84 (its kernel dfa23ac3, bootloader 2e78afb). TheTaaJ: `user/src/lib.rs`, `user/src/bin/common/serve.rs`, `user/src/bin/display.rs`, `user/src/bin/keyd.rs`, `user/src/bin/init.rs`, `user/src/block_service.rs`, `user/src/bin/keycheck.rs`, `user/src/bin/pagedhostile.rs` (new), `user/manifests/pagedhostile.manifest` (new), `user/manifests/list.rs`, `Makefile`. TheKernel: `kernel64/scripts/paged-hostile-test.sh` (new). No kernel change.*

## Why

A security audit found a denial of service that predates this branch:
- Any program may make a memory object filled by a pager of its own (MEMORY_PAGED, no right needed).
- If it hands that object to a trusted service and never answers the page faults, the service stops the moment it touches a mapping of that memory. If the pager's end is closed instead, the service is ended by a "page lost".

The audit's list, most serious first:
1. The file service's READ_INTO and WRITE_FROM. One loop serves every client, so every file client stops.
2. The display's window pixels: open, resize, popup, and restore_windows after a restart. The last would hang again after every restart.
3. The display's drag.
4. keyd's SignMemory. Stopping keyd stops logins and mounts.
5. Paste into windows (`window.rs`) and into the terminal (`term.rs`).
6. init's build-code starts.

At the root were `taaj::memory_read_or_map` and `memory_write_or_map`. They tried MEMORY_READ or MEMORY_WRITE, and on WrongType (exactly what a paged object gets) mapped the object and touched it.

## What changed

The kernel already has every call needed:
- MEMORY_READ and MEMORY_WRITE refuse paged objects.
- MEMORY_MAP's RESIDENT refuses any object a pager fills.
- MEMORY_MAP's TRUSTED_PAGER allows only a file service's clean pager.

Nothing here changes the kernel. Per receiver:
- **The helpers (`user/src/lib.rs`):**
  - `memory_read_or_map` reads with the new `memory_read_now`: MEMORY_READ with a deadline that has already passed. Plain memory is read as before. A paged object whose pager is not a file service's is WrongType. A file service's object, or a mixed image imaged marked, gives only pages already in memory; it is never asked for a page and never waited on (TimedOut instead).
  - Its fallback for an object MEMORY_READ does not take (a device's, a composed one) maps it RESIDENT, never plain.
  - `memory_write_or_map` is MEMORY_WRITE alone. The objects MEMORY_WRITE refuses cannot be told apart from paged ones without mapping, so none is mapped.
  - New `memory_map_plain(memory, writable)`: maps first, which refuses a mixed object and touches nothing, then reads one byte with no deadline. That read is WrongType at once for every paged object and for a device's. If it fails, the mapping is removed before the error returns.
- **The file service (`serve.rs`, `Lent`):**
  - A big READ_INTO (over 128 KiB) maps with `memory_map_plain`, writable.
  - A big WRITE_FROM maps RESIDENT.
  - The small copies use the helpers.
  - Every refusal answers BadRequest (ReadOnly for a handle without WRITE, as before) and says so in the log, e.g. `[fs] a READ_INTO's 1048576 bytes could not be mapped: WrongType`.
- **The display:**
  - Window pixels at open (dialogs come this way too), resize, popup and restore_windows map RESIDENT.
  - On a refusal at restore, `give_up` drops the window and forgets its hold entry, so a restarted display never meets that memory again.
  - The drag reads through the helper. Its refusal now says "its text cannot be read, or has a control character...".
  - The wallpaper (`take_wall`, `restore_wallpaper`) maps RESIDENT too. The review found that a sealed alias of a file service's object passes the seal check, and the display would then wait on that service's disk. Every real sender sends plain sealed memory.
- **keyd:** SignMemory copies with `memory_read_now` alone, never a map.
- **Paste:** `window.rs` and `term.rs` go through the helper. A refused paste is an empty one, as an unreadable paste already was.
- **init:** carried_code maps the build-code file TRUSTED_PAGER, as imaged does. The file is plain, or an alias of a file service's clean object; anything else is "cannot be read" and the file is closed. `Trust::check` maps too, but only after sealing, and a paged object that is not clean cannot be sealed.
- **`block_service`:** only its comments changed. fs lends it plain windows.

## Not done

1. **init still reads the build-code file through a mapping.** TRUSTED_PAGER limits the wait to a file service, so a hostile client can no longer stop init. But a stalled disk still stops that start's thread (CARRY_THREADS_MAX bounds them, and the main loop never waits). A page the file service cannot give (K294) would end init. imaged reads with MEMORY_READ and a deadline for this reason (loader-safe-1); init could do the same for the ELF header and the zero tail it reads. This predates the branch and is not this audit's bug.
2. **File service objects and marked mixed images in the copy paths depend on what is in memory.** They give their bytes if every page asked for is in memory, else TimedOut. The big WRITE_FROM path (RESIDENT) always refuses them. No sender of a paste, a drag, a write or a signature hands one over. Refusing them outright would need to know an object's kind, which only the unmerged memory_info call says.
3. **Not tested by a boot:** init refusing a paged build-code file (it needs a start on `carried.build-code`), the display's restore_windows and wallpaper refusals (a paged object can no longer reach the hold, and a sealed clean alias needs a file service), and the marked-mixed path.
4. Not changed, as the audit found them safe: gpu (already probes), imaged (RESIDENT/TRUSTED_PAGER), drivers, net, audio, IME, logd, power, libc shm and spawn.

## Bugs

1. **Any program could stop the file service, the display, keyd, a paste's receiver or an init start with memory its own pager never fills** (the audit's finding, above). Fixed per receiver as in What changed.
2. **A client could deadlock the file service on itself through a mixed image imaged marked.** Found by this branch's review. MEMORY_READ with no deadline reads such an image through its pieces' pagers and waits as long as they take. If the image is a library from this same file service, a small WRITE_FROM of a page not yet in memory waits for a FILL only the same serve loop could send. keyd, the display's drag and paste would wait on the file service in the same way. Fixed by `memory_read_now` in the helper and in keyd.

## Tests

- New boot test `pagedhostile64-test` (`paged-hostile-test.sh`, `user/src/bin/pagedhostile.rs`), on x86_64, one CPU. Its paged objects are made with SWAP and no ZERO, and their pager's end is held open and never read, so a touch would wait for ever. It checks, in order:
  - The helpers refuse paged objects and still copy plain memory.
  - The file service refuses READ_INTO into a paged object (1 MiB and 8 KiB), and WRITE_FROM from one (256 KiB and 4 KiB): BadRequest, all four in 0 ticks. Then the file reads back whole and unchanged, and a big READ_INTO into plain memory works.
  - The display refuses a window, a dialog and a tool tip of paged memory. Each then opens with plain memory.
  - Alt+F8: a resize answered with paged memory is refused ("its new pixels cannot be used"). The plain answer after it is taken.
  - With the button held: a drag of paged memory is refused, then a plain drag is taken.
  - Ctrl+Shift+C answered with paged memory, then Ctrl+Shift+V into the program's own window: 0 bytes, at once.
  - The program closes its window with its pagers still open. In the terminal, `echo `, Ctrl+Shift+V, `alive`: the shell gets "echo alive".
  - Result: 25 checks, 0 failed.
- keycheck (keyring64-test): SignMemory of a paged object of its own is REFUSED, and keyd signs plain memory again after it.
- `cd servicefile && cargo test --release -q --test user_files` (capped): 9 passed. No other host test covers these files: they are no_std programs for the target.
- An independent review, given the code and the bug:
  - Round 1 found Bug 2 and the wallpaper (both fixed). Its other notes are Not done 1-3.
  - Round 2 was clean but for a stale doc comment, now fixed.
- The mutation boot and the regression boots: the Testing note.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Better: no client can stop the file service, the display, keyd, a paste's receiver or an init start with a pager of its own |
| Fast | The same calls as before for every real sender; a big READ_INTO pays a one-byte MEMORY_READ |
| Reliable | Each service refuses and goes on; the display's restart cannot loop on such memory |
| Small kernel | Nothing in the kernel |

## Testing note

This branch's final build, on TheJat-WSL, 2026-12-31 (KVM, one boot at a time), all passed:
- pagedhostile64-test (25 checks; also run again on the final tree), keyring64-test (keycheck's 169 checks, the paged SignMemory refused in 69 us);
- boot64-test, gui64-test, fstools64-test, user-keys64-test, chooser64-test, swap64-test, cwindow64-test (window resize and popups), clipboard64-test, aarch64-gui-test.

A mutation boot with the file service's old writable map put back: pagedhostile64-test failed. The file service stopped at the big READ_INTO, and the client's later requests timed out.

qt64-test was not run: Qt is not built in this tree. Qt's windows open through libc's taaj/window.h, whose memory is `memory_create`'s, as cwindow64-test's are.

For the full test: pagedhostile64-test is new in test64. A hang there (a step's key never answered, or `the file service answered them at once` failing) means a receiver touched the paged object again.
