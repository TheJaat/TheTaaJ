/* The `net` protocol, version 1. The network service (abi::net, user/src/bin/net.rs): what a program asks of the machine's network stack, on "net", "net.ssh" (sshd-k7: what "net" may, and a listener on TCP port 22, for the machine's sshd) or "net.admin". A port below 1024 is net.admin's (Status NOT_ALLOWED otherwise), but for port 22 on "net.ssh". Each request comes with a channel for the answer first among its handles. An address is its four bytes in order, written here as a u32 (u32::from_le_bytes of them). Messages without a byte of their own here travel on a socket's, a listener's or a connection's channel, not the request channel. The service does not serve Version yet.
 * Written by tools/idl from idl/net.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_NET_H
#define TAAJ_PROTOCOL_NET_H

#include <taaj/wire.h>

#define NET_VERSION 1
#define NET_OP_VERSION 0
#define NET_OP_INFO 1
#define NET_OP_PING 2
#define NET_OP_UDP_BIND 3
#define NET_OP_TCP_CONNECT 4
#define NET_OP_TCP_LISTEN 5
#define NET_OP_FILTER_SET 6
#define NET_OP_FILTER_GET 7
#define NET_OP_TIME_SYNC 8
#define NET_OP_LOSS_SET 9
#define NET_OP_PING6 10
#define NET_OP_UDP_BIND6 11
#define NET_OP_TCP_CONNECT6 12
#define NET_OP_TCP_LISTEN6 13
#define NET_OP_TCP_CONNECT_RINGED 24
#define NET_OP_TCP_CONNECT6_RINGED 25
#define NET_OP_TCP_LISTEN_RINGED 26
#define NET_OP_TCP_LISTEN6_RINGED 27
#define NET_OP_TCP_CONNECTOR 28
#define NET_OP_INFO6 14
#define NET_OP_RESTART 15
#define NET_OP_CRASH 23
#define NET_OP_HOSTS 16
#define NET_OP_HOSTS_NAME 17
#define NET_OP_INTERFACES 18
#define NET_OP_ROUTES 19
#define NET_OP_ROUTE_ADD 20
#define NET_OP_ROUTE_REMOVE 21
#define NET_OP_GATEWAY_SET 22
#define NET_OP_ADDRESS_SET 32
#define NET_OP_ADDRESS_CONFIRM 33
#define NET_OP_ADDRESSING 34
#define NET_OP_FIREWALL_SET 40
#define NET_OP_FIREWALL_GET 41
#define NET_OP_FIREWALL_STATUS 42
#define NET_OP_FIREWALL_FLOWS 43
#define NET_OP_KEEP_READY 44
#define NET_OP_MDNS_BIND 30

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Who this machine is, and what the stack has counted: answered Described. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_info_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* An echo request to `to`, with `sequence` sent back, `length` bytes of data (PING_DATA_MAX at most), waiting `wait` ticks (1 to PING_WAIT_MAX): answered Pong, or Status (TIMED_OUT, UNREACHABLE, BAD_REQUEST). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_ping_encode(unsigned char *out, size_t room, uint32_t to, uint16_t sequence, uint16_t length, uint32_t wait)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_u32(out, room, &at, to))
        return 0;
    if (!taaj_put_u16(out, room, &at, sequence))
        return 0;
    if (!taaj_put_u16(out, room, &at, length))
        return 0;
    if (!taaj_put_u32(out, room, &at, wait))
        return 0;
    return at;
}

/* A UDP port (0: any free one); `socket` is from now on the socket, its messages Datagram. Answered Bound, or Status. Handles: answer, socket. Its length, or 0 if it does not fit. */
static inline size_t net_udp_bind_encode(unsigned char *out, size_t room, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* A TCP connection to `port` on `to` (not port 0); `connection` is its channel, its messages Stream ones. Answered Bound (the port here) when it is made, or Status. Handles: answer, connection. Its length, or 0 if it does not fit. */
static inline size_t net_tcp_connect_encode(unsigned char *out, size_t room, uint32_t to, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_u32(out, room, &at, to))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* Listening on `port` (0: any free one); `listener` is its channel (Accept and Connection). Answered Bound, or Status. Handles: answer, listener. Its length, or 0 if it does not fit. */
static inline size_t net_tcp_listen_encode(unsigned char *out, size_t room, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* The packet filter's rules from now on, net.admin's only: `rules` is FilterRule::SIZE (8) bytes each - address (4), prefix (u8), protocol (u8), port (u16) - FILTER_RULES_MAX at most. Answered Status: OK, NOT_ALLOWED, NO_ROOM or BAD_REQUEST. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_filter_set_encode(unsigned char *out, size_t room, const void *rules, size_t rules_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_bytes(out, room, &at, rules, rules_length))
        return 0;
    return at;
}

/* The packet filter's rules: answered Rules. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_filter_get_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    return at;
}

/* net.admin's: the time asked of the SNTP server at `port` on `to`, and the clock set. Answered Time, or Status (TIMED_OUT, NOT_ALLOWED, NO_ROOM, IN_USE). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_time_sync_encode(unsigned char *out, size_t room, uint32_t to, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    if (!taaj_put_u32(out, room, &at, to))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* net.admin's, for tests (K35): from now on, `percent` frames in a hundred dropped on purpose, each way - a lossy network made of a good one. 0: none. Answered Status (OK, BAD_REQUEST above 50, NOT_ALLOWED). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_loss_set_encode(unsigned char *out, size_t room, uint8_t percent)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 9))
        return 0;
    if (!taaj_put_u8(out, room, &at, percent))
        return 0;
    return at;
}

/* IPv6 (K36): an address is sixteen bytes in order, written here as two u64s (u64::from_le_bytes of the first eight and of the last eight). A socket, connection or listener asked for by these speaks IPv6's addresses, and IPv4's as ::ffff:a.b.c.d. As Ping, to an IPv6 address: answered Pong6, or Status. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_ping6_encode(unsigned char *out, size_t room, uint64_t to_first, uint64_t to_last, uint16_t sequence, uint16_t length, uint32_t wait)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 10))
        return 0;
    if (!taaj_put_u64(out, room, &at, to_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, to_last))
        return 0;
    if (!taaj_put_u16(out, room, &at, sequence))
        return 0;
    if (!taaj_put_u16(out, room, &at, length))
        return 0;
    if (!taaj_put_u32(out, room, &at, wait))
        return 0;
    return at;
}

/* As UdpBind; the socket's messages are Datagram6 and Undelivered6. Handles: answer, socket. Its length, or 0 if it does not fit. */
static inline size_t net_udp_bind6_encode(unsigned char *out, size_t room, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 11))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* As TcpConnect, to an address of either kind. Handles: answer, connection. Its length, or 0 if it does not fit. */
static inline size_t net_tcp_connect6_encode(unsigned char *out, size_t room, uint64_t to_first, uint64_t to_last, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 12))
        return 0;
    if (!taaj_put_u64(out, room, &at, to_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, to_last))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* As TcpListen; connections, from machines of either kind, arrive as Connection6. Handles: answer, listener. Its length, or 0 if it does not fit. */
