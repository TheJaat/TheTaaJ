# Random first numbers, IP fragments and ICMP errors, and who may listen where

*Journal entry #NNN · K29, K34 and K56, in one branch (`net-3`), stacked on `net-2`. Written on TheJat-WSL/ci. The `network` lane's wave 2, less K32 and K58.*

## Why

- **K29.** A TCP connection's first sequence number was a small mixing function of its two ends. Its secret was made from the clock, the card's address and the service's process number, all of which anyone on the wire can guess. Whoever can guess the next connection's number can forge segments in it. DHCP's exchange number and DNS's question number were the clock too: an answer forged with the right number is taken.
- **K34.**
  - A datagram was one frame (1472 bytes). A packet that came in pieces was dropped, so a big DNS answer, or anything sent through a link with a smaller MTU, never arrived.
  - Programs were never told what the network answered back: a datagram to a closed port just went unanswered. A TCP connection to a machine that answers "port unreachable" waited for its timeout.
- **K56.**
  - Ports were first come, first served: any program given the network could take port 80 before the web server did.
  - There was no way to keep a machine's packets out.

## What it is

### K29: random first numbers

- **The stack's first number** for a connection is now a BLAKE2s, keyed with a 32-byte secret, of the two addresses and two ports, plus the clock's four-microsecond steps. This is RFC 6528's way. The `net` crate takes BLAKE2s from the `crypto` crate (K176).
- **The secret** is 32 random bytes from the kernel (`taaj::random`), read when the service starts. Without them it falls back to the clock and the card's address, and says so in the log.
- **DHCP's exchange number and DNS's question number** are random too.

### K34: IP fragments

- **Received.** The stack keeps the pieces of up to 4 packets at once, each up to 16 KiB plus a UDP header, for 30 s. Once every piece has come, the whole packet goes back in through the queue looped frames use (K33), as if it had arrived in one frame.
  - Pieces that overlap drop the whole packet. Two different answers for the same bytes is how a firewall is got past (RFC 5722 says so for IPv6).
  - A piece that isn't a multiple of 8 bytes (except the last) is damaged.
  - A packet longer than 16 KiB is dropped.
  - With all 4 places in use, the oldest packet's pieces are let go.
- **Sent.** A UDP datagram too big for one frame goes in pieces of 1480 bytes, all with the same number. It is never sent in pieces to everyone (broadcast), since that is a way to fill every machine's memory.
- **For programs,** a datagram is now up to a message: `abi::net::DATAGRAM_MAX` is 16 KiB less its 6-byte header, up from 1018.
- **The stack holds back 16 frames** while it asks who has an address, up from 4: all the pieces of a big datagram.

### K34: ICMP errors to programs

- **"Unreachable" and "time exceeded"** quote the start of the packet they are about. The stack reads the quote and finds whom it concerns.
  - **A TCP connection being made** ends: "refused" for "no such port" or "no such protocol", else "unreachable". It ends only if the quoted sequence number is one it sent and that hasn't been acknowledged (RFC 5927), so a forger off the path would have to guess it. A connection already made ignores them, as RFC 1122 says, and TCP's own timeouts decide.
  - **A UDP datagram's program is told** through a message on its socket's channel. The message is marked as "from 255.255.255.255:0", which no datagram is: the stack now drops packets from a broadcast or multicast source.
  - **"Too big, do not fragment"** (Path MTU discovery) is not handled: nothing here sends packets that big with "do not fragment".
- **`taaj::net`**: `UdpSocket::arrival_until` returns an `Arrival`, either a datagram or `Undelivered { to, port, status }`. `receive_until` passes errors over.
- **libc**: a *connected* UDP socket's next receive fails with ECONNREFUSED (or EHOSTUNREACH), as on Linux; a socket with no peer is not told.
- **`udpsend`** says the error: `udpsend: 10.0.2.2:4001: nothing is listening on that port there`.
- **`Net::resolve`** gives up at once when the name server's port is closed, instead of waiting out its two tries.

### K56: who may listen where, and a packet filter

- **A second name for the network service, `net.admin`.** init makes it a channel of its own (grants 68 and 69) and registers it. The service answers both channels the same way, except:
  - binding or listening on a port below 1024 (`PORTS_FOR_ALL`) is only allowed through `net.admin`; through `net` it is NOT_ALLOWED, which libc turns into EACCES;
  - the packet filter's rules can only be set through `net.admin`. Anyone can read them.
