# dhcp-renew-1: the DHCP lease kept - renewed at T1, rebound at T2, dropped at its end

*Journal entry · MaK-WSL, 2027-01-01 (K30's "Left"). On origin/main (fab70a843); TheKernel from its main, with `abi::net::ADDRESS_GONE`. TheTaaJ: `net/src/dhcp.rs` (`Client`, `Times`, `renew`, `reboot`, `keep`/`kept`; options 58 and 59), `net/src/dhcp/tests.rs` (new), `net/src/stack.rs` (`Slot::local`, `Tables::addresses`, `Shard::addresses_gone`, routers of interfaces with no address), `net/src/tcp.rs` (`Failure::AddressGone`), `user/src/bin/net.rs`, `libc/src/sockets.rs` (ECONNABORTED), `fuzz/src/bin/net_apps.rs`, `tools/fuzz.sh`, `Makefile` (`dhcp64-test`), `documentation/14-networking.md`. TheKernel: `abi/src/lib.rs`, `kernel64/scripts/dhcp-wire.py` and `dhcp-renew-test.sh` (new).*

## Why

K30 gave the machine an address from DHCP and never asked again (K30's row, "Left: renewing the lease"). `net/src/dhcp.rs` had the four messages of the first exchange and nothing else; neither it nor `user/src/bin/net.rs` knew the lease had an end. On a real network the server gives the address to another machine when the lease is over - typically one to eight hours on an office or home router - and two machines then answer for one address. QEMU's own network gives a day, so no test ever saw it.

## What changed

**RFC 2131's client state machine** (`net::dhcp::Client`), in the net crate, by a clock the caller gives it in milliseconds, so every move is host-tested with a fake clock:

| State | Sends | Until |
|---|---|---|
| BOUND | nothing | T1: option 58, else half the lease |
| RENEWING | REQUEST, `ciaddr` the address, neither option 50 nor 54, to the server alone | T2: option 59, else seven eighths |
| REBINDING | the same, to everyone | the lease's end |
| INIT, SELECTING, REQUESTING | DISCOVER, then REQUEST (50 and 54), from 0.0.0.0 | an ACK |
| REBOOTING | REQUEST with option 50, no server, to everyone (INIT-REBOOT) | ACK, NAK, or three sends unanswered |

- Waits (RFC 2131 4.1, 4.4.5): DISCOVER and the REQUESTs of REQUESTING and REBOOTING again after 4, 8, 16, 32, then 64 s, each ±1 s at random; RENEWING's and REBINDING's after half of what is left until T2 or the end, at least 60 s, never past T2 or the end. A lease's times count from when its REQUEST first went (4.4.1). Each exchange has a new random xid (xorshift64* from 8 bytes of the kernel's random numbers, K29).
- The end: `Event::Lost`, and DISCOVER at once. A NAK (in any state that asked): `Event::Lost` if there was a lease, and DISCOVER after 1 s, then 2, 4 ... up to 60 s for NAKs in a row (as dhcpcd; reset by a lease). REQUESTING's REQUEST unanswered three times: discovery again with a new xid. REBOOTING unanswered: the lease kept for what is left of it (3.2's "MAY"), `Event::Kept`.
- Odd leases: under 20 s taken as 20 (dhcpcd's floor); `0xffffffff`, or an ACK with no lease time, for ever (dhcpcd's reading). T1 and T2 taken only in order (T1 < T2 < the lease) and not under 10 s, else the defaults - dhcpcd's rule, plus the floor the review asked for (Bugs 2). An ACK of 0.0.0.0 or 255.255.255.255 is not one, nor an ACK or OFFER naming such a server.

**The network service** (`user/src/bin/net.rs`): a client for each interface that got a lease (`Service::dhcp`), its deadline in `next_timer`, `dhcp_tick` in the loop, a server's datagram to port 68 handed to it in `frame()` (only where there is a client: with none, a program given port 68 still gets it). The first exchange at boot is still `ask_dhcp`, which waits (the fixed address after 1.5 s), and now returns when its REQUEST went. What the client says is applied in `dhcp_event`:

