# A closed watch let go when it is closed (watch-sweep-1)

*Journal entry #NNN · MaK-WSL's finding (mailbox 83), on branch `watch-sweep-1` from `smallfiles-3`. Written on TheJat-WSL, 2026-12-10. The file service's loop (`user/src/bin/common/serve.rs`), `fileserver`'s watch module, `watchcheck`, and TheKernel's `watch-test.sh`.*

## Why

MaK-WSL found it while giving the shell a watch on `/bin` (`shell-13`). A watch's client closing its channel did not end the watch in the file service: the service kept its end of the channel and its entry in the hold (`watch.KEY`, K146). That lasted until a change the watch would hear of made a send fail, or until the list was full (`WATCHES_MAX`, 16) and a new watch swept it. On a quiet directory, that can be never. A closed watch kept a channel alive, and a test that counts channels (boot64's two `ps`) counted one more. MaK-WSL worked around it on `shell-13` (`SH1_KEYS`): after the shell's watch closed, one more change in `/bin`, to make the service notice.

## What it is

- **Each watch's channel wakes the service when its client closes it.**
  - It is bound to the service's port, as an open file's channel is, under its own kind of key (`WATCH` and the watch's key).
  - On that wake the service asks `closed(channel)`. If the client has gone, the watch goes at once: its binding, its channel, its hold entry.
  - If the client has not gone (it sent something, which a watch never asks for: taken and dropped), the channel is bound again.
- **The list moved into `fileserver`** (`watch::Watchers`), so that it can be tested on the host:
  - adding a watch;
  - a wake;
  - the sweep, still made before refusing a new watch for want of room;
  - telling a change, and the overflow;
  - all over a small trait, `WatchChannels` (closed, send, bind, let go), which the service implements with the system calls, its port and its hold, and the tests with pretend channels.
- **Watches taken back after a restart** (K146) are bound the same way.
- **`watchcheck quiet`:** a watch on a quiet directory, `/wquiet`, made and closed, with nothing changed after it.
- **`watch64-test`** runs `ps`, the quiet watch, `ps`, the quiet watch, `ps`, and requires the second and third channel counts to be the same.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How the service learns of a close | The watch's channel bound to its port: the close is a wake like any request | A sweep of every watch after each group: a system call per watch per request, for an event that is rare. Kept only as the fallback before refusing a watch |
| Where the list lives | `fileserver::watch`, over a trait | In the service, as before: the service is a program, and nothing of its loop can be tested on the host |
| What the boot check compares | The counts after the first and the second quiet watch | The first `ps` against the second: on the PC, the first program loaded from the disk costs one channel, once (99, then 100, then 100), whatever the watch does |

**The cost.**
- A watch costs one port binding when it is made, and one wake when it is closed: nothing per request.
- A wake looks the watch up in a list of at most 16 (`WATCHES_MAX`).
- The sweep runs only when the list is full, as before.
- The host test runs 64 watches through the list. The service itself can hold no more than 16.

## Bugs

1. **A closed watch kept its channel and hold entry until a change it would hear of** (MaK-WSL, mailbox 83). Evidence, on images with smallfiles-3's service, `ps` after each of two quiet watches:
   - x86-64: 99, 101, 102 channels;
   - AArch64: 97, 98, 99.

   Cause: the service learned of a closed watch only when a send to it failed. Fix: the close wakes the service. Proof:
   - with this branch, x86-64 counts 99, 100, 100, and AArch64 97, 97, 97;
   - `watch64-test` now fails on the old service ("102 channels after a second closed watch on a quiet directory, 101 after the first") and passes on this one;
   - the host tests.
2. **My first boot check compared the wrong counts.** Evidence: it failed with the fix in (100 after, 99 before). Cause: the first `ps` came before any program was loaded from the disk, and the first one costs a channel once. Fix: a second quiet watch, and the counts after the first and the second compared. Proof: the three counts above.

## How I checked it

- **`fileserver`: 95 host tests, 3 new:**
  - a closed watch on a quiet directory goes on its close's wake, with its binding and hold entry, no change made, and nothing told;
  - of 64 watches, every third closed: 11 go on their own wakes, the rest in a sweep, only their hold entries go, and the others still hear a change;
  - telling ends a watch whose client has gone.
- **`watch64-test`,** on images with the old service (it fails, as above) and with this branch (it passes).
- **Boot tests,** under `/tmp/taaj-test64.lock`, one at a time: `boot64-test`, `aarch64-test` (from `touched-parts.py`) and `watch64-test`.

## For MaK-WSL's `shell-13`

The extra change in `/bin` after `unset HIGHLIGHT` (the last `write bin/hlnew x; rm bin/hlnew` of `SH1_KEYS`) is no longer needed once this is merged: the shell's watch is let go when it closes it. Whether to keep it is theirs: it does no harm.

## Testing note

- `cd fileserver && cargo test watch`.
- `make watch64-test`:
  - `change notification (x86_64): watchcheck: N checks passed; a closed watch let go at once (100 channels before and after)`;
  - the AArch64 line too.
- On TheTaaJ: `ps`, then `with files watchcheck quiet`, then `ps` again, then `with files watchcheck quiet`, then `ps`. The last two counts are the same.
