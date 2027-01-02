# mDNS and DNS-SD, and driverless printing (mdns-1)

*Design note · MaK-WSL, 2027-01-01 (`mdns-1`), for TheJat-WSL's mail 692, item 2 ("the user's words: yes, start WireGuard, mDNS and SMB, let MaK-WSL do it"). The journal entry NNN-mdns-1.md says what was built of it and how it was tested.*

## What is asked

Mail 692, item 2:

- **mDNS** (RFC 6762) and **DNS-SD** (RFC 6763): an `mdnsd` service answering `NAME.local` and our own services, and browsing (printers, other computers, `_ipp._tcp`, `_smb._tcp`, `_ssh._tcp`). Link-local only (TTL 255 checks, no forwarding), conflict handling, rate limits. IPv4 and IPv6 multicast in `net`, adding the multicast receive and join pieces that are missing.
- **Privacy:** announcing is off on networks marked "public" (a Settings switch). Browsing is allowed.
- **Driverless printing:** IPP Everywhere / IPP over HTTP, PWG Raster and PDF output, discovered through `_ipp._tcp`. A `print` command; a print dialog in the toolkit later.
- **Tests:** a boot with a Linux peer running Avahi (resolve both ways, browse); IPP against CUPS's `ippeveprinter`; hostile packets (compression loops, floods).

## What is there today (checked on fab70a843)

- `net` has **no IPv4 multicast** at all: `receive_ip` drops what is not to this machine or a broadcast, `route4` sends 224/4 to the gateway, no group is ever told to the card. **IPv6 multicast** exists for Neighbour Discovery only: `takes6` accepts ff02::1 and the solicited-node groups, `groups6` tells the card their MAC addresses (`Nic::groups`). No IGMP and no MLD report is ever sent.
- A UDP socket's message (`abi::net` Datagram) carries the source and port only: not the destination (group or unicast), not the TTL, not the interface.
- Names are resolved **in each program** (`taaj::net::Net::resolve_family`, used by libc's `getaddrinfo`): `/etc/hosts` (through net's HOSTS), then unicast DNS. `.local` today goes to the unicast name server. `ping` takes addresses only.
- HTTP/1.1's client (the `http` crate: `Request::post`, `Client::exchange`) and its connector with TLS (`user/src/bin/common/connect.rs`, chains checked to `/etc/tls`) exist; `image` decodes PNG and JPEG.
- Nothing of mDNS, DNS-SD, IPP or PWG Raster exists (`git log --all` has none).

## Threat model

- **The local network is the attacker's.** Anyone on the link can send any mDNS packet, forge any source, answer any question, flood. mDNS has no authentication (RFC 6762 §21): an answer for `printer.local` can be a lie, and nothing here can prevent that. What must hold:
  - a packet can cost `mdnsd` only bounded memory and time (strict parsing, caps on everything kept, rate limits), and never crash it;
  - no packet from beyond the link is believed (RFC 6762 §11: IP TTL 255, the source on the link);
  - nothing learned by mDNS is trusted for more than a name: an address from `.local` is as good as the link it came from. IPP over TLS (`ipps`) checks the printer's certificate chain as every TLS here does: **no exception** for a self-signed printer (the user's standing rule), so `ipps` works with a printer whose certificate chains to an anchor in `/etc/tls`, and otherwise fails with the reason said.