static inline size_t net_tcp_listen6_encode(unsigned char *out, size_t room, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 13))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* As TcpConnect, with fewer hops (net-fast-4): answered BoundRinged when made - the port here, and the connection's rings, memory of STREAM_RING_MEMORY bytes that the program maps and uses at once, following grown rings (as having answered StreamRingsTaken 2); nothing about them comes on `connection`. Answered Bound with no handle when there was no memory for rings (the stream in messages), or Status. Handles: answer, connection. Its length, or 0 if it does not fit. */
static inline size_t net_tcp_connect_ringed_encode(unsigned char *out, size_t room, uint32_t to, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 24))
        return 0;
    if (!taaj_put_u32(out, room, &at, to))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* As TcpConnectRinged, to an address of either kind. Handles: answer, connection. Its length, or 0 if it does not fit. */
static inline size_t net_tcp_connect6_ringed_encode(unsigned char *out, size_t room, uint64_t to_first, uint64_t to_last, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 25))
        return 0;
    if (!taaj_put_u64(out, room, &at, to_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, to_last))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* As TcpListen, but on `listener` the program asks with AcceptMany, and each connection comes as ConnectionRinged (or as Connection, in messages, with no memory for rings). Handles: answer, listener. Its length, or 0 if it does not fit. */
static inline size_t net_tcp_listen_ringed_encode(unsigned char *out, size_t room, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 26))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* As TcpListenRinged, the connections as ConnectionRinged6 (or Connection6). Handles: answer, listener. Its length, or 0 if it does not fit. */
static inline size_t net_tcp_listen6_ringed_encode(unsigned char *out, size_t room, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 27))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* A channel straight to one of the service's shards' threads (net-fast-4): TcpConnectRinged and TcpConnect6Ringed sent there are served by it, answered as on "net". Answered Connector, or Status. A service before it answers BAD_REQUEST. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_tcp_connector_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 28))
        return 0;
    return at;
}

