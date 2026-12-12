# USB 3's debug port: the xHCI Debug Capability, host-tested (dbc-1: K226's first part)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09. The user's day of development: Track E's third branch. K226 is one of the items added that day ("debugging on the real PC", docs/items/era-15.md on `lanes-1`).*

## Why

- **A laptop has no serial port.** Everything TheTaaJ says while it starts - and everything it says when it stops - goes to COM1, which a test machine and a desktop have and a laptop has not. Without it, a crash on a real laptop leaves nothing behind but a frozen screen.
- **The xHCI controller has the answer built in:** its Debug Capability turns one USB 3 port into a USB *device* - a serial line to another computer over an ordinary USB 3 or USB-C cable (A-to-A, or C-to-C). Linux uses it for exactly this (`xhci-dbc`, `earlyprintk=xdbc`), and every Intel xHCI since Skylake has it.

## What changed

**`usb::dbc`** (new, in the `usb` crate, beside `xhci`):
- `find`: the capability (ID 10) among the controller's extended capabilities, walked from HCCPARAMS1's xECP, a list that points at itself ending after 64 steps.
- `Dbc::start`: the DbC switched off first (a firmware's or an earlier kernel's may be on with other rings), then its own three pages set up - the info context with four USB string descriptors (languages, "manufacturer", "product", serial), the bulk OUT and IN endpoint contexts (1024-byte packets, the burst the DbC says it takes), an event ring of one segment, the two transfer rings - and the ids. Then on (DCE), with link-status events, and the port enabled as Linux does. It never waits for the other side.
- **Linux's ids** (vendor 0x1d6b, product 0x0010, protocol 0), so that the computer at the other end, running Linux, binds its `usb_debug` serial driver and gives a `/dev/ttyUSB0` - no driver to write on that side.
- `poll`: the other side configuring the device (DCCTRL's run bit, its change cleared), the cable pulled (the port's connect bit), and the events - chunks sent, chunks received. Two register reads and a look at the event ring when nothing changed.
- `write`: up to 8 chunks of 512 bytes in flight; takes what fits *now* and says how much - nothing while the other side is not there, never a wait. `write_or_drop` counts what it could not take. `read`: what the other side sent, its 8 chunks queued again as they are read.
- **Silent when it cannot work:** `start` gives None without a DbC; `write` takes nothing without a cable or before enumeration. A log must never stop because a cable is missing.
- `xhci::Dma::size`, and `Ring::push` and `Event::from_trb` shared with the crate (they were private to `xhci`).

## How I checked it

**Host tests** (`usb`, 6 new, all 43 passed): a simulated DbC and the computer at the other end - the DbC's capability found after two others (and not found, and a looping list ended); the strings and ids as the other side reads them from the context, the endpoint contexts' words; nothing sent and no doorbell rung before the other side configures it, then a line received whole; 20,000 bytes of log through 8 chunks, `write` taking 4 KiB and then nothing until the other side reads, round the 64-TRB rings several times and received byte for byte; 40 messages from the other side read in pieces of 3 bytes with the IN chunks queued again; the cable pulled (nothing taken, `Waiting`) and plugged again (the rings go on), and `stop` switching it off.

**No boot test:** QEMU's xHCI has no Debug Capability. The boot tests with USB (`usb64-test` and the others) are unaffected: nothing outside `usb::dbc` calls it yet.

## Bugs

None found: the six tests passed on their first run. (One mistake of mine caught while writing, before any test ran: DCPORTSC was to be written with the enable bit cleared to clear the changes - which would have disabled the port. Written back as read instead: the change bits are cleared by writing 1, the enable bit kept.)

## What is still missing

- **The kernel's log sent there.** The log and its last words are Era 22's files, `ci`'s lane - TheJat-WSL's; told in the mailbox. The DbC needs the xHCI's BAR mapped in the kernel and three pages of DMA memory, and `usb`'s controller reset must leave it working (whether HCRST resets the DbC is to be read in the xHCI specification's 7.6 and tried on a real controller - not checked tonight).
- **The gdb stub** reading from it (`read` is there).
- **A real cable:** QEMU has no DbC, so this has met only the simulation. On a real PC the other side needs a USB 3 A-to-A or C-to-C debug cable (the power lines cut).
- Several event ring segments, a DbC that loses its configuration while chunks are in flight on the other side (they are dropped here, as on a serial line nobody listens to).

## Testing note

`usb`'s host tests (`kernel64-test`) include `tests/dbc.rs`; there is no boot test for the DbC.
