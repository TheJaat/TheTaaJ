# ddk-1: the DDK - a third party's driver, built, signed, run and tested without the OS's source

*Journal entry · MaK-WSL, 2027-01-01. On `sdk-1` (4bba02bf4), unmerged. The design: `docs/design/ddk.md`, reviewed by independent reviewers in four rounds, and the code in a code review and a security review (their findings in the design's "Review" section and under Bugs below). TheTaaJ:
- `docs/design/ddk.md` (new): the API (0.x, unstable), matching, granting, signing and starting, the restart and reclaim contract, the harness, how it ships, security, tests, the review rounds.
- `user/src/bin/drivers.rs` (new): `drivers`, the packaged drivers' manager; `user/services/drivers.service`, `init.conf`, `list.rs`; `shell.service` uses `drivers` and `drivers.admin`.
- `user/src/bin/ddkcheck.rs` (new) and its manifest: the harness's client, the administrator's commands, the escape probe.
- `user/src/bin/init.rs`: the functions no row takes, of an allowed class, sent to `drivers`; the fact `packaged-devices`; hid's and i2chid's device copies without WRITE.
- `user/src/start.rs`: `start_driver`, `start_probe`, `packages_view`, `driver_line`; `user/src/device.rs`: `confined`, `dma_limit`; `session.rs` (`drivers.admin` admin-only), `shell/login.rs` (`drivers` a user's name).
- `devices/src/packaged.rs` (new): the declaration, its matching, the class allow-list; `pkg/src/packaged.rs`: `drivers` allowed to packages; `servicefile`: the fact.
- `ddk/` (new): the `taaj-ddk` crate; `sdk/templates/driver/` (new): the template (vrng, QEMU's virtio-rng-pci, and its client); `sdk/taaj-sdk`: `driver new/build/package/sign/run/test`; `sdk/make-sdk.py`: ships the crate, the guide and a `ddk 0.1` line in `VERSION`; `sdk/ddk-test.sh` (new), `Makefile`: `ddk-test`, `ddkcheck` on the disk.
- `usb.service`: its device granted `write` (EHCI's hand-off).
- `docs/ddk.md` (new): the driver developer's guide. `docs/who-does-what.md`: the Now row.

TheKernel (`ddk-1`): `abi::ddk` (the protocol: START, PING/PONG, the statuses, the lies, OPEN, the administrator's ops); device ops `CONFINED` (21) and `DMA_LIMIT` (22); `ROUTE` and `CONFIG_WINDOW` need the handle's WRITE right, `DMA_LIMIT` its DUPLICATE; `iommu::confines` asks that no RMRR names the function; `drivers` built into the image.*

## Why

A driver for TheTaaJ could only be written in this repository and built with the whole OS. Its drivers are already ordinary programs - each holds handles to its own device only, is restarted by a supervisor when it dies, and its clients wait meanwhile - so a third party's driver needs no more trust than a built-in one. The DDK makes that path open: a developer with the SDK alone writes a driver from a template, builds, signs and runs it, and a must-pass harness checks it survives a killed driver, a hung device, a lying device (bad descriptor index, lengths out of range, the used index far ahead, an interrupt storm), an unplug and replug, and that it cannot reach past its device.

## What changed

A third party can now write, build, sign, run and test a driver for TheTaaJ with the SDK alone, and the harness proves the template survives what a device or its driver may do wrong:

- **`drivers`** takes a PCI function no built-in row drives, of an allowed class, when a signed package's declaration (`/system/drivers/NAME.driver`) matches it - and only if an IOMMU confines the device (`CONFINED`: DMA translated, interrupts remapped, alone on bus 0, no RMRR). It gives the driver the device without WRITE or DUPLICATE, its DMA memory (the device's DMA budget lowered to it, `DMA_LIMIT`), its requests channel, and a control channel it pings on; it restarts a dead or hung driver with a backoff (at once for DEVICE_BROKEN), gives up after 5 deaths in 60 s, and keeps the memory, the requests and the processes in its hold so that its own restart loses nothing and strands no driver. A device whose declaration changed while taken is left undriven until the next start.
- **`taaj-ddk` 0.1** (unstable): the device, its registers, its interrupt (pings answered while waiting), its DMA memory, a modern virtio device's queues (checked: a descriptor never given is skipped, a length is cut to the buffer, a used index too far ahead breaks the queue), the requests and their answers, and the harness's lies, told by the library.
- **The SDK**: the template (`taaj-sdk driver new`, a virtio-rng driver and its client), `driver build/package/sign/run/test`, the guide `docs/ddk.md`; `make ddk-test` runs the whole path outside the tree.
- The kernel: `CONFINED`, `DMA_LIMIT`, `ROUTE`/`CONFIG_WINDOW` only with WRITE.

## Not done

- Real PCI hotplug (the kernel neither sees a slot's event nor tells a handle's holder its device is gone): the harness emulates unplug and replug (`lies gone`, then `off`).
- Drivers for devices behind a bridge, or multi-function: `CONFINED` answers only for a single-function device on bus 0 (in 0.1, most real PCs' devices are refused, and said so in the log).
- A bad index in range but not in flight (a completion told twice) is not lied in 0.1: the lie is always past the queue.
- Device handles that cannot be passed on: a driver may give its own device's handles to a client (its own authority only; restart step 1 resets the device).
- A package update taking effect while the system runs: the device is left undriven until the next start (device handles that cannot be passed on would allow it).
- Packaged drivers on AArch64 (the image and the harness are x86_64's); drivers in C (the crate is Rust's).
- A publishers' key directory (K106's lane): a developer's key in `/packages/trusted` is trusted as the system's own packages' key is (`docs/ddk.md` warns).
- `taaj::start::locate` (the shell's start by name) follows a package's symbolic link from its namespace's root, as `packages_view` did before the design's third review: not this step's change, noted for K106's lane.

## Bugs

Found by the boots (1-5, 21), by the code reviews (6-12, 19, 22), by the security reviews (13-15, 18, 20), and by the design's fourth review (16-17). Each is fixed in this branch; the later boots are the proof (Tests).

1. **The harness's device was never offered to `drivers`' declarations: `drivers` could not read /system at all.** Evidence: the first `ddk-test` run's boot 1 had no `[drivers]` line; with the lines added, `[drivers] the packages in use cannot be read (no packages service)` every 5 s, though `[packages] ready` came before. Cause: `packages_view`, `start_driver` and `start_probe` asked `taaj::services()`, which reads the startup flag a *program* is given; a service's names are one of the handles its file grants (`grant names send`, `drivers`' 5th), which `services()` does not read. Fix: the three take the names (`&Services`), and `drivers` passes its startup handle 5. Proof: the next boot said `[drivers] /system/drivers: 1 declaration(s)` and `vrng: started for 00:03.0`.
2. **`drivers` answered nobody once a driver ran.** Evidence: `ddkcheck: vrng: drivers did not answer (Err(TimedOut))`, and every admin request after it, right after `[vrng] ready`. Cause: `taaj::receive` waits when the channel is empty; `drivers`' pong loop received up to 8 times without asking first, and waited for the driver's next pong for ever. The library's `Requests::pings` did the same (a driver would have stopped serving at its first request). Fix: each `receive` is asked only of a channel `poll` says has a message (or a closed peer); the library's request loop exits when its requests channel's senders are all gone instead of spinning. Proof: the next run's `starts` - 50 requests, 50 OK.
3. **A driver waiting out a hung device was stopped as hung.** Evidence: the third run's `lies-index`, `hung-device` and `killed-mid-io` failed with `[drivers] vrng: no answer to a ping for 3 s - stopped as hung`, the driver killed again right after each restart. Cause: the library answered the manager's pings only between requests; a driver whose requests each wait the device's timeout (1 s), one after another, answered none for longer than three timeouts. Fix: `Interrupt::wait` (and the `gone` and `storm` lies' waits) also wake on the manager's channel and answer its pings; the template also never waits past a request's deadline, however often its interrupt fires. Proof: not this fix alone - the next run failed the same three cases, which found bug 21; with both, the ddk-test run below passes all ten.
4. **The template's declaration said QEMU's class wrong in the docs and tests**: virtio-rng-pci is class 00 ff 00 (`[pci] 00:03.0 1af4:1044 class 00.ff.00` in the boot log), not ff 00 00 as the design and the `packaged` tests said. The template matches by ids, so only the words were wrong; both fixed (class 00 is offered, only 00 01 is not).
5. **`drivers`' first boots were silent about why no driver started.** Fix: `[drivers] BB:DD.F (ids class ...): offered`, what `/system/drivers` holds each time it changes, and which device no declaration matches, each said once.
6. **`lies gone` was told from the driver's start** (code review 1, blocking): the template could never set its device up, was given up after 5 deaths, and `lies-gone`, `replug` and `escape` would have failed with it. Fix: `gone` is told from the driver's first wait for requests.
7. **A message longer than `drivers`' 256-byte buffer stayed in its channel for ever** (code review 1): `receive` refuses it and leaves it queued, the channel stays ready, and the loop spun while every client behind it waited. Fix: every receive buffer is `MESSAGE_MAX`, with room for handles, which are closed.
8. **LIES and ESCAPE on a given-up driver answered OK and started nothing** (code review 1). Fix: one `again` for RESTART, LIES and ESCAPE, which takes a given-up driver back with a new requests channel.
9. **The lie cases passed even if no lie reached the driver, and a device that finished before the driver waited was never lied about** (code review 1). Fix: the lies are told at each `take_used` too; `index` and `jump` need at least one answer that is not OK. Also: `storm` kept no deadline (fixed), the escape regex accepted any refusal (it needs `writing 0x100000`), the harness failed a boot on a refusal that is retried (only one for good counts).
10. **Small ones from code review 1**: INFO's reply described wrongly in `abi`; a KILL during the probe hid the next death; a START that cannot be made left the driver waiting for ever (now a death).
11. **A declaration that could not be read was taken for one gone** (code review 2): the packages service away would have let the device go and closed its clients' requests. Fix: `declarations` says whether it read everything; only a complete read lets a device go.
12. **The escape probe was never stopped, and made `drivers` wake every tick** (code review 2). Fix: the probe is not pinged, and is stopped after 60 s. Also: "no DMA memory" after a package update is tried again (the old memory may not be freed yet), not refused for good; the "no channel" path closed its memory.
13. **One driver, or any client, could starve the others** (security review): `drivers` served only the channel its wait named, the lowest ready; a driver flooding its own control channel, or a client flooding `drivers`, kept the rest unread, and other drivers were killed as hung. Fix: each wake looks at everything, a bounded amount (the administrator, then each driver, then the clients).
14. **A driver could pin up to 8 MiB of DMA memory** (security review): its own copy of the device may ask DMA memory (`DMA` takes no right), up to the kernel's budget. Fix: a new device op, `DMA_LIMIT` (22), lowers a device's budget, never raises it; `drivers` lowers it to what the declaration asked once it has that memory, and refuses to start a driver if it cannot.
15. **The escape probe's DMA case passed for the wrong reason** (security and code review 1): 4096 pages are refused for their size, whatever the budget. It asks one page now, and tries to lower the budget (refused: see 16).
16. **A driver could lower its device's budget to nothing** (design review 4), and the next declaration's driver would get no memory: `DMA_LIMIT` needs the handle's DUPLICATE right, which `drivers`' copy has and the driver's not.
17. **A package updated while `drivers` ran wedged its device** (design review 4): the old declaration's hash refused the new program at every start, counted as deaths, and the driver was given up. Fix: a start refused because the declaration changed or went lets the device go (its clients told) and leaves it undriven until the machine starts again - not at once, as first built: the old driver may have passed its device's handles to another package's client, which could then reach the new driver's memory through the device (the second security review).

18. **`drivers` busy itself counted as another driver's silence** (security review 2): reading a large image (up to 512 MiB) in the main loop delayed every pong, and a driver with `timeout = 1` would be stopped as hung. Fix: the pongs that came meanwhile are read before any driver is stopped as hung.
19. **Two threads of a driver could both take one ping** (code review 3): the one that lost waited in `receive` until the next ping, its interrupt or requests stalled. Fix: each look at the manager's channel and its receive are held together under a lock; a channel that cannot be read is not waited on again.
20. **"Undriven until the next start" did not survive a restart of `drivers`** (security review 3): the refusal lived in its memory, and a device kept under another declaration's hash was let go and taken by the new one. Fix: `release` keeps `released.KEY` in the hold; `take` refuses a device with that mark, or with entries kept under another declaration.
21. **No ping was ever answered.** Evidence: the full harness run after the pings fix still failed lies-index, hung-device and killed-mid-io, with "[drivers] vrng: no answer to a ping for 3 s - stopped as hung". A boot with the library printing each wake and each PONG showed the driver woken by every ping and answering it, with `send` failing every time (`pong at 1538 false`). Cause: init gives a program's standard input with RECEIVE only (`user/src/bin/init.rs`, the STDIN grant), and the library answered on standard input; the passing cases were all shorter than three times the timeout. An end cannot be sent through its own channel (K66), so a copy of standard input with SEND could not go in START either. Fix: `drivers` makes a second channel for the pings and sends the driver's end as START's fourth handle; the library takes it from there and closes standard input, and `drivers` closes its end of standard input once START is sent. Proof: the ddk-test run below.
22. **Small ones from code review 3**: ESCAPE while the probe runs answers BUSY (it used to start the driver instead); a declaration over the size limit is refused as too long, not cut and refused for its hash; `start_probe` closed neither name when only one was found.

The design's own rounds (1-3: 3 blocking, 11 should-fix, all taken before any code) are in `docs/design/ddk.md`, "Review".

## Tests

- `make ddk-test` (SDK sha256 c0f2da016b9b10084a96f3c06936411b04bf9b1e33d71f414d0b77b215755750), in a boot slot (`boot2.sh`) under KVM, with the tree hidden by a mount namespace: **passed**. The template: 10 of 10 - starts (50 of 50 OK), lies-index (10 answered DEVICE_HUNG, none stopped), lies-length (10 OK, cut), lies-jump (10 DEVICE_LIED), lies-storm (10 OK), lies-gone (10 DEVICE_GONE), replug (10 OK), escape (none of 10 ways out worked; the IOMMU refused the device's write at 0x100000), hung-device (5 OK, 7 DEVICE_HUNG, none stopped), killed-mid-io (2 kills, 2 starts, no request unanswered). **The broken variant** (trusting the used ring's descriptor id): caught at lies-index - the driver panicked (exit -2), 4 requests unanswered.
- The runs before it: 7 of 10 twice (bugs 3 and 21); a boot with the library's pings traced found bug 21.
- Host tests: `devices` (packaged: 4), `ddk --no-default-features` (3), `kernel/abi` (ddk: 2), `servicefile` (90) pass; `tools/journal-check.py`, `tools/marker-check.py` pass.
- Not run: `make test64` (the brief: never), AArch64 (no packaged drivers there).

## Testing note

In the tree: `make sdk`, then `flock /tmp/taaj-test64.lock flock /tmp/taaj-build.lock make ddk-test`: `ddk-test: passed - the template driver made, built, signed and passed the harness outside the tree; the broken variant failed at lies-index` (three boots under KVM).

By hand, anywhere outside the tree:

```sh
tar -xJf build/sdk/taaj-sdk-1.0-linux-x86_64.tar.xz -C /var/tmp
export PATH=/var/tmp/taaj-sdk-1.0-linux-x86_64/bin:$PATH
cd /var/tmp && taaj-sdk driver new vrng && cd vrng && taaj-sdk driver test
```

It prints a PASS line for each of `starts`, `lies-index`, `lies-length`, `lies-jump`, `lies-storm`, `lies-gone`, `replug`, `escape` (boot 1), `hung-device` and `killed-mid-io` (boot 2), and writes `target/taaj/test/report.txt`. `taaj-sdk driver run` boots the same machine with the window: in its terminal, `vrng-read 16` prints 16 random bytes in hex, `ddkcheck list` shows `vrng` running for `00:03.0`, `ddkcheck kill vrng` and then `vrng-read 16` again shows it started again; the log has `[drivers] 00:03.0 (1af4:1044): vrng (...), 4 KiB DMA at ..., confined by the IOMMU`.