/* IPv6's side of Info: answered Described6. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_info6_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 14))
        return 0;
    return at;
}

/* net.admin's, a test (K59): answered Status OK, then the service ends and init starts it again; its sockets and listeners are taken back. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_restart_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 15))
        return 0;
    return at;
}

/* net.admin's, a test (K148, crash-count-1): the service dies serving it, unanswered; refused (Status BAD_REQUEST) after it has twice. Answered Status NOT_ALLOWED on "net". Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_crash_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 23))
        return 0;
    return at;
}

/* The addresses /etc/hosts gives `name` (hosts-1), as the service reads it: for programs given the network and not the files. Answered HostsFound (none if the file does not name it), or Status. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_hosts_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 16))
        return 0;
    if (!taaj_put_bytes(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* The name /etc/hosts gives `address` (dns6-1), an IPv4 one as ::ffff:a.b.c.d: the first name on the first line with it. Answered HostsNamed (no name if none), or Status. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_hosts_name_encode(unsigned char *out, size_t room, uint64_t address_first, uint64_t address_last)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 17))
        return 0;
    if (!taaj_put_u64(out, room, &at, address_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, address_last))
        return 0;
    return at;
}

/* The machine's interfaces (K209): answered InterfacesDescribed. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_interfaces_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 18))
        return 0;
    return at;
}

/* The routing table (K209), in the order a lookup prefers its lines: answered RoutesDescribed. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_routes_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 19))
        return 0;
    return at;
}

/* net.admin's (K209): a route to `network`/`prefix` out of interface `interface`, by way of the router `via` (0: straight to the machine), in place of one set for the same network and prefix. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, bits past the prefix, or a router that is not a neighbour on that interface's network), NO_ROOM. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_route_add_encode(unsigned char *out, size_t room, uint32_t network, uint8_t prefix, uint32_t via, uint8_t interface)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 20))
        return 0;
    if (!taaj_put_u32(out, room, &at, network))
        return 0;
    if (!taaj_put_u8(out, room, &at, prefix))
        return 0;
    if (!taaj_put_u32(out, room, &at, via))
        return 0;
    if (!taaj_put_u8(out, room, &at, interface))
        return 0;
    return at;
}

/* net.admin's (K209): the route set for `network`/`prefix` taken away. Answered Status: OK, NOT_ALLOWED, NO_SUCH_ROUTE. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_route_remove_encode(unsigned char *out, size_t room, uint32_t network, uint8_t prefix)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 21))
        return 0;
    if (!taaj_put_u32(out, room, &at, network))
        return 0;
    if (!taaj_put_u8(out, room, &at, prefix))
        return 0;
    return at;
}

/* net.admin's (K209): interface `interface`'s router from now on, the default by way of it; 0: none. An admin's choice, kept over each new lease's; 255.255.255.255 (GATEWAY_FROM_DHCP) lets it go, for the lease's again. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, or not a neighbour there). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_gateway_set_encode(unsigned char *out, size_t room, uint8_t interface, uint32_t gateway)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 22))
        return 0;
    if (!taaj_put_u8(out, room, &at, interface))
        return 0;
    if (!taaj_put_u32(out, room, &at, gateway))
        return 0;
    return at;
}

/* net.admin's (settings-net-1): interface `interface`'s IPv4 from now on - set by hand (`mode` 1: `address`/`prefix`, the router `gateway` and the name server `dns`, 0.0.0.0 for none; the prefix 1 to 30, checked as net::addressing::Manual::check does) or DHCP's again (`mode` 0, the rest ignored: DHCP asked). A set address is kept over the link's coming back and a Wi-Fi network's joining: DHCP is not asked for it. With `trial` 1 to TRIAL_MAX_SECONDS (300), what was there before is put back by the service itself when the trial ends unless AddressConfirm keeps it - so a setting that cuts the machine off its network comes undone whoever asked; 0: for good at once. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, a setting no machine can have, a trial too long), IN_USE (a trial is running on it). Not kept across a restart of the service or a boot. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_address_set_encode(unsigned char *out, size_t room, uint8_t interface, uint8_t mode, uint32_t address, uint8_t prefix, uint32_t gateway, uint32_t dns, uint16_t trial)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 32))
        return 0;
    if (!taaj_put_u8(out, room, &at, interface))
        return 0;
    if (!taaj_put_u8(out, room, &at, mode))
        return 0;
    if (!taaj_put_u32(out, room, &at, address))
        return 0;
    if (!taaj_put_u8(out, room, &at, prefix))
        return 0;
    if (!taaj_put_u32(out, room, &at, gateway))
        return 0;
    if (!taaj_put_u32(out, room, &at, dns))
        return 0;
    if (!taaj_put_u16(out, room, &at, trial))
        return 0;
    return at;
}

/* net.admin's (settings-net-1): the trial on interface `interface` kept (`keep` 1) or undone now (0). Undone, what was there is put back whole: a `route default` set on the interface while the trial ran goes with it. Answered Status: OK, NOT_ALLOWED, BAD_REQUEST (no such interface, `keep` not 0 or 1), TIMED_OUT (no trial is running: it ran out and what was there before is back, or there never was one). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_address_confirm_encode(unsigned char *out, size_t room, uint8_t interface, uint8_t keep)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 33))
        return 0;
    if (!taaj_put_u8(out, room, &at, interface))
        return 0;
    if (!taaj_put_u8(out, room, &at, keep))
        return 0;
    return at;
}

/* How each interface has its address (settings-net-1): answered AddressingDescribed. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_addressing_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 34))
        return 0;
    return at;
}

/* The stateful firewall (K305, docs/design/firewall.md). net.admin's: the rules and policy from now on - `policy` is the listener policy (0 closed, 1 admin, 2 all; bit 7: log the policy's drops), `rules` FIREWALL_RULE_SIZE (56) bytes each, FIREWALL_RULES_MAX (64) at most. Answered Status: OK, NOT_ALLOWED, NO_ROOM or BAD_REQUEST. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_firewall_set_encode(unsigned char *out, size_t room, uint8_t policy, const void *rules, size_t rules_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 40))
        return 0;
    if (!taaj_put_u8(out, room, &at, policy))
        return 0;
    if (!taaj_put_bytes(out, room, &at, rules, rules_length))
        return 0;
    return at;
}

/* The firewall's rules in force: answered FirewallRules. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_firewall_get_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 41))
        return 0;
    return at;
}

/* The firewall's counts: answered FirewallCounts. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_firewall_status_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 42))
        return 0;
    return at;
}

/* net.admin's: the firewall's flows from place `from` of its table: answered FirewallFlowList, or Status NOT_ALLOWED. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_firewall_flows_encode(unsigned char *out, size_t room, uint32_t from)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 43))
        return 0;
    if (!taaj_put_u32(out, room, &at, from))
        return 0;
    return at;
}

/* Whether /etc/network, the interfaces kept across a boot (net-keep-1, docs/design/net-keep.md), has been read: net.admin's; a program keeping an interface's setting asks first. Answered Status: OK; TIMED_OUT while it has not been read (the service tries once more, briefly); UNREACHABLE once it was given up on (read again only when the network service starts again); NOT_ALLOWED on "net". Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t net_keep_ready_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 44))
        return 0;
    return at;
}

/* On "net.mdns" only (mdns-1, docs/design/mdns.md): the Multicast DNS socket - UDP port 5353 on every interface, the groups 224.0.0.251 and ff02::fb taken while it is bound; `socket` is from now on its channel, its messages MdnsDatagram both ways. One at a time. Answered Status: OK, IN_USE, NO_ROOM, NOT_ALLOWED (on another channel). Numbers 24 to 29, 32 to 34 and 35 to 44 are other branches' (net-fast-4/5, settings-net-1; firewall-1's 40 to 43 and net-keep-1's 44, 35 to 39 left for branches in flight): a further request takes 45 or above (mak-hand-1). Handles: answer, socket. Its length, or 0 if it does not fit. */
static inline size_t net_mdns_bind_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 30))
        return 0;
    return at;
}

