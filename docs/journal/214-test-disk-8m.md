# The tests' disk: 8 MiB

*Journal entry #214 · a fix found by J86 (the `libc` lane, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. No item: the boot tests' disk had run out of room.*

## Why

Most boot tests (`boot64-test`, `aarch64-keys-test`, the AHCI, NVMe and USB ones, and the rest that call `make-test-disk`) attach a TaajFS volume the Makefile makes: 1024 blocks, 4 MiB. It holds every program in `/bin`, and every C program carries libc.

libc has grown with Eras 20 and 21: libm, the crypto library, wide characters, regex. The disk has been the limit three times in two days:

- J88's malloc, until a link mistake was fixed;
- J86's iconv checks, which left clib;
- after J86's regex, 9 blocks of 1024 were left at the end of `boot64-test`'s session.

The session writes about 230 blocks of its own: copies of a file bigger than a channel holds, the system log, crash reports. The next C program that grows would have failed the boot tests with `the file system is full`.

## What changed

- **`make-test-disk-from`:** 2048 blocks, 8 MiB, on both CPUs.
- **The disk's size, where tests check it:** 16384 sectors and 8192 KiB, in place of 8192 and 4096.
  - in the Makefile's `EXPECT_DISK`, which the `disk` tool's line is checked against;
  - in `ahci-test.sh`, `nvme-test.sh` and `usb-test.sh` (TheKernel): what IDENTIFY and READ CAPACITY say, and the drivers' ready lines.

## Checked

- **`boot64-test` and `aarch64-keys-test`:** 1266 of 2048 blocks free at boot, 1033 at the end of the session.
- **`ahci64-test`, `nvme64-test`, `usb64-test` and `stick64-test`:** each says 16384 sectors.
- The full `make test64` is for the night: the other tests that make this disk don't look at its size, and run there.

## Testing note

| Do | You should see |
|---|---|
| `make boot64-test`, then the log's `[fs] ready` line | `TaajFS on the disk, … of 2048 blocks free` |
| `disk` in the boot test's session | `disk: 16384 sectors of 512 bytes (8192 KiB)` |

Automated: `boot64-test`, `aarch64-keys-test`, `ahci64-test`, `nvme64-test`, `usb64-test` and `stick64-test` (all part of `make test64`).
