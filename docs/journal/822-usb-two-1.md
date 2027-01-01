# Two USB controllers, and more than 8 devices on each (usb-two-1: K76)

*Journal entry #822 · MaK-WSL, 2026-12-14. On `boot-stick-1`. Milestone 1 part A: what a real PC needs, built and tested in the simulated one.*

## Why

Many PCs have two xHCI controllers: AMD's have one in the processor and one in the chipset, and Thunderbolt brings one of its own. TheTaaJ drove the first on PCI only. On such a PC half of the ports on the case would have been dead, and nobody can tell from outside which half. With the keyboard or the boot stick in a dead one, the first hand test on a real PC would have stopped at the prompt.

A controller also gave a place to 8 devices at most. A laptop uses up several before anything is plugged in (camera, Bluetooth radio, card reader), and a hub is a device too.

## What it is

- **A second `usb` process** (`usb2.service`, `program usb`), with the second controller's registers, interrupt and DMA memory, and its own sticks' buffer. The program is unchanged and knows of one controller. A fault on one controller costs the other nothing, and each driver is restarted alone.
- **The same class drivers.** `usbhid`, `usbstorage`, `usbserial` and (`usb-net-two-1`) `usbnet` have a channel to each. Two copies of `usbstorage` would each have had to choose the system's disk and name sticks `usb.disk`, without knowing of the other.
- **Numbers told apart** (`usb::class::controllers`). Each controller counts its slots and ports from 1. On the way in, the second one's slots are moved up by 32 and its ports by 100 (`Message::from_controller`); a request is moved back (`for_controller`). A slot no controller gives is refused, since it could pass for a device on the other. In the logs, the class drivers say "port 103" for the second controller's port 3; `usb` itself says "port 3".
- **`Welcome` is one controller's.** When a bus driver starts again, only its own devices are forgotten.
- **Choosing the system's disk waits for both** controllers to say what is plugged in, for 3 seconds at most (`HELLO_TICKS`). A controller that never starts must not keep the system from a disk on the other.
- **No second controller:** init closes the other end of its channels, so the `Hello` fails at once and nobody waits.
- **16 devices** on each controller (`xhci::SLOTS`). Its DMA memory follows from the layout now (101 pages, was 69), not from a number written twice.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| Where two controllers meet | In the class drivers, one channel each | One `usb` program with two controllers: every loop, timeout and interrupt in it would handle both, and one stuck controller would hold up the other |
| The numbers | Moved by the receiver | A controller number in every message: the bus driver would have to be told which it is, and every class driver changed |
| The limit | Two | As many as there are: needs services made at run time, K76's manager program |

## Bugs

1. **The second controller's devices did not exist.** Evidence: `Kind::Usb.most()` was 1, so init said the second was not driven. Fix: as above. Proof: `usbtwo64-test`.
2. **A key held while its keyboard went away stayed down for ever.** Older than this branch: usbhid has done it since a keyboard could be pulled out. Found by `usbtwo64-test`'s first run.
   - Evidence: `service restart usb2`, typed on the second controller's keyboard, then the next line. The shell ran two empty lines, then `echo after the secondecho == end ==` as one: the Enter between them was lost.
   - Cause: the Enter that started the restart went down, and its "up" never came, because usbhid forgot the keyboard without a word. The display repeats a held key itself (K116), hence the empty lines. And it takes a press of a key it holds for a keyboard's own repeat, hence the lost Enter.
   - Fix: a keyboard that goes lets its keys go (`BootKeyboard::let_go`), and a mouse its buttons (a drag would never have ended).
   - Proof: the host test `a_keyboard_that_goes_lets_its_keys_go`; `usbtwo64-test` holds Enter for 1.5 s across the restart.
   - Left: `usbhid` itself ending with a key down. The new one does not know what the old one had told.

3. **usbnet took the last adapter plugged in at its start, not the first** (`usb-net-two-1`). With two there, it announced both as `nic.usb` and served the second. Seen in the code while adding the second controller. Now the first is served, and the next is refused with a line in the log, as one plugged in later always was.

## Not done

- The second controller's Bluetooth radios and speakers are named in the log and not driven. (Network adapters: done in `usb-net-two-1`, on `big-mount-1`. On a PC whose own network card has no driver, a phone's tethering is the way to the network, from any port.) Their class drivers have one channel still.
- Selective suspend's policy (K83) goes to the first controller only.
- A third controller.

## Testing note

- Automated: `make usbtwo64-test` (in `make test64`), three machines at once: `both` (twelve devices on the second controller, hubs in a row, a serial and a network adapter, each driver restarted), `silent` (the second driver stopped), `system` (started from a stick on the second). Host: `cd usb && cargo test` (`two_controllers_devices_are_told_apart` has every message), `cd devices && cargo test`.
- "port 51" and up in `[usbhid]`, `[usbstorage]` and `[usbserial]` lines is the second controller's port 1 and up, "port 101" the third's, "port 151" the fourth's (50 apart since K76 step 2, `usb::class::controllers::PORTS`; "port 101" was the second's when there were two).
- By hand: on a real PC, a keyboard in every port in turn (`docs/milestones/real-pc-list.md`).
