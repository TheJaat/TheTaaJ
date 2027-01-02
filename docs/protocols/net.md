# The `net` protocol

*Version 1. Written by `tools/idl` from `idl/net.idl`.*

The network service (abi::net, user/src/bin/net.rs): what a program asks of the machine's network stack, on "net", "net.ssh" (sshd-k7: what "net" may, and a listener on TCP port 22, for the machine's sshd) or "net.admin". A port below 1024 is net.admin's (Status NOT_ALLOWED otherwise), but for port 22 on "net.ssh". Each request comes with a channel for the answer first among its handles. An address is its four bytes in order, written here as a u32 (u32::from_le_bytes of them). Messages without a byte of their own here travel on a socket's, a listener's or a connection's channel, not the request channel. The service does not serve Version yet.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Info (request 1)

Who this machine is, and what the stack has counted: answered Described.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Ping (request 2)

An echo request to `to`, with `sequence` sent back, `length` bytes of data (PING_DATA_MAX at most), waiting `wait` ticks (1 to PING_WAIT_MAX): answered Pong, or Status (TIMED_OUT, UNREACHABLE, BAD_REQUEST).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | to | u32 |
| 5 | sequence | u16 |
| 7 | length | u16 |
| 9 | wait | u32 |

Handles, in order: answer.

## UdpBind (request 3)

A UDP port (0: any free one); `socket` is from now on the socket, its messages Datagram. Answered Bound, or Status.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | port | u16 |

Handles, in order: answer, socket.

## TcpConnect (request 4)

A TCP connection to `port` on `to` (not port 0); `connection` is its channel, its messages Stream ones. Answered Bound (the port here) when it is made, or Status.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | to | u32 |
| 5 | port | u16 |

Handles, in order: answer, connection.

## TcpListen (request 5)

Listening on `port` (0: any free one); `listener` is its channel (Accept and Connection). Answered Bound, or Status.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | port | u16 |

Handles, in order: answer, listener.

## FilterSet (request 6)

The packet filter's rules from now on, net.admin's only: `rules` is FilterRule::SIZE (8) bytes each - address (4), prefix (u8), protocol (u8), port (u16) - FILTER_RULES_MAX at most. Answered Status: OK, NOT_ALLOWED, NO_ROOM or BAD_REQUEST.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | rules | bytes |

Handles, in order: answer.

## FilterGet (request 7)

The packet filter's rules: answered Rules.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |

Handles, in order: answer.

## TimeSync (request 8)

net.admin's: the time asked of the SNTP server at `port` on `to`, and the clock set. Answered Time, or Status (TIMED_OUT, NOT_ALLOWED, NO_ROOM, IN_USE).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |
| 1 | to | u32 |
| 5 | port | u16 |

Handles, in order: answer.

## LossSet (request 9)

net.admin's, for tests (K35): from now on, `percent` frames in a hundred dropped on purpose, each way - a lossy network made of a good one. 0: none. Answered Status (OK, BAD_REQUEST above 50, NOT_ALLOWED).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 9 |
| 1 | percent | u8 |

Handles, in order: answer.

## Ping6 (request 10)

IPv6 (K36): an address is sixteen bytes in order, written here as two u64s (u64::from_le_bytes of the first eight and of the last eight). A socket, connection or listener asked for by these speaks IPv6's addresses, and IPv4's as ::ffff:a.b.c.d. As Ping, to an IPv6 address: answered Pong6, or Status.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 10 |
| 1 | to_first | u64 |
| 9 | to_last | u64 |
| 17 | sequence | u16 |
| 19 | length | u16 |
| 21 | wait | u32 |

Handles, in order: answer.

## UdpBind6 (request 11)

As UdpBind; the socket's messages are Datagram6 and Undelivered6.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 11 |
| 1 | port | u16 |

Handles, in order: answer, socket.

## TcpConnect6 (request 12)

