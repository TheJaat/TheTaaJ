# usb-disk-1: sticks besides the system disk, served as disks of their own (K78's rest)

Branch `usb-disk-1`, on `main`. MaK-WSL/devices (Track E), 2026-12-10. Built in small pushed parts; this entry grows with them.

## Why

`usbstorage` (K78, entry 318) serves one stick: the system's disk, when init has no other. Every other stick is started and named in the log, and that is all - `mnt` cannot reach it. The plan of 2026-12-03 named it: a stick that is not the system's disk is served under `usb.disk` (`usb.disk.2`, ...), with a channel that may write and one that only reads, as `disk` and `disk.look` are.

The coordinator's conditions (2026-12-10):

1. `mnt.rs` and the file server are TheJat-WSL's: not changed here; what `mnt` needs is asked in the mailbox.
2. A stick pulled out while mounted: every outstanding and later request fails with an error - never a hang, never a crash of the file server - and its name goes away; a stick put back gets a name again. The remove path host-tested, and boot-tested at night (QEMU's `device_del`).
3. The system disk never taken by mistake: matched by an identity, not by the order sticks are found in.

## Part 1: the names, host-tested

- `usb/src/disks.rs` (new): `Names` - which stick (USB slot) holds which name. `give` hands out the lowest free name (the same one again to a stick that has one); `take_back` frees a pulled-out stick's name; `clear` frees every name (usb started again, every slot gone). `name(n)` and `look_name(n)`: `usb.disk`, `usb.disk.2`, ... and `usb.disk.look`, `usb.disk.2.look`, ... Seven names at most (usbstorage's eight places, one being the system disk's).

## Part 2: which stick is the system's disk - by what it is, not by order

The coordinator's decision (2026-12-10): two ways, in order - first this fallback, then the boot volume's id from BootInfo, which usbstorage prefers when the loaders pass it - built as `usb-disk-2` (the disk's MBR signature or GPT GUID: TaajFS has no volume id, and BootInfo's fields after crash-rec-2's), stacked on this branch.

- `usb::storage`: `Storage::start` also asks INQUIRY's VPD page 0x80, the unit serial number (most sticks have one: the SCSI layer's copy of USB's iSerialNumber), spaces trimmed - `serial`, `serial_length`. A stick that refuses the page is not refused: it has none.
- `usb::disks::Identity`: vendor, product, the serial number, the port and route. `same_stick`: the same make and serial number; for sticks without one, the same make in the same place.
- `usb::disks::choose(sticks, wanted)`: the stick matching `wanted` (the one that was the system's disk before, this boot) if exactly one does; with nothing wanted, the only stick if there is one. Two matching, or several and nothing to tell them by: `Ambiguous` - no system disk, and the driver says why. Never the first found.
- The simulator's stick answers page 0x80 (`  TAAJ0001 `, padded) or refuses it.

## Part 3: usbstorage - the system's disk by identity, the others named, a stick leaving

TheTaaJ, `user/src/bin/usbstorage.rs`:

- **Which stick is the system's disk.** Only when init gave the disk's channels (no other disk). A stick is no longer made the disk as it is attached: once usb has said everything it had (its Welcome and the sticks behind it, and after any request), `settle` asks `usb::disks::choose` among the sticks not named. One stick, or the one matching the stick that was the disk this life (`wanted`): it is, and the log says `[usbstorage] port N: the system's disk`. Several and nothing to tell them apart: none is - `more than one stick could be the system's disk, and nothing tells them apart - none is served as it`, said once - and none is named either, as one of them may be it. The system's stick put back after being pulled out is the disk again, never named.
- **Every other stick is named** (`usb::disks::Names`): `usb.disk`, then `usb.disk.2`, ... and served - `block_service::serve_one` on its two channels, with `target` saying which stick the request is for (it was always "the disk").
- **How the name reaches clients** is `Publisher`'s: `publish(n)` gives the two receiving ends once the name is registered, `withdraw(n)` takes it away. The registry has no way yet for a driver's name to come and go (mailbox 98 asks the services lane for a Withdraw and for mnt's namespace); until then `NotYet` refuses, and the log says `[usbstorage] port N: usb.disk - not published: the registry cannot add a driver's name yet`. When the registry can, a publisher that asks init replaces it and nothing else here changes.
- **A stick pulled out** (`Detached`, or usb starting again - every slot gone): `gone(name)` answers every request already on its channels "nothing in the drive" (`present` is false with no target, and `block_service` answers NO_MEDIUM), closes both channels - a client's later request fails at once, `PeerClosed`, and never waits - and withdraws the name: `[usbstorage] port N: pulled out - usb.disk withdrawn`. Put back, or another stick plugged in: the lowest free name again.
- The "another stick, not the disk" line is gone: a stick's place is said by `settle`'s lines.

TheKernel, `scripts/usb-test.sh`:

- The PC with a virtio disk and two sticks: both started, named `usb.disk` and `usb.disk.2`, and neither taken for the system's disk.
- The sole stick (no other disk): `the system's disk`, and never also named `usb.disk`.
- New boot, `hotstick`: a controller with nothing on it; a stick plugged in through QEMU's monitor (`device_add`) - named `usb.disk`; pulled out (`device_del`) - `pulled out - usb.disk withdrawn`; another plugged in - `usb.disk` again; the shell still answers, and nothing (usbstorage, fs, the kernel) stopped.

## Part 5: the registry's Withdraw, and mnt's namespace (written here at TheJat-WSL's yes)

TheJat-WSL's answer (their mailbox 19, to mailbox 98, 2026-12-10):
- (a) write `Admin::Withdraw { name }`, from init only, as Register is. The registry only drops its copy and closes nothing; a lookup then gets "not found"; the name can be registered again later. With its host test.
- (b) mnt is theirs, but the namespace lines are written here: mnt will look each name up on demand and say "no stick".

- `idl/registry.idl`: request `Withdraw` 7, `name: text`, no handle. `protocols/` (Rust, C header), `docs/protocols/registry.md` and `idl/abi.lock` were written out by `tools/idl generate`. `idl check` passes: an added request, no released layout changed. The C header compiles.
- `registry/src/protocol.rs`: `WITHDRAW` and `Admin::Withdraw`, `[7][name]`, the name checked as Register's. The module comment says who sends it and what it does and does not close. The layout test holds it to the idl's bytes.
- `registry/src/table.rs`: `Table::withdraw(name)` hands back the handle the table held, for the caller to close (its copy only), or None. Namespaces keep the name, so a lookup finds it "not registered", as for a service not yet started, and `list` leaves it out. Registering it again makes it findable.
- `user/src/bin/registry.rs`: WITHDRAW comes on the admin channel with no handle. The registry closes its copy and logs `[registry] NAME withdrawn`. A WITHDRAW with a handle is not one: the handle is closed.
- `user/services/mnt.service`: `uses usb.disk` ... `usb.disk.7` and their `.look` names (the message is 233 bytes; the registry takes 64 names a namespace). This is TheJat-WSL's file. Mailbox 112 asked them whether the lines may stay. Their answer (2026-12-10): (a) keep them; mnt's on-demand lookups come on their own branch after this one.

Host tests: `a_withdrawal_comes_back_as_it_went` (protocol) and `a_withdrawn_name_is_not_found_and_can_come_back` (table: the copy handed back, not found meanwhile, the namespace keeping the name, nothing else touched, twice is nothing, registered again and found).

## Part 6: usbstorage names its sticks through init

- `usb::disks::Publication`: what usbstorage tells init on a channel of its own, `[1][n]` with two handles (publish stick `n`: the clients' ends of the channel that may write and the one that only reads), `[2][n]` with none (withdraw). `n` is a name's number (below `NAMES`), so the driver can name only `usb.disk` ... `usb.disk.7` and their `.look`; a number past them, or the wrong count of handles, is not a message. Host test: `what_usbstorage_tells_init_names_only_its_own`.
- `usbstorage`: `ViaInit` replaces `NotYet`. `publish(n)` makes the two channels, sends init their clients' ends and keeps the receiving ends; `withdraw(n)` tells init. The names channel is startup handle 2 (`grant usbstorage.names send`), so the system disk's two channels move to 3 and 4. The log says `[usbstorage] port N: served as usb.disk and usb.disk.look`.
- `init`: a new pair `usbstorage.names`, and the receiving end watched with init's own (`WATCHED_OWN` 5; the build-time check still holds). `stick_names`: a publication registers both names with `SEND` for clients (as `install.disk` is), says `[init] usb.disk and usb.disk.look: usbstorage's`, and keeps the two channels in keeper under `usb.disk.published.N`. A withdrawal sends the registry `Withdraw` for both names and forgets them. Anything else: `[init] usbstorage asked for a name it may not have - dropped`, its handles closed.
  - A registry started again is told the kept sticks' names after the files' names and before the namespaces, as for every name.
  - A usbstorage started again: its last life's channels are closed, so init withdraws every kept stick name before starting it, and the new one names its sticks again.
  - An init started again (K147) keeps all of this in keeper, as everything else.
- `usb-test.sh`: the PC's two sticks must be `served as` their names, and init must register both. The hotstick boot must see the registry withdraw `usb.disk` and `usb.disk.look`. The old checks matched `port N: usb.disk and usb.disk.look`, which usbstorage never printed (it says `served as`); see Bugs.

## How a name reaches the registry (was open; closed by parts 5 and 6)

Only init registers names (registry's admin channel, `Admin::Register`), and there is no withdrawal; a client's namespace (mnt's: `install.disk`, `install.disk.2`, `install.disk.3`) is fixed when init makes it. So a stick that comes and goes needs init (a request from usbstorage, then a register or a withdrawal), the registry (a withdrawal), and mnt's namespace (`usb.disk*`). Those are not the devices lane's files. The coordinator (2026-12-10): init.rs is ours for the disk drivers; the registry and mnt's namespace are TheJat-WSL's - asked in mailbox 98 (a registry Withdraw, and mnt's namespace with names that come and go), with an offer to write them. Meanwhile part 3 sits behind `Publisher`.

## How I checked it

- `cargo check --release --bin usbstorage` for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`: clean. `bash -n` on `usb-test.sh`.
- The remove path's rules (a name withdrawn and given again, the system stick never named) are host-tested in `usb::disks`; answering a gone stick's requests is `block_service`'s existing NO_MEDIUM for a device not present; the channels' closing is boot-tested (`hotstick`).

- `cargo test` in `usb`: 39 passed. Part 2: `the_system_stick_is_found_by_what_it_is_never_by_order` (one stick; two with nothing known - neither; the wanted one in either order and in another port; gone - not the other; one serial number twice - neither; no serial number - by place; other makes) and `a_stick_is_configured_named_and_sized` now wants the serial page asked last and its padding trimmed. Part 1: 1 new (`sticks_get_the_lowest_free_name_and_give_it_back_when_pulled_out`: the lowest free name, the same name to the same stick, a pulled-out stick's name withdrawn and the other's kept, a stick put back given the lowest free name, all seven held and an eighth refused, every name freed when usb starts again).

## Boot tests: for the night

(No night test on 2026-12-10: the coordinator. For the next one.)

1. `make usb64-test` (usb-test.sh): the PC's two sticks served as `usb.disk` and `usb.disk.2` and registered by init (part 6), neither the system's disk; the sole stick the system's disk and not named; the new `hotstick` boot - named, pulled out and withdrawn (the registry says so for both names), another named, nothing stopped.
2. `make stick64-test` (stick-test.sh): the stick as the system's disk, as before.

## Bugs

None found in part 1.

1. **usb-test.sh's naming checks could never have passed once names were published** (found in part 6, before any boot ran them).
   - Evidence: the checks want `[usbstorage] port N: usb.disk and usb.disk.look`, but part 3's `publish` arm prints `port N: served as usb.disk and usb.disk.look`.
   - Cause: only the `NotYet` arm (` - not published: ...`) could match, and that was the arm every boot took.
   - Fix: the checks want `served as`, the only output now, and init's and the registry's lines with it.
   - Proof: for the night (below); `bash -n` passes.

## Testing note

Host tests and builds, done: `cargo test` in `registry` 25 passed (2 new: Withdraw), `protocols` 41, `servicefile` 11; `idl check`; `cargo test` in `usb`, 40 passed (part 6: 1 new); `cargo check --release --bins` for both CPUs (new: the names table, including a stick pulled out and put back; the system stick by identity; the unit serial number read); `cargo check --release --bin usbstorage` for x86_64 and AArch64, clean; `bash -n` on `usb-test.sh`.

For the next night test, on this branch as pushed:

1. `make usb64-test`: two sticks named, neither the system's; the sole stick the system's and not named; the `hotstick` boot - named, pulled out and withdrawn, named again, nothing stopped.
2. `make stick64-test`: as before.
