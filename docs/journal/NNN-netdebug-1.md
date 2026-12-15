# The kernel's log over the network, on a card of its own (netdebug-1: K225's first part)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-15. On `memory-wait-1`. Milestone 2 part A: K225, "debugging over the network". The user's word that morning: "complete the M2 development".*

## Why

- **A laptop has no serial port.** Everything the kernel says goes to COM1. On a real PC without one, a crash leaves a frozen screen and nothing else.
- **What was there before:**
  - the crash record survives a reset and a power-off (K224), but only once the machine is back;
  - the screen shows the last words (entry 164), but not the boot before them;
  - USB 3's debug port (K226) needs a special cable and has met only a simulation.
- **What it needs instead:** an ordinary network cable to another computer, as Windows' KDNET and Linux's netconsole use.
- **Why the kernel drives the card itself:** the network service is a program. When the kernel is stopping, or the service has crashed, or interrupts are off, a log that went through it would stop exactly when it is wanted. So, as KDNET does, the kernel keeps one card for itself and drives it polled.

## What it is

```
netdebug=10.0.2.15,10.0.2.2:6666        (the loader's menu.cfg, on the kernel's command line)
        |
        v
the first Intel gigabit card (82540EM, 82545EM, 82543GC, 82574L)
  kept by the kernel: never handed to init (pci::Gate::keep), not a driver's bus master
  its registers mapped, its rings and buffers in 26 pages of the kernel's (through the IOMMU, if any)
        |
every piece of the log -> console.rs -> netcons::log -> netdebug::Link -> UDP datagram -> host:6666
the last words, stopping -> netcons::last_words (the card's lock taken from whoever held it)
each tick on CPU 0       -> netcons::poll: ARP answered, the host's MAC asked for until known
```

- **`kernel64::netdebug`** (new, a lib module, host-tested): the protocol half, on bytes. It covers:
  - the boot option;
  - Ethernet, IPv4 and UDP frames, with both checksums;
  - ARP: the host asked for (once every 0.5 s until it answers), questions for this machine answered;
  - a backlog of 32 KiB, kept until the host answers, then sent oldest first;
  - pieces cut to 1,400 bytes;
  - gdb's datagrams (to port 6667, from the host only, checksums checked, no fragments) told from the rest, and answered to their sender.

  Nothing allocates once the link is made: the log is sent from interrupt handlers, under locks, and from a stopping kernel.
- **`netcons.rs`** (new, x86_64): the card through the `e1000` crate (the same one the user-space driver uses), with a `Bus` that spins on the counter instead of sleeping. Three entries:
  - `log`, which waits at most 1 ms for another CPU's send, and drops at once if this CPU is already sending (a fault in the middle);
  - `last_words`;
  - `poll`.
- **`pci::Gate::keep`**: a function the kernel keeps without being an IOMMU, so nobody else's bus mastering waits for it. Before, keeping anything made every driver wait for an IOMMU decision.
- **`devices::keep`**: sizes the card's BARs and turns its decoding and bus mastering on. `offer` says `kept by the kernel` and skips it.
- **`tools/netdebug.py`**: the host's end. It prints the log as it comes and keeps it in a file.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who drives the card | The kernel, polled | The network service: gone exactly when it is wanted (a crash, a stop, interrupts off) |
| Which card | The first Intel gigabit card, kept away from init | Sharing the service's card: two drivers on one ring. Linux's netpoll does share, but its driver is in the kernel too |
| Transport | UDP, a datagram per piece | TCP: a state machine in the kernel, and a stopping kernel cannot wait for acks. KDNET and netconsole use UDP too |
| The host's MAC | ARP, asked for until it answers; the log kept meanwhile | A MAC on the command line: one more thing to type wrong |
| Routing | None: the host is on the same network | A gateway: a debug cable is point to point, and QEMU's 10.0.2.2 is on the link |
| When the log is sent | In the same places it reaches the system log (logtap), and at the stopping path's polled write | Only at `arch::console_write`: with COM1 by interrupt, kernel lines reach it a byte at a time from a queue |

## Bugs

None found by the tests: the host tests and both boots passed on their first run.

