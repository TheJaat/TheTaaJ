# Messages of 16 KiB

*Journal entry #NNN · K63, in one branch (`ipc-3`), stacked on `ipc-2`. Written on TheJat-WSL/ci. Era 13's. The `ipc` lane's last item of the user's list.*

## Why

A message carried at most 1 KiB. Everything bigger was cut into pieces of 1023 bytes, one byte for the kind:

- a file's contents read through the file service;
- a stream (a program's output written to a file, a file read as input);
- a pipe between two programs;
- text for the screen.

A 1 MiB file was a thousand requests, each two system calls and two switches. Every service paid that per KiB.

## What it is

- **`MESSAGE_MAX` is 16 KiB.** Everything that took its size from it now carries 16 times as much at once:
  - the file protocol's reads (`READ_MAX`), stream pieces and listings;
  - a program's stdin and stdout streams (`stream::DATA_MAX`);
  - TCP data between the network service and a program (`STREAM_DATA_MAX`);
  - libc's pipes.
- **Two protocols keep 1 KiB**, through a new `MESSAGE_SMALL`:
  - a NIC's pieces of a frame (`nic::PIECE_MAX`): a frame now fits in one message, but its tests sit at the old boundaries, and putting whole frames in messages is the network lane's K54;
  - a UDP datagram (`DATAGRAM_MAX`): one packet here, with no IP fragments to carry more.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Bigger messages or shared rings | Bigger messages | Shared rings for streams: a protocol of their own for every stream, and a memory object each; bigger messages change one number, and every protocol gains |
| How big | 16 KiB | 64 KiB: a channel's full queue (32 messages) would be 2 MiB, half of what a program may have queued in all (4 MiB). And programs keep buffers of this size, many on the stack and zeroed per call. 16 KiB still fits a 16-bit length |
| The NIC and UDP | Kept at 1 KiB | Grown with the rest: a frame or datagram bigger than a packet is refused below, and their tests are about those edges |

## Bugs met

- **Tests that counted in KiB.** Three of the file service's host tests assumed 1 KiB messages: a listing of 200 names had to page, and a file of 2500 bytes had to take three stream messages. A test in the abi asserted 1023 for TCP's piece. They are now written in terms of the size: 250 names of the longest a component can be, a file of two and a half messages.
- **`fscheck` assumed 1 KiB too.** Its "two reads' worth" check took a slice of its 5000 bytes of test data, which at 16 KiB a read is 32766 bytes: it panicked at boot, in the kernel's selftest, and every boot test failed with it. Its data is now sized from READ_MAX.
- **A screen's text lost from the log.** `boot64-test` types `cat long` and looks for its last line in the serial log, and found none of it. A program's output shown on the screen is copied to the kernel's log with `debug_write`, which takes at most 4 KiB at once. `cat` reads a file 16 KiB at a time now, so its whole 4692 bytes came in one write, and the kernel refused all of it. The library's `debug_write` now hands the kernel pieces of 4 KiB. Any program that printed more than 4 KiB in one call lost it the same way before; none did.
- **An environment too big** to travel in init's request was 1100 bytes in `pipes.c`'s check. It travels now, and the check uses 17 KiB.
- **Not this branch's, found here:** `log64-test` expected a program's read of the kernel to be "not allowed". With separate tables (`memory-6`, on with QEMU's own PC CPU) the kernel is not in the program's tables, and the report says "nothing there". The test takes either now. The fix is on `memory-6`, merged up through `ipc-2` to here.

## How I checked it

- **Host:** the abi's tests (56), the kernel library's (275), the file service's (65), the network stack's (78), the window manager's (126) and the input crate's (95): all pass.
- **Boot tests by hand, all passed** (after the fixes above): `boot64-test`, `aarch64-test`, `smp64-test`, `pipe64-test`, `watch64-test`, `tools64-test`, `make64-test`, `basics64-test`, `ahci64-test`, `nvme64-test`, `net64-test`, `ip64-test`, `tcp64-test`, `http64-test`, `e1000-64-test`, `thread64-test`, `conformance64-test`, `ipcbench64-test`, `handles64-test`, `fuzz64-test`, `languages64-test`, `edit64-test`, `screen64-test`, `gui64-test`, `log64-test`, `top64-test`, `trace64-test`, `profile64-test`, `kill64-test`, `pages64-test`, `debug64-test`, `power64-test`.
- **`screen64-test` failed in one of my two test trees and not the other.** That tree's bootloader was an older commit, without the screen's own size (K39), not the one the superproject points to: my test script brought the kernel up to date and not the bootloader. Bisecting `memory-5` and `memory-6` across the two trees made it look like `memory-6`'s doing until the trees were compared. The script now updates both.
- **`fsbench`**, `ipc-2` against `ipc-3`, alone on the machine, twice each (the PC, 1 CPU; the other columns move alike):

  | | `ipc-2` | `ipc-3` |
  |---|---|---|
  | An 8 MiB file read by messages | 7, 7 MB/s | 111, 111 MB/s |
  | 2000 names listed | 28, 28 ms | 2, 2 ms |
  | A small file read | 381, 343 us | 207, 268 us |
  | An 8 MiB file written | 35, 33 MB/s | 35, 34 MB/s |
  | 2000 names made | 1021, 1060 us each | 1031, 1038 us each |

  - **Reads by messages are 16 times as fast**: a sixteenth of the messages.
  - **Listings are 14 times as fast**: a reply holds 16 times as many names.
  - **Writes are as they were**: they wait for the disk's commits, not for messages.
  - AArch64 (emulated) gains alike: 1 to 20-23 MB/s for reads, 132-136 to 13-15 ms for listings.
- The full `make test64` is for the night.

## Not done

- **Shared rings** for streams: bigger messages made them less needed; the network lane's K54 (frames through shared rings) is where they come back.
- **Whole frames per message** for NICs (K54).

## What I learned

The one number touched 40 files, but almost all of them took it from the abi already. The ones that wrote 1023 or 1024 themselves were tests, and the two protocols whose limit is really a packet's.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `with programs fsbench` | its rates, against the entry before's |

Automated: `make fsbench64-test`, `make test64`.
