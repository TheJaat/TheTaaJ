# IPv6's addresses, names of addresses, and DNS over TCP (dns6-1)

*Journal entry #NNN · dns6-1, written on TheJat-WSL, 2026-12-10, in the `network` lane; stacked on hosts-1, whose "Not done" it closes: AAAA questions, reverse lookups, `gethostbyname`. getnameinfo's numbers are git-1's (see Design decisions: how the two meet).*

## Why

A name server was asked for IPv4 addresses only: with AF_INET6 a name had no address unless `/etc/hosts` gave one, and AF_UNSPEC never saw IPv6. An address had no name at all - libc had no `getnameinfo` with names, and no `gethostbyname` or `gethostbyaddr`, which older programs (and many ports) still call. And an answer that did not fit in UDP's 512 bytes was simply not one.

## What it is

- **`net::dns`** asks for any type - A, AAAA, PTR (`query_for`) - and reads the answer of each (`addresses`, `pointer`), following a chain of aliases (CNAME) in any order, classless delegation's CNAME before a PTR (RFC 2317) included. `reverse_name` makes the PTR name: the address's bytes backwards under `in-addr.arpa`, its nibbles backwards under `ip6.arpa`. An answer cut short (TC) is `Failure::Truncated`. Nothing in an answer is trusted: the question must be the one asked (id, name, type, class); every length and pointer is checked against the message; pointers point only back, so a loop of them ends; a name is at most 255 bytes; a PTR's name must fill its record.
- **`taaj::net`**: `Net::resolve_family(name, server, V4 | V6 | Both)`; `Net::resolve` is its V4. Each question goes over UDP as before, and once more over TCP when the answer was cut short (its length in two bytes before it, RFC 7766; at most 16 KiB read). For Both, both questions, IPv6's answer first only if `prefers_ipv6` (below). `Net::name_of(address)`: `/etc/hosts` (the network service's new HOSTS_NAME), `localhost` for a loopback address, then PTR. `taaj::net::address_name` does the same for a program with no network service, from the file alone.
- **The network service** answers **HOSTS_NAME** (`abi::net` 17, `idl/net.idl`'s `HostsName` and `HostsNamed`, `abi.lock` appended): the first name on the first line of `/etc/hosts` with the address, read as HOSTS reads the file.
- **libc**: `getaddrinfo` asks A for AF_INET, AAAA for AF_INET6, both for AF_UNSPEC. `getnameinfo` (`libc/c/inet.c`) asks `__taaj_name_of` (`libc/src/netdb.rs`) for a name unless NI_NUMERICHOST; with none it gives the numbers, unless NI_NAMEREQD (EAI_NONAME, or EAI_AGAIN/EAI_FAIL if no name server could say); a name that does not fit is EAI_OVERFLOW. **`gethostbyname`** and **`gethostbyaddr`**: IPv4, as POSIX has them, the answer in static storage overwritten by the next call, `h_errno` (HOST_NOT_FOUND, TRY_AGAIN, NO_RECOVERY, NO_DATA). `gai_strerror` knows EAI_OVERFLOW.
- **`cnet`**: `addrs NAME 4|6|any SERVER`, `name ADDRESS SERVER`, `host NAME SERVER`, `hostaddr ADDRESS SERVER`.
- **The test's name server** (`dns-host.py`) answers AAAA, two aliases in a row, a name with IPv6's address only, PTR both ways, and a name whose answer does not fit in UDP - cut short there, whole over TCP on the same port.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| AF_UNSPEC's order | IPv6 first only if this machine has an IPv6 router and a ready address beyond its own wire (RFC 6724's simplest rule, as glibc's AI_ADDRCONFIG) | IPv6 always first (RFC 6724's default table): a machine with link-local IPv6 alone would try first what it cannot reach; IPv4 always first: wrong once IPv6 is real. On QEMU's network the machine has both, so IPv6 comes first - the boot test prints the order |
| One family's failure | A name with addresses of one family only has those; no such name ends both questions at once | Failing the lookup if either failed |
| A truncated answer | Asked again over TCP, once, 16 KiB read at most | Taking the cut answer's records: a server may leave records out, and RFC 7766 says ask over TCP |
| The PTR question | From the program, over its own UDP socket, as names are | In the network service: its loop would wait for a name server, for every program at once. The service answers only what it has - the file (HOSTS_NAME) |
| getnameinfo with git-1's | git-1's function (and its netdb.h block, its test, its host name) put here unchanged, in a commit of its own; names added on top: a call to `__taaj_name_of`, and the numbers kept for when there is no name | A Rust getnameinfo: with git-1's C one, two definitions of one symbol, which the merge cannot see and the link refuses. See "How it meets git-1" |
| gethostbyname, gethostbyaddr | Added: thirty lines on the same lookups | Left for later: cheap enough, and ports use them |