Caught while writing, before any test ran:
- **The 32 KiB backlog was first a field of `Link`**, so `Box::new(Link::new(..))` would have built it on the kernel's stack. It is a heap slice now.
- **`pci::Gate` counted any kept function as "an IOMMU is being set up".** Keeping the card would have made every driver's bus mastering wait, for ever on a PC, where nothing decides an IOMMU it never kept. It has a flag of its own now, with a host test.

## How I checked it

- **Host tests:** `netdebug` (8) and `pci`'s Gate (1 new). The simulated host checks every frame as a real stack would: both checksums, the lengths, the addresses.
  - **The ARP flow:** one question, broadcast; none again before 0.5 s; the answer sends the kept log in order; afterwards nothing is asked.
  - **Losses:** a full backlog loses its oldest bytes and counts them; a piece bigger than the backlog keeps only its end; a full ring loses the piece and counts it.
  - **Size:** 3,000 bytes go as 1,400 + 1,400 + 200, each datagram with its own IPv4 id.
  - **Questions:** this machine's are answered; another address's and a stranger's are not, a stranger is never taken for the host, and a frame cut short is not read.
  - **gdb's datagrams:**
    - taken: with a checksum, and without one;
    - refused: another port, a damaged checksum, another sender, a cut datagram, a fragment;
    - the answer goes to gdb's port.
  - **Checksums:** RFC 1071's example.
- **Boot test `netdebug64-test`:** two UEFI boots with QEMU's user network on an e1000. The host's end is `tools/netdebug.py` on a free UDP port.
  1. The usual kernel, with a virtio card besides. Checked:
     - the option reached the kernel;
     - the card is kept and not handed to init: init's network driver gets the virtio card, the network service an address on it, and no user-space driver the e1000;
     - no stop, and the boot finished;
     - the host received the card's own line and `[kernel] idle`;
     - every kernel line the serial port has after the card's line is also among the host's, as written.
  2. The fault-ud kernel (an invalid opcode in the kernel): the host received `*** CPU EXCEPTION 6:`, the last words.

## Results

`netdebug64-test` (x86_64 under KVM, 2026-12-15, first run):

| | |
|---|---|
| The option | reached the kernel: `command line   netdebug=10.0.2.15,10.0.2.2:50638` |
| The card | `[netdebug] 00:02.0 82540EM kept by the kernel, 52:54:00:12:34:56 at 10.0.2.15`; `[pci] 00:02.0: kept by the kernel`; init used the virtio card |
| The boot | 22,078 bytes at the host; all 213 of the kernel's lines after the card's line, as the serial port has them |
| fault-ud | 14,473 bytes at the host, ending with `*** CPU EXCEPTION 6: invalid opcode` and the last words after it |

No other test boots with `netdebug=`, so the card stays the network service's in them. Run with this kernel as well: `riscv64-pci-test` (the IOMMU kept by the kernel: `pci::Gate`'s other user), `e1000-64-82540em-test` (the user-space e1000 driver, untouched) and `boot64-uefi-test`. All three passed (2026-12-15).

## Not done (K225's rest)

- **The gdb stub over the card.** The protocol half answers gdb's datagrams already (host-tested). Left:
  - the stub's transport (COM2 today, `arch/x86_64/gdb.rs`) switched to the card;
  - its wait at boot moved after the card is up;
  - `tools/netdebug.py` carrying gdb's TCP over UDP.
- **The boot's first lines.** Lines before the card starts (memory, ACPI, the IOMMU) are not sent: they are in the system log's ring, which could be sent first.
- **Other cards:** the I219 (its PCH steps, `e1000::pch`, are untested on hardware), Realtek's, virtio. And AArch64.
- **A real PC.** On real hardware: a cable to another computer, its address on the option, and `tools/netdebug.py` on it.

## Testing note

- Automated: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu netdebug:: pci::`; `make netdebug64-test`.
- By hand:
  1. `make run64 RUN_NIC=e1000` with the option is not possible (BIOS boots have no command line), so boot UEFI.
  2. Put `entry TheTaaJ | \kernel\kernel.elf | netdebug=10.0.2.15,10.0.2.2:6666` in the ISO's `\kernel\menu.cfg`.
  3. Run `tools/netdebug.py` in another terminal: the boot's log appears there as it does on the serial port.
