# Routes and interfaces from a program (netinfo-1)

*Journal entry #NNN · netinfo-1, K209, written on TheJat-WSL, 2026-12-12. Based on night-b19 in both repos, which holds net-5 (K57, entry 310) and net-6b. It needs neither K203 nor K208: ci-2 (entry 329) says K203 waits until something measured shows the network service is the limit, and K208 because it changes every program's memory. Nothing here does either.*

## Why

K57 gave the stack a routing table: an interface's network, a default by way of each interface's router, and routes set (`Stack::set_routes`). Nothing outside the stack could see the table or change it. A machine with a second network behind a router could not be told about it, and a wrong default from DHCP could not be put right. `netinfo` showed one address, one router and the counters. K209 asks for each interface and the routing table to be shown, and for `net.admin` to add and remove routes and set the default gateway.

## What it is

- **The stack** (`net/src/stack.rs`):
  - `add_route` takes the place of a route set for the same network and prefix, or adds one. It refuses:
    - no such interface;
    - a prefix over 32, or an address with bits past the prefix;
    - a router that is not a neighbour on that interface's network (this machine, the broadcast address, or an interface with no address yet);
    - more than ROUTES_MAX.
  - `remove_route`.
  - `set_gateway`: an admin's router for an interface, `Ipv4::NONE` for none. `forget_gateway` lets it go.
  - `table()`: every line, in the order a lookup prefers them. Each line has its kind (set, network, default) and where it came from (`RouteOrigin`: `Link`, `Dhcp`, `Admin`).
- **Origins, as Linux and the BSDs.** An admin's router is kept over each new lease's. `set_interface`, which every lease goes through, remembers the lease's router under it, for `forget_gateway`. All routes set are an admin's: DHCP here learns no routes. They go only when an admin takes them away or their card goes (`reset_interface`: a USB adapter pulled out or replaced). A link that drops and comes back is not a card gone.
- **Five requests** in `idl/net.idl` (18-22) and `abi::net`:
  - `INTERFACES` answers `abi::net::Interface` records (34 bytes): card address, IPv4 address and prefix, router, MTU, link, frames in and out.
  - `ROUTES` answers `abi::net::Route` records (12 bytes): network, prefix, router, interface, kind, origin.
  - `ROUTE_ADD`, `ROUTE_REMOVE` and `GATEWAY_SET` change the table. `GATEWAY_SET` with 255.255.255.255 (`GATEWAY_FROM_DHCP`) goes back to the lease's router.
  - A new status, `NO_SUCH_ROUTE` (11). `NOT_ALLOWED`'s text now names the routes.