As TcpConnect, to an address of either kind.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 12 |
| 1 | to_first | u64 |
| 9 | to_last | u64 |
| 17 | port | u16 |

Handles, in order: answer, connection.

## TcpListen6 (request 13)

As TcpListen; connections, from machines of either kind, arrive as Connection6.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 13 |
| 1 | port | u16 |

Handles, in order: answer, listener.

## TcpConnectRinged (request 24)

As TcpConnect, with fewer hops (net-fast-4): answered BoundRinged when made - the port here, and the connection's rings, memory of STREAM_RING_MEMORY bytes that the program maps and uses at once, following grown rings (as having answered StreamRingsTaken 2); nothing about them comes on `connection`. Answered Bound with no handle when there was no memory for rings (the stream in messages), or Status.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 24 |
| 1 | to | u32 |
| 5 | port | u16 |

Handles, in order: answer, connection.

## TcpConnect6Ringed (request 25)

As TcpConnectRinged, to an address of either kind.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 25 |
| 1 | to_first | u64 |
| 9 | to_last | u64 |
| 17 | port | u16 |

Handles, in order: answer, connection.

## TcpListenRinged (request 26)

As TcpListen, but on `listener` the program asks with AcceptMany, and each connection comes as ConnectionRinged (or as Connection, in messages, with no memory for rings).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 26 |
| 1 | port | u16 |

Handles, in order: answer, listener.

## TcpListen6Ringed (request 27)

As TcpListenRinged, the connections as ConnectionRinged6 (or Connection6).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 27 |
| 1 | port | u16 |

Handles, in order: answer, listener.

## TcpConnector (request 28)

A channel straight to one of the service's shards' threads (net-fast-4): TcpConnectRinged and TcpConnect6Ringed sent there are served by it, answered as on "net". Answered Connector, or Status. A service before it answers BAD_REQUEST.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 28 |

Handles, in order: answer.

## Info6 (request 14)

IPv6's side of Info: answered Described6.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 14 |

Handles, in order: answer.

## Restart (request 15)

net.admin's, a test (K59): answered Status OK, then the service ends and init starts it again; its sockets and listeners are taken back.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 15 |

Handles, in order: answer.

## Crash (request 23)

net.admin's, a test (K148, crash-count-1): the service dies serving it, unanswered; refused (Status BAD_REQUEST) after it has twice. Answered Status NOT_ALLOWED on "net".

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 23 |

Handles, in order: answer.

## Hosts (request 16)

The addresses /etc/hosts gives `name` (hosts-1), as the service reads it: for programs given the network and not the files. Answered HostsFound (none if the file does not name it), or Status.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 16 |
| 1 | name | bytes |

Handles, in order: answer.

## HostsName (request 17)

The name /etc/hosts gives `address` (dns6-1), an IPv4 one as ::ffff:a.b.c.d: the first name on the first line with it. Answered HostsNamed (no name if none), or Status.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 17 |
| 1 | address_first | u64 |
| 9 | address_last | u64 |

Handles, in order: answer.

## Interfaces (request 18)

The machine's interfaces (K209): answered InterfacesDescribed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 18 |

Handles, in order: answer.

## Routes (request 19)

The routing table (K209), in the order a lookup prefers its lines: answered RoutesDescribed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 19 |

Handles, in order: answer.

## RouteAdd (request 20)

net.admin's (K209): a route to `network`/`prefix` out of interface `interface`, by way of the router `via` (0: straight to the machine), in place of one set for the same network and prefix. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, bits past the prefix, or a router that is not a neighbour on that interface's network), NO_ROOM.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 20 |
| 1 | network | u32 |
| 5 | prefix | u8 |
| 6 | via | u32 |
| 10 | interface | u8 |

Handles, in order: answer.

## RouteRemove (request 21)

net.admin's (K209): the route set for `network`/`prefix` taken away. Answered Status: OK, NOT_ALLOWED, NO_SUCH_ROUTE.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 21 |
| 1 | network | u32 |
| 5 | prefix | u8 |