- **Privacy.** Answering makes the machine visible: its name, its addresses, its services. So responding is **off by default**; browsing and resolving (asking) are always allowed - the questions themselves say what is looked for, as on every system.
- **Local programs.** Any program given `mdns` may ask questions (bounded per request and in total); only an administrator's session may publish a service (`mdns.publish`) or turn announcing on (the setting is guarded).
- **Out of scope:** a hostile printer beyond its own answers (it sees what is printed, as any printer); traffic analysis; unicast DNS-SD (wide-area, RFC 6763 §11's `b._dns-sd._udp`); the mDNS/DNS-SD Sleep Proxy; DNSSEC.

## Where it runs: a separate service

| | Inside `net` | **A service `mdnsd` (chosen)** | In each program |
|---|---|---|---|
| Parsing hostile packets | In the process that holds every socket and connection | In a process that holds one socket and the settings it reads | In every program that resolves |
| Cache | One | One | One per program; no known-answer suppression |
| Responding | Possible | Possible | Not possible (one owner of port 5353) |

`mdnsd` holds:
- **`net.mdns`**, a new narrow name of the network service (its 8th grant, startup handle 7): it may only ask for **the mDNS socket** (`MdnsBind`, below) and read the interfaces (`Interfaces`, `Info6`). No TCP, no other port, no ping, no filter. A broken `mdnsd` can send mDNS-shaped datagrams out of the machine's interfaces and nothing else;
- **`settings`** (read and watch; not settings.change) for `mdns.announce` and `mdns.name`.
It serves **`mdns`** (questions: resolve, browse, look up, status) and **`mdns.publish`** (services published while their channel stays open). Its heap may be swapped: it holds no secret.

`mdns` goes to every session (console users' USER_NAMES and SSH's REMOTE_NAMES, as `net` does) and to programs whose manifest says `uses mdns`. `mdns.publish` is in `taaj::session::ADMIN_ONLY`: an administrator's session only. The setting names `mdns.` join servicefile's GUARDED_PREFIXES: only `settings.admin` changes them.

## The network service's part

### The mDNS socket

- New request **`MdnsBind` (30)** (24-29 are taken by net-fast-4/5's requests on their branches, not yet on main) on `net.mdns` only (NOT_ALLOWED on every other channel; IN_USE if one is bound). Its handles: the answer, the socket's channel. Answered Bound(5353).
- **Port 5353 is the mDNS socket's alone**: `UdpBind`/`UdpBind6` of 5353 is NOT_ALLOWED on every channel, net.admin's too (`net::ports::may_bind`). A program cannot sit on the port to see or answer mDNS, nor get replies meant for `mdnsd`.
- While it is bound, the stack **joins 224.0.0.251 and ff02::fb on every interface** (and on any interface that comes later), and tells each card the two MAC addresses (01:00:5e:00:00:fb, 33:33:00:00:00:fb) with IPv6's own groups (`Stack::groups(on)`, replacing `groups6` at net's call site). When the channel closes, it leaves them.
- **Messages both ways** on the socket's channel, `MdnsDatagram`: `[interface u8, flags u8, hops u8, address 16, port u16, data...]` (21 bytes of header; IPv4 as ::ffff:a.b.c.d):
  - to the program: the interface it came in on; `flags` bit 0 = it was sent to the group (else to this machine alone); `hops` = the TTL or hop limit it arrived with; the source and its port;
  - from the program: the interface to send out of; bit 0 = to the group, whose family the address's says (::ffff:224.0.0.251, or ff02::fb; any other address with the bit is BAD and dropped); else to `address`/`port` (a unicast reply). **Every datagram from this socket goes out with TTL and hop limit 255** (RFC 6762 §11), from the interface's own address (its IPv6 link-local for ff02::fb and for link-local peers), out of that interface only, never through a router: a unicast reply to an address that is not on that interface's link is dropped (the stack's route is not asked).