/* What a request that fails is answered, and FilterSet: just the status (0 OK, 1 BAD_REQUEST ... 10 NOT_ALLOWED, 11 NO_SUCH_ROUTE). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_status_encode(unsigned char *out, size_t room, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

/* What UdpBind, TcpListen and TcpConnect are answered: OK and the port here. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_bound_encode(unsigned char *out, size_t room, uint8_t status, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* What TcpConnectRinged is answered (net-fast-4): OK, the port here, and the connection's rings. Handles: rings. Its length, or 0 if it does not fit. */
static inline size_t net_bound_ringed_encode(unsigned char *out, size_t room, uint8_t status, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* What TcpConnector is answered: OK and the channel to a shard's thread. Handles: connector. Its length, or 0 if it does not fit. */
static inline size_t net_connector_encode(unsigned char *out, size_t room, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

/* What Info is answered: OK, then abi::net::Info's bytes. The card's address is six bytes: its first four as `mac_first`, its last two as `mac_last`. Then the counters, in abi::net's order (COUNTERS of them), and the name server DHCP named. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_described_encode(unsigned char *out, size_t room, uint8_t status, uint32_t mac_first, uint16_t mac_last, uint32_t address, uint8_t prefix, uint32_t gateway, uint64_t frames_in, uint64_t frames_out, uint64_t arp_answered, uint64_t echoes_answered, uint64_t datagrams_in, uint64_t bad, uint64_t not_for_us, uint64_t unsupported, uint64_t undelivered, uint64_t no_such_port, uint64_t not_taken, uint64_t segments_in, uint64_t segments_again, uint64_t segments_refused, uint64_t reassembled, uint64_t pieces_dropped, uint64_t icmp_errors, uint64_t filtered, uint32_t dns)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u32(out, room, &at, mac_first))
        return 0;
    if (!taaj_put_u16(out, room, &at, mac_last))
        return 0;
    if (!taaj_put_u32(out, room, &at, address))
        return 0;
    if (!taaj_put_u8(out, room, &at, prefix))
        return 0;
    if (!taaj_put_u32(out, room, &at, gateway))
        return 0;
    if (!taaj_put_u64(out, room, &at, frames_in))
        return 0;
    if (!taaj_put_u64(out, room, &at, frames_out))
        return 0;
    if (!taaj_put_u64(out, room, &at, arp_answered))
        return 0;
    if (!taaj_put_u64(out, room, &at, echoes_answered))
        return 0;
    if (!taaj_put_u64(out, room, &at, datagrams_in))
        return 0;
    if (!taaj_put_u64(out, room, &at, bad))
        return 0;
    if (!taaj_put_u64(out, room, &at, not_for_us))
        return 0;
    if (!taaj_put_u64(out, room, &at, unsupported))
        return 0;
    if (!taaj_put_u64(out, room, &at, undelivered))
        return 0;
    if (!taaj_put_u64(out, room, &at, no_such_port))
        return 0;
    if (!taaj_put_u64(out, room, &at, not_taken))
        return 0;
    if (!taaj_put_u64(out, room, &at, segments_in))
        return 0;
    if (!taaj_put_u64(out, room, &at, segments_again))
        return 0;
    if (!taaj_put_u64(out, room, &at, segments_refused))
        return 0;
    if (!taaj_put_u64(out, room, &at, reassembled))
        return 0;
    if (!taaj_put_u64(out, room, &at, pieces_dropped))
        return 0;
    if (!taaj_put_u64(out, room, &at, icmp_errors))
        return 0;
    if (!taaj_put_u64(out, room, &at, filtered))
        return 0;
    if (!taaj_put_u32(out, room, &at, dns))
        return 0;
    return at;
}

/* What Ping6 is answered: OK, who answered and the hop limit its packet came with. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_pong6_encode(unsigned char *out, size_t room, uint8_t status, uint64_t from_first, uint64_t from_last, uint8_t hop_limit)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u64(out, room, &at, from_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, from_last))
        return 0;
    if (!taaj_put_u8(out, room, &at, hop_limit))
        return 0;
    return at;
}

/* What Info6 is answered: OK, the router and the name server a router named (all zeros: none), then the addresses, abi::net::INFO6_ADDRESS (18) bytes each - the address (16), its prefix's length, its state (abi::net::ADDRESS_*). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_described6_encode(unsigned char *out, size_t room, uint8_t status, uint64_t router_first, uint64_t router_last, uint64_t dns_first, uint64_t dns_last, const void *addresses, size_t addresses_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u64(out, room, &at, router_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, router_last))
        return 0;
    if (!taaj_put_u64(out, room, &at, dns_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, dns_last))
        return 0;
    if (!taaj_put_bytes(out, room, &at, addresses, addresses_length))
        return 0;
    return at;
}

/* Hosts's answer: each address 16 bytes, an IPv4 one as ::ffff:a.b.c.d; HOSTS_ADDRESSES_MAX at most. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_hosts_found_encode(unsigned char *out, size_t room, uint8_t status, const void *addresses, size_t addresses_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, addresses, addresses_length))
        return 0;
    return at;
}

/* HostsName's answer: the name, as text; empty if the file has none for the address. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_hosts_named_encode(unsigned char *out, size_t room, uint8_t status, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* What Interfaces is answered: OK, then abi::net::Interface::SIZE (34) bytes each - the card's address (6), the IPv4 address (4), its prefix's length, the router (4), the MTU (u16), 1 if the link is up, and the frames in and out (u64 each), counted by the service. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_interfaces_described_encode(unsigned char *out, size_t room, uint8_t status, const void *interfaces, size_t interfaces_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, interfaces, interfaces_length))
        return 0;
    return at;
}

/* What Addressing is answered: OK, then abi::net::Addressing::SIZE (16) bytes each, in Interfaces' order - the mode (0 DHCP, 1 by hand), the card (0 one found at start, 1 a USB adapter, 2 the Wi-Fi station, 3 the WireGuard tunnel), the seconds left of a trial (u16, 0 none), the name server (4: set by hand, or the lease's), and the last lease's server (4) and length in seconds (u32) - the lease's two all zeros when set by hand or none was had. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_addressing_described_encode(unsigned char *out, size_t room, uint8_t status, const void *interfaces, size_t interfaces_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, interfaces, interfaces_length))
        return 0;
    return at;
}

/* What Routes is answered: OK, then abi::net::Route::SIZE (12) bytes each - the network (4), its prefix's length, the router (4, 0 for none), the interface, the kind (abi::net::ROUTE_DEFAULT, ROUTE_NETWORK or ROUTE_SET), and where it came from (ORIGIN_LINK, ORIGIN_DHCP, or ORIGIN_ADMIN: kept over each new lease). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_routes_described_encode(unsigned char *out, size_t room, uint8_t status, const void *routes, size_t routes_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, routes, routes_length))
        return 0;
    return at;
}

/* On an IPv6 socket's channel, both ways: one datagram, as Datagram. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_datagram6_encode(unsigned char *out, size_t room, uint64_t address_first, uint64_t address_last, uint16_t port, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u64(out, room, &at, address_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, address_last))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* On an IPv6 socket's channel, as Undelivered: from ffff:...:ffff port 0. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_undelivered6_encode(unsigned char *out, size_t room, uint64_t from_first, uint64_t from_last, uint16_t from_port, uint8_t status, uint64_t to_first, uint64_t to_last, uint16_t to_port)
{
    size_t at = 0;
    if (!taaj_put_u64(out, room, &at, from_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, from_last))
        return 0;
    if (!taaj_put_u16(out, room, &at, from_port))
        return 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u64(out, room, &at, to_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, to_last))
        return 0;
    if (!taaj_put_u16(out, room, &at, to_port))
        return 0;
    return at;
}

/* On an IPv6 listener's channel, to the program: as Connection. Handles: connection. Its length, or 0 if it does not fit. */
static inline size_t net_connection6_encode(unsigned char *out, size_t room, uint64_t address_first, uint64_t address_last, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u64(out, room, &at, address_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, address_last))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* What Ping is answered: OK, who answered and the time to live its packet came with. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_pong_encode(unsigned char *out, size_t room, uint8_t status, uint32_t from, uint8_t ttl)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u32(out, room, &at, from))
        return 0;
    if (!taaj_put_u8(out, room, &at, ttl))
        return 0;
    return at;
}

