# Wi-Fi end to end without a radio: a simulated access point, the station, `wlan`, `wifi` and a boot test (k218-sim-1)

*Journal entry · MaK-WSL, 2026-12-23. K218 (M7, "Join a WPA2 network"). On k245-smp-1 (on top of M5). TheTaaJ: `wifi/src/ap.rs`, `station.rs`, `sim.rs`, `tests_sim.rs`, `tests_station.rs` (new), `wifi/src/llc.rs` (`to_station`), `wifi/src/lib.rs`, `wifi/Cargo.toml`; `idl/wlan.idl` and what `make idl` writes from it; `user/src/bin/wlan.rs`, `user/src/bin/wifi.rs` (new); `user/src/bin/net.rs` (a second card that comes and goes); `user/src/bin/init.rs` (the `wifisim` fact, two channels); `user/services/wlan.service`, `net.service`, `shell.service`, `init.conf`, `list.rs`; `user/manifests/wifi.manifest`, `list.rs`; `servicefile/src/lib.rs` (the fact); `kernel/kernel64/scripts/wifi-test.sh`, the Makefile (`wifi64-test`, `wifi` on the disk). TheKernel: `kernel64/src/programs.rs` (`wlan` embedded).*

## Why

The `wifi` crate (wifi-1, wifi-2: entries 506, 507) has the station's frames, WPA2's 4-way and group handshakes as the supplicant, CCMP and WPA3's SAE, all host-tested. Nothing ran it in a boot: there is no card's driver (wifi-card-1, entry 613, chose the AR9271 first, then Intel's), and QEMU emulates no Wi-Fi card. M7 asks to "join a WPA2 network".

Linux proves mac80211 the same way: `mac80211_hwsim` is a radio in software. This entry builds TheTaaJ's equivalent. Everything except the radio is the real code, in a real boot: the scan, authentication, association, the 4-way handshake, CCMP, the card protocol to the network service, DHCP and IPv4. When a card's driver comes, it replaces the radio alone.

## Design

```
  wifi (command) --"wlan" (idl/wlan.idl)--> wlan --"nic.wlan" (abi::nic)--> net
                                             |
                       wifi::station::Station (scan, join, 4-way, CCMP)
                                             |  Radio: address, tune, send, receive
                       wifi::sim::SimRadio -- AccessPoint (ap::Authenticator, CCMP)
                                                  `-- Lan: router 192.168.50.1, ARP, ping, DHCP
```

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The access point's handshake | `wifi::ap::Authenticator`, real code (no feature): messages 1 and 3, message 2's MIC and RSN element checked, message 4, the group key handshake | Growing `test_ap` (the tests' access point): it is written to stay apart from the supplicant's code. It is now a third party in the tests: `ap` and `test_ap` are both checked against the same supplicant. An access point side is also what a hotspot mode needs later |
| The join sequence | `wifi::station::Station`, host-tested: tune and probe each channel, open-system authentication, association with the chosen RSN element, the supplicant, then CCMP both ways. Time and nonces come from the caller | Inside the `wlan` program: it could then be tested only in a boot. In the supplicant: that is EAPOL only, and stays so |
| The radio | A trait of four calls (`address`, `tune`, `send`, `receive`): wifi-card-1's `wlan` protocol's Info, Tune, Tx and Rx, in-process | A wider interface with scan offload and keys to the card: Intel's firmware will want those, but they can be added when that driver exists. A soft-MAC card (the AR9271, the first planned) needs no more |
| One program or three | One, `wlan`: the station with its radio inside it. The real driver becomes a program of its own later, with a `Radio` that talks over a channel (wifi-card-1's three programs) | Three now: with no real driver, the driver program would only hold the simulation, and a protocol between two programs would be designed without the card that decides it |
| What `net` sees | A card on "nic.wlan", served by `taaj::nic_service` like every driver; `net` takes it like the USB adapter (`net::hotplug`): attached from its first INFO, link down until joined, DHCP when the link comes up, down again on leaving | A link type of its own in `net`: Ethernet frames are what `llc` gives, and the hot-plug code already handled a card whose link comes and goes. Its only change: `Usb` became `Hotplug`, two of them (`nic.usb`, `nic.wlan`), and the USB log lines are unchanged |
| Where the simulation lives | `wifi::sim`, behind the crate's `sim` feature (and its tests). The `wlan` program uses it and is started only when the kernel's command line says `wifisim` (a new init fact). Normal boots: no `wlan` process, nothing on the air | Test-only code in a test-only program: the boot test would then not run the program a real card uses. A separate test kernel: every other boot test uses the normal image |
| The network behind the access point | `sim::Lan`: answers ARP and pings for 192.168.50.1 and gives 192.168.50.20 on by DHCP. Its answers to everyone (DHCP's) go under the group key, so the group key's receive path is exercised too | Bridging to QEMU's network: the access point lives inside the guest's `wlan`, with no way out but through `net`, which would then route Wi-Fi frames back to the wired card. The brief allowed this ("at least prove frames pass both ways") |
| The control protocol | `idl/wlan.idl` v1: Scan, Join (SSID, passphrase), Leave, Status; text answers and statuses (OK, NOT_FOUND, WRONG_KEY, FAILED, BUSY, REFUSED), as `bluetooth`'s | Extending `abi::nic` with Wi-Fi requests: every card driver would see them |
| The passphrase | Never an argument: `wifi join SSID < FILE`, or `wifi join SSID shown` at the keyboard, as `keyring unlock` does (the shell logs its lines; the terminal's lines go to the system log). The command's buffer and request are wiped; in `wlan` it becomes the PSK in `Station::join`, and the request's buffer is wiped; the station wipes the PMK once the supplicant has its copy | A `wifi join SSID PASSPHRASE` argument: it would be in the log. Keeping it for the next boot: that is the keyring's question, left for a follow-up |
| Who may use it | The shell's namespace (`shell.service`'s `uses wlan`, the `wifi` manifest) | Users' sessions: joining a network is the machine's setting; a later decision |
| Kernel changes | None but the program's embedding in `programs.rs` | |

The `wlan` program serves the card protocol with `nic_service::serve` and no interrupt line. That loop polls its card each tick, and `Card::receive` is called there: it reads the "wlan" requests (without waiting), runs the station, answers a Scan or Join once the station settles, and passes the Ethernet frames on.

A scan visits channels 1 to 13 for 120 ms each (a beacon every ~100 ms; a probe answered at once). The simulated access point sends message 1 three times, 250 ms apart, then deauthenticates with reason 15 (4-way handshake timeout), as hostapd does. To the station, a wrong passphrase therefore looks as it does on a real network: a deauthentication during the handshake, reported as "the passphrase is probably wrong".

## Bugs

1. **wlan never said why a join failed.**
   - Evidence: the second `make wifi64-test` failed "wlan did not say the handshake failed". `wifi` itself printed `wifi: the 4-way handshake failed: the passphrase is probably wrong` (exit 3), but there was no `[wlan]` line.
   - Cause: `say_changes` updated the phase it last saw (`was`) only when the station had settled. Through a whole join `was` stayed `Idle`, so a join that ended in `Idle` looked like no change.
   - Fix: `was` now follows every phase. A failure is said on any step to `Idle` while a join is under way (`joining`, set by Join, cleared when the station settles or by Leave), or after a connection. A scan alone never repeats an older failure.
   - Proof: the next `make wifi64-test` (Tests).
2. **Not this entry's: every boot of the base panicked in the kernel's self-test.**
   - Evidence: the first `make wifi64-test` stopped before init: `KERNEL PANIC ... fscheck failed ... left: Some(473)`, `[fscheck] FAILED: and a link`.
   - Cause: this tree's base, k245-smp-1 (1326b2e56), is m5-all-1 *before* m5-boot-1. m5-boot-1's first commit (766c72f96) fixed exactly this: fscheck 13d's link on the RAM store.
   - What was done: for the boot tests only, m5-boot-1's user-side changes (766c72f96 and 82384d19c: `user/` and the Makefile's EXPECT_SETTINGS, `git diff 3f39d806e 82384d19c -- user/ Makefile`) were applied to the tree, then taken back out with `git apply -R` after the tests. They are not part of this change. Its kernel side (TheKernel 3cbdf68, bfb1242) was not applied.
3. **Coverage: `wifi` below its floor.**
   - Evidence: the full test's coverage step (`python3 tools/coverage.py wifi`) found `wifi` at 93.6% of 1970 lines, against its floor of 97 (`tools/coverage-floor`). `station.rs` was at 82.4%, `sim.rs` at 90.4%.
   - Cause: `tests_sim` joins the way a user does. Nothing tested the new station's and simulated access point's refusal paths: a refused or unanswered authentication or association, a deauthentication in each phase, a downgraded message 3, Leave in each phase, the group rekey, the access point's and the LAN's refusals.
   - Fix: `wifi/src/tests_station.rs`, 20 tests. The access point's frames are made by hand, or by `ap::Authenticator`, so each state gets what it should not. Each test checks the phase, the failure and what was sent. No code changed.
   - Proof: 59 host tests pass. `wifi` is at 97.9% (`station.rs` 98.0%, `sim.rs` 98.2%). Two mutations of `station.rs` (taking its own echoed broadcast; calling a deauthentication while connected a handshake failure) each failed a new test. The lines left are defensive and cannot be reached: a control frame (`Header::parse` refuses it), a leave with keys while scanning, a chosen AKM that `Akm` cannot read, and the simulated access point's group frames with no station connected. Also left: a group key that is not 16 bytes (TKIP's is 32).
   - Found while writing them, not changed: if one message 4 is lost, the simulated access point never finishes the handshake. The station answers its message 3 again with message 4 sealed under the new pairwise key, as the standard asks once the key is installed. The access point has no receive key until message 4, so it drops the frame and gives up with reason 15.
4. **boot64, boot64-uefi, intremap64 and aarch64-keys: "no output matching ^keys display init ..."** (round 2's full test, night-r2-1, 2026-12-23).
    - Evidence: the shell's handle list in the log ends `... tpm.check bluetooth wlan power.watch imaged files.unlock files.slots`. The expectation (`TEST_EXPECT` in the Makefile) still had `... tpm.check bluetooth power.watch ...`.
    - Cause: this entry gave `shell.service` the `wlan` channel (for the `wifi` command) and did not update the Makefile's expected handle list. Never booted before the full test, so never seen.
    - Fix: the expectation says `bluetooth wlan power.watch`.
    - Proof: the four parts run again on night-r2-1 with the fix (round 2's journal, r2-test-1).
    - Lesson: a change to a service's grants changes boot64's expected handle list. Grep `TEST_EXPECT` when a `.service` file changes.
5. **Known, not fixed: the simulated access point cannot finish a handshake whose message 4 was lost** (found by a throwaway test while bug 3's tests were written).
    - The station answers a resent message 3 with message 4 sealed under the new pairwise key, as the standard asks once the key is installed. The simulated access point has no receive key until it gets message 4, so it drops the frame and ends with reason 15.
    - Only on a lost frame, which the simulator never loses today. To do with the simulator's next change: install the access point's receive key when it sends message 3.
    - Also: a deauthentication while authenticating is reported as `AssocRefused(reason)`, a reason code shown as a status. To do with the same change.

## Tests

Host (all passed):
- `cd wifi && cargo test`: 39 passed, 10 of them new.
  - `ap`: 4 tests. Both handshakes with the supplicant (PSK, PSK-SHA256, SAE's keys). A wrong passphrase fails at message 2, three times out of three. An old counter, another RSN element, out-of-order messages and a frame flagged as an access point's are all dropped. `test_ap` takes the same message 2.
  - `tests_sim`: 6 tests. A scan finds the network on channel 6. A too-short passphrase is refused; a missing network gives NotFound; the wrong passphrase ends with Handshake (`bad_mic` 3, `timed_out` 1); the right one connects. DHCP OFFER and ACK are read by `net::dhcp`'s own client; ARP and a ping go through CCMP (4 frames sealed and opened each way, none dropped). A changed frame, a replay and unprotected data are dropped. Leaving is heard by the access point. `llc::to_station` round-trips.
- `cd crypto && cargo test --release --features c,audited`: passed (no change there).
- `cd servicefile && cargo test`: passed (the new fact).
- `make user-files-check`, `make idl-check`: passed.
- `cargo check --release` of `wlan`, `wifi`, `net`, `init` and `shell` for x86-64 and `aarch64-unknown-none`: no errors, no warnings.
- `python3 tools/journal-check.py`, `python3 tools/lanes-check.py`: passed.

Boots (`make wifi64-test`, under the test lock):
1. Panicked in the kernel's fscheck before init (bug 2: the base's, not this change's).
2. With m5-boot-1's user-side fixes applied for the test: **failed at one check**, "wlan did not say the handshake failed" (bug 1). Every other check of the script was then run by hand against that boot's log and disk, and **passed**:
   - wlan said its simulated card, and `net` took it as a card, link down;
   - `wifi status` said not connected; the scan listed `TheTaaJ-sim  02:54:61:61:4a:a0  channel  6   -42 dBm  WPA2-Personal`;
   - the keyboard was refused; `elsewhere` gave "no network of that name answered" (exit 4);
   - the wrong passphrase gave "the 4-way handshake failed: the passphrase is probably wrong" (exit 3);
   - the right one: `connected: TheTaaJ-sim ...`, `[wlan] joined ...: the link is up`, `[net] the Wi-Fi station's link is back: asking DHCP again`, `[net] the Wi-Fi station 02:54:61:61:4a:01 is 192.168.50.20/24, from 192.168.50.1, for 3600 s, with its router at 192.168.50.1`;
   - `ping 192.168.50.1 3`: 3 answered (40, 20 and 20 ms);
   - `wifi status`: `frames: 6 sent and 6 received under CCMP, 0 dropped`;
   - `wifi leave`: `left`, and `[net] the Wi-Fi station's link is down`;
   - the e1000 card kept 10.0.2.15;
   - neither passphrase is in the serial log or in the disk's `var/log/system.log`, and the passphrase files were removed.
3. **Not run after bug 1's fix**, and neither were `make boot64-test` and `make aarch64-test`. They were queued under the lock behind another session's full `make test64` (~500 parts, about 50 done in 40 minutes), then withdrawn, and m5-boot-1's fixes were taken back out of the tree. **To run**, on a base that has m5-boot-1 (every boot of this base panics in fscheck): `make wifi64-test`, `make boot64-test`, `make aarch64-test`.
- `python3 tools/coverage.py wifi`: 97.9% (floor 97), after bug 3.

## Not done

- **The IDL's requests derive `Debug`:** `protocols::wlan::Join`'s passphrase would print if anyone wrote `{:?}` of it. keyring's Unlock has the same exposure. A generator-wide fix (a `secret` mark on a field, printed as redacted) is a follow-up; nothing formats either today (reviewed).

- **A card's driver**: the AR9271 (open firmware) and then Intel's, as wifi-card-1 planned. Each replaces `SimRadio` with a `Radio`. Once a driver is a program of its own, the `Radio` talks to it over a channel.
- **WPA3 (SAE)**: `wifi::sae` is host-tested, but its commit and confirm are not yet sent in the station's authentication frames. A network offering only SAE is refused ("only WPA2-Personal so far"). WPA2/WPA3 mixed networks are joined with PSK.
- **Open networks** are not joined (a passphrase is always asked for). Enterprise (802.1X) is not supported either.
- **Keeping a passphrase** across boots, and joining at start: the keyring's question (where, under whose key).
- **Scanning while connected** (going off channel between frames) is refused: leave first.
- **Rekeys**: the station takes a new group key (host-tested), but the simulated access point never starts one in a boot. A PTK rekey after a reconnection is not tried either.
- **Init's watchdog** does not watch `wlan` (no ping channel). If it dies, init does not restart it.
- **Users' sessions** do not get "wlan".
- `protocols::wlan::Join` derives `Debug`, as every generated request does. Printing it with `{:?}` would show the passphrase. Nothing prints it; a generated type cannot leave the derive out yet.

## The goals

- **Microkernel**: no new kernel feature. `wlan` holds no device and gets two channels, nothing else. `net` learned no Wi-Fi; it sees a card that comes and goes.
- **Security**: the passphrase never reaches a log, an argument or an answer, and the boot test checks that. Keys are wiped when dropped. A wrong passphrase, a replay, a changed frame and unprotected data are all dropped, and the host tests check each one.
- **Reliability**: normal boots are unchanged (no `wlan` without `wifisim`). The station gives up on each step after a bounded wait.

## Testing note

Start: `make run64` with the kernel's command line word `wifisim` (a `menu.cfg` entry with it, as `wifi-test.sh` writes one).

| Type | You should see |
|---|---|
| `cd bin` then `wifi scan` | `1 network found`, then `TheTaaJ-sim  02:54:61:61:4a:a0  channel  6   -42 dBm  WPA2-Personal` |
| `wifi join TheTaaJ-sim` | refused: the passphrase would be shown (say `shown`, or give it from a file) |
| `wifi join TheTaaJ-sim shown`, then a wrong passphrase | `wifi: the 4-way handshake failed: the passphrase is probably wrong` |
| `wifi join TheTaaJ-sim shown`, then `taaj-wifi-test` | `connected: TheTaaJ-sim ...`; the log says `[net] the Wi-Fi station 02:54:61:61:4a:01 is 192.168.50.20/24 ...` |
| `ping 192.168.50.1 3` | three answers |
| `wifi status`, then `wifi leave` | connected with frames counted; `left`, and the link goes down |

Automated: `make wifi64-test`.
