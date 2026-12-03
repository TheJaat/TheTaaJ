# IPv6

*Journal entry #NNN · K36, in a branch (`net-7`) of its own, from main at entry 313. Written on TheJat-WSL/ci, 2026-12-03, at the user's word ("start building net-7").*

## Why

Every address in the system was four bytes. The stack, the network service's protocol, the C library's sockets: IPv4, and only IPv4. A network today gives a machine an IPv6 address whether it asks or not, and QEMU's own network has been a router for IPv6 all along - advertising `fec0::/64` to a machine that never listened.

## What it is

- **Addresses** (`net`): `Ipv6`, read in every form RFC 4291 allows and written as RFC 5952 says; the link-local address made from the card's (EUI-64), solicited-node groups and their card addresses; `Ip`, an address of either kind, which is what the stack now hands over and takes everywhere - a datagram's sender, a connection's other end, a ping's answer.
- **The wire** (`net::wire`): IPv6's header (options for each router and for the destination skipped; a route through others, and pieces, not taken), ICMPv6 with its pseudo-header, Neighbour Discovery's messages and options (card addresses, prefixes, the MTU, a name server). UDP's and TCP's checksums over either kind of address; over IPv6 a UDP checksum is not optional.
- **The stack** (`net/src/stack6.rs`), on an interface asked to:
  - its link-local address checked: "does anyone have it?" from `::`, and nobody answering in a second, it is this machine's (DAD, RFC 4862); someone answering, or checking the same address at the same time, and it is given up;
  - routers asked for (three times, four seconds apart). An advertisement names the router, the networks on the wire, and those in which a machine may make its own address: the prefix and the card's interface id, checked as the first was (SLAAC). Each runs out with its lifetime;
  - "who has this address?" asked of its solicited-node group, answered, and kept in the same table as ARP's answers - packets wait for it as they wait for ARP's;
  - pings, datagrams, TCP (a segment of 1440 bytes: IPv6's header is 20 longer) and ICMPv6's errors, both ways. Nothing is cut up: every packet fits the link.
- **The cards** (`nic`'s new `Groups`): Neighbour Discovery speaks to groups, which a card throws away unless told. The e1000 driver sets their bits in the card's multicast table; the driver service keeps back what shares a bit but was not asked for (and what a virtio card passes on of every group).
- **The network service** turns IPv6 on for each card at start, tells the cards the stack's groups whenever they change, says each address in the log once it is this machine's, and serves `Ping6`, `UdpBind6`, `TcpConnect6`, `TcpListen6` and `Info6` (in `idl/net.idl`, with equivalence tests against `abi::net`). A socket or listener asked for that way speaks IPv6's addresses, and IPv4's as `::ffff:a.b.c.d`: one program reaches machines of both kinds.
- **taaj::net**: `ping` and `tcp_connect` take either kind; `udp_bind6`, `tcp_listen6`, `info6`. **ping** takes an IPv6 address; **netinfo** lists the addresses and the router.
- **The C library**: `AF_INET6` sockets (`struct sockaddr_in6`), `inet_pton` and `inet_ntop` for IPv6, `in6addr_any` and `in6addr_loopback`, the `IN6_IS_ADDR_` macros, `struct sockaddr_storage`, and `getaddrinfo` giving IPv6 addresses written as such (and `::1` for localhost asked for IPv6).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| An address in the stack | `Ip`, an enum of the two | Everything as 16 bytes, IPv4 as `::ffff:a.b.c.d`: every IPv4 path would carry and check the mapping, and the code that is IPv4's alone (ARP, pieces, DHCP) would read worse |
| Where IPv6 lives | A module of the stack's own (`stack6.rs`), the rest made to take either kind | A second stack: TCP, the neighbour table, packets waiting for an address, the connections - all would be twice |
| A program's socket | Dual: an IPv6 socket reaches IPv4 machines as `::ffff:a.b.c.d` (Linux's default) | IPv6-only sockets: a program would need two of everything to reach both |
| The protocol | New requests (Ping6 ... Info6), the old ones unchanged | Version 2 of `net`: every program changed at once, for no gain to IPv4's |
| Addresses | SLAAC from routers' advertisements | DHCPv6: QEMU's network, and most, advertise; it can come when a network needs it |
| Neighbours | ARP's table and its timers (60 s believed) | NUD's states and probes (RFC 4861 7.3): more code for what an entry that runs out does too, a little later |
| Pieces | Not cut up, not put together: dropped and counted | Reassembly as IPv4's (K34): nothing here sends one, and IPv6's routers never cut |
| `IPV6_V6ONLY` | 0 taken, 1 refused | 1 pretended: a program that also binds IPv4's port would find it taken |

## Bugs

- **No router was ever heard.** The first boot on QEMU's network showed three router solicitations and three advertisements answering them in the packet dump, and no address made. The network service listens to the card for the frame types it knows - IPv4's and ARP's - and the driver passed IPv6's to nobody. Fixed: IPv6's type is the service's too. The stack's host tests could not have found it: they hand frames to the stack themselves.
- **niccheck failed twice, the driver not at fault.** The network service now sends on the card while niccheck does (its address checked, routers asked for): niccheck's count of frames out was exact, and the wire's count against it. And on the 82540EM, the group `01:00:5e:00:00:01` (which niccheck's peer sends to, expecting the card to keep it back) shares a bit of the multicast table with every IPv6 machine's group, `33:33:00:00:00:01`: the card let it through, and the driver kept it back - neither of the two outcomes niccheck allowed. Fixed: niccheck counts its own frames and allows for others', its peer passes over IPv6's, and either of the two may keep a group's frame back.
- **A router advertisement written wrong** (`ndp::write_router_advert`, for tests): the MTU option's first four bytes copied into eight. Found by its own test.

## How I checked it

- **Host:** `net` 120 tests (113 before): addresses read and written against RFC 4291's and RFC 5952's examples; a ping, its ICMPv6 checksum worked out apart from the code (Python); headers that lie and extensions; UDP over IPv6 without a checksum refused; Neighbour Discovery written and read back, options of length 0 refused; and two stacks on one wire - addresses checked, routers asked for three times then quiet, an address from a router's prefix and its lifetime running out, a duplicate given up (answered, or checked at the same time), a ping found by Neighbour Discovery, datagrams and the refusal of one, TCP with 5000 bytes and a SYN that offers 1440. `e1000`: the groups asked for are taken and no others (the simulator filters as QEMU does). `protocols`: the IPv6 requests and messages are `abi::net`'s bytes. `libc-test`: `inet_pton` and `inet_ntop` for IPv6 against glibc's - every pattern of zero groups, IPv4 in them, awkward texts: 275,569 checks.
- **Boot tests, all passed:** ipv6-64 (virtio), e1000-64-ipv6 (82540EM: its multicast table), aarch64-ipv6 - each: the link-local address, QEMU's router, `fec0::5054:ff:fe12:3456` from its prefix; net6check's 23 checks (a ping to the host and to `::1`, 200,000 bytes to the host's `::1` and back, a datagram there and back, a refused one, an IPv4 socket that cannot be reached from IPv6, an IPv6 socket that reaches IPv4's, a listener taking connections from `127.0.0.1` and `::1`); cnet six's 21 (the same from C, `getaddrinfo`, an IPv4 machine's connection accepted by an IPv6 socket); `ping fec0::2`; netinfo. And the IPv4 tests with IPv6 now beside them: net64, e1000-64-82540em, e1000-64-82574l, tcp64, e1000-64-tcp.

## Not done

- **Pieces** (a fragment header): dropped, counted as unsupported. **Path MTU discovery**: nothing sent from here is longer than the link's MTU.
- **AAAA lookups**: names are looked up for their IPv4 addresses only; `getaddrinfo` with AF_INET6 knows only addresses written as such, and localhost.
- **NUD's probes**, **DHCPv6**, **privacy addresses** (RFC 8981), **more than one router**, **IPV6_V6ONLY 1**, the packet filter's rules for IPv6 networks (rules that name no network hold for IPv6 too).
- **httpd** and the other servers still listen with IPv4's requests.

## What I learned

The protocol was the easy half. What took the time was everything that had quietly assumed four bytes - and the one assumption no test could see from inside: a service that asks the card for the frame types it knows, written when it knew two. The packet dump said in a line what an afternoon of reading would not have.

## Testing note

Start: `make run64` (QEMU's network advertises `fec0::/64`)

| Type | You should see |
|---|---|
| (at boot, in the log) | `[net] IPv6: fe80::5054:ff:fe12:3456 on the wire`, `the router is fe80::2`, `this machine is fec0::5054:ff:fe12:3456/64` |
| `ping fec0::2` | `56 bytes from fec0::2: seq=1 ttl=255 ...` |
| `netinfo` | `ipv6     fec0::5054:ff:fe12:3456/64`, `router6  fe80::2` |

Automated: `cargo test` in `net/`, `make ipv6-64-test`, `make e1000-64-ipv6-test`, `make aarch64-ipv6-test`.
