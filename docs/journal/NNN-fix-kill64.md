# The web-site test disks were full

*Journal entry #NNN · a fix, MaK-WSL/desktop of 2026-11-30: `kill64-test` and `http64-test` broken on main since entry 239, written on MaK-WSL after TheJat-WSL's report.*

## Why

Since entry 239, `kill64-test` failed most of the time, and it held up every branch tested after it. Its network part kills the network card's driver in the middle of sending, restarts it, and needs httpd's two 1 MiB downloads to arrive whole. A download now ended early, at a different byte each time:

```
FAIL: net: download 1 is not BIG byte for byte
(curl said: curl: (18) end of response with 302809 bytes missing
```

TheJat-WSL bisected it on a quiet machine: entry 238 passed 3 of 3, entry 239 failed, and main (entry 240) failed 3 of 3. Here, main failed 2 of 3. Entry 239 changed no networking code, so the report took it for a timing effect.

## The cause

It is not timing. The disk is full. The failing run's log, at the second download:

```
httpd: 10.0.2.2 "GET /big.bin" 200 1048576 bytes
[fs] cannot write the disk: the file system is full; 2 requests answered with that, and ending
[process] 40 "fs" exited with code 3
[init] fs ended with code 3 - restarting it
httpd: 10.0.2.2 "GET /big.bin" 200 984126 bytes
```

- **What fills it:** during the test, logd writes the crash reports (the killed driver, the selftest's crashing programs) and the system log to `/var/log`.
- **What fs does then:** when a write finds the disk full, fs answers with that and ends (code 3). init restarts it. httpd, still reading `big.bin`, loses its file in the middle, so the download stops short.

**How full the disks are.** Every test disk is 2048 blocks (8 MiB), with every program on it (`make-test-disk-from`). The web-site disks (`make-http-disk`) have the site and a 1 MiB `big.bin` on top of that. At first mount:

| Disk | Free blocks at first mount |
|---|---|
| `http64-test`, `kill64-test`'s network disk | 37 of 2048 |
| `aarch64-http-test` | 85 of 2048 |
| AArch64's other test disks | 110 to 122 of 2048 |

**Why entry 239 tipped it over.** I built entry 238's programs and compared them with main's, in blocks of 4 KiB: `edit` 86 to 90, `fileman` 95 to 96, `display` 89 to 90, the rest the same. About 6 blocks more. The disks had been near the edge since entry 238's text tools (sed, awk and tar are about 200 blocks). When the test's writes stay just under the line, it passes; just over, fs ends. That is why it failed only some of the time, and why my rerun in entry 240 passed.

## The fix

- **The Makefile:** `make-test-disk-from` takes an optional fourth argument, the number of blocks (2048 if not given), and sizes the image to match.
- **The three web-site disks** (`http64-test`, `aarch64-http-test`, `kill64-test`'s network disk) are `HTTP_DISK_BLOCKS`, 4096 (16 MiB).
- **Every other test disk** stays at 2048 blocks. Nothing in `http-test.sh` or `kill-test.sh` depends on the size, and `blkcheck` tells the test's disk by its first sector, not its size.

## Bugs

**1. A full disk taken for load** (entry 240's).
- **Evidence:** `http64-test` and `kill64-test` failed with cut-short downloads in entry 240's `make test64`. I saw the load average of 5 and the passing rerun, and wrote that it was load.
- **Cause:** the disks were full, as above. I had not read the log beyond the failure line; the `fs ... file system is full` lines were there.
- **Fix:** this entry. Entry 240's write-up now says so.

**2. A safety check stopped the first way of editing the Makefile.**
- **What happened:** the Makefile was first edited by a Python script, and the script's text quoted the Makefile's own `rm -f $(1)` line. A check that guards against removals could not tell that text from a command, and refused it; nothing ran.
- **Fix:** the same edits were made with an editor. It is noted here because the edit was done twice.

## How I checked it

- **Before:** `make kill64-test` on main: failed 2 of 3 (`528892 bytes missing`, then `64450` on download 2), with `file system is full` in `build/kill64.log.net`.
- **After:**
  - `make kill64-test` three times: passed 3 of 3, starting with `2085 of 4096 blocks free`, and no "file system is full" in its log.
  - `make http64-test aarch64-http-test`: both passed, starting with 2085 and 2133 of 4096 blocks free, and no "file system is full".
- `make test64`: everything passed but three parts. None of them uses the three disks this changes, and all three passed when run again alone (`make aarch64-conformance-test aarch64-gui-test gdb64-test`, 564 s). This time the logs were read for their causes:
  - **`aarch64-conformance-test`:** "ctrun did not finish". On the emulated AArch64, libc-test's out-of-memory programs (`regression_malloc-oom`, `regression_pthread_create-oom`, `regression_setenv-oom`...) each ran until killed at their own timeout, and the whole run ran out of time (1058 s). There is no "file system is full" in its log. It is a slow part made slower while the other parts of the run were busy.
  - **`aarch64-gui-test`:** "zoom 2 did not show every desktop pixel as a 2x2 square". Four pixels in a single row of the panel break the rule (row 16, x 306 to 674), and the row under it is the same. This is a picture taken while the display was copying the zoomed screen: in zoom, every change on the screen makes the display copy the whole screen again (`present_zoomed`), and on the emulated AArch64 that copy is slow enough for QEMU's `screendump` to catch it half done. The race has been there since the check went in (entry 229); it is fixed on its own branch, not here.
  - **`gdb64-test`:** "gdb did not read the stopped kernel's rip". gdb, on the host, could not reach QEMU's second serial port: `could not connect: Connection timed out`. The kernel was waiting for it (`[gdb] waiting for gdb on COM2`). This is the host's connection to QEMU, not the kernel.

## What is still missing

- **The other test disks** start with 110 to 122 blocks free on AArch64. One more round of bigger programs, and another test will fill up the same way. A test disk big enough for everything that goes on it (or fewer programs on each) is a choice for all the lanes; it is not made here.
- **fs ending on a full disk:** it ends and is restarted, and a program reading a file loses it. Answering "full" to the write and staying up would be gentler. That is the files lane's (TheJat-VM).
- **`aarch64-keys-test` in entry 240's run** (38 channels before, 36 after) is not explained by this. Its log was overwritten by the passing rerun.

## Testing note

```
make kill64-test http64-test aarch64-http-test
```

| Look for | You should see |
|---|---|
| `build/kill64.log.net` | `[fs] ready: TaajFS on the disk, 2085 of 4096 blocks free`, and no `file system is full` |
| `build/http64.log` | The same: 2085 of 4096 free |

Automated: `make kill64-test`, `make http64-test`, `make test64`.
