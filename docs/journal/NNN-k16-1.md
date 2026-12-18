# A disk's driver told to stop flushes and shuts its disk down first (k16-1, K16)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-18 (K16, the drivers' half of a clean shutdown; the user's "keep developing next"). From `main` (85e38ce33). TheTaaJ only: `taaj::stop` (new), `block_service`, `usbstorage`.*

## Why

Since stop-1 (entry 530), init stops a service with SIGTERM, then its grace (3 s; at shutdown at most 10 s for all), then SIGKILL. That happens at shutdown and on `service stop`. The watchdog still kills at once.

No disk driver caught SIGTERM, so each one ended the moment it came. That was harmless only where someone had flushed the disk first:

- **The system disk was safe.** `disk.service` has `finish shut-down disk.out`, and `usbstorage.service` the same `if usb-disk`. So at shutdown init asks SHUT_DOWN before the TERM (entry 296). The drivers' SHUT_DOWN already does the right thing (entry 264):
  - NVMe flushes, then shuts the controller down (CC.SHN, waiting for CSTS.SHST).
  - AHCI does FLUSH CACHE, then STANDBY IMMEDIATE.
  - virtio-blk flushes when the device has a write cache.
  - A USB stick gets SYNCHRONIZE CACHE; SD gets the card's flush.
- **A USB stick mounted for data was not safe.** It has no `finish` line, so at every power-off and reboot its driver was ended by the TERM with whatever its write cache held. That is the one case seen in practice; sticks keep writes in RAM.
- **Any disk on `service stop`**, and a second AHCI disk if it were ever a service of its own, were the same.

Writes a client had been told were done (a FLUSH answered) were never at risk. Writes done but not yet flushed were, and a stick's are the slowest to reach the flash.

## What changed

**`taaj::stop`** (user/src/stop.rs, new): SIGTERM caught, for a service that must finish before it ends.

- **`catch()`** installs a signal entry for SIGTERM only; every other signal stays at its default.
  - The entry is a few instructions per architecture (x86_64, AArch64, RISC-V, as the shell's): it keeps the context register, aligns the stack, calls a Rust function, and returns through SIGNAL_RETURN.
  - The Rust function sets `asked`, and calls THREAD_INTERRUPT for every thread that said `serve_here()`. It uses only atomics and system calls.
  - LoongArch has no entry yet: `catch` says false there, and a TERM ends the program at once as before.
- **No lost wake-up.** THREAD_INTERRUPT asks first and wakes after (ipc.rs): a wait that has begun ends Interrupted, and one about to begin ends so at once. So a TERM between a look at `asked` and the wait is not missed. `serve_here` also checks `asked` after registering, for a TERM that came before.
- **`wait`, `wait_until`** give `Ready`, `TimedOut` or `Stop`.
  - They use a new **`taaj::object_wait_once`**: one wait, Interrupted given back. taaj's other waits keep restarting on Interrupted (`restarting`), so a driver's waits in the middle of a disk command are not cut short.

**`block_service`** (every driver's loop: blk, nvme and ahci through `serve_queued`; sdhci through `serve`):

- **`serve_queued`:** after SIGTERM it takes no more requests. It waits on the disk's interrupts only, until everything in flight is finished and answered. A command the disk never finishes is failed after the driver's limit, as always, since it still looks once a second. A FLUSH or SHUT_DOWN that was waiting for those is answered. Then the disk is shut down and the driver ends with 0, or 6 if the disk refused.
- **`serve`:** the same between requests, where nothing is in flight.
- **Nothing acknowledged is lost.** A request still in the channel was never answered; its client gets PeerClosed, as for any driver that ends.
- **`Shut`:** a disk that SHUT_DOWN left shut down, with nothing reaching it since, is not shut down again. At shutdown the system disk gets SHUT_DOWN (its `finish` line) and then the TERM. Shutting it down again would wake it first, only to stop it again: NVMe's `awake` resets the controller, and AHCI's next command spins the disk up. Every op that reaches the disk clears it, reads too.
  - `serve_one` is unchanged for its callers; a private `serve_request` also says the op and the status, for `Shut`.
- **Several disks:** ahci serves each extra disk on a thread, and each registers itself. One TERM interrupts them all. The main thread joins the others before it returns, so each finishes its own disk's stop.

**`usbstorage`:** its own loop waits through `taaj::stop`. After SIGTERM, between requests, it flushes every stick it has: the system's, named ones, unnamed ones (SYNCHRONIZE CACHE, through SHUT_DOWN), then ends. A stick already flushed is told again, which costs one command.

**Log lines** (new): `[NAME] stopping (SIGTERM): the disk is shut down`, `... the disk was shut down already, nothing since`, `... shutting the disk down failed (status N)`, and `[usbstorage] stopping (SIGTERM): every stick flushed`. init's own line becomes `[init] NAME ended on SIGTERM, in N ms` (stop-1's).

**Unchanged:** the watchdog kills at once (STOPPED, -1001), so `stall64-test` and `kill64-test` see the same codes; the protocol; init; the service files.

## Bugs

None found in this change. The review of the diff checked three things:
- **The lost wake-up** (closed by THREAD_INTERRUPT's order).
- **A double shutdown at power-off** (closed by `Shut`). Without it NVMe would have reset its controller just to shut it down again.
- **ahci's threads** (it joins them before ending).

## Tests

- The five disk drivers (blk, nvme, ahci, sdhci, usbstorage) build with `cargo clippy --release`. None of its 25 warnings falls on a changed line or in `stop.rs`; all are older.
- blk and usbstorage build for AArch64 and RISC-V too.
- The entry disassembled in the x86_64 and AArch64 builds of blk: context kept, stack aligned, the call, SIGNAL_RETURN (37).
- taaj has no host tests. `Shut` and the stop path are proved only by boots (below).

## What is still missing

- **A boot that proves it.** stick64 with a second stick mounted for data, written, then `poweroff`, and the data read back from the image afterwards: the case this fixes. That needs a new step in a test script; the scripts are TheJat-WSL's (`kernel64/scripts/*-test.sh`), so it is asked of them.
- **NIC and sound drivers** hold nothing that outlives the power, so they still end at once on TERM. A NIC's last frames are the network's to resend.
- **LoongArch:** no signal entry yet (none of TheTaaJ's Rust programs catch signals there).
- **A USB controller left running** (xHCI's run/stop bit) when usb ends: harmless at power-off. On a reboot the firmware resets it.

## The goals

- **Safe:** writes that sat in a stick's cache at power-off now reach its flash; nothing acknowledged was ever at risk, and still isn't.
- **Microkernel:** all of it in user space, in the drivers' shared code; the kernel and init are unchanged.
- **Portable:** x86_64, AArch64 and RISC-V.

## Testing note

Tonight: `power64-test` (the shutdown: the disk's `finish` SHUT_DOWN, then the TERM, with "the disk was shut down already" expected), `stick64-test` (a USB stick as the system disk), `usb64-test`, `nvme64-test`, `ahci64-test`, `boot64-test` and `aarch64-test` (`service stop dev`, unchanged), `stall64-test` and `kill64-test` (the watchdog's -1001 and -1000, unchanged), and the SD test if one runs here. Results are added here before a merge.
