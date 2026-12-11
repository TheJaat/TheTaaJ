# A USB network adapter that comes and goes (net-usb-1)

*Journal entry #NNN · net-usb-1, written on TheJat-WSL, 2026-12-11, in the `network` lane; based on MaK-WSL's `usbnet-1` (the adapter's driver, `usbnet`, served as `nic.usb`) with `dns6-1` merged in (hosts-1 and net-rings-1 with it). Agreed with MaK-WSL in their mailbox 140, 141 and 146: the driver is theirs, the network service and service files mine.*

## Why

`usbnet-1` drives a USB network adapter - QEMU's usb-net, the dongles, a phone - and serves it with the card protocol everything else uses. But the network service looked up "nic", then "nic.2", once, at its start, asked each for INFO and waited for the answer, and ended if there was no "nic". An adapter is plugged in when someone plugs it in; its driver answers INFO only once one is there; another adapter brings the driver back with another address. And a machine whose only network is such an adapter never started the service at all (`when card`).

## What it is

- **`when FACT FACT...`** (servicefile): holds if any of its facts does; separate `when` lines must all hold, as before, and a `when` of one fact is as it always was. `net.service` says `when card usb`, and `uses nic nic.2 nic.usb files.look`.
- **`net::hotplug`** (host-tested): what an INFO answer or the driver's going means - `Attach`, `LinkUp`, `LinkDown`, `Replace` (another address), `Gone` - and how often to ask: every 2 s while nothing is attached, every second while something is (as the other cards' links).
- **`Stack::reset_interface`**: an interface given to another card, its number kept. Everything of the old card's goes: the routes through it, its neighbours and the frames held for them, its IPv6 (off until started again, its groups' generation moved on so that the card is told them).
- **Offloads per card** (K58): the stack kept one set, the first card's, for every interface - a segment cut for a virtio card would have gone to a USB adapter that cannot cut it. Each interface has its own now (`Stack::set_offloads_on`); a new interface, or one given to another card, has none until told. The second card is told its own; the adapter, which does none, nothing.
- **`taaj::nic`**: `Nic::ask_info` sends INFO and gives back the channel its answer comes on; `Nic::info_answer` reads it when it has come.
- **The network service** (`user/src/bin/net.rs`):
  - looks up "nic.usb" until it is there, every 2 s; asks it INFO, one question at a time, the answer's channel bound into its port (KEY_USB_INFO) - nothing waits;
  - on an answer, what `hotplug` says: an adapter gets an interface (the one it had before; the first, if there is no other card; else a new one), is listened to, its IPv6 started, DHCP asked if its link is up; its link down or back is said, DHCP asked again when back; another adapter, or its driver gone (its frames' channel closed - usbnet ends when another adapter comes), drops the interface for the next;
  - with no "nic" at all, starts anyway, its first interface kept empty for the adapter;
  - the cards' frames are per interface and may be absent (a USB adapter gone); a third card's frames have their own key. The adapter's link is not asked by `link` (with `Nic::info`, which would wait while its driver reads nothing).
- **`net-usb64-test`**: QEMU's PC with a virtio card and usb-net on xHCI, the adapter on a network of its own (192.168.7.0/24, so that a connection to 192.168.7.2 can leave by the adapter alone). DHCP through the adapter, a TCP connection to the host and back; the adapter pulled out through QEMU's monitor (`device_del`): its link down; another put in (`device_add`, another MAC): the old interface dropped, the new adapter taken, DHCP, and a TCP connection through it. With `NET_USB_ONLY=yes`, the same again with the adapter as the machine's only card - which needs init's change below.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| `when card usb` | A `when` of several facts holds if any does | A second line: `when` lines all must hold - that is AND, and changing it would change every service file; a new word (`when-any`): one more thing to learn for what reads plainly |
| Asking the adapter | One INFO at a time, its answer through the port; asked again when answered (every second) or, if none is out, every 2 s | A new INFO every 2 s whatever: the driver reads none until an adapter is there, so they would pile up in its channel (16 at most) and be answered all at once later; `Nic::info` with a short wait: every wait is a stop of the whole service |
| Where the adapter goes | Its own interface, kept: the first on a machine with no other card | Removing an interface: every other interface's number - routes, neighbours, sockets' choices - would move |
| Another adapter | The interface reset (`reset_interface`) and given to it | Keeping its address: another adapter may be on another network |
| A machine with no card | Started for the USB bus too, waiting with an empty first interface | Waiting before the loop: init's watchdog pings the service and would stop it as hung |
| The driver's frames closed | For the adapter: gone, its INFO's answer brings the next; for the other cards: listened to again, as before | Listening again for the adapter: the restarted driver answers nothing until an adapter is there, and `listen` would wait for ever |

## Bugs

- **On a machine with no card, init closes the network service's request channels** (`user/src/bin/init.rs`, `if card.is_none() { keeper.close_end("net.in", ...) }`), so net cannot be started there whatever its service file says: the first boot of the test said `[init] could not start net: InvalidHandle`. init is MaK-WSL's: asked for (see Not done). The test boots beside a card by default, and the adapter alone with `NET_USB_ONLY=yes`.
- **With no card, the name "nic" is still there, its channel closed.** Once init kept net's channels (tried locally), net looked up "nic", found it, asked INFO, and ended: "the network card's driver cannot be reached". A closed channel (PeerClosed) now means no card, and net waits for the adapter; any other failure ends it as before, so that init starts it again.
- **A second card's offloads were the first's** (since K57): found while reading what a USB adapter beside a virtio card would be sent. Per card now, host-tested: the hint goes only to the card that takes it.
- **My first plan would have stopped the service once a second.** `link` asks every card's INFO synchronously, once a second; after another adapter, usbnet starts again and reads nothing until one is plugged in, so each of those questions would have waited out its time. Found reading `link` before writing; the adapter's interface is left out of `link`, its link known from its own INFO answers.
- **Listening again after a driver's going would have waited for ever** for the same reason (`listen` loops until it is answered). For the adapter, its frames' channel closing is `hotplug::Plug::lost`; the next adapter's INFO answer brings the next listen, once.

## How I checked it

- **Host:** `net`, 141 (4 new: each card left only what it does itself; `hotplug` none-up-down-new-MAC and the driver gone; `reset_interface` - routes, neighbours, held frames, IPv6 and its groups' generation, the other interface untouched). `servicefile`, 12 (1 new: `when card usb` with and without each fact, an `unless` beside it, a second `when` line still AND, a fact not known, `unless` of two refused); its coverage 100% of lines, as before.
- **Boot tests** (one at a time, under the lock): net-usb64 beside a virtio card - the adapter's own DHCP (192.168.7.15), TCP to 192.168.7.2 through it, `device_del` and its link down, `device_add` with another MAC, the old interface dropped, the new adapter taken (192.168.7.16: another MAC, another lease) and TCP again. The adapter alone (`NET_USB_ONLY=yes`) with init's one-line change applied locally and taken out again: `[net] no network card's driver: waiting for a USB adapter`, 10.0.2.15, TCP to the host, the same pull-out and replacement (10.0.2.16), TCP again - passed. Then, one at a time: tcp64, route64 (two cards, each with its own offloads now), net64 (the link pulled and put back), kill64 (the card's driver killed: listened to again), e1000-64-tcp, boot64 - all passed. usb64 failed, twice, on usbserial's check (`[lost 6421 bytes]`: the system log's first line dropped from its 8 KiB outbox); it fails the same way on usbnet-1 itself (`[lost 6917 bytes]`), so it is not this branch's - told to MaK-WSL. Host: `net` 141, `servicefile` 12, idl-check, unsafe-check.

## Not done

- **init's side, for a machine whose network is a USB adapter alone** (MaK-WSL's `init.rs`): keep net's channels when net will run - `if card.is_none() && usb_controller.is_none()`, or better, whether `net.service` runs (`file.runs(holds)`), so the two cannot disagree again. Then `NET_USB_ONLY=yes` can be the test's default.
- **init starts `net` before `usb` and `usbnet`** (init.conf, MaK-WSL's): harmless now - the service looks for "nic.usb" every 2 s until it is there - but on a machine with a USB bus and no adapter it looks for ever, one registry question every 2 s.
- **A link down drops no address** (as for the other cards, K32): a connection may carry on if the same adapter comes back. Only another adapter drops the interface.

## What I learned

The hard part of hot-plug was not the plugging but the waiting: every place the service asked a card something and waited was harmless while cards were always there, and a stall once a card could be absent.

## Testing note

Start: `make run64 RUN_NET="-device qemu-xhci,id=nx -netdev user,id=u0 -device usb-net,bus=nx.0,netdev=u0"` - a USB adapter in place of the card.

| Type | You should see |
|---|---|
| (the boot log, the adapter the only card) | `[net] no network card's driver: waiting for a USB adapter (nic.usb)`, then `[net] a USB adapter 52:54:...`, `[net] the USB adapter 52:54:... is 10.0.2.15/24, ...` |
| `cnet send 10.0.2.2 PORT hello` (with a host listening) | the line back |
