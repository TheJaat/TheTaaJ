# DHCP, DNS, and the network measured

*Journal entry #NNN · K30, K31 and K53, in one branch (`net-2`), stacked on `net-1`. Written on TheJat-WSL/ci. The `network` lane's wave 1, and K31 from wave 2.*

## Why

- **K30.** The machine's address was fixed: 10.0.2.15, router 10.0.2.2, which is QEMU's own network. On any other network, a real PC's for one, it had no address at all.
- **K31.** A program could reach an address, never a name. A C program had no `getaddrinfo`, so code written for Unix could not even be compiled against libc's headers.
- **K53.** The network had never been measured. The lane's speed items (K54 shared rings, K58 offload) need a number to be measured against, taken before they change anything.

## What it is

### K30: DHCP

- **The network service asks for its address first.**
  - It sends a DISCOVER, up to three times, half a second apart, and a REQUEST for the first offer. The ACK gives the address, the network's size, the router, the name server and the lease.
  - It starts with no address. It takes DHCP's, or the fixed one if no server answers in 1.5 s, and then says which:

    ```
    [net] this machine is 10.0.2.15/24 on card 52:54:00:12:34:56, with its router at 10.0.2.2
    [net] the address is DHCP's, from 10.0.2.2, for 86400 s; the name server is 10.0.2.3
    ```
- **The messages are the `net` crate's** (`net/src/dhcp.rs`): bytes in and out, no sockets, tested on the host. They are BOOTP messages with the broadcast flag: a machine with no address cannot take a reply sent to it.
- **`netinfo` says the name server.** `abi::net::Info` gained `dns`, added at the end.

### K31: DNS and `getaddrinfo`

- **`net/src/dns.rs`**: a query for a name's A records, and the addresses taken from the answer. It follows aliases (CNAME) in any order, and refuses a pointer that points forward or loops.
- **`taaj::net::Net::resolve(name, server)`**: asks over UDP, twice, two seconds each. The server is the one named, else DHCP's, else QEMU's 10.0.2.3.
- **libc** (`netdb.h`, `libc/src/netdb.rs`): `getaddrinfo`, `freeaddrinfo`, `gai_strerror`.
  - An address written as one is itself, and `localhost` is 127.0.0.1. Neither needs the network.
  - The environment's `TAAJ_NAMESERVER` (`ADDRESS` or `ADDRESS:PORT`) names another server.
  - One entry per address, and per socket type unless the hints ask for one. Services by number, or the few names everyone uses (`http`, `https`, `ssh` ...).
  - The errors are Linux's numbers.
- **`cnet resolve NAME [SERVER:PORT]`** prints what `getaddrinfo` found.

### K53: the network benchmark

`netbench HOST SINK SOURCE CLOSE [MIB]` (`user/src/bin/netbench.rs`), against `netbench-host.py` on this host, measures:

- TCP out and in: MIB each way (16 by default);
- connections a second: 200 made and ended;
- a ping's round trip: the median and the worst of 50;
- TCP through loopback (K33): the service and its stack alone, no card.

`make netbench64-test` runs it on the PC with virtio and with e1000e (KVM here), and on AArch64 (emulated, 4 MiB). It checks that each measurement was made, not how fast (entry 105: a benchmark that fails on a slow host is a flaky test).

**The numbers**, on this machine, QEMU's user network (slirp) on the other side:

| | PC, virtio, KVM | PC, e1000e, KVM | PC, 82540EM, KVM | AArch64, virtio, emulated |
|---|---|---|---|---|
| TCP out | 31 MB/s | 20 MB/s | 22 MB/s | 6 MB/s (4 MiB) |
| TCP in | 39 MB/s | 26 MB/s | 26 MB/s | 9 MB/s |
| Connections | 1224 a second | 11 a second (see below) | 49 a second | 630 a second |
| Ping, median / worst | 91 / 385 µs | 90 / 581 µs | 69 / 141 µs | 472 / 1123 µs |
| TCP through loopback | 468 MB/s | 511 MB/s | 421 MB/s | 67 MB/s |

What they say:

