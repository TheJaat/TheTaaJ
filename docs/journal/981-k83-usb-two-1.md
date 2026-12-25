# USB selective suspend on the second controller too (k83-usb-two-1: K83)

*Journal entry #981 · MaK-WSL/devices, 2026-12-17, the night list's item 12. On `full-1218` (939df9ff0, TheKernel c7a82d2). TheJat-WSL's yes for the init lines: asked in mail 363, given in 271.*

## Why

power-usb-1 (entry 682) sends USB selective suspend's policy to the bus over one channel, `usb.power`: power's startup handle 4, usb's handle 7. usb-two-1 (entry 822) then gave the second xHCI controller its own `usb` process (`usb2.service`, the same program). Nobody gave that one the policy. It starts with none, and with no policy usb suspends nothing. So on a PC with two controllers, which AMD's PCs and those with Thunderbolt have, a device nobody drives on the second controller was never suspended.

## What changed

- **init** (`init.rs`) keeps a second pair, `usb2.power.tx`, next to usb2's other channels, and hands out its ends as `usb2.power.tx` and `usb2.power.rx`. With no second controller it closes usb2's end, as it does for usb2's class-driver links (K76). The pair is closed through `close_end` in `pair`'s own order, so an init started again gets the kept end back the same way round.
- **usb2.service** grants `usb2.power.rx` eighth, so it is handle 7, where usb.service puts `usb.power.rx`. The program does not change: it reads its policy from handle 7 whichever controller it drives.
- **power.service** grants `usb2.power.tx` after `usb.power.tx`, as handle 5. **power** (`power.rs`) sends the same policy to both buses, at the start and every minute. Each bus is said once, the first time its send works: `(sent to the bus)` and `(sent to the second controller's bus)`. A failed send is quiet and is tried again the next minute. That covers a closed end (one controller), a full queue, and a bus that is gone. power's wait includes the next sending when either channel is there.
- **The handles' places are checked** (TheJat-WSL's ask with the yes for init, mail 271). `devices::usb_power` names them: `BUS_HANDLE` (7) and `POWER_HANDLES` ([4, 5]). usb.rs and power.rs read those, not bare numbers. A host test, `the_service_files_put_the_channels_where_the_programs_read_them`, reads usb.service, usb2.service and power.service and finds each policy grant at that place. It also fails if a grant before it ends in `if` or `unless`: servicefile counts such a line only where the fact holds, which would move every later handle on other machines. Tried both ways: an extra grant in usb2.service fails it (`left: 8, right: 7`), and so does `if card` on power.service's `names` line.
- **usb-two-test** (TheKernel): the `both` machine gets a smart card reader (`usb-ccid`) on the second controller, port 3. Nothing here drives one. The checks: power's two "sent to" lines; the reader seen as "a smart card reader ... not driven", and that same port "suspended - nobody drives its device". The first controller has only a stick, which is driven, so that suspension can only come from usb2 having the policy. Counting usb's "selective suspend: devices nobody drives" lines would prove nothing: the first driver says it again at each minute's policy and after its restart.

## Bugs

1. **usb-two-test's new check looked for the reader at a port numbered from 100** (the first usbtwo64-test, 2026-12-18). *Evidence:* `FAIL: build/usbtwo-64.both: the second controller's smart card reader was not seen as not driven`. The log had `[usb] port 7: 08e6:4433, full speed, a smart card reader (class 0x0b) - not driven` and, two seconds after power's `(sent to the second controller's bus)`, `[usb] port 7: suspended - nobody drives its device (selective suspend)`. So the change worked and the check was wrong. *Cause:* only the class drivers' port numbers are moved up by 100 for the second controller (K76's `Message::from_controller`): `[usbstorage] port 101`, `[usbnet] port 106.3`. `usb`'s own lines number each controller's ports from 1, and I took the class drivers' numbering for usb's. *Fix:* the reader is the machine's one device nobody drives, so the check reads its port from its "not driven" line and wants that port suspended. A comment says why. *Proof:* the new check, run by hand on the failed boot's log, finds port 7 and its suspension. Then usbtwo64-test again (the Testing note).

No other bug found by review or by the tests below.

2. **power64's check took tmp's ready line for fs's answer** (not K83's code: the check from night-c1-fix-8).
   - **Evidence:** the second power64 boot at this branch's last code (round 17) failed: "build/power64.log.q35-reboot: fs did not go on without the disk driver that gave up". After the reboot the log has `[init] ahci ended (code 5) 5 times in 30 s - giving up on it`, then `[fs] ready: files in memory, up to 256 of 1024 KiB each, 8 MiB in all`, and only then `[fs] no disk (no disk (or its driver stopped)): files in memory only`. fs did what it should.
   - **Cause:** tmp and mnt are the fs program (`program fs` in their service files), with no disk by design, and they say their ready line as `[fs]`. The check wants the first `[fs]` line after the giving-up to be fs's "no disk", so one of their lines landing in between fails it. Which line comes first depends on when the services start.
   - **Fix** (TheKernel, `power-test.sh`): while fs's answer is awaited, `[fs] ready: files in memory, ...` lines are skipped. Any other `[fs]` line is still the answer, and must be "no disk".
   - **Proof:** on the failed log (carriage returns stripped, as the test's `text` does), the old check fails (gave 2, went 2, bad) and the new one passes. With fs's line changed to another, or removed, the new check fails. A rerun of power64 is in the Boots.

## Boots

On this machine, under the test lock:
- At the first commit (a3eb35d8, TheKernel db51833): power64-test passed in 29 s and usb64-test in 43 s. usbtwo64-test failed on bug 1, which was the check's fault: the log already shows the reader suspended.
- At the fix (a88640e7, TheKernel 6d99aa2): usbtwo64-test passed in 110 s. Its log has `(sent to the bus)` and `(sent to the second controller's bus)`, the reader `[usb] port 7: 08e6:4433, full speed, a smart card reader (class 0x0b) - not driven`, and `[usb] port 7: suspended - nobody drives its device (selective suspend)`.
- At the handles' check (3a354e8a, TheKernel 6d99aa2): usbtwo64-test passed in 105 s. power64-test failed on bug 2, which was the check's fault.
- At bug 2's fix (TheKernel 7d3d9cc): power64-test passed twice (113 s with the build, then 27 s), and usbtwo64-test in 25 s.

## What is still missing

- A third controller and beyond: usb-two-1 starts two `usb` processes, no more, and this item follows it.
- The classes (HID, storage, serial, hubs) are still step 2 of usb-suspend-1, each to be proved by a boot. e1000's power states are TheJat-WSL's.

## Testing note

`usbtwo64-test` fails with "power did not send its policy to the second controller's bus" when power has no handle 5: check power.service's `grant usb2.power.tx send` and that init names `usb2.power.tx` in its table. `cargo test` in `devices` says first if a grant moved. "was not suspended" with both "sent to" lines present means usb2 did not read handle 7: check usb.service's `grant usb$n.power.rx receive` (one file of places since K76 step 2; usb2.service is gone), which must stay eighth (`devices::usb_power::BUS_HANDLE`).
