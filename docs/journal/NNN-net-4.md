# The card's own work, and the time from the network

*Journal entry #NNN · K58 and K156, in one branch (`net-4`), stacked on `net-3`. Written on TheJat-WSL/ci. The `network` lane's wave 2 done.*

## Why

- **K58.** Every TCP and UDP checksum was added up by the network service, going out and coming in. Every segment was one frame, so 16 MiB took about 11,500 trips through the stack and the driver. The card can do both: finish a checksum, check one, and cut a long segment into frames (TSO). net-2's netbench measured the baseline to compare against.
- **K156.** The clock was whatever the real-time clock said at boot, and nothing could set it. Nothing could correct a machine whose RTC is wrong or never set (QEMU's AArch64 PL031 starts where the host's clock is; a real PC's battery dies).

## What it is

### K58: the card finishes checksums, checks them, and cuts segments

- **The protocol (`abi::nic`).**
  - The driver's INFO says what its card does: OFFLOAD_CHECKSUM, OFFLOAD_CHECKED, OFFLOAD_SEGMENT.
  - A frame to send may come after a HINT. The hint says where the TCP or UDP header begins, where its checksum goes, and, for a segment the card is to cut, how much data goes in each frame.
  - A received frame the card checked ends with CHECKED in place of LAST.
  - A segment for the card to cut may be up to SEGMENTED_MAX long (16 KiB of data and its headers). It travels to the driver in pieces as big as a message, two for the longest, where 1 KiB pieces would take seventeen.
- **The stack.** `set_offloads` tells it what the card does.
  - A TCP or UDP packet going to the card carries only the pseudo-header's sum, plus a hint.
  - A TCP connection may send one segment of up to 16 KiB, within both windows. Its pseudo-header sum leaves the length out, as cards want; retransmissions stay one MSS.
  - What the card checked isn't added up again.
  - What goes back in to this machine, and the pieces of a big datagram, are summed in software as before.
  - A wire that can't do the work gets it done in software: `Hint::finish`, and `Hint::cut` for segments.
- **The shared nic service** passes hints and CHECKED along. For a card that can't finish checksums, it finishes them in software.
- **The e1000 family.**
  - A context descriptor says what to do (where the IP and TCP/UDP sums go, the segment size and the headers' length for TSO). Extended data descriptors then carry the frame, across up to nine buffers.
  - RXCSUM turns on the card's checking.
  - TSO is on for every model but the 82543GC, which is older than it. While TSO is on, the ring counts as full unless the longest frame fits.
  - The crate's simulated card does all of this the way a card does, and its tests check it.
- **virtio.** CSUM, GUEST_CSUM and HOST_TSO4 are asked for. The driver writes and reads the header's checksum and GSO fields, and chains up to nine of its 16 transmit buffers for a long frame. Sixteen buffers fit exactly in the 40 pages of DMA memory it is given.
  - QEMU offers none of these features over its user or socket networks, which can't carry the virtio header. Only a tap backend, which needs root, would exercise this code. So the virtio half is written to the spec and has never run.

### K156: network time

- **`CLOCK_SET` (59).** It sets the time of day, and needs a handle to the system with WRITE. Init's has it; the copy programs get, to look at the system, has no rights.
  - MONOTONIC doesn't move; REALTIME jumps.
  - The kernel also writes the new time to the real-time clock, so it holds across a power-off: the CMOS clock (in BCD or binary, 12 or 24 hours, whatever its status B says) or the PL031's load register. It reads the RTC back and logs what it says.
- **`net::ntp`**: SNTP's question and answer as bytes. An answer is taken only if it is to this question: its origin timestamp, a server's mode, a stratum of 1 to 15, and a server whose own clock is set. The offset is NTP's average of the two legs, and timestamps are read in the era nearest 2036's turn.
- **The network service** holds the system with WRITE (init's grant 69).
  - It asks a time server from port 123 and sets the clock.
  - It does this at boot, if DHCP named a time server (option 42, which it now asks for).
  - It also does it when a program with `net.admin` asks (TIME_SYNC): two tries, a second each.
- **`timesync ADDRESS[:PORT]`** asks for that, then reads the clock as any program does:

  ```
  timesync: the clock is now 2030-01-02 03:04:51 UTC, moved 97414228 s; from 10.0.2.2:47954, stratum 1
  [clock] set to 2030-01-02 03:04:51 UTC by process 55 (...); the CMOS clock now says 2030-01-02 03:04:51 UTC
  ```

## The numbers

netbench (net-2's K53) on this machine, KVM, QEMU's user network; TCP in MB/s, 16 MiB each way:

| | Before (net-2's entry) | Now | What the card does |
|---|---|---|---|
| 82540EM, out / in | 22 / 26 | **37** / 24 | finishes, checks, cuts |
| 82574L (e1000e), out / in | 20 / 26 | **30** / 17 | finishes, checks, cuts |
| virtio, out / in | 31 / 39 | 33 / 40 | nothing (see above): the same as before |
| AArch64 virtio, emulated, 4 MiB | 6 / 9 | 6 / 9 | nothing |

- **Going out, the Intel cards are 50 to 70% faster.** A 16 KiB segment is one trip through the stack, two messages to the driver and ten descriptors. The same data used to be eleven segments, twenty-two messages and eleven descriptors.
- **Coming in, the e1000e is slower.** net-3 measured the same way that day gave 20 MB/s, so net-2's 26 was partly noise; the cost is about 15%. With RXCSUM on, QEMU checks every frame's sum in software on the host, which a real card does for nothing. The 82540EM's emulation does no such work and is as before.
- The connection rate on the Intel cards is still QEMU's slirp, as net-2 found (500 ms SYN-ACKs).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K58: how a frame says what the card is to do | A HINT message before it; CHECKED in place of LAST | A header on every frame: every client and listener would change, for frames that need nothing |
| K58: e1000 checksums | Context and extended data descriptors (as Linux) | The legacy descriptor's CSO/CSS: simpler, but QEMU's support for it is not certain, and TSO needs the context anyway |
| K58: a frame under 60 bytes | Summed in the driver, sent padded the ordinary way | Offloaded: QEMU's 82574L sums an offloaded padded frame wrong (2 off on a SYN), and its 82540EM sends an unpadded one short |
| K58: a frame the card calls wrong | Passed on unchecked; the stack sums it | Dropped: QEMU's 82574L calls some right ones wrong |
| K58: TSO's size | 16 KiB of data | 64 KiB, as Linux: a message is 16 KiB, the driver's DMA buffers are 2 KiB each, and the most each card's ring and memory hold is about this |
| K156: who may set the clock | The system handle with WRITE | A new kind of object for the clock: the system handle already says "init's, and what it hands on", and its copies with no rights already exist |
| K156: who asks the time server | The network service, for DHCP's or a net.admin program's server | A time program holding the system handle: one more thing init starts, and one more holder of WRITE |
| K156: how the clock moves | A step, at once | Slewing (running the clock fast or slow until it agrees): right for a running machine with programs that watch the time; a step is what a first setting needs |

## Bugs met

- **QEMU's 82574L summed an offloaded SYN 2 off.** The SYN is 58 bytes, and the driver padded it to 60 before handing it over. The card took the padding for TCP data. So a frame under 60 bytes is summed in the driver and sent the ordinary way. Not padding it instead made QEMU's 82540EM send it short, which the hand-made router in ip-test rightly refused.
- **TCP in fell from 26 MB/s to 4 on the e1000e.** CHECKED was a message of its own before each checked frame. A listener's queue holds 32 messages, so it held a third fewer frames, and bursts were lost. CHECKED now ends the frame in place of LAST.
- **The 82540EM's TSO frames all had a wrong IP sum.** The card sums the IP header as it finds it, and the stack had left a whole sum for the long segment in the field. The driver now zeroes it, as Linux does. The simulated card had zeroed the field itself, which hid this; it now sums as a card does, and its test failed until the fix.
- **The virtio card offered nothing.** Over QEMU's user and socket networks the header can't be carried, so no offload is offered. Found by the boot test's missing "the card …" line.

## How I checked it

- **Host:**
  - **net (91 tests):**
    - the card finishes and checks sums;
    - 200 KB through segments cut as a card does, every byte arriving and nothing sent twice;
    - SNTP's timestamps, an answer and its offset, and what isn't an answer.
  - **e1000 (14):**
    - a checksum finished;
    - a short frame summed in the driver;
    - a 5000-byte segment cut into four right frames (sums, sequence numbers, FIN and PSH on the last);
    - the ring's room;
    - received frames marked checked, or passed on unchecked.
  - **abi (59):** a hint or CHECKED goes with one frame only; a checksum is finished as a card would.
  - **Kernel library (289):** a date written to the CMOS registers reads back the same, in each of the four formats.
- **Boot tests by hand, all passed:**
  - `e1000-64-test`, all four parts: the hand-made router checks the 82540EM's offloaded UDP sums, and tcp-test runs over the e1000e;
  - `tcp64-test` and `aarch64-tcp-test`: the clock set to 2030 on both machines, and the CMOS clock and the PL031 read back;
  - `net64-test`, `aarch64-net-test`, `ip64-test`, `aarch64-ip-test`, `http64-test`, `aarch64-http-test`, `virtio-modern64-test`, `netbench64-test`, `boot64-test`, `aarch64-test`.
- The full `make test64` is for the night.

## Not done

- **virtio's offloads have never run**: QEMU offers them only with a tap backend.
- **TSO for what is sent to this machine itself**, and for UDP (UFO, which few cards have).
- **Receiving large segments** (LRO/GRO, the card or the stack putting frames back together).
- **Slewing the clock**, a time server chosen by name, several servers compared, and keeping the clock set over time (asking again every so often).
- **Which program may set the clock** is only "whoever holds the system with WRITE": init and the network service.
- **init.rs and shell.rs** (MaK's files) gained one grant (69: the system with WRITE, for net), one handle in the network service's grants, and `timesync` in the shell's list of `net.admin` programs.

## What I learned

Every bug in K58 came from the card, not the stack: what QEMU's two Intel cards do with padding, with the IP sum field, and with frames they think are wrong. Each was found by looking at the packets. The simulated card had been written from what a card should do; it caught one of them only once it did what a card actually does.

Network time turned out to be mostly a question of who may set the clock. The handle for it already existed: init's system handle, whose copies with no rights programs already had.

## Testing note

Start: `make run64 RUN_NIC=e1000e` (an Intel card: QEMU's virtio card offers no offloads over its own network).

| Type | You should see |
|---|---|
| (nothing; in the log, with an Intel card) | `[net] the card finishes checksums, checks them, cuts segments` |
| `timesync 10.0.2.2:PORT` (a time server on the host) | `timesync: the clock is now ...` and the kernel's `[clock] set to ...` line |

Automated: `make e1000-64-test`, `make tcp64-test`, `make netbench64-test`, `make test64`.