Handles, in order: answer.

## GatewaySet (request 22)

net.admin's (K209): interface `interface`'s router from now on, the default by way of it; 0: none. An admin's choice, kept over each new lease's; 255.255.255.255 (GATEWAY_FROM_DHCP) lets it go, for the lease's again. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, or not a neighbour there).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 22 |
| 1 | interface | u8 |
| 2 | gateway | u32 |

Handles, in order: answer.

## AddressSet (request 32)

net.admin's (settings-net-1): interface `interface`'s IPv4 from now on - set by hand (`mode` 1: `address`/`prefix`, the router `gateway` and the name server `dns`, 0.0.0.0 for none; the prefix 1 to 30, checked as net::addressing::Manual::check does) or DHCP's again (`mode` 0, the rest ignored: DHCP asked). A set address is kept over the link's coming back and a Wi-Fi network's joining: DHCP is not asked for it. With `trial` 1 to TRIAL_MAX_SECONDS (300), what was there before is put back by the service itself when the trial ends unless AddressConfirm keeps it - so a setting that cuts the machine off its network comes undone whoever asked; 0: for good at once. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, a setting no machine can have, a trial too long), IN_USE (a trial is running on it). Not kept across a restart of the service or a boot.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 32 |
| 1 | interface | u8 |
| 2 | mode | u8 |
| 3 | address | u32 |
| 7 | prefix | u8 |
| 8 | gateway | u32 |
| 12 | dns | u32 |
| 16 | trial | u16 |

Handles, in order: answer.

## AddressConfirm (request 33)

net.admin's (settings-net-1): the trial on interface `interface` kept (`keep` 1) or undone now (0). Undone, what was there is put back whole: a `route default` set on the interface while the trial ran goes with it. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, `keep` not 0 or 1), TIMED_OUT (no trial is running: it ran out and what was there before is back, or there never was one).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 33 |
| 1 | interface | u8 |
| 2 | keep | u8 |

Handles, in order: answer.

## Addressing (request 34)

How each interface has its address (settings-net-1): answered AddressingDescribed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 34 |

Handles, in order: answer.

## FirewallSet (request 40)

The stateful firewall (K305, docs/design/firewall.md). net.admin's: the rules and policy from now on - `policy` is the listener policy (0 closed, 1 admin, 2 all; bit 7: log the policy's drops), `rules` FIREWALL_RULE_SIZE (56) bytes each, FIREWALL_RULES_MAX (64) at most. Answered Status: OK, NOT_ALLOWED, NO_ROOM or BAD_REQUEST.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 40 |
| 1 | policy | u8 |
| 2 | rules | bytes |

Handles, in order: answer.

## FirewallGet (request 41)

The firewall's rules in force: answered FirewallRules.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 41 |

Handles, in order: answer.

## FirewallStatus (request 42)

The firewall's counts: answered FirewallCounts.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 42 |

Handles, in order: answer.

## FirewallFlows (request 43)

net.admin's: the firewall's flows from place `from` of its table: answered FirewallFlowList, or Status NOT_ALLOWED.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 43 |
| 1 | from | u32 |

Handles, in order: answer.

## KeepReady (request 44)

Whether /etc/network, the interfaces kept across a boot (net-keep-1, docs/design/net-keep.md), has been read: net.admin's; a program keeping an interface's setting asks first. Answered Status: OK; TIMED_OUT while it has not been read (the service tries once more, briefly); UNREACHABLE once it was given up on (read again only when the network service starts again); NOT_ALLOWED on "net".

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 44 |

Handles, in order: answer.

## MdnsBind (request 30)