/* What FilterGet is answered: OK and the rules, 8 bytes each as in FilterSet. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_rules_encode(unsigned char *out, size_t room, uint8_t status, const void *rules, size_t rules_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, rules, rules_length))
        return 0;
    return at;
}

/* What FirewallGet is answered: OK, the policy, how many rules, the rules (56 bytes each), then each rule's count (u64 each). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_firewall_rules_encode(unsigned char *out, size_t room, uint8_t status, uint8_t policy, uint8_t count, const void *rules, size_t rules_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u8(out, room, &at, policy))
        return 0;
    if (!taaj_put_u8(out, room, &at, count))
        return 0;
    if (!taaj_put_bytes(out, room, &at, rules, rules_length))
        return 0;
    return at;
}

/* What FirewallStatus is answered: OK and FIREWALL_COUNTS (11) counts, u64 each. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_firewall_counts_encode(unsigned char *out, size_t room, uint8_t status, const void *counts, size_t counts_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, counts, counts_length))
        return 0;
    return at;
}

/* What FirewallFlows is answered: OK, the place to ask from next (0: no more), and the flows (56 bytes each). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_firewall_flow_list_encode(unsigned char *out, size_t room, uint8_t status, uint32_t next, const void *flows, size_t flows_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u32(out, room, &at, next))
        return 0;
    if (!taaj_put_bytes(out, room, &at, flows, flows_length))
        return 0;
    return at;
}

/* What TimeSync is answered: OK (or NOT_ALLOWED if the clock could not be set), the time now (ns since 1970), how far the clock moved (ns), and the server's stratum. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_time_encode(unsigned char *out, size_t room, uint8_t status, uint64_t now, int64_t moved, uint8_t stratum)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u64(out, room, &at, now))
        return 0;
    if (!taaj_put_i64(out, room, &at, moved))
        return 0;
    if (!taaj_put_u8(out, room, &at, stratum))
        return 0;
    return at;
}

/* On a socket's channel, both ways: one datagram. From the program, where it goes; from the service, where it came from (DATAGRAM_MAX bytes of data at most). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_datagram_encode(unsigned char *out, size_t room, uint32_t address, uint16_t port, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, address))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* On a socket's channel, to the program: a datagram sent from here was not delivered. From 255.255.255.255 port 0, then the status (REFUSED or UNREACHABLE) and where it was going. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_undelivered_encode(unsigned char *out, size_t room, uint32_t from, uint16_t from_port, uint8_t status, uint32_t to, uint16_t to_port)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, from))
        return 0;
    if (!taaj_put_u16(out, room, &at, from_port))
        return 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u32(out, room, &at, to))
        return 0;
    if (!taaj_put_u16(out, room, &at, to_port))
        return 0;
    return at;
}

/* On a listener's channel, from the program: one more connection will be taken. `accept` is always 1 (LISTENER_ACCEPT). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_accept_encode(unsigned char *out, size_t room, uint8_t accept)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, accept))
        return 0;
    return at;
}

/* On a listener's channel, to the program: a connection made, who it is with, and its channel. Handles: connection. Its length, or 0 if it does not fit. */
static inline size_t net_connection_encode(unsigned char *out, size_t room, uint32_t address, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, address))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* On a ringed listener's channel, from the program (net-fast-4): `count` more connections will be taken (1 to ACCEPT_AHEAD_MAX). `accept` is always 1 (LISTENER_ACCEPT). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_accept_many_encode(unsigned char *out, size_t room, uint8_t accept, uint8_t count)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, accept))
        return 0;
    if (!taaj_put_u8(out, room, &at, count))
        return 0;
    return at;
}

