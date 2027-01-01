# k76-devmgr-2: a place per USB controller and card, made from the device table; four controllers; device-tree rows

*Journal entry · TheJat-WSL, 2026-12-25. K76 step 2 (handed over by MaK-WSL, mail 583; claimed as k76-devmgr-2). On k76-devmgr-1 (not merged) with origin/main merged in (nothing new). TheTaaJ: servicefile/src/lib.rs, servicefile/src/tests.rs, servicefile/tests/user_files.rs, devices/drivers.table, devices/src/{lib,table,usb_power,power}.rs, usb/src/class.rs, usb/src/tests/mod.rs, user/services/{usb,card,power,usbhid,usbstorage,usbserial,usbnet}.service, user/services/init.conf and list.rs (usb2.service and card2.service gone), user/src/bin/{init,usbhid,usbstorage,usbserial,usbnet,power}.rs, Makefile (usbmany64-test), documentation/08 and 14, docs/items/era-15.md, docs/lanes.md, docs/tier1-tests.md. TheKernel: scripts/usb-many-test.sh (new), scripts/usb-two-test.sh.*

## Before starting (no rework)

- K76's row (docs/items/era-15.md) and k76-devmgr-1's journal: step 1 made the table data (`devices/drivers.table`, checked when init is built); its "Left" is this step - init's fixed places (`card`/`card2`, `usb`/`usb2` with hand-numbered startup handles, `target.in*`), more than two USB controllers, device-tree matching.
- Branches: `git branch -r | grep -i k76` - only `origin/k76-devmgr-1` (814117822, TheKernel 26bea6ad), not in main; built on. origin/main (831046758) was already in it: the merge was empty.
- The loop agreed in mails 388/292 (MaK's proposal 3): "one loop over controllers x class drivers ... service files grant usbX.link* by pattern ... MOST can go to 4". That is what this step builds; usbbt and usbaudio taking the other controllers is left (below).
- No EHCI or UHCI driver exists (`grep -ril 'ehci\|uhci' usb user/src`: nothing), and no item for one (`git grep -i ehci -- docs/items`: nothing). "xhci/ehci/uhci as found" is therefore xHCI controllers, as many as the table drives; an EHCI controller is matched by no row and left alone (the new boot has one).
- The kernel gives init device-tree devices only as virtio ones (`mmio` messages, `MmioDeviceInfo`: kind, version, registers - no compatible string; kernel64/src/main.rs, `b"mmio"`). Matching a board's own device by its compatible string needs a new message from the kernel: an ABI change, not made here (the brief: ask nothing new of the ABI).

## Design

**Files of places** (servicefile). A service file may say `instances KIND` (KIND in `servicefile::KINDS`: usb, card): it is then started once per place of that kind, as `NAME`, `NAME2`, `NAME3`... - as many as the device table's `kind` line says. In its lines `$n` is the place's suffix (nothing for the first, `2`, `3` after) and `$.n` the same with a dot (`nic`, `nic.2`). A line `each KIND FROM LINE...` in any other file is LINE once per place from FROM on: a class driver's channel to each controller. Facts follow the places: `usb` is the first controller, `usb2` ... `usb9` the others (`is_fact`, `place_fact`; the old facts `usb2` and `card2` were dropped from FACTS, being places now).

`servicefile::expand(text, number, most)` turns a file into the plain file of one place: `instances KIND` becomes `place KIND N` (read into `Service::place`), `$n`/`$.n` are filled, `each` lines are repeated; `places(name, text, most)` gives every place's (name, text). `service()` refuses a file read without it - an `instances` or `each` line, or a `$n` left - so a file of places can never be started as one unexpanded service. Lines keep their numbers (except after an `each` line that gives other than one line), so an error still says the file's line.

    # usb.service
    instances usb
    program usb
    when usb$n
    grant usb$n.device none
    grant usb$n.hid.link send receive
    ...
    # usbhid.service
    grant usbhid.link send receive
    grant keys.out send
    grant display.tx send
    grant usbhid.ping.rx receive
    each usb 2 grant usbhid.link$n send receive

The names the first two places had stay (`usb.hid.link`, `usb2.hid.link`, `usbhid.link2`, `card2.in`, `nic.2`, the services `usb2` and `card2`), so the keeper's names, the tests' `service restart usb2` and route64's `card2` are unchanged.

**init.** Cards and USB controllers are kept in a place each - `cards: Vec<Option<...>>` and `usb_controllers: Vec<Option<UsbController>>`, as long as the table's counts - instead of `card`/`card2`, `usb_controller`/`usb2_controller` and their buffers. Their channels are made in one loop per kind, named by place (`place_name`), into `placed`, which init's handle lookup searches beside its fixed table (40 names left it). Absent places past the first close their class drivers' ends as usb2's were. The description message, the cards' `info`, the `$cardN` program, the facts and the held-pin list all go by the service's place (`Service::file.place`) instead of its name. The services are expanded once at start (`service_texts`); a file needing no change keeps its own static text.

**Four USB controllers.** `usb::class::controllers::MOST` is 4 and the table says `kind usb 4`; the table's check is now `kind usb` at most MOST (was: exactly), so fewer is a table line alone. Slots stay 32 apart (4 x 32 = 128 of 255); ports are said 50 apart (were 100): the second's from 51, the third's from 101, the fourth's from 151 - four times 100 does not fit a port's byte. The class drivers' links come from their startup handles one per place after the first (usbstorage's disk channels move after them: 4 + MOST - 1). power gets a channel to every controller's usb (`each usb 1` at handle 4), so config.windows and power.profile move after them (`devices::power::PROFILE_HANDLE` = 5 + the table's count: 9).

Radios (usbbt) and speakers (usbaudio) stay on the first controller only, as they were: usbbt's end goes in the first's description alone; every usb place is granted an audio link (one file), and past the first its far end is closed - only the first has a sound buffer.

**Device-tree rows.** The table reads `dt COMPATIBLE` (`Match::Dt`), refused for `virtio,mmio` (those are `mmio KIND`) and on two rows; `devices::for_dt(compatible)` takes the property as the tree holds it (NUL-ended strings, most particular first) and returns the driver of the node's first string any row names - Linux's order, whatever the rows' order. `usb` keeps its class check, so a `dt` row for it is refused (it drives PCI controllers). The real table has no `dt` row: nothing would send init such a node yet.

## Security

Each driver gets what it got: a usb place its own controller's device handle, its own DMA memory, its own sticks' buffer and its own channel to each class driver - the narrow channels per instance asked for; a class driver gets one channel per controller, nothing else. Grants stay positional and checked against the program's reading place by host tests (devices' `grant_lines` expands `each` and `$n` as servicefile does). A file of places can name only a kind in KINDS and only places the table has; `$n` outside a file of places is refused. No handle, right or name is new beyond the per-place copies of existing ones.

## Bugs

1. **A hand mutation survived: `for_dt`'s filter of empty names was dead code.**
   - **Evidence:** with `.filter(|name| !name.is_empty())` removed (D7 below), all 175 devices tests passed.
   - **Cause:** no row can name the empty string (a table word is never empty), so an empty piece between two NULs never matches anyway.
   - **Fix:** the filter removed; the test's `b"\0\0"` and `b""` cases still pin that such a node gets nothing.
   - **Proof:** the dt test passes; the mutant is now the code.

2. **usbnet ended at its first look on a machine with fewer controllers than places.**
   - **Evidence:** usbtwo64-test's two-controller machine: `[process] 83 "usbnet" exited with code 3`, five times, then `[init] usbnet ended (code 3) 5 times in 30 s - giving up on it`; no `[usbnet]` line, and the test failed "the second controller's network adapter was not served". In usbmany64-test (all four places filled) usbnet ran.
   - **Cause:** usbnet dropped the second link alone when its Hello failed (`if !usb.tell(1, ...)`); the third and fourth places' links, whose usb ends init closes where there is no controller, stayed, and `Usb::next` took a peer-closed channel's receive error as "init's channel closed: the system ends" - exit 3. usbhid, usbserial and usbstorage already tried every place's Hello (this step's loops).
   - **Fix:** Hello on every place after the first, each link dropped if it fails.
   - **Proof:** usbtwo64-test again (below).

## Tests

Host:
- `servicefile`: `cargo test --release` - 58 unit tests (4 new: a file of places is one service per place, `each` lines, strictness, place facts) and the 5 of tests/user_files.rs (`make user-files-check`), which now read every file of places for every place the table has (`table_most` reads devices/drivers.table).
- `devices`: 175 tests; new `a_device_tree_node_is_matched_by_its_most_particular_name`, dt form errors, `five USB controllers` refused / `three` allowed in the table's mutation test, the usb and power handles checked for each of the four places.
- `usb`: 147 tests; new `every_controllers_devices_are_told_apart` (slots and ports for each of four, said 1, 51, 101, 151).
- `make user64` and `make user-aarch64`: no warnings. `cargo clippy --all-targets` in servicefile: nothing new (one older warning in stop.rs).

Hand mutants (each alone, then restored):
- servicefile: M1 `$.n` without its dot; M2 `each` from FROM+1; M3 `usb1` a fact; M4 the unexpanded-`$n` refusal off; M5 one place fewer; M6 `usb02` a fact; M7 a place beyond the table allowed; M8 place facts not facts - each fails a test.
- devices/usb: D1 `for_dt` by rows' order; D2 the dt overlap rule off; D3 `kind usb` bound off by one (the build stops); D4 `power_handle` off by one; D5 power.service's `each usb 2` for `each usb 1`; D6 `dt virtio,mmio` allowed; D8 ports 100 apart (the build stops) - each caught. D7 survived (bug 1).

Boots (KVM, each in the shared boot slot, one at a time):
- `usbmany64-test` (new): **passed** (before and after bug 2's fix). `[init] device 00:05.0 (1b36:000d): usb, usb 1 of 4` to `00:08.0 ... usb 4 of 4`; four `[usb] xHCI 1.0 controller at 00:0N.0` lines; `[init] started: ... usb usb2 usb3 usb4 usbhid ...`; `[usbstorage] port 101: served as usb.disk`; power's policy "sent to" each of the four buses; "typed on the fourth" and, after `[init] stopped usb4, when asked` / `[init] started usb4, when asked`, "after the fourth". The EHCI controller (8086:293a, `[pci] 00:09.0 ... class 0c.03.20`) got no line from init.
- `usbtwo64-test`: failed first (bug 2), then **passed** - the second controller's sticks, serial and network adapters at ports 5x, both restarts, the policy on both buses, the system's stick on the second controller.
- `devmgr64-test`: **passed** - three virtio disks, two e1000s from card.service's two places; card2 killed and restarted on the same device (00:05.0, 52:54:00:12:34:57).
- `route64-test`: **passed** - two cards, two networks (card2 started by name, as before).
- `nvme64-test`: **passed** - including power's profile on `power.profile`, whose handle moved from 7 to 9.
- `usb64-test`: **passed** - one controller's keyboard, mouse, sticks, the stick as the system's disk (usbstorage's disk channels moved after its link handles), radios and speakers' paths unchanged.
- `power64-test`: **passed** - power started with its handles in their new places; services stopped in order.
- `aarch64-test`: **passed** (all its boots; `make user-aarch64` built without warnings).
- `boot64-test`: **passed** (with smp64-test before it).
- `quickboot64-test`: **passed** (its first run stopped compiling a C program: /tmp, a RAM disk shared by every lane, was full - another project's 9.3 GB; run again with TMPDIR in the worktree).

## Not done

- **EHCI and UHCI controllers** are not driven: there is no driver for either. Such a controller is matched by no row and left alone (usbmany64-test has one). A driver each is new work (an item of its own: the table row, the `usb` place and the class drivers' protocol are ready for another bus driver).
- **Device-tree devices other than virtio's** cannot reach init: the kernel sends only `mmio` messages for `virtio,mmio` nodes, without compatible strings. Matching them (`dt` rows, `for_dt`) is ready in the table; the kernel's message for such a node (its compatible bytes, registers, interrupt) is a new ABI message - not made, per the brief; to propose.
- **The disks' places** (`target.in`, `.2`, `.3`, `devices::TARGETS`, init.conf's `install.disk.N` lines) stay as they were: they already are a loop over an array, but their names and count are still fixed beside the table's `kind disk 4`.
- **usbbt and usbaudio** take only the first controller's radios and speakers (as before this step): each would need a channel per controller and to tell them apart, as usbhid does.
- Cards stay at most two: net drives two networks (`nic`, `nic.2`); the place is made from the table, the bound is net's.

## Testing note

Host: `cd servicefile && cargo test --release`; `cd devices && cargo test --release`; `cd usb && cargo test --release`.

Boot: `make usbmany64-test` - one PC with four `qemu-xhci` controllers (a mouse on the second, a stick on the third, a keyboard on the fourth) and an `ich9-usb-ehci1`. The log has `[init] device 00:0N.0 (1b36:000d): usb, usb 1 of 4 (drivers.table)` up to `usb 4 of 4`, nothing for 8086:293a (the EHCI), `[init] started: ... usb usb2 usb3 usb4 ...`, `[usbstorage] port 10N: ... served as usb.disk`, power's `(sent to the fourth controller's bus)`; typed lines arrive from the fourth controller's keyboard before and after `service restart usb4`.

By hand: `qemu-system-x86_64 ... -device qemu-xhci,id=a -device qemu-xhci,id=b -device qemu-xhci,id=c -device qemu-xhci,id=d -device usb-kbd,bus=d.0`, then at the shell `service list` shows usb, usb2, usb3 and usb4 running; `service restart usb4` and the keyboard types again.

`make usbtwo64-test` checks the second controller's devices as `port 5N` now (was `port 1NN`).
