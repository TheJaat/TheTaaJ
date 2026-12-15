# gdb over the network, on the kernel's own card (netdebug-2: K225's second part)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-15. On `netdebug-1`. Milestone 2 part A: the rest of K225. The user, that afternoon: "go ahead with the gdb stub over the network".*

## Why

`netdebug-1` sent the kernel's log over the network, for a PC with no serial port. The gdb stub (K198) still needed one: it talked on COM2. On a laptop that left the kernel's debugger with no way in at all. KDNET and kgdboe both give the debugger the same cable the log uses.

## What it is

```
gdb  --TCP-->  tools/netdebug.py --gdb 1234 --kernel ADDRESS  --UDP-->  the kernel's card, port 6667
                                                        <--UDP--  the stub's answers, to gdb's datagrams' sender
```

- **The stub's transport** (`arch/x86_64/gdb.rs`), in a kernel built with `gdb-stub`:
  - with the card up, `put` gathers the stub's bytes, and `get` sends them as one datagram before it waits for gdb's next byte;
  - `get` polls the card, so it works with interrupts off on the stopped CPU;
  - without the card, it is COM2 as before.
- **Where it waits at boot:** on COM2, the stub waits before the self-tests, as before. With `netdebug=` it waits after the card is up, just before the devices are handed to init. With `netdebug=` but no card, it waits on COM2 there instead.
- **`netcons`:**
  - gdb's datagrams are kept for the stub (16 KiB), whichever CPU polled the card: CPU 0's tick may take them while another CPU is stopped;
  - `gdb_byte()` and `gdb_send()` wait for the card's lock as long as it takes, because the stopped CPU has nothing else to do.
- **`netdebug`:** gdb's datagrams are answered to the frame's own sender. No ARP is needed first, and the stub can answer while the log still waits for the host's MAC. That MAC is still learnt from ARP alone.
- **`tools/netdebug.py --gdb TCP_PORT --kernel ADDRESS[:PORT]`:** a TCP port for gdb. Each read from gdb goes as one datagram, and the kernel's answers come back on the same socket.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How gdb reaches UDP | A small bridge in `netdebug.py` | gdb's own UDP target (`target remote udp:`): deprecated in gdb, and it sends each byte as its own datagram |
| Datagrams from the stub | One per wait: everything said since gdb's last byte (a `+` and the answer together) | One per byte: hundreds of datagrams for a register dump |
| Losing a datagram | Left to gdb's protocol: no `+`, so it sends again | Acks of our own: the remote protocol has them already |
| Where the boot waits with `netdebug=` | After the card is up | Before the self-tests, as on COM2: there is no card yet |

## Bugs

1. **`netdebug64-test`'s comparison of the boot's lines could fail by chance.** The check is netdebug-1's; it showed on this branch's first run of the test.
   - Evidence: `FAIL: boot: 1 of 213 kernel lines did not reach the host, the first: [selftest] console: line 5 of [selftest] console: a line of 72 bytes, written polled as a panic writes`. In the serial log, line 5 of the console self-test's eight is cut in two by another line. The host had `line 5 of 8` whole.
   - Cause: the console self-test times the polled path with `console::write_polled`, which writes straight to COM1. Meanwhile COM1's interrupt was still sending line 5 from the queue, so one serial line holds two. That spliced line is in no log but the serial port's. And `write_polled` is a timing test of the port alone, so it is never sent over the network.
   - Fix: that line is left out of the comparison, with the reason beside it in the script. Not the network's fault, and not the kernel's: a real panic's last words go through `Console::write_str`, and so to the card (boot 2 checks it).
   - netdebug-1's branch still has the old check; this branch, on top of it, has the fix.

## How I checked it

- **Host tests:** `netdebug`'s gdb test now runs with the host's MAC not yet known. The answer still goes back to the sender, and the host is not taken from it.
- **`netdebug64-test`'s third boot:**
  1. The gdb-stub kernel, with QEMU forwarding a free UDP port to the card's 6667.
  2. When the kernel says it waits over the network, gdb runs through `netdebug.py --gdb`. It reads the registers, walks the stack to `kernel_main`, reads stack memory, sets a breakpoint at `devices::offer`, continues to it, reads `rip` there, and detaches.
  3. Then the boot must finish, and the log after the stop must reach the host.
- **`gdb64-test`**, the COM2 stub on a BIOS boot, run again with this kernel.

## Results

2026-12-15, x86_64 under KVM:

| | |
|---|---|
| `netdebug64-test`, first run | failed in boot 1 (bug 1, the test's comparison); boots 2 and 3 not reached |
| `netdebug64-test`, second run | passed, all three boots |
| boot 3: the kernel | `[gdb] waiting for gdb over the network, on the kernel's card's UDP port 6667`, then `[gdb] going on`, and the boot finished |
| boot 3: gdb | stopped in `gdb::wait_at_boot`, called from `kernel_main` (main.rs:203); `rip`, `rsp`, the stack's memory; `Breakpoint 1, kernel64::devices::offer` called from `start_init`, `rip` there; `[Inferior 1 (Remote target) detached]` |
| `gdb64-test` (COM2, BIOS) | passed |

## Not done

- Other cards, and AArch64 (as netdebug-1).
- Several gdb sessions after each other in one boot work as on COM2 (a detach and a new `target remote`), but no test does it.

## Testing note

- Automated: `make netdebug64-test` (its third boot), `make gdb64-test`.
- By hand:
  1. Build the kernel with `--features gdb-stub`.
  2. Boot it under UEFI with `netdebug=10.0.2.15,10.0.2.2:6666`, QEMU's `-netdev user,id=d,hostfwd=udp:127.0.0.1:7777-:6667 -device e1000,netdev=d`.
  3. Run `tools/netdebug.py --gdb 1234 --kernel 127.0.0.1:7777`, then `gdb kernel64 -ex 'target remote :1234'`.