- **What net delivers:** UDP to port 5353 that is to a joined group, or to this machine. A datagram to a group on any other port is dropped as not for us (no other program can join a group), and so is one broadcast to 5353. Nothing to a group is ever refused with ICMP (it would be an answer from every machine).
- **Ordinary sockets may not send to a group** (224/4, ff00::/8 but ff02::1's existing uses inside net): such a datagram is dropped and counted. Today `route4` would send 224/4 to the router.
- To carry the interface, the destination and the TTL to the socket, `receive_ip` is given the interface (`on`) and `Received::Udp` gains `to`, `hops` and `on`; IPv4 datagrams to a joined group are taken like broadcasts (no TCP, no ICMP answer). A send from the mDNS socket pins the interface (`pinned`, as DHCP's does) and sets the TTL (a new `ttl` beside `pinned`, as `ipv4::write` fixes 64 today).
- **Address changes:** `mdnsd` reads `Interfaces` and `Info6` every two seconds; a change restarts probing of the host's names (§8.4 as a new record set). After net restarts and the socket is bound again, everything is probed again before it is announced.

### Join reports: not in this step

- net sends **no IGMP or MLD report** today, for any group (IPv6's solicited-node groups included). Adding them is not small (review 1, finding 12): IGMP is not parsed, hearing queries needs 224.0.0.1 joined, `ipv4::write` writes a fixed 20-byte header (Router Alert needs options) and MLD a hop-by-hop header. 224.0.0.0/24 is flooded by snooping switches (RFC 4541 §2.1.2), so IPv4 mDNS works without reports; ff02::fb behind an MLD-snooping switch may not reach this machine - as Neighbour Discovery's groups already may not. Both reports are *Not done*, an item of their own for net.

### Host tests (net's floor is 97%)

Joining and the card's groups; a datagram to 224.0.0.251:5353 and to ff02::fb delivered with its interface, flags and TTL, one to another port dropped, one to a group never refused; a send to the group on interface N: its MAC, TTL 255, source N's address; a unicast reply off-link dropped; 5353 refused to UdpBind on every asker.

## The `mdns` crate (pure, no_std, host-tested and fuzzed)

Nothing in it knows of channels or clocks: time is milliseconds passed in, randomness is passed in.

### Wire (`mdns::wire`)

- A message is parsed whole or not at all. **Strict:** header 12 bytes; each count bounded by what the bytes can hold (a question is at least 5 bytes, a record 11); a **name** at most 255 bytes on the wire and 127 labels, labels at most 63, **pointers only backward, to a place strictly before the current label**, at most 64 jumps (a loop cannot last: each jump goes lower); label types 01/10 refused; record data exactly its RDLENGTH for every type read - A 4, AAAA 16, PTR/CNAME one name filling it, SRV 6 + a name filling it, TXT strings summing exactly to it (an empty TXT is one zero byte, RFC 6763 §6.1), NSEC a name and type bitmaps (window order, lengths 1-32); other types kept as opaque bytes, at most 1 KiB each. Names inside record data may point anywhere earlier in the message (as compression does). The top bit of a question's class is "unicast response wanted" (QU), of a record's class "cache flush". Only class IN.
- Names are kept as labels of bytes (an instance name is UTF-8 and may contain dots), compared without ASCII case. Written with compression.
- Messages written: queries (with known answers, the QU bit), responses (answers and additionals), probes (questions of type ANY with the proposed records in the authority section).
- Sizes: a packet sent is at most 1440 bytes of DNS (RFC 6762 §17, IPv6's 1500 less headers); known answers that do not fit are left out (more queries are acceptable; TC-continued known-answer lists are read but never written: *Not done*).

### The cache (`mdns::cache`)

- Records keyed by name, type, class and data, each with the TTL it came with and when. **Caps:** 512 records in all, 64 per name, 64 instances of one browsed type, and a received TTL capped at 75 minutes (a record is asked again before then if wanted). When full, the record closest to expiry goes first.
- **Goodbyes** (TTL 0) are kept 1 s, then dropped (RFC 6762 §10.1). **Cache flush** (§10.2): a unique record's arrival marks older records of its name, type and class that came more than 1 s before it to expire in 1 s.
- **Refresh:** for a record someone is waiting on (an open browse, a resolve), queries at 80, 85, 90 and 95% of its TTL plus up to 2% random (§5.2). A record nobody waits on when its time comes is not refreshed; a question that starts later takes up its refreshes from its next point.
- **Only records of responses** are cached (the answer and additional sections of a response that passed the checks below). Questions, and the authority section of probes, never enter the cache.
- **Only what is wanted** (review 1, finding 19): a record is cached if its name is asked by an open question (or one closed in the last minute), is an instance of a type being browsed, or is the host an SRV of such an instance names. A flood of other names costs nothing kept. And a byte cap: 256 KiB of record data in all.
- **Addresses that cannot be a peer's** are never cached: loopback, unspecified, multicast, 255.255.255.255, and this machine's own (review 1, finding 21) - a LAN attacker cannot point `printer.local` at a service listening on 127.0.0.1.
- Records are kept per interface: a flush on one interface touches only that interface's records; "ours" means ours on any interface.

### The querier (`mdns::engine`)

- A resolve (A/AAAA of `NAME.local`): asked at once (a one-shot's first query is not delayed), again after 1 s and 2 s; answered with what came by the deadline the client gave (at most 5 s), or at the first answer.
- A browse (PTR of `_type._tcp.local`): continuous querying - first after 20-120 ms, then intervals doubling from 1 s (§5.2), while a client waits. Each query carries **known answers** (§7.1): the cached answers to it with more than half their TTL left.
- **Duplicate question suppression** (§7.3): a question another machine asked in the last second on the same interface, whose known answers are all among ours (the answers we would list: more than half their TTL left), is not asked again by us for that second.
- A lookup of a service instance: SRV and TXT of the instance, then A/AAAA of the SRV's target, from the cache or asked.
- Outgoing limits: no question sent twice within 1 s; at most 20 packets a second from `mdnsd` in all.

### The responder (`mdns::engine`, the same engine), when announcing is on

- **Our records:** per interface, `NAME.local` A (its IPv4) and AAAA (its link-local IPv6; global addresses from a router's prefix are on the link too, but `Info6` does not say which interface has them - *Not done*, and a peer that cannot use a link-local address's zone takes the IPv4 one), the reverse PTRs (`x.x.x.x.in-addr.arpa`, the ip6.arpa name) - unique, TTL 120 s; each service published: PTR `_type._tcp.local` -> `Instance._type._tcp.local` (shared, 4500 s), SRV and TXT (unique; SRV 120 s, TXT 4500 s), and `_services._dns-sd._udp.local` PTR -> `_type._tcp.local` (shared, §9).
- **Probing** (§8.1): three probes 250 ms apart, each a QU question (§8.1 says SHOULD), the first after 0-250 ms, the proposed records as authority without the cache-flush bit (§10.2: only in responses); a conflicting answer heard while probing (a goodbye claims nothing) → rename and probe again; a simultaneous probe → the tie-break of §8.2, name by name (each name's records compared class, type, then data bytes, the greater wins; losing for any name, it waits 1 s and probes again). After 15 conflicts in 10 s - while probing or after (§9's) - 5 s before the next probe. A probe or announcement the outgoing limit holds back is tried again 50 ms later, not counted as sent.
- **Renaming:** `taaj` → `taaj-2` → `taaj-3`...; an instance `Name` → `Name (2)`... (as Avahi and Bonjour do), the name cut (at a character's boundary) to keep the label within 63 bytes. The name taken is said in the log and in Status.
- **Announcing** (§8.3): twice, 1 s apart, with the cache-flush bit on unique records. Again when an interface's address changes or the socket comes back (probing first: the host, then every service once the host's name is ours again; an interface gone gets goodbyes for the host's and the services' records).
- **Answering** (§6): a unique record at once, shared ones after 20-120 ms; the answers a querier listed as known (with TTL at least half ours) left out (§7.1); additional records as RFC 6763 §12 and RFC 6762 §6.2 say (SRV, TXT and addresses with a PTR; addresses with an SRV). A record is multicast **at most once a second** (§6), but for probe defence (250 ms). **QU** questions answered by unicast when the record was multicast within the last quarter of its TTL and the asker is on the link, else multicast (§5.4, §11). **Duplicate answers** (§7.4): a shared answer waiting for its delay that another responder gives first is not sent. A query with TC waits 400-500 ms for its known answers (§7.2). **Negative answers** for every unique name of ours - the host's, each instance's (§6.1): an NSEC saying which types the name has.
- **Legacy unicast** (§6.7): a query from a port other than 5353 is answered by unicast to that port, with its ID, its question, TTL at most 10 s, no cache flush - if it came from an address on the interface's link. "On the link" never includes the network's own address or its broadcast, and net sends mDNS unicast to neither (code review 2: an answer to 10.0.2.255 would reach everyone).
- **Conflicts after announcing** (§9): a response with a unique record of our name, type and class and other data → probe again (and rename if that fails). Our own record echoed back is not a conflict.
- **Goodbyes** (§10.1): records withdrawn (a service's channel closed, announcing turned off, an address or interface gone) are sent with TTL 0 once. Not when `mdnsd` itself is stopped (*Not done*: it has no stop path; its records then age out, 120 s for the host's).

### Received packets: checks, in order

1. From net's mDNS socket only (so to port 5353). Source port 5353 with IP TTL/hop limit **not 255**: dropped and counted apart (`not_255`). This is stricter than RFC 6762 §11, which takes anything sent to the group as the link's and only says responders SHOULD send 255; the brief asks for the check, Bonjour and Avahi send 255, and a device that sends less is lost - an interop risk said here and counted. (Avahi's own `check-response-ttl` is off by default.) Anything sent to this machine alone must come from an address on the interface's link (§11's second test). A **legacy query** (source port ≠ 5353) is taken only if it was sent **to the group** (routers do not forward 224.0.0.251 or ff02::fb, so it cannot come from beyond the link, whatever source it claims - review 1, finding 18) and its source is on the link.
2. Parsed strictly (above), or dropped and counted. A single record that is well formed but of no use - a class other than IN, an unknown type over 1 KiB, a name with a control character (RFC 6763 §4.1.1 forbids 0x00-0x1F and 0x7F in instance names) - is skipped, not the whole message; its lengths are still checked. A zero-length TXT is one empty string (RFC 6763 §6.1). Questions in a response are ignored.
3. A response (QR set) from a port other than 5353: dropped (§6). Any message whose opcode or rcode is not 0: dropped (§18.3, §18.11).
4. **Rate limit:** at most 200 packets a second taken in all, and 50 a second from one source (a table of 64 sources, oldest forgotten): past that, dropped and counted. The cost of a packet is bounded: at most 64 questions and 128 records read per packet.

## The client side

- **`idl/mdns.idl`** (protocols crate, `docs/protocols/mdns.md` written by `make idl`): on `mdns`:
  - `Resolve(name, family, wait_ms)` → `Addresses` (16 bytes each, IPv4 mapped), NO_SUCH (nothing answered by the deadline) or BAD_REQUEST (not a `.local` name);
  - `Browse(type, wait_ms)` → `Instances` (each instance's label, length-prefixed: a name cannot forge another entry), what was known by the deadline;
  - `Lookup(instance, type, wait_ms)` → `Service` (host, port, the TXT strings, addresses);
  - `Status` → the name announced (or none), announcing on or off and why, per-interface addresses, the cache's count, the counters (dropped by kind);
  - on `mdns.publish`: `Publish(instance, type, port, txt)` with a channel kept open while the service should exist → `Published` with the instance name taken after any rename.
  Each request's wait is capped at 5 s; at most 32 requests wait at once in `mdnsd` (NO_ROOM past that), at most 16 services published, a published TXT at most 1300 bytes (one packet). One program can take all 32 slots, or the 200 packets a second taken in: `mdns` has no per-client identity (one request channel for all, as `net`), so per-client limits wait for per-client channels (docs/design/per-client-channels.md) - *Not done*.
- **Text from the link is escaped** before `dns-sd` or `print` writes it to a terminal: instance names, TXT strings, and IPP's text attributes (`printer-info`, `job-state-message`) - a control character is shown as `\DDD`.
- **The resolver:** `Net::resolve_family` asks `mdnsd` for names ending in `.local` (after `/etc/hosts`), and **never** sends them to the unicast name server (RFC 6762 §3, §22.1); without `mdns` it fails (NoAnswer). libc's `getaddrinfo` uses it, so every C program gets `.local`. `ping` takes names.
- **`dns-sd`**, the command, in Apple's `dns-sd` words: `dns-sd -B TYPE` (browse, 3 s, or `-t SECONDS`), `dns-sd -L INSTANCE TYPE` (look up), `dns-sd -G v4|v6|v4v6 NAME` (addresses), `dns-sd -R INSTANCE TYPE PORT [KEY=VALUE...]` (publish while it runs, administrators), `dns-sd -S` (status).

## Settings

- `mdns.announce`: `no` (default) or `yes`. With `no`, `mdnsd` is a querier only: it sends no probe, no announcement and no answer, and publishing is accepted but held (Status says so). Turned `yes`: probe and announce; turned `no`: goodbyes.
  - 692's "off on networks marked public": there is no network profile yet (settings-net-1 builds the network page). Until there is, this one switch is the profile: off by default, as a public network's. When profiles come, announcing is on only when the switch is on **and** the network is private.
- `mdns.name`: the host name announced (default `taaj`; letters, digits and hyphens, 1-63). A rename after a conflict is not written back (as Avahi).
- Both under the guarded prefix `mdns.`.

## Driverless printing (same branch, its own commits)

### The `ipp` crate (pure, host-tested, fuzzed)

- **Encoding and decoding** (RFC 8010 §3): version, operation or status, request id, attribute groups (operation, job, printer, unsupported, document), values of every type RFC 8010 defines (integer, boolean, enum, octetString, dateTime, resolution, rangeOfInteger, collections with their member names, text/name with and without language, keyword, uri, uriScheme, charset, naturalLanguage, mimeMediaType; out-of-band unsupported, unknown, no-value; the other out-of-band tags and unknown value tags kept as opaque values, RFC 8010 §3.5.2), additional values (empty name), then the data. **Strict and bounded:** every length within the message; integer/enum exactly 4 bytes, boolean 1 (0 or 1), dateTime 11, resolution 9, range 8; collections nested at most 8 deep; at most 16384 values in a message (`ipp::VALUES_MAX`; a value's bytes are bounded by its 16-bit length and the message itself), and the document data is not the decoder's: `decode` returns where it starts.
- **Operations:** Get-Printer-Attributes, Print-Job, Validate-Job, Get-Job-Attributes, Get-Jobs, Cancel-Job. Status codes named.
- **PWG Raster** (PWG 5102.4): the "RaS2" sync word, each page's 1796-byte header (CUPS's `cups_page_header2_t` layout, big-endian, with PWG's fields: HWResolution, cupsWidth/Height, BitsPerColor 8, BitsPerPixel 8 or 24, BytesPerLine, ColorOrder chunky, ColorSpace sGray (18) or sRGB (19), NumColors, PageSize in points, TotalPageCount, CrossFeed/FeedTransform 1, PageSizeName), then the lines with PWG's run encoding (a line-repeat count, then runs: 0-127 = the next pixel n+1 times, 129-255 = 257-n pixels as they are; 128, which no writer makes, read as 257 - 128 = 129 pixels, as CUPS reads it). A reader too, for the tests.
- **Tests:** RFC 8010 Appendix A's examples (A.1, A.2, A.3, A.4, A.7's collections, A.8, A.9) encoded and decoded byte for byte; round trips; every bound; a fuzz target. The raster's run encoding against hand-worked lines and a decoder round trip.

### The `print` command

- `print -l`: the printers on the link - browse `_ipp._tcp` and `_ipps._tcp` (RFC 8010's and IPP Everywhere's TXT keys: `rp`, `ty`, `pdl`, `Color`, `TLS`), each looked up; its name, URI, and the formats it says.
- `print -a PRINTER`: Get-Printer-Attributes (state, formats, media, resolutions, colour, sides).
- `print [-P PRINTER] [-c COPIES] [-s one|two] FILE`: the printer by instance name, or a URI (`ipp://...`, `ipps://...`), or the only one on the link. The document as the printer takes it, in this order: **PDF** as it is if `application/pdf` is supported; **PWG Raster** files as they are; **JPEG** as it is if supported; PNG and JPEG otherwise **converted to PWG Raster** at a resolution the printer supports (300 dpi if it can), sRGB if it prints colour else sGray, the picture fitted to the printable area of the default medium (A4 or Letter) and centred, one line at a time (never a whole decoded page in memory). A PDF for a printer without PDF: refused with the reason (turning PDF into raster needs a PDF renderer - pdf-1's; *Not done*). Print-Job with `document-format`, `job-name` and `requesting-user-name` (generic unless given: below), then the job's state followed until it ends or 60 s.
- `print -j [-P PRINTER] [JOB]`: the job, or the printer's jobs (Get-Jobs), their states. (`-s` is sides.)
- HTTP over the `http` crate (POST, `Content-Type: application/ipp`, `Expect` not sent); `ipps` through `common::connect`'s TLS, the chain checked (no exception). Document at most 64 MiB; answers at most 1 MiB.
- **Privacy of what is printed** (review 1, finding 22). Plain `ipp://` carries the document, its name and the user's name across the link in the clear, and almost every printer's `ipps` certificate is self-signed, which is not trusted here (no exceptions). So:
  - a printer offering both is printed to over `ipps`; with `-u`, if `ipps` fails (most certificates are self-signed), over plain `ipp`, and `print` says so - but only if the `_ipp._tcp` service names the same machine (host and addresses) as the `_ipps._tcp` one: anyone can advertise `_ipp._tcp` under a printer's name, and `-u` accepts "unencrypted", not "to another machine" (code review 2);
  - **plain `ipp` needs `-u`** ("unencrypted is fine"): without it `print` refuses and says why - never a silent fall back from `ipps` to `ipp`, which an attacker advertising only `_ipp._tcp` under the same name could force;
  - `job-name` is `document` unless `-t TITLE` is given; `requesting-user-name` is `taaj` unless `-U NAME` is given. The file's name and the user's login never leave the machine unasked.
- **Memory** (review 1, finding 2): the `http` crate's POST takes its body whole (`Request::post`), so the document is in memory whole - twice while it is sent: the request's body (the IPP message put before the document's bytes in place) and the `http` crate's encoded request - a PDF as read (64 MiB at most), a converted picture as its compressed raster (built a line at a time from the decoded picture; a page at 300 dpi is 26 MB uncompressed, and a photo's raster compresses little - 64 MiB cap there too, refused past it). A chunked request body in `http` (RFC 8010 §4 requires printers to take chunked requests) would stream it: *Not done*.
- The print dialog in the toolkit: a later step (692 allows it).

## Failure cases

| Case | What happens |
|---|---|
| net restarts | `mdnsd`'s socket channel closes: it binds again (retrying each second), probes, then announces again, and its waiting requests are answered NO_SUCH |
| `mdnsd` dies | init starts it again; programs' lookups of `.local` fail meanwhile (NoAnswer) and work again; published services are gone until their programs publish again (their channels closed) |
| No interface, or no address yet | Questions wait for their deadline; announcing waits for an address and probes then |
| A conflict on our host name | Renamed (`taaj-2`), said in the log; Status shows the name |
| A flood | Dropped past the rate limits, counted in Status; the cache keeps its caps |
| Settings unreachable | Announcing stays off |
| A printer that refuses the format | `print` says which formats it takes |
| A printer that stops answering mid-job | the job's state is asked until 60 s, then `print` says it does not know the end |
| `ipps` with a self-signed certificate | refused: "the printer's certificate is not trusted here (add its anchor to /etc/tls)" |

## Tests

- **Host:** the `mdns` crate - parsing (every bound, compression loops forward/self/back, counts beyond the bytes, rdata lengths), writing (compression, sizes), the cache and TTLs with a fake clock (goodbye, flush, refresh times, caps), the querier's schedule and known answers, the responder's state machine (probe, tie-break, announce, conflict and rename, QU, legacy unicast, NSEC, rate limits) driven packet by packet; the `ipp` crate as above; net's multicast. Fuzz targets `mdns` and `ipp` (fuzz/src/bin), with seeds. Coverage floors for the two new crates set at what they reach; net's kept.
- **Boot `mdns64-test`:** the test runs in a user and network namespace of its own (`unshare -rnm`, no privilege), with a tap (`taaj0`, 10.0.2.2/24) as the machine's card, so the link is real Linux's. No DHCP server is needed: net takes 10.0.2.15/24 with router 10.0.2.2 when none answers in 1.5 s (net.rs's fallback). Avahi runs as the namespace's root with `--no-drop-root --no-chroot --no-rlimits`, a passwd naming `avahi` as uid 0 bind-mounted over /etc/passwd (it looks the user up even so), a tmpfs on /run, and `DBUS_SYSTEM_BUS_ADDRESS` at the private bus. The tools come from Ubuntu's .debs unpacked (`avahi-daemon`, `avahi-utils`, `libavahi-core7`, `libdaemon0`, `cups-ipp-utils`: `AVAHI_ROOT` names where; no sudo needed). **Not in test64** in this branch: TheJat-VM and TheJat-WSL have not got the tools, and Ubuntu 24.04's AppArmor may refuse unprivileged user namespaces (`kernel.apparmor_restrict_unprivileged_userns`); putting it in test64 is the user's decision once both machines can run it. On it: a private D-Bus, **Avahi** (`avahi-daemon`, host name `linuxpeer`, publishing a `_ssh._tcp` service, and claiming `taaj.local` for another address with `avahi-publish-address`, so that TheTaaJ's name meets a conflict and becomes `taaj-2`) and **`ippeveprinter`** (registered through Avahi as `_ipp._tcp`, PDF, JPEG and PWG Raster, jobs kept). TheTaaJ: `dns-sd -G v4 linuxpeer.local`, `ping linuxpeer.local`, `dns-sd -B _ssh._tcp`, `dns-sd -L`, `print -l`, prints a PDF, a JPEG and a PNG (as PWG Raster) with `-u` to `ipp://linuxpeer.local:8631/ipp/print` (the test printer's `ipps` certificate is self-signed, so not trusted here); then `setting set mdns.announce yes` and `dns-sd -R`; Linux's `avahi-resolve -n taaj-2.local` and `avahi-browse` must find it. The printer's kept files are compared with what was sent (the PDF and JPEG byte for byte; the raster read back by a small decoder: header, size, every line's runs, the picture on the page). Hostile packets from the Linux side: answers for `ghost.local` sent with IP TTL 1 must not be believed while the same at 255 for `ghost2.local` are; then a flood of 2000 packets (a compression loop, a name past 255 bytes, counts beyond the bytes, random bytes, unasked answers) - then a resolve still works, and Status counts the drops. Fails, never skips, if Avahi or `ippeveprinter` is missing, naming the packages.
- `netescape64-test`, `netstress64-test`, `boot64-test`.

## What is revealed (announcing off)

Even as a querier only, the machine shows the link: the `.local` names its programs resolve (a web page can make a browser resolve one), the service types browsed, and in its queries' known answers what it has heard. Announcing on adds its name, its addresses and its published services. `mdns.name`'s default `taaj` names the OS; there is no machine host name to default from yet (two TheTaaJ machines on one link become `taaj` and `taaj-2`).

## Review 1 (an independent reviewer, the design against RFC 6762, 6763, 8010, the brief and the code; with a security and privacy round)

25 findings: 5 major (request 24 taken on net-fast-4/5's branches; the whole-body POST against "never a page in memory"; the boot's IPv4 address; a zero-length TXT refused; plain-text printing), the rest minor and nits. Review 2 (the same reviewer, on the revised note): **clean**; its six small findings (stale words on join reports and restarts, `-u` in the boot test, §9's rule without the flush bit, RFC 8010's opaque tags and A.4, a per-type cap) taken. Review 1's findings all taken as above, except: finding 3's address (net's fallback to 10.0.2.15 already gives one, the reviewer had missed it; the tools' install and the namespace limits are written down, and the test stays out of test64); finding 10 (global IPv6 addresses - *Not done*, `Info6` has no interface); finding 12 (join reports - *Not done*, with the reasons); finding 23 (per-client limits - *Not done*, no per-client identity); finding 24's default name (no host name to take it from).

## Not in this step

IGMP and MLD reports; global IPv6 addresses in our AAAA records; the interface (zone) of a link-local IPv6 address given to programs (it matters with more than one card); two cards on one link hearing each other's probes (RFC 6762 §14); goodbyes when `mdnsd` is stopped; per-client limits in `mdnsd`; a chunked request body for `print`; Unicast DNS-SD, the Sleep Proxy, multi-packet known-answer lists written (read only), TC on responses, reverse lookups of link-local addresses from `getaddrinfo`'s side (`name_of` for fe80::/10 and 169.254/16), mDNS on IPv4 link-local addresses (169.254/16, RFC 3927), the network profile, the print dialog, PDF to raster, a `print` queue (jobs go straight to the printer; nothing is spooled here), IPP authentication.