- **Who gets `net.admin`**: the shell's grant lists decide. `udpecho`, `tcpecho` (port 7), `httpd` (port 80) and `netfilter` are given `net.admin` under the name "net", the way `files.look` is given as "files". Their code is unchanged. `ping`, `netinfo`, `udpsend`, `tcpsend`, `netbench` and `cnet` have `net`.
- **The filter** (`Stack::set_filter`): up to 16 rules, each dropping packets from a network (address and prefix, or anywhere), of a protocol (or any), to a port here (or any). It looks at whole packets only, so pieces are checked once they're put together. What it drops is counted.
- **`netfilter`** lists the rules, adds one (`netfilter drop FROM [tcp|udp|icmp] [PORT]`, FROM an address, ADDRESS/PREFIX, or `any`), or clears them. The rules last until the service restarts.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K29: the hash | BLAKE2s keyed (the `crypto` crate's) | SipHash written here: a second implementation of something the tree has, tested to the standard, already |
| K34: a put-together packet | Queued, and received again as one frame (the looped queue) | Returned from `receive` at once: `Received` borrows from the frame given, and the whole packet is the stack's |
| K34: overlapping pieces | Drop the whole packet | Keep the first copy of each byte (RFC 791 allows either): two answers for the same bytes is an attack, never an accident |
| K34: an error on a UDP socket | A message "from 255.255.255.255:0" | A first byte on every socket message saying what it is: every datagram's format, in libc and every program, would change |
| K34: TCP and ICMP errors | End only a connection being made, and only with a quoted number sent and not acknowledged | Every error ending any connection: anyone could cut connections off with one forged packet |
| K56: telling programs apart | A second name, `net.admin`, given as "net" by the shell's lists | A list of program names in the service: it cannot know who sends a request; the grant is the only identity a program has |
| K56: which ports | Below 1024, as Unix | A table of port and program: the grant already says which programs serve; a table can come with K108's users |
| K56: what the filter matches | Source network, protocol, port here | Rules for what is sent too, or by connection state: more than "keep this machine's packets out" needs now |

## Bugs met

- **`ip-test` counted the deliberate bad piece in the wrong place.** wire-ip sends a 28-byte piece with "more to follow". Before K34 it was "not spoken here"; now it is damaged, since every piece but the last is a multiple of 8. The machine still says nothing back, and the count was updated.
- **A 1200-byte datagram was expected to be dropped** (by `wire-ip.py` and `udp-host.py`), because a program was handed 1018 bytes at most. It is a program's now. Those checks became fragment checks: 1200 and 5000 bytes come back, 17000 do not.
- **QEMU's user network answers a closed host port with "port unreachable"**, which I had not been sure of. So the ICMP error check runs on both of ip-test's boots, not only the hand-made one.
- **With `net.admin`, nothing the shell ran could reach any service.** The shell's namespace became 17 names, and the registry takes 16 at most (`NAMES_MAX`). It dropped the whole namespace, with one line in the log ("no room, or a bad name"), and every program started from the shell found no services. Every network test failed in the same way at once, which pointed away from the network. `NAMES_MAX` was 24 here; main had meanwhile met the same wall with "audio" (K47) and made it SERVICES_MAX, which the merge kept. And `boot64-test`, which lists the shell's names, expects `net.admin` among them.
- **libc's EACCES text was written for files only** ("this program was not given the files"); a port refused now gives EACCES too. It says "this program was not given that (the files, or a port below 1024)", and the three C programs' checks in `boot64-test` that quoted it were changed with it.
- **`tcpecho 7 1`, typed to check a port in use, listened.** Typed late in the test, it found the first tcpecho gone, its five connections served. It is typed just before `cnet serve 7 1` now: the host waits for cnet's refusal before its last connection, so the first tcpecho is still there.
- **The stack's counters test** counted the bad piece as unsupported. It is now damaged, and a packet from 255.255.255.255 is damaged too.

## How I checked it

- **Host: the `net` crate's tests, 86**, 3 of them new:
  - **a big datagram:** 5000 bytes go in four pieces, with the right offsets and "more" flags and one number. Another stack receiving them in a jumbled order puts them back together. One piece twice drops the packet. A missing piece lets the others go after 30 s. 16 KiB works both ways. Never in pieces to everyone. In pieces to this machine itself, and whole again;
  - **ICMP errors:** "port unreachable" and "host unreachable" for a datagram reach its port. One about another machine's packet is not believed. A forged one with the wrong sequence number leaves a connection being made alone, and the real one ends it, refused; "host unreachable" ends it as unreachable;
  - **the filter:** by port, by network and protocol. A filtered ping is not answered. A rule with a port never matches ICMP. Too many rules changes nothing.

  The first-number test now uses the keyed hash.
- **Host: abi's tests, 57**: an error message is not a datagram, and a datagram of 7 bytes is not an error; a filter rule's bytes there and back.
- **`cnet self` (33 checks, 5 new)**: 5000 bytes to itself in one datagram, whole; a datagram to a closed port, and the connected socket's next receive is ECONNREFUSED. The same source passes the same 33 on Linux.
- **ip-test**, both boots:
  - on the hand-made router (`wire-ip.py`, which now puts the machine's pieces together and checks how they are cut):
    - 3000 bytes in three pieces out of order come back in pieces;
    - 17000 bytes do not come back;
    - pieces that overlap are dropped;
    - port 4001's "port unreachable" reaches `udpsend`;
  - on QEMU's network: 1200 and 5000 bytes come back, 17000 do not, and the ICMP error from a closed host port reaches `udpsend`. `netinfo` says `pieces 1 packets put together, 1 dropped; 1 ICMP errors`.
- **tcp-test**:
  - `cnet serve 7` is refused, because cnet has `net`;
  - `tcpecho 7` is refused, because port 7 is taken;
  - `netfilter drop 10.0.2.2 icmp` is listed, and `ping 10.0.2.2` gets no answer;
  - after `netfilter clear` the ping is answered, and `netinfo` counts what was filtered.
- **Boot tests by hand, all passed:**
  - the network's: `ip64-test`, `aarch64-ip-test`, `tcp64-test`, `aarch64-tcp-test`, `e1000-64-test` (with its tcp part), `net64-test`, `aarch64-net-test`, `http64-test`, `aarch64-http-test`, `virtio-modern64-test` and `netbench64-test`;
  - since init's grants changed: `boot64-test`, `aarch64-test`, `smp64-test`, `debug64-test` and `kill64-test`.

  `kill64-test` failed once, in its AHCI boot, while the second tree ran ten others: a line typed did not run in time. Run on its own, it passed. Nothing in it touches the network.
- The full `make test64` is for the night.

## Not done

- **K32 (link state) and K58 (offload)** are this lane's other wave-2 items; K58 is `net-4`'s.
- **Path MTU discovery**: "too big, do not fragment" is passed over.
- **Pieces sent for TCP**: TCP sends segments that fit a frame and needs none.
- **A program with `net` cannot change the filter.** The service refuses it, but no boot test tries, because no program with `net` has a way to ask. The host tests and the service's code are all that check it.
- **The filter's rules are not kept**: they are gone when the service restarts. Rules from a file at boot need the service to read files.
- **Ports for users** (K108): which user may use which port, once there are users.
- **init.rs and shell.rs** are MaK's files (the desktop lane). The user agreed to these small edits: grants 68 and 69, one registered name, one name in the shell's namespace and in the network service's grants; in the shell, a list of `net.admin` programs and two grant lines. MaK's lane adds grants too: by the time this was merged, main had taken 66 for the second disk's driver (K12), so these became 67 and 68.

## What I learned

The grant was the only identity a program has here, and it was enough. The service cannot tell programs apart, but it can tell its two channels apart. Who gets which channel is decided where every other "who may" is decided, so the network needed no new idea of its own. `files.look` had been doing the same for files all along.

Putting pieces together turned out to be the smaller half of K34. Deciding what an error may change, when anyone on the path can send one, took longer than any of the code.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `udpsend 10.0.2.2 9 hello` | `udpsend: 10.0.2.2:9: nothing is listening on that port there` |
| `cnet serve 80 1` | `cnet: port 80: this program was not given that (the files, or a port below 1024)` |
| `netfilter drop 10.0.2.2 icmp` | `netfilter: 1 rules` |
| `ping 10.0.2.2 1` | `no answer from 10.0.2.2: seq=1` |
| `netfilter clear`, then `ping 10.0.2.2 1` | the ping answered |
| `netinfo` | `pieces` and `filtered` lines |

Automated: `make ip64-test`, `make tcp64-test`, `make test64`.