/* On a ringed listener's channel, to the program (net-fast-4): as Connection, with the connection's rings. Handles: connection, rings. Its length, or 0 if it does not fit. */
static inline size_t net_connection_ringed_encode(unsigned char *out, size_t room, uint32_t address, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, address))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* On a ringed IPv6 listener's channel, to the program: as Connection6, with the connection's rings. Handles: connection, rings. Its length, or 0 if it does not fit. */
static inline size_t net_connection_ringed6_encode(unsigned char *out, size_t room, uint64_t address_first, uint64_t address_last, uint16_t port)
{
    size_t at = 0;
    if (!taaj_put_u64(out, room, &at, address_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, address_last))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    return at;
}

/* On a connection's channel, both ways: the next bytes of the stream. `what` is always 1 (STREAM_DATA); STREAM_DATA_MAX bytes at most. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_stream_data_encode(unsigned char *out, size_t room, uint8_t what, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, what))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* On a connection's channel, both ways: no more will come this way. `what` is always 2 (STREAM_END). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_stream_end_encode(unsigned char *out, size_t room, uint8_t what)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, what))
        return 0;
    return at;
}

/* On a connection's channel, to the program, and the last there: the connection failed. `what` is always 3 (STREAM_FAILED). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_stream_failed_encode(unsigned char *out, size_t room, uint8_t what, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, what))
        return 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

/* On a connection's channel, to the program, the first there if any (K210): the stream's rings, memory of STREAM_RING_MEMORY bytes. Sent again, to a program that answered 2, with grown rings of STREAM_GROWN_MEMORY bytes, before the STREAM_RECORD_MOVED record that says to take them (net-fast-2). `what` is always 4 (STREAM_RINGS). Handles: memory. Its length, or 0 if it does not fit. */
static inline size_t net_stream_rings_encode(unsigned char *out, size_t room, uint8_t what)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, what))
        return 0;
    return at;
}