**How it meets git-1.** git-1 adds a numbers-only `getnameinfo` to `libc/c/inet.c`, NI_*/EAI_OVERFLOW to `netdb.h`, tests to `inet_test.c` and `getnameinfo taaj_getnameinfo` to `libc/c/host_names`. This branch has those, byte for byte (`f37980df`, `b4703c20`), then changes three things: inet.c's host part (a name first), netdb.h's comment over the prototype, and inet_test.c (a stand-in `__taaj_name_of` and the name checks). Merged in either order, the lines both add alike merge as one; where this branch went further, inside what git-1 adds, git will report a conflict - one hunk in inet.c (the host part), one in netdb.h (the comment over getnameinfo) and one in inet_test.c (the stand-in and the name checks). Each is resolved by taking this branch's side, which is git-1's text with the names added; git-1's numbers path is unchanged in it. A conflict-free merge was not possible: names have to be found inside the function git-1 adds.

## Bugs

- **The boot test's patterns ended in `$`, and the serial log's lines end in a carriage return.** Every lookup had worked; the first check failed anyway. The house way, `\s*$`, is used now; all thirteen patterns were checked against that run's log before booting again.
- **Two of my host tests were wrong, not the decoder.** A CNAME target's offset was one byte off (the test's arithmetic), and the over-long name's labels were put where records go, so both cases failed as Malformed for the wrong reason. The long name is now kept in a record's data, as a real message would carry it, and 255 bytes are shown to be read while 319 are refused.
- **A test of the inet test's stand-in expected an overflow from a 300-byte name in a 1025-byte buffer.** Removed: the case was the same as "a name that does not fit", which stays.

## How I checked it

- **Host:** `net`, 137 (6 in `dns`: a recorded answer with a CNAME and an authority record, AAAA through a chain of two aliases given last first, a wrong-length AAAA, an alias of another name, no AAAA, TC, NXDOMAIN, a record's length past the end, more records said than there are, two pointers pointing at each other, a label cut off, a 319-byte name of pointers refused and a 255-byte one read, a question instead of an answer, an answer to another name or type; PTR names both ways, PTR answers, one that does not fill its record, an empty one, classless delegation; `hosts`: `name_of` and loopbacks). Coverage 97.2%. `inet-test` (host, against glibc): 275,633 checks in all - git-1's, and the name checks with a stand-in for `__taaj_name_of` - a name, a name required and found, NI_NUMERICHOST, a name that does not fit, no answer (the numbers; EAI_AGAIN with NI_NAMEREQD), no name (the numbers; EAI_NONAME), IPv6's. `protocols` 41, `abi` 62, idl-check, unsafe-check.
- **`dns-host.py`** tried on the host before any boot: each name, each type, NXDOMAIN, TC over UDP and the 40 addresses over TCP.
- **Boot tests:** tcp64 and aarch64-tcp - `cnet addrs taaj.test 6` fd00::99; `any` both, `fd00::99 10.0.2.99 10.0.2.98` (IPv6 first: QEMU's network gives the machine a router and an address); two aliases; `six.taaj.test` with AF_INET "the name has no address"; `big.taaj.test`'s 40 addresses (over TCP); `cnet name` for 10.0.2.99 and fd00::99 (PTR both ways), 127.0.0.1 (the file's `localhost`), 10.0.2.96 (no such name); gethostbyname and gethostbyaddr. http64, boot64. No helper was left running after the failed run (the EXIT trap).

## Not done

- **NI_NOFQDN** (the name without its domain) changes nothing yet; **NI_NAMEREQD's EAI_AGAIN** is only as good as the name server's silence (two tries of two seconds).
- **AAAA and A are asked one after the other**, not at once: a slow name server costs twice.
- **No cache**: each lookup asks again. The network service could keep answers for their TTL.
- **`gethostbyname2`, `gethostbyname_r`** and the like: not in libc.

## What I learned

Most of a resolver is distrust: most of the answer tests are answers that are not what they claim. And the order of a dual-stack answer is a policy, not a fact - the simplest rule that does no harm is "IPv6 first only when there is a route for it".

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `cnet addrs localhost any 10.0.2.3:53` | `cnet: addrs localhost any: 127.0.0.1 ::1` |
| `cnet name 127.0.0.1 10.0.2.3:53` | `cnet: name 127.0.0.1: localhost` |
| `cnet host localhost 10.0.2.3:53` | `cnet: host localhost: localhost, 127.0.0.1` |