On "net.mdns" only (mdns-1, docs/design/mdns.md): the Multicast DNS socket - UDP port 5353 on every interface, the groups 224.0.0.251 and ff02::fb taken while it is bound; `socket` is from now on its channel, its messages MdnsDatagram both ways. One at a time. Answered Status: OK, IN_USE, NO_ROOM, NOT_ALLOWED (on another channel). Numbers 24 to 29, 32 to 34 and 35 to 44 are other branches' (net-fast-4/5, settings-net-1; firewall-1's 40 to 43 and net-keep-1's 44, 35 to 39 left for branches in flight): a further request takes 45 or above (mak-hand-1).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 30 |

Handles, in order: answer, socket.

## Status (a reply)

What a request that fails is answered, and FilterSet: just the status (0 OK, 1 BAD_REQUEST ... 10 NOT_ALLOWED, 11 NO_SUCH_ROUTE).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |

## Bound (a reply)

What UdpBind, TcpListen and TcpConnect are answered: OK and the port here.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | port | u16 |

## BoundRinged (a reply)

What TcpConnectRinged is answered (net-fast-4): OK, the port here, and the connection's rings.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | port | u16 |

Handles, in order: rings.

## Connector (a reply)

What TcpConnector is answered: OK and the channel to a shard's thread.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |

Handles, in order: connector.

## Described (a reply)

What Info is answered: OK, then abi::net::Info's bytes. The card's address is six bytes: its first four as `mac_first`, its last two as `mac_last`. Then the counters, in abi::net's order (COUNTERS of them), and the name server DHCP named.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | mac_first | u32 |
| 5 | mac_last | u16 |
| 7 | address | u32 |
| 11 | prefix | u8 |
| 12 | gateway | u32 |
| 16 | frames_in | u64 |
| 24 | frames_out | u64 |
| 32 | arp_answered | u64 |
| 40 | echoes_answered | u64 |
| 48 | datagrams_in | u64 |
| 56 | bad | u64 |
| 64 | not_for_us | u64 |
| 72 | unsupported | u64 |
| 80 | undelivered | u64 |
| 88 | no_such_port | u64 |
| 96 | not_taken | u64 |
| 104 | segments_in | u64 |
| 112 | segments_again | u64 |
| 120 | segments_refused | u64 |
| 128 | reassembled | u64 |
| 136 | pieces_dropped | u64 |
| 144 | icmp_errors | u64 |
| 152 | filtered | u64 |
| 160 | dns | u32 |

## Pong6 (a reply)

What Ping6 is answered: OK, who answered and the hop limit its packet came with.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | from_first | u64 |
| 9 | from_last | u64 |
| 17 | hop_limit | u8 |

## Described6 (a reply)

What Info6 is answered: OK, the router and the name server a router named (all zeros: none), then the addresses, abi::net::INFO6_ADDRESS (18) bytes each - the address (16), its prefix's length, its state (abi::net::ADDRESS_*).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | router_first | u64 |
| 9 | router_last | u64 |
| 17 | dns_first | u64 |
| 25 | dns_last | u64 |
| 33 | addresses | bytes |

## HostsFound (a reply)

Hosts's answer: each address 16 bytes, an IPv4 one as ::ffff:a.b.c.d; HOSTS_ADDRESSES_MAX at most.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | addresses | bytes |

## HostsNamed (a reply)

HostsName's answer: the name, as text; empty if the file has none for the address.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | name | bytes |

## InterfacesDescribed (a reply)

What Interfaces is answered: OK, then abi::net::Interface::SIZE (34) bytes each - the card's address (6), the IPv4 address (4), its prefix's length, the router (4), the MTU (u16), 1 if the link is up, and the frames in and out (u64 each), counted by the service.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | interfaces | bytes |

## AddressingDescribed (a reply)

What Addressing is answered: OK, then abi::net::Addressing::SIZE (16) bytes each, in Interfaces' order - the mode (0 DHCP, 1 by hand), the card (0 one found at start, 1 a USB adapter, 2 the Wi-Fi station, 3 the WireGuard tunnel), the seconds left of a trial (u16, 0 none), the name server (4: set by hand, or the lease's), and the last lease's server (4) and length in seconds (u32) - the lease's two all zeros when set by hand or none was had.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | interfaces | bytes |