- a lease (new, renewed, rebound, kept over the link's return): the interface's address, network and router (an admin's router still kept over it, K209), the name server if it is the first interface; `[net] the lease of A renewed by S: for N s`, or `[net] this machine is A/P again, from S, for N s` (the line K32's tests wait for);
- another address on renewal: applied, `[net] the lease gave another address: B/P in place of A ...; connections on A are over`;
- lost: address, network, router and name server dropped (`[net] the lease of A ran out, no server having answered: its address, routes and name server dropped; asking for another`, or "was refused by the server (a NAK)"). An admin's router is kept for the next lease; the stack no longer routes by way of an interface with no address, and `netinfo`'s table no longer lists it (`Tables::route4`, `Stack::table`).

**Connections on an address that went are told** (`net/src/stack.rs`). Each TCP connection remembers its own address (`Slot::local`: `source_for` the other end when it is made or accepted - what its segments go from). `set_interface` and `reset_interface` count address changes in the shared tables (`Tables::addresses`); `Stack::tick` - each shard's thread, every turn - sees the count move and ends every connection whose IPv4 address is no longer the machine's, with `Failure::AddressGone`, nothing sent (nothing can go from that address). The program gets `STREAM_FAILED` with the new `abi::net::ADDRESS_GONE` (12), which libc gives as ECONNABORTED - what Linux's SOCK_DESTROY (Android) and Windows give a connection whose address is taken away. When an address is replaced or lost, the control thread rings the shards' doorbells so they look at once (a first address ends nothing, so it rings none). A connection made while there was no address is given the next address as its own, not ended by it. 127.0.0.1 and IPv6 connections are untouched; UDP sockets are bound to ports, not addresses, and go on from the new one.

**The link back (K32)**: an interface with a client asks to keep its lease (INIT-REBOOT) without holding the loop up; an interface on the fixed address asks as at boot, as before. A card that comes and goes (USB, Wi-Fi: `hot_dhcp`) asks afresh (DISCOVER, waited for, as before): a Wi-Fi station's link is back most often on another network, and `wifi-test` joins two. Unanswered, the lease it had stays with its client, which still renews it and drops it at its end.

**Over a restart of net (K59)**: the lease is kept in the hold as `dhcp.N` (49 bytes: the card, the lease, its start in ticks since boot, which go on through the service's restart; `dhcp::keep`/`kept`), kept again at each change and forgotten when lost. A service started again takes it if it is the same card's and has time left, goes on with it, and asks to keep it (INIT-REBOOT, not waited for). The hold's owed-keep rules (`user/src/hold.rs`): a keep or forget owed replaces any owed under the same name, so only the last lease is ever sent; no handles; cards that come and go are not kept (their interfaces are given out again). A kept lease of another card, or over, is forgotten.

## Bugs

1. **A test asserted the wrong rule for T1 and T2** (`t1_and_t2_default_to_a_half_and_seven_eighths`, first host run). Evidence: `left: renew 300000, right: 180000` for T1 300 s, T2 400 s, a lease of 360 s. Cause: the test expected both defaults when T2 is past the end; the code (as dhcpcd) replaces T2 alone and keeps a T1 that is still before it. Fix: the test says dhcpcd's rule, and a second case (T1 past the default T2) checks T1's default. Proof: 245 of 245 pass.
2. **A server's T1 or T2 of 0 made the client ask again at once after each ACK** - found by the first review. Evidence: `Times::of` took any T2 below the lease and any T1 below T2; after an ACK, `take` counts T1 from the REQUEST's time, already past with T1 = 0, so the next `poll` sent a REQUEST, and `dhcp_received` polls at once: one REQUEST per ACK at the server's pace, for as long as the server said 0. Cause: no floor on the options, only on the lease. Fix: T1 and T2 under `TIMER_MIN` (10 s, half of LEASE_MIN) are not taken. Proof: `t1_and_t2_default_to_a_half_and_seven_eighths` now checks 0 and 9 s for each and a client given 0 and 0 that sends nothing before 10 s.

3. **The boot test's server called a correct renewal wrong** (the first `dhcp64-test`). Evidence: `dhcp-wire: FAIL: another REQUEST to the server alone after T1, 16.5 s after the ACK` - with every other check passing (renewals at 15.0, 15.5 and 16.0 s, rebinding at 28.9 s, DISCOVER at 33.0 s). Cause: the wire went silent after the third ACK and took any unicast REQUEST as wrong, but the lease of 33 s it had just given is renewed at T1 = 16.5 s, once, before REBINDING; only a second one before T2 would break RFC 2131's minute. The machine was right. Fix: the wire expects that one unanswered renewal at T1 (to the server alone, from 10.0.2.15, on time) and fails only on a second. Proof: the next run below.

4. **A NAK had the client DISCOVER at once** (the second review). Evidence: `received` on a NAK called `lose`, which left `next = now`, and `dhcp_received` polls at once: a server or relay that NAKs every REQUEST had DISCOVER, OFFER, REQUEST and NAK go round at its pace. Fix: `REFUSED_WAIT` doubling from 1 s to 60 s with NAKs in a row, reset by a lease. Proof: `a_nak_ends_the_lease_at_once` counts the waits over nine NAKs: 1, 2, 4, 8, 16, 32, 60, 60, 60 s; then the same client, bound and refused while RENEWING, waits 1 s again.
5. **A hot card's link back with no server left its address with no client** (the second review). Evidence: `hot_dhcp`'s unanswered arm set `self.dhcp[on] = None` with the interface's address still set - never renewed, never dropped, K30's bug again, after a Wi-Fi or USB link flap. Fix: the client is left as it was. While `hot_dhcp`'s blocking ask runs it reads the card's frames itself, so an ACK to the client's own REQUEST then is not seen and the client asks again; replies to the ask reach the client only with another xid and are dropped. Proof: read; no boot flaps a hot card's link with its server gone.
6. **A server named 0.0.0.0 or 255.255.255.255 was taken** (the second review): RENEWING would unicast to it. Fix: `parse` refuses such an OFFER or ACK. Proof: `builders_and_parse`'s new cases.
7. **A connection made with no address would be ended by the next one** (the second review): its `local` would be 0.0.0.0, never the machine's. The third review found it cannot happen today - `tcp_connect` refuses with no address (`NoRoute`: no route goes by way of an interface with none) and no SYN is taken for none - so `addresses_gone` gives such a connection the address its SYN now goes from, as a defence only. Proof: `connections_on_an_address_gone_are_over_and_say_why`'s last case asserts the `NoRoute`; the defence itself is reached by no test.

## Not done

- **INIT-REBOOT's REQUEST goes from the address, not 0.0.0.0** (the review, finding 4): the stack sends from the interface's address, which is still set while REBOOTING. RFC 2131 4.1 says a client broadcasts from 0 before its address is confirmed. QEMU's server, and the ones tested here, do not mind; a strict relay might. Sending from 0.0.0.0 with an address set needs a source override in `send_udp_on`.
- **Time asleep**: the timers count ticks since boot. If ticks stop while the machine is suspended or hibernated, a lease that ended meanwhile is believed until its old T1. Suspend's resume should call `Client::link_up` (INIT-REBOOT).
- **DHCPDECLINE** after an ARP check of the offered address, and **DHCPRELEASE** at shutdown.
- **The lease's time left in `netinfo`** (optional in the item): it would change `abi::net::Info`'s size.
- A connection's address is fixed when it is made; on a machine with two cards a route change could move its packets to the other card's address (the review's finding 5). With one card they are the same.
- AArch64 runs the same Rust; `dhcp64-test` is x86_64 only (AArch64's boot script has no `see:` waits to keep the machine up for 90 s).

## Tests

- `net`'s host tests (`cargo test --lib`, 245): 20 in `dhcp::tests` - each state's messages (ciaddr, broadcast flag, options 50/54 present or absent), T1/T2 defaults, given, out of order, 0 and small; leases of 0, 1, 19 s, `u32::MAX - 1` and for ever, a clock near its end; renewing at T1 to the server, three renewals; RENEWING's and REBINDING's waits over a 3600 s lease (1800, 2475, 2812, 2981, 3065, 3125; 3150, 3375, 3487, 3547; the end at 3600); a silent server (REBINDING at 26.25 s, the end at 30 s and DISCOVER in the same poll); NAK in RENEWING, REBINDING and REQUESTING, and the waits after NAKs in a row; another address on renewal; INIT-REBOOT answered, refused and unanswered (4 and 8 and 16 s apart, then kept), after the end, with no lease; discovery's waits; an offer never acknowledged; a lease kept over a restart in each state; the hold's bytes. In `stack::tests`: `connections_on_an_address_gone_are_over_and_say_why` (the same address kept: nothing; another: the connection out over with AddressGone and nothing sent from the old address, 127.0.0.1's kept; the address gone: the newer one over) and `an_interface_whose_lease_ended_is_no_way_out`.
- The fuzz target `net_apps` hands each reply to a client in SELECTING, REQUESTING, RENEWING, REBINDING and REBOOTING, its xid written in, then runs its clock (`Client::xid`, new); `tools/fuzz.sh`'s seeds have options 58 and 59 and an ACK.
- **`dhcp64-test`** (new): `dhcp-wire.py`, a DHCP server and router on QEMU's socket network written without the system's code, under a 256 MiB cap. Results below.

## Testing note

Host (each under the build lock and a memory cap):
- `cd net && cargo test --lib`: 245 pass, no warning.
- `python3 tools/coverage.py net`: 97.2% of lines (floor 97).
- The fuzz target `net_apps` alone, 180 s: 8.4 million runs, no crash. (`tools/fuzz.sh build` stops on `bt_classic`, whose `Bond` lacks the field `class` on origin/main: not this branch's; `net_apps` was built with the script's own flags.)
- `tools/journal-check.py` and `tools/marker-check.py` pass.

Boots (KVM), on the final build:
- `dhcp64-test`: `dhcp-wire: ok: 26 checks; renewal 1 15.0 s after the REQUEST; renewal 2 15.5 s ...; renewal 3 16.0 s ...; renewing unanswered 16.5 s ...; rebinding 28.9 s ...; DISCOVER 33.0 s after the REQUEST`, and the machine said each: `renewed by 10.0.2.2: for 31 s` (32, 33), `ran out, no server having answered: its address, routes and name server dropped; asking for another`, `this machine is 10.0.2.16/24 again, from 10.0.2.2, for 3600 s`; netinfo showed 10.0.2.16/24.
- `net64-test`, `netinfo64-test` (the link back: `this machine is 10.0.2.15/24 again, from 10.0.2.2, for 86400 s`, by INIT-REBOOT), `ip64-test`, `tcp64-test`, `netescape64-test`, `wifi64-test` (a hot card's link back on another network, DISCOVER afresh), `boot64-test`: passed.
- AArch64 (emulated): `aarch64-net-test`, `aarch64-netinfo-test`, `aarch64-ip-test`: passed.
- Under the shared machine's two boot slots (from 14:30Z) or the single lock before; none failed, none run again.

By hand, on `make run64` (QEMU's own server, a day's lease):

| Type | You should see |
|---|---|
| `log -s net` | `[net] the address is DHCP's, from 10.0.2.2, for 86400 s; ...` |
| `netinfo` | the address, as before |