- **Loopback is 12 to 20 times the card.** The stack and the service are not what limits TCP to a card: the copies and messages between the service, the card's driver and the card are (K54).
- **The connection rate on the Intel cards is QEMU's, not TheTaaJ's.** A packet capture of the e1000e run (`filter-dump`) shows our SYN leaving on time and slirp's SYN-ACK coming 500 ms later, about once every few connections. Between those gaps a connection takes 0.6 ms. QEMU's main loop seems to notice the host's finished connect only at its half-second timeout when the guest is idle waiting on an Intel card. So compare connection rates on virtio.
- **The numbers move from run to run** by a fifth or so (two runs: TCP out on virtio 31 and 31, connections on e1000e 11 and 18).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K30: where DHCP runs | In the service, before its loop | A program of its own: it would need the network before the network has an address, and to tell the service its answer |
| K30: no server | The fixed address, after 1.5 s | Waiting: the machine on QEMU's socket network (`net-test`) has no server, and must still work |
| K30: renewing the lease | Not yet | The lease QEMU gives is a day; a renewal is a timer in the service's loop, for when a real network needs it |
| K31: where the lookup is | `taaj::net` (Rust), which libc calls | In libc only: Rust programs would need their own |
| K31: which server | `TAAJ_NAMESERVER`, else DHCP's, else QEMU's | `/etc/resolv.conf`: no file of that kind here yet, and an environment variable is simpler to give a test |
| K53: what is checked | That each number was measured | A floor on each: it would fail on a busy host (entry 105) |
| K53: the other side | Python sockets on this host, through slirp | A second machine: two boots for one test, and slirp is what every network test here already uses |

## Bugs met

- **`net-test` failed once the service asked DHCP (K30).** Its network is a socket to `wire.py`, with no server. The service's DISCOVERs fell inside `niccheck`'s window and were counted with the driver's frames, by `niccheck` and by `wire.py`. Now the test waits for the service's address before typing `niccheck`, and `wire.py` leaves DHCP requests out of its count.
- **An abi test missed `Info`'s new field**, and `Lookup` had its derive twice. Both were found by the host tests.
- **AArch64's typer knew no `see~~:`, and took `see:`'s commas as commas** (`serial-type.py`). `netbench-test` typed nothing on AArch64. `net-test`'s new wait never matched and just ran out its ten seconds. It now reads them as `qemu-boot.sh` does (commas are spaces; `see~~:` waits ninety seconds). `debug64-test`, whose `see:` tokens have commas too, still passes.

## How I checked it

- **Host:** the `net` crate's tests, 83, with new ones:
  - DHCP: a DISCOVER's and a REQUEST's bytes; an OFFER, an ACK and a NAK parsed; another exchange's and another card's replies ignored; a mask that is not one, and an option cut short, refused;
  - DNS: a query's bytes; two addresses, an alias, no such name, no address, a server's failure, a pointer loop.

  `dns-host.py`'s answers were checked against the crate's parser over real UDP.
- **`tcp64-test`** has `cnet resolve` against `dns-host.py`, a name server on this host:
  - `taaj.test` gives its two addresses;
  - `alias.taaj.test` gives the same two, through the alias;
  - `nowhere.taaj.test` gives "no such name";
  - `localhost` and `10.0.2.2` need no lookup.

  Its log also shows K30: `the address is DHCP's, from 10.0.2.2`.
- **`netbench64-test`**: every measurement made, on all three machines (the numbers above).
- **Boot tests by hand, all passed:**
  - `net64-test`, `aarch64-net-test` and `e1000-64-test`, with the `niccheck` fix;
  - `tcp64-test` and `aarch64-tcp-test`;
  - `ip64-test` and `aarch64-ip-test`;
  - `http64-test` and `aarch64-http-test`;
  - `debug64-test` and `boot64-test`.
- The full `make test64` is for the night.

## Not done

- **Renewing a DHCP lease**, and DHCP on a link that comes up later (K32, link state).
- **`/etc/resolv.conf` and `/etc/hosts`**; IPv6 (AAAA); a reply bigger than 512 bytes (TCP for DNS); a cache of answers.
- **`gethostbyname`**, the old interface. `getaddrinfo` is the one to use.
- **The connection rate on the Intel cards without slirp's delay**: a socket network, or a tap device, would measure TheTaaJ and not QEMU's main loop.
- **The shell's list of programs given the network** (`user/src/bin/shell.rs`, `NET_PROGRAMS`) gained `netbench`: one word, in the line the network's programs are listed on.

## What I learned

A benchmark's first finding was about the thing measured against, not the thing measured. The e1000e's 11 connections a second looked like a driver bug, and a capture showed it was QEMU's user network waiting half a second. Measuring the bench itself first, before believing a number, is the step to keep.

DHCP had one cost nobody had asked about: every test that counted frames on the wire now saw the machine ask for its address. Anything that runs at boot is in every test's window.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (nothing; in the log) | `[net] the address is DHCP's, from 10.0.2.2, for 86400 s; the name server is 10.0.2.3` |
| `netinfo` | a `dns      10.0.2.3` line |
| `cnet resolve localhost` | `cnet: localhost is 127.0.0.1, port 80` |

Automated: `make tcp64-test` (DHCP and getaddrinfo), `make netbench64-test` (the numbers), `make test64`.