- **The service** answers the three changes `NOT_ALLOWED` unless they came on `net.admin`; the check is made before the stack is touched. It says each change in the log (`[net] a route set: ...`, `[net] the route to ... taken away`, `[net] interface 0's router is ... from now on`). On a new lease it says when it kept an admin's router: `[net] the router an admin set, 10.0.2.3, is kept over the lease's (10.0.2.2)`.
- **Frames counted per interface**: frames out by each `Nic` (`Nic::sent`), frames in where the service reads them (`frame()` and the DHCP exchange).
- **The client** (`user/src/net.rs`): `interfaces`, `routes`, `route_add`, `route_remove`, `set_gateway`. `REPLY_MAX` is raised to hold a full table (24 lines).
- **Programs**, sharing `user/src/bin/common/routes.rs`:
  - `netinfo` keeps its old lines and adds the interfaces and the table:

```
interface 0 up 52:54:00:12:34:56 10.0.2.15/24 router 10.0.2.2, mtu 1500, frames 2 in, 3 out
route    10.0.2.0/24        straight on 0, link
route    default            by way of 10.0.2.2 on 0, dhcp
```

  - `route` (new; its manifest: `uses net from net.admin`) shows both, and changes the table: `route add NETWORK/PREFIX [via ADDRESS] [on N]`, `route del NETWORK/PREFIX`, `route default ADDRESS|none|dhcp [on N]`.
  - `netinfo route ...` takes the same words, so that the test can show the service refusing a program given only `net`.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who decides a change is allowed | The service, by the channel the request came on | A check in `route`: any program can send the same bytes |
| One program or two | `netinfo` to show (and be refused), `route` to change | One program with both rights: the refusal could not be shown without a second manifest |
| An admin's router and a new lease | The admin's kept; the lease's remembered under it | The lease's (as at first): the coordinator pointed out that a link that blinks would undo what an admin set. Linux keeps `proto static` over `proto dhcp`, and the BSDs' dhclient leaves a static default alone |
| Going back to the lease's | `GATEWAY_SET` 255.255.255.255 | A sixth request: one value that is never a router does it |
| Routes and a card gone | Dropped with it (`reset_interface`, as before) | Kept for a card that might come back: its number is reused by the next adapter, perhaps on another network |
| The table's order | `table()` sorts as `route4` chooses: prefix, then set, network, default, then interface | Listing routes as stored: the first line that matches would not be the one used. A host test checks that they agree |
| MTU | `FRAME_MAX - 14` (1500) for every card | Asking each driver: none has another MTU yet |
| A routing table that survives a restart | Not kept | A file under /system: that is the machine's settings (K106/K107), not this step |

## Bugs

- **The x86_64 boot image was too small for the kernel.**
  - *Evidence:* the first `make netinfo64-test` stopped in `iso64` at `mcopy ... ::/kernel/kernel.elf` with `Disk full`. The stripped kernel is 8,709,376 bytes; `.rodata` (the programs it carries) is 7.4 MB of it.
  - *Cause:* night-b19's kernel has outgrown the 8 MiB EFI partition, as it outgrew 4 MiB before (K54, K183, K25). My change adds a few tens of KB; the image was about 320 KB over, more than the whole net service (177 KB). So every x86_64 boot on night-b19 stops there on this host.
  - *Fix:* the three EFI partitions (`iso64`, the big-image ISO, AArch64's) are 16 MiB. El Torito counts the image in 512-byte sectors, 16 bits: 32 MiB at most, and mkiso writes the count as such.
  - *Proof:* the boots below were built with it.
- **The service's first version took the routes' right from the stack's answer** (caught reading it, before the first build). The `ROUTE_ADD` arm read `match self.stack.add_route(route) { _ if !admin => NOT_ALLOWED, ... }`, which adds the route first and refuses after.
  - *Cause:* a match guard on the result, not a check before the call.
  - *Fix:* `if !admin { NOT_ALLOWED } else { match ... }`, before the stack is touched.
  - *Proof:* the boot test requires exactly one `[net] a route set` line: the refused one makes none.

## How I checked it

- **Host tests** (`net`, 146 pass):
  - `the_longest_prefix_wins`: a /12, a /24 and a /32 for one host, each taking over as it is added. Neighbours in the /24 and the rest of the /12 still go their own way. For six addresses, the table's first matching line is what the lookup chose.
  - `ties_between_routes_as_long`: a route set as long as a card's network wins over it; the same network and prefix again replaces, not adds; two defaults, the first interface's; two cards on one network, the first's.
  - `removing_the_default`: with no router, only the networks are reached (`Sent::NoRoute`); a route set for 0.0.0.0/0 is a default too, and removed it is gone; the router back.
  - `an_admins_router_and_routes_outlast_a_lease`: an admin's router and route kept over a new lease; the origins in the table; `forget_gateway` gives the last lease's; an admin's "none" kept too; a card reset drops its admin's router and routes.
  - `routes_refused`: every refusal, and ROUTES_MAX.
- **Protocol** (`protocols`, 46 pass): the generated requests and answers against `abi::net`'s bytes, and records that are not ones (a prefix over 32, an unknown kind or origin, a link neither up nor down, a record cut short). `make idl-check` passes.
- **Boots**, each under the test lock. `kernel64/scripts/netinfo-test.sh` boots one card on QEMU's network and pings this host's own address (172.25.243.33 here), off that network. QEMU sends a guest's echo on through an ICMP socket of its own, so it is answered only if it went to the router. In the order typed, with what each came to:

```
in order: answered|route: no default on 0|no route|netinfo: refused: only a program given net.admin may do that (a port below 1024, the filter, or the routes)|route: 172.25.243.33/32 by way of 10.0.2.2 on 0, set|answered|route: 172.25.243.33/32 taken away|no route|route: default by way of 10.0.2.3 on 0|route: the default on 0 is its lease's again|answered|
```

  On x86_64 the link is dropped and put back between `route default 10.0.2.3` and the next `route`:

```
[net] interface 0's router is 10.0.2.3 from now on
[net] this machine is 10.0.2.15/24 again, from 10.0.2.2, for 86400 s
[net] the router an admin set, 10.0.2.3, is kept over the lease's (10.0.2.2)
interface 0 up 52:54:00:12:34:56 10.0.2.15/24 router 10.0.2.3, mtu 1500, frames 8 in, 10 out
route    10.0.2.0/24        straight on 0, link
route    default            by way of 10.0.2.3 on 0, admin
[net] interface 0's router is its lease's again: 10.0.2.2
```

  - `make netinfo64-test` and `make aarch64-netinfo-test`: passed. On AArch64 the same steps came to the same, the link drop aside.
  - The network boots around it, each passed: `net64-test`, `aarch64-net-test` (the link dropped and back), `route64-test`, `aarch64-route-test` (two cards, K57's table), `ip64-test`, `aarch64-ip-test`, `ipv6-64-test`, `aarch64-ipv6-test` (they read `netinfo`'s older lines), `http64-test`, `tls64-test`.
- **Clippy** on `net`, `netinfo` and `route`: nothing in the lines changed.
- **`make unsafe-check`** fails on night-b19 itself, in six places this branch does not touch: `libc/src/descriptors.rs:1240`, `libc/src/quota.rs:111`, `user/src/bin/term.rs:1107`, `user/src/bin/nic.rs:498`, `user/src/bin/hibernate.rs:64`, `kernel64/src/arch/x86_64/watchdog.rs:37`. This branch adds no `unsafe`.

## Not done

- **The link dropped on AArch64.** Its boot script has no QEMU monitor for `set_link`, as in net-test.sh. The host test covers the lease rule there.
- **Routes kept across a restart.** They live in the service; a file the service reads at start belongs with the machine's settings (K106/K107).
- **IPv6 routes.** The table is IPv4's; IPv6 still takes its router from router advertisements.
- **An admin's router that is no longer a neighbour** after a lease on another network is kept, as Linux keeps a static route whose gateway is unreachable. Packets for the default then go nowhere until an admin changes it.
- **Interface names.** Interfaces are numbered (0 the first card, then `nic.2`, then the USB adapter), as the stack numbers them.

## Testing note

`make netinfo64-test` and `make aarch64-netinfo-test` need this host to have an IPv4 address off 10.0.2.0/24 (`hostname -I`'s first), and ICMP sockets allowed to the user running QEMU (`net.ipv4.ping_group_range`; here `0 2147483647`). Without them, the first ping is not answered and the test fails at its first step.