## RoutesDescribed (a reply)

What Routes is answered: OK, then abi::net::Route::SIZE (12) bytes each - the network (4), its prefix's length, the router (4, 0 for none), the interface, the kind (abi::net::ROUTE_DEFAULT, ROUTE_NETWORK or ROUTE_SET), and where it came from (ORIGIN_LINK, ORIGIN_DHCP, or ORIGIN_ADMIN: kept over each new lease).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | routes | bytes |

## Datagram6 (a reply)

On an IPv6 socket's channel, both ways: one datagram, as Datagram.

| Byte | Field | Type |
|---|---|---|
| 0 | address_first | u64 |
| 8 | address_last | u64 |
| 16 | port | u16 |
| 18 | data | bytes |

## Undelivered6 (a reply)

On an IPv6 socket's channel, as Undelivered: from ffff:...:ffff port 0.

| Byte | Field | Type |
|---|---|---|
| 0 | from_first | u64 |
| 8 | from_last | u64 |
| 16 | from_port | u16 |
| 18 | status | u8 |
| 19 | to_first | u64 |
| 27 | to_last | u64 |
| 35 | to_port | u16 |

## Connection6 (a reply)

On an IPv6 listener's channel, to the program: as Connection.

| Byte | Field | Type |
|---|---|---|
| 0 | address_first | u64 |
| 8 | address_last | u64 |
| 16 | port | u16 |

Handles, in order: connection.

## Pong (a reply)

What Ping is answered: OK, who answered and the time to live its packet came with.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | from | u32 |
| 5 | ttl | u8 |

## Rules (a reply)

What FilterGet is answered: OK and the rules, 8 bytes each as in FilterSet.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | rules | bytes |

## FirewallRules (a reply)

What FirewallGet is answered: OK, the policy, how many rules, the rules (56 bytes each), then each rule's count (u64 each).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | policy | u8 |
| 2 | count | u8 |
| 3 | rules | bytes |

## FirewallCounts (a reply)

What FirewallStatus is answered: OK and FIREWALL_COUNTS (11) counts, u64 each.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | counts | bytes |

## FirewallFlowList (a reply)

What FirewallFlows is answered: OK, the place to ask from next (0: no more), and the flows (56 bytes each).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | next | u32 |
| 5 | flows | bytes |

## Time (a reply)

What TimeSync is answered: OK (or NOT_ALLOWED if the clock could not be set), the time now (ns since 1970), how far the clock moved (ns), and the server's stratum.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | now | u64 |
| 9 | moved | i64 |
| 17 | stratum | u8 |

## Datagram (a reply)

On a socket's channel, both ways: one datagram. From the program, where it goes; from the service, where it came from (DATAGRAM_MAX bytes of data at most).

| Byte | Field | Type |
|---|---|---|
| 0 | address | u32 |
| 4 | port | u16 |
| 6 | data | bytes |

## Undelivered (a reply)

On a socket's channel, to the program: a datagram sent from here was not delivered. From 255.255.255.255 port 0, then the status (REFUSED or UNREACHABLE) and where it was going.

| Byte | Field | Type |
|---|---|---|
| 0 | from | u32 |
| 4 | from_port | u16 |
| 6 | status | u8 |
| 7 | to | u32 |
| 11 | to_port | u16 |

## Accept (a reply)

On a listener's channel, from the program: one more connection will be taken. `accept` is always 1 (LISTENER_ACCEPT).

| Byte | Field | Type |
|---|---|---|
| 0 | accept | u8 |

## Connection (a reply)

On a listener's channel, to the program: a connection made, who it is with, and its channel.

| Byte | Field | Type |
|---|---|---|
| 0 | address | u32 |
| 4 | port | u16 |

