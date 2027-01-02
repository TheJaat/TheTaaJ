# net-keep-1: network settings kept across a boot (K311) - /etc/network, read at every start

## Why

settings-net-1 lets an administrator set an interface's address by hand, from `route address N ...` or the Settings app's Network page, but its Not done item 1 says the address lives only in the network service's memory. After a restart of the service or a boot, the machine asks DHCP again. Wi-Fi networks are already kept by wlan, and the firewall's rules are kept in `/etc/firewall` by firewall-1; this branch keeps the rest of an interface's setting the same way as the firewall: a strict file with a last good copy, where damage never leaves the machine with no network.

## Merges

The branch was made by merging, not rebasing: it starts at settings-net-1 (e0f223ffd, kernel 47bc8f37), then merges firewall-1 (54b1ff88d, kernel f90282ea), then dhcp-renew-1 (2e4bfb09b, kernel d480c3ff). In `kernel/`, the local branch `net-keep-1` has both merges: a162efb8 and e4ff6c94. The idl outputs were made again with `make idl` each time.

**firewall-1 into settings-net-1** (a0d0cc49e; kernel a162efb8):
- **`abi/src/lib.rs`:** both blocks kept:
  - settings-net's ADDRESS_SET 32, ADDRESS_CONFIRM 33 and ADDRESSING 34;
  - net-fast-4's TCP_*_RINGED constants;
  - firewall's FIREWALL_* 40-43.
- **`idl/net.idl`:** both request blocks. `abi.lock`, the protocols and `docs/protocols/net.md` were taken from settings-net-1; `make idl` then added firewall-1's entries.
- **`user/src/bin/netfilter.rs`:** firewall-1's FILE, FILE_NEW and FILE_GOOD constants taken. settings-net's `describe` (`net::page::rule`) was dropped: firewall-1 rewrote the rules, and the page shows them through `net::page` still.
- **`user/src/bin/net.rs`:**
  - `Listener` has both `ringed` (net-fast-4) and `admin` (firewall-1).
  - The hold's listen record is now 7 bytes: `[six, wanted×4, ringed, admin]`. Taken back:
    - 5 bytes, as before both;
    - 6 bytes, as net-fast-4's `ringed` (batch 2 merges first);
    - 7 bytes, as both.

    A missing `admin` is what firewall-1 took it to be: `port < 1024`.
  - The `Service` struct has settings-net's `addressing` and `dhcp_due`, and firewall-1's `wall` and `said_closed`. firewall-1's copy of `crashes` was dropped: since net-fast-4 it is in `Shared`.
  - `next_timer` chains the trial's, DHCP's and the firewall file's times.
  - `listen_as` builds the listener with `six`, `ringed` and `admin`.
- **`docs/who-does-what.md`:** both rows.

**dhcp-renew-1** (2a8106761; kernel e4ff6c94, clean: ADDRESS_GONE 12, dhcp-wire.py, dhcp-renew-test.sh):
- **`Makefile`:** the firewall64-test and dhcp64-test rules, both in TEST64_PARTS.
- **`net/src/stack.rs`:** `Slot` has dhcp-renew-1's `local` and firewall-1's `ended: false`.
- **`user/src/bin/net.rs`:**
  - `frame_as` is firewall-1's `receive_as` plus dhcp-renew-1's DHCP arm.
  - `next_timer` adds the leases.
  - The link's return, `hot_dhcp` and the second card take dhcp-renew-1's `lease_taken`.
  - A hot card gone or replaced runs both `forget_addressing` (settings-net) and `dhcp[on] = None` (dhcp-renew).
  - The loop runs both `addressing_tick` and `dhcp_tick`.
  - `addressing_tick`'s DHCP ask goes through `lease_taken`, said with `lasting()`.
  - main's explicit `addressing.leased` was removed: `lease_taken` and `dhcp_event`'s Bound now tell the addressing table, so renewals and new leases reach the Settings page too.
  - A new `drop_client(on)` takes the DHCP client away and forgets its held lease. `set_by_hand` calls it, and so does `undone` when an interface goes back to by hand: an address set by hand is never renewed, rebound or dropped at a lease's end.
- **`docs/who-does-what.md`:** both rows.

