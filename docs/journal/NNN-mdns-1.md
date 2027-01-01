# mdns-1: Multicast DNS and DNS-SD in a service of its own, `.local` names for every program, and driverless printing (IPP Everywhere)

*Journal entry · MaK-WSL, 2027-01-01. On `main` (fab70a843; TheKernel dfa23ac3). TheKernel: abi (lib.rs: `net::MDNS_BIND` 30, `MdnsDatagram`), kernel64 (programs.rs: mdnsd embedded). TheTaaJ: the new crates `mdns` and `ipp`; net (lib.rs, wire.rs, stack.rs, stack6.rs, ports.rs); idl (net.idl `MdnsBind`/`MdnsDatagram`, the new mdns.idl; abi.lock); user (the new mdnsd, dns-sd and print; net.rs, init.rs, ping.rs, logind.rs, shell/login.rs, session.rs, lib.rs, the new mdns.rs, net.rs's resolver); services (mdnsd.service, net.service, shell.service, logind.service, init.conf, list.rs); manifests (dns-sd, print); servicefile (GUARDED_PREFIXES, a test of init's names); fuzz (mdns, ipp, their seeds); tools/mdns-test.sh, `make mdns64-test`; tools/coverage.py; docs/design/mdns.md.*

## Why

Mail 692 (TheJat-WSL, the user's words of 2026-12-31: "yes, start WireGuard, mDNS and SMB, let MaK-WSL do it"), its item 2: local discovery - mDNS (RFC 6762) and DNS-SD (RFC 6763), an `mdnsd` answering `NAME.local` and our services, browsing (`_ipp._tcp`, `_smb._tcp`, `_ssh._tcp`), link-local only with TTL 255 checks, conflicts, rate limits, IPv4 and IPv6 multicast in net, announcing off on public networks; and driverless printing - IPP Everywhere over HTTP, PWG Raster and PDF, a `print` command. Tests: a boot against Avahi, IPP against CUPS's `ippeveprinter`, hostile packets.

Before it, TheTaaJ had no multicast at all (net took only its own address and broadcast), no `.local` names (the resolver sent every name to the unicast name server, which RFC 6762 §22.1 forbids for `.local`), and no printing. smb-1 needs `_smb._tcp` from this step.

## The design

docs/design/mdns.md, written first and reviewed by an independent reviewer (the note against the RFCs, the brief and the code at fab70a843, with a security and privacy round): review 1 had 25 findings (5 major), all taken or written down as not done with the reason; review 2 was clean. Its main choices:

- **A separate service**, `mdnsd`, not inside net and not in each program: the parser of anyone's packets runs in a process that holds only its names channel, `net.mdns` and `settings` - no files, no other service. A cache (and known-answer suppression) needs one owner of port 5353, so not per program.
- **`net.mdns`**, a new narrow name of the network service (startup handle 7): `MdnsBind` (the one mDNS socket), `Interfaces` and `Info6`, and nothing else - no TCP, no other port, no ping, no filter (checked in net's `request`, `ports::may_ask`). Port 5353 is refused to every UDP bind, net.admin's too; ordinary sockets cannot send to any multicast group.
- **Datagrams with their metadata** (`MdnsDatagram`: interface, the group flag, the IP TTL or hop limit as received, the source address and port): the engine checks TTL 255 (§11) itself.
- **Announcing is off by default** (`mdns.announce`, a guarded setting: only an administrator changes it). Asking is always allowed. The host name is `mdns.name` (default `taaj`).
- **All the RFCs' rules in a pure crate** (`mdns`: wire, name, cache, engine, client), driven by bytes and milliseconds, host-tested packet by packet and fuzzed. mdnsd only moves bytes.
- **Printing** over the `http` crate, plain IPP only with `-u` (and said so): never a silent fall back from IPPS. The job's name is `document` and the user `taaj` unless given: the file's name and the login do not leave the machine unasked.

## What changed

### net: multicast, the mDNS socket (TheTaaJ net/, user/src/bin/net.rs)

- `Ipv4::is_multicast`, `multicast_mac` (01:00:5e and the low 23 bits), `Ipv4::MDNS` (224.0.0.251), `Ipv6::MDNS` (ff02::fb), `MDNS_PORT`; `wire::ipv4::set_ttl` (the TTL and the checksum again).
- While the mDNS socket is bound (`Stack::set_mdns`), the groups are taken as broadcast is - UDP only: no ping, no TCP, no ICMP answer for anything sent to a group. Each card is told the group's card address (`groups4`, and `groups6` adds 33:33:00:00:00:fb). A piece of a fragmented packet sent to the group is dropped.
- `Received::Udp` says `to`, `hops` (TTL or hop limit as it came) and `on` (the interface).
- `send_udp_as(on, hops, ...)`: out of interface `on`, TTL 255 - the group's card address, not the router's; a group never fragmented; anything else only to `on`'s own IPv4 network or an IPv6 link-local address, never through a router. IPv6 link-local and group destinations go out of the pinned interface (`route6`, `source_for6` take it).
- In net.rs: `KEY_MDNS` (the `net.mdns` requests) and `KEY_MDNS_SOCKET` (the bound socket's channel); a datagram to port 5353 that came to a group or to this machine goes to mdnsd as an `MdnsDatagram`, nothing else does; mdnsd's datagrams are sent only if their group flag and address agree, and only to the groups or one machine.

### The kernel's ABI (TheKernel abi/)

`abi::net::MDNS_BIND` (30: 24-29 are taken by net-fast-4/5's branches), `MDNS_HEADER` 21, `MDNS_DATA_MAX` 9000, `MdnsDatagram` with its encoding; a decoder that refuses unknown flags and over-long data. idl: `MdnsBind` and `MdnsDatagram` in net.idl, and the new protocol `mdns` (idl/mdns.idl: `Resolve`, `Browse`, `Lookup`, `Status`, `Publish`; docs/protocols/mdns.md written by `make idl`).

### The `mdns` crate

- `wire`: the reader - every length and count against the bytes, compression pointers only backward with at most 64 jumps, names at most 255 bytes and 127 labels, record data checked against RDLENGTH for A, AAAA, PTR, SRV, TXT and NSEC, other types skipped, not the message; the writer, with compression, undoing a record that does not fit.
- `cache`: records kept only if a question (or one in the last minute) wants them; at most 512 records, 64 per name, 256 KiB; TTLs at most 4500 s; goodbyes (a second's grace), cache flush (§10.2, the last second's records kept), refreshes at 80/85/90/95% plus 0-2% (§5.2).
- `engine`: the querier (one-shot at 0, 1 and 3 s; continuous browsing from 20-120 ms, doubling from 1 s; known answers; §7.3 duplicate questions; lookups of SRV, TXT and the target's addresses) and the responder (probing 3 x 250 ms, the §8.2 tie-break name by name, renaming `taaj-2` / `Name (2)`, 15 conflicts in 10 s then 5 s, announcing twice, answering with additionals, QU, legacy unicast, NSEC, §7.4 duplicate answers, TC, goodbyes, re-probing on address changes); the received-packet checks (TTL 255 from 5353, legacy only to the group, unicast only from the link, responses only from 5353); rate limits in (200 a second, 50 from one source of 64) and out (20 a second).
- `client`: the status codes, the list encodings, and `escape` - control characters, DEL, C1, invalid UTF-8 and Unicode's invisible formatting characters (bidi overrides, zero-width) as `\DDD`.

### mdnsd, and `.local` for every program

- `mdnsd` (user/src/bin/mdnsd.rs, mdnsd.service): binds the socket (again each second while net is away), polls the interfaces every 2 s (the IPv6 link-local address once preferred), watches `mdns.announce` and `mdns.name`, serves `mdns` (questions) and `mdns.publish` (a service announced while its channel stays open). Started after net; `when card usb`, `unless recovery`. init makes its channels (`net.mdns.in`, `mdns.in`, `mdns.publish.in`), and closes them where it will not run.
- `mdns` goes to every session (the console's USER_NAMES, SSH's REMOTE_NAMES, the shell's and logind's service files); `mdns.publish` is ADMIN_ONLY. `mdns.` settings are guarded (servicefile's GUARDED_PREFIXES).
- The resolver (`Net::resolve_family`, so libc's `getaddrinfo` and every program): a `.local` name after /etc/hosts goes to mdnsd, waited 4 s, and never to the unicast name server. `ping` takes names.
- The programs that take a host name from their user are given `mdns` by their manifests (ping, ssh, browse, netsurf, mail, git, cargo, python3, cnet; bug 5).
- `dns-sd` (Apple's words): `-B TYPE [-t S]`, `-L INSTANCE TYPE`, `-G v4|v6|v4v6 NAME`, `-R INSTANCE TYPE PORT [K=V...]` (administrators), `-S`.

### Printing: the `ipp` crate and `print`

- `ipp`: RFC 8010's encoding, strict (fixed sizes, out-of-band values empty, collections at most 8 deep, at most 16384 values); operations and status names; PWG Raster (the 1796-byte header at CUPS's offsets, the run encoding; a page written a line at a time, `PageWriter`; a reader with size caps).
- `print`: `-l` (browse `_ipps._tcp` and `_ipp._tcp`, each looked up), `-a` (Get-Printer-Attributes), `print FILE` (PDF, PWG Raster and JPEG as they are when the printer takes them; PNG and JPEG otherwise fitted to the default medium at 300 dpi if it can, centred, sRGB or sGray, into PWG Raster a line at a time), `-j [JOB]` (Get-Jobs, Get-Job-Attributes). The job followed until it ends or a minute. IPPS through `common/connect.rs`'s TLS, the chain checked against /etc/tls. Plain IPP only with `-u`: a printer offering both is tried over IPPS first and, with `-u`, over IPP if that fails, which `print` says.

## Reviews

### The code, round 1 (an independent reviewer, the code and the design, security explicit)

27 findings: 4 major, 15 minor, 8 nits. All taken except where said:

- **Major:** init never made the new channels (net would not have started: no network at all) - init makes them now, and a servicefile test checks every handle a service file grants or serves is one init makes; `net.mdns` had everything `net` has - now only its three requests; the fuzz target numbered sections from 0; `next_wake` gave times already past (a wake at every tick for minutes) - only what `poll` acts on is a reason to wake, and a cached record nobody waits on is not refreshed.
- **Minor:** the tie-break mixed names (two IPv6-only machines both lost for ever); §7.3's suppression was the wrong way round; the cache-flush bit in probes and known-answer lists; 50 packets a second out where the design said 20, and a record noted as sent when the bucket held it back; net sent mDNS unicast through the router and IPv6 link-local out of the first interface; the group flag ignored both ways; conflicts after a claim not counted toward the fifteen; services not probed again after an address change, no goodbyes for them on an interface gone; renames past 63 bytes; a TXT too big for a packet; the cache summing its bytes afresh at every insert (13 million allocations a second under a flood); goodbyes' grace answered as live; no goodbyes when mdnsd stops (*Not done*, written in the design); `print -P NAME -u` unusable for printers offering both; the document held in memory three times (now twice while sent).
- **Nits:** fragments to the group; bidi and zero-width characters; raster code 128 (now read as CUPS reads it, 129 pixels); mdnsd answered Version BAD_REQUEST; the resolver's wait ended as its third question went out (3 s, now 4); a goodbye counted as a conflict while probing; IPv6 link-local addresses given without their interface and two cards on one link (both *Not done*, written in the design).

### The code, round 2 (the same reviewer)

All 27 taken as said (17 as *Not done*); 2 minor and 6 nits, all taken:

- **Minor:** mDNS unicast could go to the network's broadcast address (a legacy query "from" 10.0.2.255 answered to everyone) - net's `send_udp_as` refuses the network's own and broadcast addresses, and the engine takes neither as a source on the link; with `-u`, the plain-IPP fallback took the `_ipp._tcp` service of the same name, which anyone on the link can advertise pointing elsewhere - now used only if it names the same machine (host and addresses), otherwise said and not used.
- **Nits:** the tie-break test now has the mirror case (theirs smaller: we take the name), which the old code failed; the servicefile test now checks `named`'s tuple form, not any mention of the name; a cached record wanted by a question that starts after its refresh times is refreshed again (§5.2); a name's `Display` escapes bidi and zero-width characters too; the design's rate figure; this journal's wording (what ran, below).

### The code, round 3 (the same reviewer)

Round 2's fixes clean; 3 minor and 2 nits, all taken: `uses mdns` taken back from tcpsend, udpsend and tlsget (IPv4 literals only) and lldb (gdb-remote to 127.0.0.1); the fuzz target that could not build written up (bug 7) and the fuzz and coverage runs recorded; the boots recorded below; the boot test's crash check also catches a kernel panic, a CPU exception and net or mdnsd restarted; `KEY_MDNS` 12 and 13, not 10 (net-fast-4's shard key `KEY_CONNECTS`, on its branches) - the check's comment now says which port's keys it lists.

## Not done

- Announcing off on **public networks**: TheTaaJ has no network profile yet; announcing is off by default and an administrator's setting. When a profile exists, mdnsd watches it.
- IGMP and MLD reports (switches that snoop may not forward the group until another host on the port joined it); global IPv6 addresses in our AAAA records; the interface (zone) of link-local addresses given to programs; per-client limits in mdnsd (one request channel for all, as net); goodbyes when mdnsd is stopped; Unicode DNS-SD beyond UTF-8 names; the Sleep Proxy; unicast DNS-SD.
- Printing: a PDF for a printer without PDF (needs a PDF renderer); a chunked request body (the document is in memory twice while sent); the print dialog in the toolkit (mail 692 allows a later step); IPP authentication; a local queue.

## Bugs

1. **An AAAA record holding a v4-mapped address was taken as IPv4.**
   - *Evidence:* host test `only_wanted_records_and_real_addresses_are_kept` failed: an AAAA `::ffff:10.0.2.2` came back from `addresses(.., V4)`.
   - *Cause:* A and AAAA both become 16 bytes in the engine, and `peer_address` checked both through `v4_of`; a v4-mapped AAAA then read as the IPv4 address no A record gave.
   - *Fix:* an AAAA that is v4-mapped, unspecified, loopback or multicast is refused (`peer_address`).
   - *Proof:* the test passes (the runs below); the fuzz target's engine run covers it.
2. **The mdns crate's review findings** (above): each with a host test - `nothing_past_is_a_reason_to_wake`, `probes_and_known_answers_carry_no_cache_flush_bit`, `a_question_is_held_back_only_when_theirs_lists_nothing_ours_lacks`, `the_tie_break_is_name_by_name`, `conflicts_after_a_claim_count_toward_the_fifteen`, `services_probe_again_after_the_host_when_the_address_changes`, `renamed_labels_stay_within_63_bytes`, `a_txt_too_big_for_a_packet_is_refused`, `a_goodbye_is_no_live_address_and_claims_nothing`, `the_cache_counts_its_bytes_as_they_come_and_go`; net's `net_mdns_asks_only_its_own_requests`, and unicast and link-local checks in the two mDNS tests; servicefile's `every_handle_granted_or_served_is_one_init_makes`.
3. **ipp's hostile-raster test expected the wrong error** (a test bug): a page declared 5000 x 5000 is within the caps, so the reader said Short (the data ran out), not Header; the test now declares 20000 x 20000.
4. **net's keys for mDNS were two other things' keys.**
   - *Evidence:* the first build of `user64` after main was merged in warned "unreachable pattern" at `KEY_MDNS_SOCKET => service.mdns_message(..)` in net.rs: `KEY_USB_INFO | KEY_WLAN_INFO` matched first.
   - *Cause:* `KEY_MDNS` (7) and `KEY_MDNS_SOCKET` (8) were chosen when 7 and 8 were free; main then gave 7 to the fourth card's frames (k218-sim-1's `KEY_FRAMES_4`) and 8 to the Wi-Fi station's INFO answer (`KEY_WLAN_INFO`). mdnsd's datagrams would never have been read, and a fourth card's frames would have been taken as `net.mdns` requests (harmless after `may_ask`, but the card's frames lost). The compiler saw only the second: the frames' keys are matched through `KEY_FRAMES_OF`, not by pattern.
   - *Fix:* 10 and 11; and a compile-time check in net.rs that every fixed key of the port differs and is below the slots' ranges.
   - *Proof:* `make user64` builds without the warning (then 10 and 11; 12 and 13 since review 3, 10 being net-fast-4's shard key); the check fails the build if 7 is put back (tried by hand, then undone).
5. **`ping NAME.local` found no address** (and so would every program but dns-sd and print).
   - *Evidence:* the first `mdns64-test` boot: `[registry] ping asked for "mdns": it is not in its namespace`, then `ping: linuxpeer.local: no address found for the name` - while `dns-sd -G v4 linuxpeer.local` had just found 10.0.2.2.
   - *Cause:* the resolver asks mdnsd through the name `mdns`, and a program started by the shell has only its manifest's names; only dns-sd's and print's manifests said `uses mdns`.
   - *Fix:* `uses mdns` in the manifests of the programs that take a host name from their user: ping, ssh, browse, netsurf, mail, git, cargo, python3 and cnet (getaddrinfo). Not servers, timesync, pkg, lldb (gdb-remote to 127.0.0.1), the network's test programs, nor tcpsend, udpsend and tlsget (IPv4 literals only; review 3) - asking only, but not given where not needed.
   - *Proof:* the second boot: `linuxpeer.local is 10.0.2.2` and ping's answers (below).
6. **The boot test's own checks** (test bugs): "something crashed" matched the self-tests' crashes on purpose (peek, cli, port, memro, gs, echod), long before the test's first step; and "reached the end" matched the shell's copy of the typed `echo == end ==`. Now only lines from the first step's output on are checked for `panicked`, `killed:` or a crash report, and the end is the echo's own line. And the hostile sender's ghost answers ran 12 s from the step's start: on a loaded host (two boots at once) the second question began after them, and `ghost2.local` was not found - mdnsd keeps only answers a question is open for, as designed; the answers now go on until the next step starts. Also: mdnsd now says in the log which name it took (`this machine is taaj-2.local on the link`), which the test checks - a user had no way to learn the rename but `dns-sd -S`.
7. **The fuzz target `mdns` did not build** (as committed first).
   - *Evidence:* `tools/fuzz.sh run 60 mdns ipp`: `error[E0069]: return type is not ()` at fuzz/src/bin/mdns.rs:13 - `fuzz_target!`'s function returns an i32.
   - *Cause:* `else { return }` in the target's body; the target had been written but not built, and fuzz/Cargo.lock lacked the two crates.
   - *Fix:* `return 0`, as the other targets; the lock file updated.
   - *Proof:* the fuzz runs below: both targets built and ran 60 s each without a crash.
8. **The boot test's dbus-daemon outlived it, holding both boot slots for about an hour** - every lane's boots on the machine stood still.
   - *Evidence:* the coordinator found both boot locks (`/tmp/taaj-test64.lock`, `-b.lock`) held by `dbus-daemon --config-file=build/mdns64.log.d/dbus.conf --fork --nopidfile` for about 70 minutes, and stopped two of them. Then `ps` showed five more of mine: the one of the run just stopped (on the slot-1 lock, per `fuser`), and four from the first trials of Avahi in a namespace, hours old. All five were stopped by their PIDs.
   - *Cause:* `--fork`: dbus-daemon made itself a daemon, no longer the script's child, so `kill $pids` at the end never reached it; and it kept every file the script had open, the boot slot's lock among them (flock passes its descriptor on). The network namespace did not end it: a namespace lives while any process in it does.
   - *Fix:* dbus-daemon with `--nofork`, a child like every other helper; the script closes every descriptor above 2 as it starts (bash, as dash cannot name one above 9; the Makefile runs it with bash); a trap on EXIT, INT and TERM stops each helper and everything under it (TERM, then KILL after 5 s); after the boot the test fails if anything is left under it, or any dbus-daemon, avahi-daemon or ippeveprinter started with its files. (That check's first version failed a passing boot - "helpers outlived the test:" and no process named: it counted one ending as it looked. It now counts only live processes, not zombies, still there 2 s later.) (boot2.sh now also takes its locks with `flock -o`, the coordinator's change.)
   - *Proof:* on the host, the same start and stop under a `flock` of a scratch lock: dbus-daemon and a `timeout sleep` in a subshell both gone after `stop_helpers`, `fuser` on the lock empty; and after the boots below, `fuser /tmp/taaj-test64*.lock` shows nothing of this test's.
9. **The boot test's helpers acted on the last run's log** (a test bug; it was run 2's failure too, not the 12 s of bug 6).
   - *Evidence:* run 4 failed as run 2 had, "ghost2.local (TTL 255) was not found", and mdnsd's status after the flood said `received 11 ... flooded 0`, where run 3's said 2074 with the flood counted. The hostile sender's `hostile.log`, and the host side's `resolved.txt` (`Failed to resolve host name 'taaj-2.local': Timeout reached`), were written at 20:38, as the helpers started, before the machine had booted.
   - *Cause:* the hostile sender waits for `== ghost ==` and `== flood ==` in the boot's log, and the host side for `announced: `; `build/mdns64.log` still held the last run's until qemu-boot.sh began the new one, so whether they waited depended on which started first.
   - *Fix:* the old log is deleted with the work directory, before any helper starts.
   - *Proof:* run 5 (below).

## Tests (only what ran)

On MaK-WSL, 2027-01-01, each under the build lock (the machine shared with about nine other sessions).

- **Host tests:** `mdns` 45 passed (the reader, writer, cache with a fake clock, querier, responder - probing, the tie-break both ways, conflicts and renames, announcing, answering, known answers, §7.3, TC, legacy unicast, goodbyes, rate limits, the packet-size checks, escaping); `ipp` 11 passed (RFC 8010's examples - Print-Job and its answer, Get-Printer-Attributes, collections - byte for byte, hostile input, PWG Raster both ways, code 128, a page a line at a time); `net` 229 and 13 passed (multicast taken only while bound, TTL 255, on-link unicast only, no broadcast, IPv6 link-local pinned, fragments to the group dropped, `net.mdns`'s three requests); servicefile's `user_files` 10 passed (every handle granted or served is in init's `named`); `kernel/abi` 166 passed (MdnsDatagram).
- **Coverage** (`tools/coverage.py mdns ipp net`): mdns 95.9% of 1479 lines, ipp 90.0% of 429, net 97.3% (its floor 97); the floors `mdns 95` and `ipp 90` added to tools/coverage-floor.
- **Fuzz** (`tools/fuzz.sh run 60 mdns ipp`, 2 jobs each): mdns 60 s, 2232 edges, corpus 133, no crash; ipp 60 s, 602 edges, corpus 608, no crash. (`fuzz.sh run` with targets named now builds only those: the whole build stopped on `bt_classic`, broken on main, not this step's - TheJat-WSL fixes it on `bt-fuzz-fix-1`, d88be02ab, left to that branch. The two meet at merge: bt-fuzz-fix-1 changes the target, this branch `fuzz.sh`'s build step; no conflict is expected, but whoever merges the second should run `tools/fuzz.sh build` once.)
- **Boots** (MaK-WSL under KVM, each through the machine's two boot slots, `boot2.sh`, its build first under the build lock):
  - `mdns64-test`, run 1 (about 16:17Z): Avahi and ippeveprinter found, three jobs printed, taaj-2 seen by Avahi; failed on `ping` (bug 5) and its own crash check (bug 6).
  - run 2: failed on ghost2.local - taken then for the ghost answers' 12 s (bug 6), but it was bug 9.
  - run 3 (17:36Z): every step right - `linuxpeer.local is 10.0.2.2` and ping's two answers; LinuxSSH browsed and looked up; TestPrinter listed (ipps and ipp), its attributes; the PDF over the IPPS-to-IPP fallback and the JPEG byte for byte as sent (`cmp` with ippeveprinter's spool), the PNG as PWG raster; ghost.local (TTL 1) not believed, ghost2.local (TTL 255) 10.0.2.77; linuxpeer.local found after 2000 hostile packets; `[mdnsd] this machine is taaj-2.local on the link`; Avahi resolved `taaj-2.local 10.0.2.15` and browsed TaajWeb on taaj-2.local:8080 - and failed on its new leftover check, counting a process already gone (bug 8). `fuser` on both boot locks: nothing of this test's; no helper left.
  - run 4 (18:19Z queued, 20:38Z booted): failed on ghost2.local - the helpers had acted on run 3's log (bug 9). No helper left, neither lock held.
  - run 5 (20:42Z queued, about 21:33Z booted): **passed**, every check - ping's answers; LinuxSSH; TestPrinter (ipps and ipp); the PDF (over the fallback) and the JPEG the same bytes in ippeveprinter's spool; the PNG as PWG raster, read back on the host: 2550x3300 at 300 dpi, 1 channel (US Letter, sGray), the picture on 2030 lines from 635; ghost.local not believed, ghost2.local 10.0.2.77; after the flood mdnsd's status `received 2098 ... not TTL 255 49 ... flooded 1895` and linuxpeer.local still found; `[mdnsd] this machine is taaj-2.local on the link`; Avahi resolved taaj-2.local at 10.0.2.15 and browsed TaajWeb on it, port 8080, `path=/`. No helper left; neither boot lock held by it.
  - `netescape64-test` passed (17:56Z: 20988 probes, 0 escapes); `netstress64-test` passed (18:01Z); `boot64-test` passed (18:03-18:17Z). After each, no helper of this test's was left and neither boot lock was held by it.
- **Build:** `make user64` (mdnsd, dns-sd, print, net, init), without warnings after bug 4; `make idl-check`.

## Testing note

A new service (mdnsd) and a new narrow name of net (`net.mdns`), net's multicast, the resolver's `.local` path, and two new commands. What to look at:

- Every boot: mdnsd starts after net (`ps`), says nothing on the link until `setting set mdns.announce yes` (an administrator's), and `net` still starts on machines without a card (recovery: mdnsd does not run, `.local` names fail at once).
- `make mdns64-test AVAHI_ROOT=...` (not in test64; the packages it names unpacked): Avahi and `ippeveprinter` in a network namespace of the user's own. TheJat-WSL and TheJat-VM need the .debs unpacked, and Ubuntu 24.04's AppArmor may refuse unprivileged user namespaces (`kernel.apparmor_restrict_unprivileged_userns`).
- By hand on a real network: `dns-sd -B _ipp._tcp`, `print -l`, `print -a -P NAME`, `print -P NAME -u FILE` to a real printer; `ping NAME.local` of a Mac or a Linux machine; with announcing on, `avahi-browse -a` or `dns-sd -B _services._dns-sd._udp` from another machine.
- netescape64, netstress64 and boot64 for net's changes.