Handles, in order: connection.

## AcceptMany (a reply)

On a ringed listener's channel, from the program (net-fast-4): `count` more connections will be taken (1 to ACCEPT_AHEAD_MAX). `accept` is always 1 (LISTENER_ACCEPT).

| Byte | Field | Type |
|---|---|---|
| 0 | accept | u8 |
| 1 | count | u8 |

## ConnectionRinged (a reply)

On a ringed listener's channel, to the program (net-fast-4): as Connection, with the connection's rings.

| Byte | Field | Type |
|---|---|---|
| 0 | address | u32 |
| 4 | port | u16 |

Handles, in order: connection, rings.

## ConnectionRinged6 (a reply)

On a ringed IPv6 listener's channel, to the program: as Connection6, with the connection's rings.

| Byte | Field | Type |
|---|---|---|
| 0 | address_first | u64 |
| 8 | address_last | u64 |
| 16 | port | u16 |

Handles, in order: connection, rings.

## StreamData (a reply)

On a connection's channel, both ways: the next bytes of the stream. `what` is always 1 (STREAM_DATA); STREAM_DATA_MAX bytes at most.

| Byte | Field | Type |
|---|---|---|
| 0 | what | u8 |
| 1 | data | bytes |

## StreamEnd (a reply)

On a connection's channel, both ways: no more will come this way. `what` is always 2 (STREAM_END).

| Byte | Field | Type |
|---|---|---|
| 0 | what | u8 |

## StreamFailed (a reply)

On a connection's channel, to the program, and the last there: the connection failed. `what` is always 3 (STREAM_FAILED).

| Byte | Field | Type |
|---|---|---|
| 0 | what | u8 |
| 1 | status | u8 |

## StreamRings (a reply)

On a connection's channel, to the program, the first there if any (K210): the stream's rings, memory of STREAM_RING_MEMORY bytes. Sent again, to a program that answered 2, with grown rings of STREAM_GROWN_MEMORY bytes, before the STREAM_RECORD_MOVED record that says to take them (net-fast-2). `what` is always 4 (STREAM_RINGS).

| Byte | Field | Type |
|---|---|---|
| 0 | what | u8 |

Handles, in order: memory.

## StreamRingsTaken (a reply)

On a connection's channel, from the program, its first (K210): 1 if it took the rings, 2 if it took them and follows grown ones (net-fast-2), 0 if it keeps to messages. `what` is always 4 (STREAM_RINGS).

| Byte | Field | Type |
|---|---|---|
| 0 | what | u8 |
| 1 | taken | u8 |

## StreamReady (a reply)

On a connection's channel, both ways (K210): records in the ring the receiver reads. `what` is always 5 (STREAM_READY).

| Byte | Field | Type |
|---|---|---|
| 0 | what | u8 |

## StreamRoom (a reply)

On a connection's channel, both ways (K210): room in the ring the receiver writes. `what` is always 6 (STREAM_ROOM).

| Byte | Field | Type |
|---|---|---|
| 0 | what | u8 |

## MdnsDatagram (a reply)

On the mDNS socket's channel (MdnsBind), both ways: one datagram. To the program: the interface it came in on, `flags` 1 if it came to the group (0: to this machine alone), the TTL or hop limit it came with, and who sent it (an IPv4 address as ::ffff:a.b.c.d). From the program: the interface to send out of, and where to - the group (224.0.0.251 as ::ffff:224.0.0.251, or ff02::fb) or one machine; `flags` and `hops` 0: it goes with TTL 255 (RFC 6762 11). At most 9000 bytes of data.

| Byte | Field | Type |
|---|---|---|
| 0 | interface | u8 |
| 1 | flags | u8 |
| 2 | hops | u8 |
| 3 | address_first | u64 |
| 11 | address_last | u64 |
| 19 | port | u16 |
| 21 | data | bytes |