After the merges, before any new code:
- net's host tests: 324 passed, 2 ignored;
- protocols: 55;
- `make idl-check`, user64 and the ISO built;
- tcp64-test, firewall64-test, dhcp64-test and settingsnet64-test all passed.

(`net/src/kept.rs`, a pure module nothing used yet, was added while the last two boots ran.)

Noted for a later step, not done: firewall-1's `ended` in `stack.rs`'s flush asks `source_for(slot.remote, None)`. It could use dhcp-renew-1's `slot.local`, which would close firewall-1's "Left" item about an address changing under a connection.

## The design

`docs/design/net-keep.md`, reviewed by an independent reviewer with a security pass, in three rounds:
- Round 1: 1 blocker, 8 should-fix, 8 nits.
- Round 2: 1 close to a blocker, 4 should-fix, 5 nits.
- Round 3: clean, with 4 nits, all taken.

What each round found and what was done is in the note's Review section. In short:

- **The file.** `/etc/network` and `/etc/network.good`, not a guarded setting:
  - a setting's value is 256 bytes at most;
  - a file gives the strict parse with a last good copy, as `/etc/firewall`;
  - the writers are administrator's-session programs.

  The service reads it only through `files.look`.
- **Reading.** One line per card: `interface MAC address A/P [router R] [dns D] [route N/P [via G]]...`.
  - A line that does not read damages the whole file: the last good copy is used, else nothing (every card DHCP's).
  - A line that reads but no machine can have is skipped, and said.
- **Writing.** The client (`taaj::net::keep_interface`):
  1. asks KeepReady (44, net.admin's) whether the service has read the file;
  2. refuses during a trial, and for the Wi-Fi station;
  3. reads the interface's setting from the service, and checks that its card has not changed meanwhile;
  4. merges it (`Kept::keep_card`: a route moved live moves its line);
  5. reads the new text back with the service's parser;
  6. writes the good copy, then the file, each as `.new` renamed;
  7. reads the file back.
- **The service.**
  - It reads the file at start (3 s, or 100 ms when the firewall's read just found the file service silent).
  - Each card's line is applied at its addressing point, instead of the held lease and the DHCP ask. A kept interface has no DHCP client.
  - A hot card reads the file again.
  - If the file was unread at start, the service tries every 10 s and gives up after 2 minutes. Until then, address and route changes are refused (TIMED_OUT).
  - Each fixed card's live way is in the hold as `manual.N` (20 bytes: mode, MAC, setting). At a restart the live way wins over the file.

## What changed

- `kernel/abi`: `abi::net::KEEP_READY` (44). `idl/net.idl`: the KeepReady request; its outputs made by `make idl`.
- `net/src/kept.rs`, new. It holds:
  - the reader (`parse`), the printer (`Kept::text`) and the checks (`Entry::check`, `Kept::check_all`, `usable_entry`);
  - the writer's merge (`Kept::keep_card`);
  - the hold record (`Held`, `hold_bytes`, `from_hold`);
  - the reading's state (`Reading`: waiting, read, given up).

  Its tests are in `net/src/kept/tests.rs`: 15 tests, two of them fuzzed.
- `user/src/bin/net.rs`:
  - firewall-1's reading of `/etc/firewall` is split so both files use it (`etc_file`). New functions: `kept_load`, `kept_try`, `kept_start`, `kept_ready`, `kept_late`, `kept_again`, `apply_kept`, `set_for_good`, `add_kept_routes`, `hold_way`, `held_way` and `start_way`.
  - The first and second cards' start asks `start_way` before the held lease and DHCP.
  - A hot card's arrival applies its line.
  - ADDRESS_SET, ROUTE_ADD, ROUTE_REMOVE and GATEWAY_SET wait for the file. ADDRESS_SET for good, ADDRESS_CONFIRM's keep and GATEWAY_SET on a by-hand interface write `manual.N`.
  - The KEEP_READY handler.
- `user/src/net.rs`: `Net::keep_ready`, `change_refusal` (TIMED_OUT is now "not read yet" for a change), `keep_interface` with `Kept`/`NotKept`.
- `user/src/bin/common/routes.rs` (`route`, `netinfo route`): `--keep` as the last word; `route address N save`.
- `user/src/bin/settings/network.rs`: Keep also keeps the setting in the file, and the status line says "also after a restart", or why not.
- Manifests: `route` and `settings` get `uses files`.
- `kernel/kernel64/scripts/netkeep-test.sh` and `netkeep-wire.py`: the boot test and its network. `settings-net-test.sh` checks that the page's Keep wrote the file. The Makefile's `netkeep64-test` is in TEST64_PARTS.
- `documentation/14-networking.md`: a section, "Settings kept across a boot".

## Not done

- IPv6 by hand, and more than one address per interface (as settings-net-1).
- The Wi-Fi station's address is never kept. An address per Wi-Fi network (kept with wlan's network) would be the way.
- The name server kept is the machine's only for the first interface: the service has one name server (as settings-net-1).
- A route kept for a card whose line is skipped is skipped with it. A route the service has no room for at boot is left out and said.
- `route del ... --keep` needs the route in the service's table. One the file names that the service lacks is dropped by `route address N save`.
- The Settings page has no "save without a trial" button; `route address N save` does it.
- firewall-1's `ended` with `slot.local` (see Merges).

## Bugs

No base failure: the four base boots passed before any new code (see Merges).

1. **The boot test's fifth boot looked for the adapter's address where netinfo does not put it.**
   - Evidence: the first `netkeep64-test` run passed boots 1-4 and failed boot 5 with "netinfo did not show the adapter's address". The log showed everything right:
     - `[net] interface 2 (52:54:00:12:34:57): by hand from /etc/network: 192.168.7.50/24, ...`
     - `[net] the USB adapter's address is set by hand: no DHCP asked`
     - netinfo's `interface 2 up 52:54:00:12:34:57 192.168.7.50/24 router 192.168.7.2`
   - Cause: netinfo's `address  ` line is the first interface's only. The check `^address  192\.168\.7\.50/24` could never match an adapter, which is never interface 0 here.
   - Fix: the check reads netinfo's `interface N up MAC ADDRESS/24 router ...` line and its `ipv4 ... set by hand` line.
   - Proof: the second run (Tests).
2. **Found by the first code review, before any boot showed them:**
   - **The damaged file's last good copy unanswered was taken for "does not read".**
     - Cause: with `/etc/network` damaged, if the file service stopped answering before `/etc/network.good` was read, `kept_load` said ".good does not read either" and marked the file read. Every card was then DHCP's for the whole run, never tried again.
     - Fix: `.good` unreachable is "not read": `Reading` tries again.
   - **Kept routes lost at a restart after `route default`.**
     - Cause: `start_way` added the file's routes only when the held setting equalled the line's in all four fields. After the third design round's nit 2, a router changed live is in the hold, so a restart dropped the kept routes.
     - Fix: `kept_routes_for` matches on the network (address and prefix) only. The routes depend on nothing else.
   - **A late read never gave a hold-restored interface its routes.**
     - Cause: at a restart whose file read was late, `start_way` found nothing kept, and `kept_late` skipped interfaces taken from the hold.
     - Fix: `kept_late` adds their kept routes by the same rule.
   - **`--keep` refused after the change was made.**
     - Cause: `route add ... on N --keep` with N DHCP's added the route, then said "not kept". `route address 1 ... trial 0 --keep` on the Wi-Fi station set its address, then refused to keep it.
     - Fix: `keepable` is asked first. A change that cannot be kept is not made. The boot test now checks that the station's address was not changed.
   - **Two writers shared `/etc/network.new`.**
     - Cause: one writer could rename the other's half-written copy, or find its own copy gone, leaving `.good` and the file different.
     - Fix: each writer writes `/etc/network.new.PID`. The read-back narrows the remaining race (two keeps in the same instant), and the design says so.
   - **A change whose extra try read the file was still refused.**
     - Fix: `kept_ready` answers `Reading::ready()` after its try.
   - **Twice-said lines for a hot card.**
     - Cause: a hot card's arrival during a late read applied its line twice. `kept_late` also walked empty hot slots (MAC zero).
     - Fix: `kept_again` says whether it applied the file, and `kept_late` skips cards with no MAC.
   - **Test checks that could pass on the wrong thing:**
     - boot 2's route check matched net's own "left out" line;
     - boot 1 counted only DISCOVERs, so a lease asked back by INIT-REBOOT after the restart would have passed;
     - a failing `keys` was typed as keys, not stopped.
   - Proof: the second run of `netkeep64-test`, and the second code review (Tests).
3. **The boot test took netsurvive's deliberate crashes for failures.**
   - Evidence: the second run passed all five boots' checks, then failed on "a program this test drives panicked" in `LOG.1`. Its two `panic: panicked at user/src/bin/net.rs:...` lines were each followed by `[net] asked to crash (abi::net::CRASH)`.
   - Cause: `netsurvive` asks the service to die serving a request (net.admin's CRASH, K148), twice, to check the crash count. settings-net-test's panic check was copied, and that test runs no netsurvive.
   - Fix: a boot's panics may number at most its `asked to crash` lines; "killed" and "stopped" are checked apart, as before.
   - Proof: the final run (Tests).
4. **The second code review's nits, taken:**
   - a writer's copy is removed if its rename fails, so none is left in `/etc`;
   - the damage is said once, not at every try while the last good copy is unanswered;
   - the routes a late read adds to a hold-restored interface are said;
   - `keepable` reports the service unreachable as that, not as "no interface N";
   - boot 2's check that the station was not changed names its address, and the step after it that undid nothing is gone.

## Tests

- **Host:**
  - `net`: 338 passed, 2 ignored. Of them, 15 are `net::kept`'s:
    - every word, order and refusal, with the damage line numbers;
    - the limits, and a file at its limits still within 8 KiB;
    - invalid lines skipped, the rest used;
    - the save checks, and `keep_card` in place, out, refused and full, including a route moved from another card's line;
    - the hold record, fuzzed 20 000 times;
    - the `Reading` state machine: tries, a late read, giving up;
    - 50 000 garbage inputs never panicking, and 20 000 fuzzed valid files read back equal.
  - `protocols`: 55.
  - `make idl-check`.
- **Reviews:**
  - The design: three rounds; the last was clean, and its 4 nits were taken.
  - The code: two rounds by an independent reviewer. Round 1 found 7 should-fix and 6 nits (Bugs 2); round 2 confirmed each fix, found no blocker or should-fix, and its 5 nits were taken (Bugs 4).
- **`netkeep64-test`:** three runs.
  - The first found the test's own bug 1.
  - The second found the test's own bug 3, after all five boots' checks had passed.
  - The third, on the final code, passed:
    1. DHCP's at start. `--keep` on a trial refused. Kept by hand (0, then 1 route). The file held the line. After netsurvive's restart it was by hand as before, from the hold, with its kept route. DHCP was asked only at the start: 1 DISCOVER, 1 REQUEST.
    2. After a reboot, by hand from the file, route included. netinfo showed it, 2 pings were answered from 10.0.2.50, and taaj.test resolved through 10.0.2.3. No DHCP message reached the wire. The station's line was skipped, and keeping its address was refused with nothing changed.
    3. The file was damaged and the last good copy's line was invalid: both were said, and the address was DHCP's. The address was kept again from the last good copy (written as both), then taken back to DHCP: the file kept no card, and `.good` was equal to it.
    4. After a reboot, DHCP's; nothing kept.
    5. Another MAC on the virtio card gave DHCP's address. The USB adapter plugged in after the start was set by hand from the host's line, and no DHCP was asked.
- **On the final code, one at a time through the runner:** netkeep64-test, settingsnet64-test (with its new check that the page's Keep wrote the file), tcp64-test, firewall64-test, dhcp64-test, netinfo64-test and boot64-test. All passed.

## Testing note

On MaK-WSL, 2027-01-02, the final build:
- host: `net` 338 (2 ignored), `protocols` 55, `make idl-check`;
- boots: netkeep64-test (new: five boots, see Tests), settingsnet64-test, tcp64-test, firewall64-test, dhcp64-test, netinfo64-test and boot64-test. All passed.

Before any new code, the merged base passed tcp64-test, firewall64-test, dhcp64-test and settingsnet64-test.

For the full test:
- netkeep64-test (new);
- settingsnet64-test (the page's Keep writes `/etc/network`; Settings' manifest has `uses files`);
- tcp64-test (netsurvive's restart; `manual.N`);
- firewall64-test (`/etc/firewall`'s reader is shared now);
- dhcp64-test (a kept interface has no DHCP client);
- netinfo64-test (`route` and `netinfo route`: the TIMED_OUT words);
- net-usb64-test (a hot card reads the file);
- wifi64-test;
- users64-test (route's and Settings' manifests: `uses files`);
- boot64-test.
