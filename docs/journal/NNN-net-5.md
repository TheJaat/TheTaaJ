# The link noticed, a web server for more than one at a time, and a routing table

*Journal entry #NNN · K32, K38 and K57, in one branch (`net-5`), stacked on `memory-8`. Written on TheJat-WSL/ci, the night of 2026-12-02 (the user asleep: built the recommended way). They were in MaK-WSL's first list; the network lane is TheJat-WSL/ci's now.*

## Why

- **K32.** Pulling the cable out changed nothing anyone could see: the network service sent into nothing, and when the cable went back in - perhaps into another network - it kept an address that might be no one's there.
- **K38.** httpd served one connection at a time, one request each. A client that was slow held up every other, and a browser opened a new connection for every file of a page.
- **K57.** A machine had one card and one network. One with two - a home network and a lab's, a router - could use only the first.

## What it is

### K32: the link

- **The network service looks at each card's link once a second** (the card protocol's INFO), and says what it sees:

```
[net] the link is down: nothing reaches the network until it is back
[net] the link is back: asking DHCP again
[net] no DHCP server answered: still 10.0.2.15/24
```

- **When it comes back, DHCP is asked again**: the other end may be another network. Without an answer the address stays.
- **The virtio card's driver reads the link from the card each time** it is asked; it used to say what it read at start. e1000 always did.

### K38: httpd

- **Each connection is served by a thread of its own**, up to 8 at once; the next waits in the listener's backlog. A client that stalls holds up nobody else.
- **A connection is kept for request after request** while the client wants (`net::http::Request::keep_alive`): HTTP/1.1's way unless it says `Connection: close`; HTTP/1.0's only with `Connection: keep-alive`. The answer says which (`Connection: keep-alive` or `close`).
- **It ends** after 5 s of quiet between requests, at 100 requests, or when the client goes. Bytes after one request - the next one, already sent - are kept for it.
- A refused POST closes the connection: its body is not read, and where the next request would begin is not known.

```
httpd: 10.0.2.2 "GET /" 200 1974 bytes
httpd: 10.0.2.2 "GET /style.css" 200 1374 bytes
httpd: 10.0.2.2: 2 requests on one connection
```

### K57: a routing table

- **The stack has interfaces** (`net::stack`): a card each, with its own address, network and router. The first is what `config` and `set_config` have always meant; `add_interface`, `set_interface`, `interfaces`.
- **Where a packet goes is the longest of the routes that take it:**
  - those set (`set_routes`: a network, and a router on one interface's network, or none for a network the card is on);
  - each interface's own network;
  - a default by way of each interface's router.

  Between two as long, a route set wins over a network, a network over a default, a first interface over a later one.
- **ARP, and the packets held while it asks, are per interface**: the same address on two networks is two machines.
- **A packet comes from the address of the card it leaves by.** Each card answers ARP for its own address only.
- **The `Wire` the stack sends on** has `send_on(interface, frame)`; a wire with one card sends everything on it, so nothing that had one card changed.
- **`send_udp_on`** sends out of one card whatever the routes say: DHCP, which asks each card's network for that card's address.
- **init drives a second card** (`card2.service`, the fact `card2`, the name "nic.2"), virtio's or Intel's, as for the first. The devices table takes two cards.
- **The network service** asks the second card's network for an address, and serves both cards' frames:

```
[net] this machine is 10.0.2.15/24 on card 52:54:00:12:34:56, with its router at 10.0.2.2
[net] and 192.168.7.15/24 on a second card 52:54:00:12:34:57, with its router at 192.168.7.2
```

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K32: how the link is learned | Asked of the card each second | The driver telling the service: a new message in the card protocol for one bit a second |
| K32: when it comes back | DHCP asked again, the address kept without an answer | Dropping the address at once: a cable put back into the same network would lose every connection |
| K38: several at once | A thread a connection, 8 | One thread, connections taken in turns: every read would have to be one that cannot wait |
| K38: a connection's end | 5 s quiet, 100 requests, the client's word | Kept for ever: one client could hold all eight threads |
| K57: one stack or one per card | One stack, interfaces in it | A stack per card: a socket would belong to a card, and a reply would go out of whichever card its socket happened to be on |
| K57: which route | The longest match, then set, network, default | The first that fits: a default before a network would send a neighbour's packets to a router |
| K57: the second card's service name | Its file's, "card2" | Its program's, as the first: two virtio cards would both be "nic" |

## Bugs met

- **The virtio card never said its cable was out:** the driver read the link once, at start, and kept saying that.
- **The routing test's DHCP for the second card**, sent to 255.255.255.255, would have gone out of the first card - everyone is on the first card's network by the route - and from its address: `send_udp_on` sends it out of the card asked, from that card's address.
- **devices' coverage fell under 100%**: with the card's own limit, the other kinds' was no longer tested.

## How I checked it

- **Host:**
  - net: 98 tests, 4 new - each network through its own card, a route set over the default, each card answering for its own address only, a datagram to everyone out of one card; the 94 before unchanged.
  - net::http: a connection kept or not, as the client says.
  - devices: two cards, one of the rest.
  - Coverage: net 97.1%, devices 100%, servicefile 100%.
- **Boot tests:**
  - `net64-test`, `e1000-64-82574l-test`, `e1000-64-82540em-test`: the cable pulled out and put back (QEMU's monitor `set_link`): down, back, DHCP asked, the address kept;
  - `http64-test`, `aarch64-http-test`: 22 connections - two pages on one kept connection, and a page answered at once while another connection stalls;
  - `route64-test`, `aarch64-route-test` (new): two cards on two networks, an address from each one's DHCP server, each router answering a ping through its own card;
  - also boot64, tcp64, ip64, aarch64-net, e1000-64, usb64, kill64, virtio-modern64; unsafe-check, idl-check.

## Not done

- **K209: routes and interfaces from a program**: `netinfo` shows the first interface only, and routes can be set only from inside the service.
- **More than two cards**: the stack takes four, init drives two.
- **AArch64 has no monitor** in its boot script: the cable is pulled out in the PC's tests only.

## What I learned

The stack had one address in nineteen places. Most of the change was deciding, for each one, which address it really meant: the sender's own, the asker's card, or the card a packet leaves by.

## Testing note

Start: `make run64` (one card), or as `route-test.sh` does with two.

| Type | You should see |
|---|---|
| `httpd 8080` | serving; a browser on the host (port 8080 forwarded) loads a page and its files on one connection |
| `ping 192.168.7.2` (two cards) | answers, through the second card |

Automated: `cargo test` in `net/`, `make route64-test`, `make aarch64-route-test`, `make http64-test`, `make net64-test`.