/* On a connection's channel, from the program, its first (K210): 1 if it took the rings, 2 if it took them and follows grown ones (net-fast-2), 0 if it keeps to messages. `what` is always 4 (STREAM_RINGS). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_stream_rings_taken_encode(unsigned char *out, size_t room, uint8_t what, uint8_t taken)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, what))
        return 0;
    if (!taaj_put_u8(out, room, &at, taken))
        return 0;
    return at;
}

/* On a connection's channel, both ways (K210): records in the ring the receiver reads. `what` is always 5 (STREAM_READY). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_stream_ready_encode(unsigned char *out, size_t room, uint8_t what)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, what))
        return 0;
    return at;
}

/* On a connection's channel, both ways (K210): room in the ring the receiver writes. `what` is always 6 (STREAM_ROOM). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_stream_room_encode(unsigned char *out, size_t room, uint8_t what)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, what))
        return 0;
    return at;
}

/* On the mDNS socket's channel (MdnsBind), both ways: one datagram. To the program: the interface it came in on, `flags` 1 if it came to the group (0: to this machine alone), the TTL or hop limit it came with, and who sent it (an IPv4 address as ::ffff:a.b.c.d). From the program: the interface to send out of, and where to - the group (224.0.0.251 as ::ffff:224.0.0.251, or ff02::fb) or one machine; `flags` and `hops` 0: it goes with TTL 255 (RFC 6762 11). At most 9000 bytes of data. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t net_mdns_datagram_encode(unsigned char *out, size_t room, uint8_t interface, uint8_t flags, uint8_t hops, uint64_t address_first, uint64_t address_last, uint16_t port, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, interface))
        return 0;
    if (!taaj_put_u8(out, room, &at, flags))
        return 0;
    if (!taaj_put_u8(out, room, &at, hops))
        return 0;
    if (!taaj_put_u64(out, room, &at, address_first))
        return 0;
    if (!taaj_put_u64(out, room, &at, address_last))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

#endif
