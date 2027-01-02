# Network settings kept across reboots (net-keep-1, K311)

*Design note, MaK-WSL, 2027-01-02. On settings-net-1 with firewall-1 and dhcp-renew-1 merged in.*

## The gap

settings-net-1 lets an administrator set an interface's IPv4 by hand (AddressSet 32, on a trial the network service undoes by itself unless AddressConfirm 33 keeps it). Nothing of it lasts: a restart of the service or a boot gives every interface DHCP's address again. The journal's "Not done" item 1.

The Wi-Fi networks joined are already kept, by wlan. The firewall's rules are kept in `/etc/firewall` by firewall-1. This note does not change either. It keeps the rest of an administrator's choices for an interface:

- DHCP's or by hand;
- the address and prefix;
- the router;
- the name server;
- static routes out of it.

## Where it is kept: `/etc/network`, not a setting

settings-net-1's journal suggested a guarded setting (`net.ipv4.N` under `GUARDED_PREFIXES`, watched with `taaj::settings::Watched`). This design uses a file instead, in the same way firewall-1 keeps its rules:

1. **Only an administrator can write it.** In a user's session (K108) the system, `/etc` included, is read-only. In an administrator's session a program given `files` can write `/etc`, as `netfilter` does.
2. **A setting's value is too short.** It holds at most 256 bytes (`abi::settings::VALUE_MAX`), and a card's line with its 8 routes is about 460. Splitting one card over several settings would lose the single line that is written whole.
3. **The file can be checked strictly, with a last good copy.** settingsd's file format reads leniently: a bad line is skipped, and there is no last good copy. An address is a setting where "half read" is worse than "not read". The file is parsed strictly as a whole, and damage falls back to `/etc/network.good` exactly as `/etc/firewall` does.
4. **Consistency.** It is the pattern a reviewer already went through in firewall-1: write then rename, `.good`, damaged-file handling, changes refused before the file is read.

Either way the network service reads only: through `files.look`, which it already has, read-only, for `/etc/hosts`.

Trade-off: a running net does not see the file change. That is not needed: the change was made live first, through the service, and only then kept. The one exception is a card that arrives later; see "When it applies".

## The file

One line per interface, keyed by the card's MAC. A line carries at most 8 routes, and the file at most 16 lines and 8 KiB:

```
# /etc/network (net-keep-1): the interfaces set by hand, kept by `route ... --keep` and Settings' Network page; read by the network service at its start and when a card comes.
interface 52:54:00:12:34:56 address 10.0.2.50/24 router 10.0.2.2 dns 10.0.2.3 route 192.168.9.0/24 via 10.0.2.9 route 10.77.0.0/16
```

- **`interface MAC`** comes first: six two-digit hex bytes, colons between, either case, written lower-case. Then **`address A/P`**, required: the prefix is 1 to 30 as `Manual`'s, and the address is read by `net::addressing::parse_address`, the strict reader (no leading zeros). Then optional words:
  - `router R`, at most once;
  - `dns D`, at most once;
  - `route N/P`, optionally followed by `via G`, repeated. P is 1 to 32. Without `via` the route goes straight out of the interface.
- **Identity is the MAC, never the interface's number.** A USB adapter plugged in first, or cards found in another order, never gets another card's address. A card with no line is DHCP's.
- **Comments.** `#` to the end of a line, as `/etc/firewall` since its seventh review. Blank lines are allowed.

### Damage

The file is damaged if any of these holds:

- it is not UTF-8, or has a control character other than tab (CR included);
- it is over 8 KiB;
- a line has a word out of place, or a value that does not read (a MAC, an address, a prefix);
- a word is given twice (`router`, `dns`, `via`);
- two lines name the same MAC;
- it has more than 16 `interface` lines (comments and blank lines are not counted), or more than 8 routes on a line;
- a route's network and prefix are named twice, on one line or on two. Routes are the machine's, keyed by network and prefix alone (`Stack::add_route` replaces one set for the same network), so a route named on two cards' lines would go to whichever card came last.

A damaged file is logged with its line number, like `/etc/firewall`, and `/etc/network.good` is read instead. If that one is damaged or absent too, nothing is kept: every card gets DHCP, and the log says so. The firewall fails closed; the network fails to DHCP, never to no network.

### Invalid entries

A line that reads but describes a setting no machine can have is checked whole, by the same code at save and at boot (`net::kept::Entry::check`, built on `Manual::check`). Such a line is logged and skipped: that card gets DHCP, and the other lines are used. The checks:

- the address must be a machine's;
- the router must be on the address's network, not this machine, not the network's own address or broadcast;
- a route's network must have no bits past its prefix;
- a route's `via` must be on the interface's network and not this machine;
- no route may be a default (prefix 0): the router is the default;
- the MAC must not be a group's (multicast bit) or all zeros.

## Who writes it, and when

A client writes `/etc/network`, never the service: `route`, or Settings' Network page, each in an administrator's session.

1. **The entry comes from the running service.** The client asks net for interface N's state after the change: INTERFACES gives the MAC, address, prefix and router, ADDRESSING gives by hand or DHCP's and the name server, ROUTES gives the routes set on N.
   - By hand: that is the entry.
   - DHCP's: the card's line is removed. Going back to DHCP deletes the kept entry.
   - Because the entry is read back from the service, what is kept is exactly what is in force. The service has already checked it (`Manual::check`), and the client checks it again (`Entry::check`).
2. **Refused while a trial runs on N.** A setting the administrator may still lose must not be kept. The client says "keep or undo the trial first".
3. **Refused at save** (the "would cut the machine off" rule):
   - an entry that fails `Entry::check`, such as a route whose `via` is off the network (the service allows no router off the network anyway);
   - an address already kept for another MAC.
   - **The text to be written is read back with the service's own reader before anything is written** (round 2, R1): `parse`, then `Entry::check` on the card's line. This one rule covers every damage rule, including any added later.
   - A route the service now has on N, which another card's line still names, moves to N's line. It was moved live (`route add` on N replaced it, since the stack keys routes by network), and the other card's line loses it, so route says "the route to X moved from card M's line". Without this, the file written would be damaged (a route named twice) and both copies with it.
   - Lines of other cards are written back as read. A line edited by hand into an invalid setting is skipped at boot either way, so it does not block keeping another card.
4. **The client reads the file, changes that card's line, and writes it.** If `/etc/network` is damaged, it starts from `/etc/network.good` and says so. If both are damaged, it refuses and says how to start again (`rm /etc/network /etc/network.good`). It never drops the other cards' lines silently.
5. **Refused until the service has read the file** (review B1). A new request, KeepReady (44), on "net.admin" only, with the right checked first: NOT_ALLOWED on plain "net" before anything is tried, so no unprivileged program can make net wait 100 ms (round 2, R3). It answers OK once net has read `/etc/network` or found it absent, and TIMED_OUT before that, after one more try of 100 ms. Without it, a keep made while net still waits for the file would read the card as DHCP's and delete its kept line. (44 and not 35-39: firewall-1 left those for the branches in flight. No branch on origin uses 35-39 or 44-49 in `abi::net`.)
6. **Wi-Fi is refused.** The station's MAC stays the same on every network it joins, and a by-hand address fits only one of them. Kept for home, it would leave the machine with no network on every other one (review S1). The client refuses `--keep`, `save` and the page's keep on a Wi-Fi interface (ADDRESSING's CARD_WIFI), and the service skips a line for the station's MAC (logged). Keying by MAC and SSID is a later step (Not done).
7. **The entry is read again at the end** (review N4). INTERFACES is asked again after ROUTES. If interface N's MAC changed meanwhile (a hot card replaced), nothing is written.
8. **Writing:** `/etc/network.new.PID` (each writer's own, so two writers never rename each other's half-written copy: the first code review) is written, then renamed to `/etc/network.good`; the same again to `/etc/network`. This is netfilter's order, so whichever file the service finds is one a writer produced whole. `/etc` not writable (a user's session, a read-only disk): the change holds but is not kept, and the client says so.
9. **Read back** (review N1). After the renames the file is read again, and its line for the card must be what was written. Two writers keeping different cards at once could otherwise lose one card's change without a word. A mismatch is said ("another program changed /etc/network meanwhile: keep again"). netfilter does not need this, because it writes the whole state from the service.

### The commands

`route` (and `netinfo route`, which has no `files` and no `net.admin`, so it is refused) takes a final `--keep`:

- `route address N ADDRESS/PREFIX [via R] [dns S] trial 0 --keep`: set for good and kept, with no trial at all, so route says so.
  - This is the one way a setting reaches the file without being confirmed live first (review S2). Over a network a typo cuts the machine off now and after every boot.
  - The way back: net is not in a recovery start (net.service), so start in recovery and `rm /etc/network /etc/network.good`. `route`'s usage and `documentation/14-networking.md` say so.
- `route address N keep --keep`: the trial confirmed, then kept. A trial's change is kept only once confirmed.
- `route address N dhcp trial 0 --keep`, or `route address N keep --keep` after a trial of DHCP: DHCP's, and the card's line removed. (Plain `route address N dhcp --keep` is on the default 60 s trial, so it is refused, as any `--keep` on a trial.)
- `route address N save`: keep N's current state without changing it (by hand: its line; DHCP's: no line).
- `route add NET/P [via G] on N --keep` and `route del NET/P --keep`: the route changed, then interface N's line written again. For `del`, N is the interface the route was on before it went.
  - Refused with `--keep` when N is DHCP's: routes are kept only with an address by hand, because a route's `via` is checked against the network, which a lease may change.
- `--keep` on a change made on a trial (`trial S`, S > 0) is refused before anything is sent: "a change on trial is kept with `route address N keep --keep`".

### The page

Keep, on the "Keep these settings?" view, confirms the trial (as now), then writes the entry. The status line says one of three things:

- "Kept, also after a restart";
- "Kept until the machine restarts: /etc/network ...why";
- "Kept until the machine restarts: keeping it refused: ...".

Settings' manifest gains `uses files`, and so does route's. In a user's session the page is read-only anyway: it has no `net.admin` and no Keep. It does gain the user's own files there, which it does not use. This is accepted, as for netfilter. A narrower grant (a `files` view of `/etc/network` alone) does not exist in the file service today.

## When it applies (the network service)

- **At start.** After the firewall's file, and before any DHCP is asked, net reads `/etc/network` once, then `.good` if needed.
  - It waits up to 3 s for the file service (`WALL_FIRST_WAIT`), or only 100 ms if the firewall's read has just found the file service not answering (review S7). One start does not wait 6 s.
  - Each entry is applied at its card's own addressing point in `main`, in place of `kept_lease`/`ask_dhcp`: the first card, then the second card, which is added after the firewall's read.
  - An interface set by hand also skips what a lease would give: the fixed-address fallback, the name server taken from the lease, and the lease's time server. A machine whose first card is set by hand gets no network time from DHCP. `timesync` or a time server in settings still works.
  - Each card found at start with a valid line is set by hand, for good, with no trial. Its static routes are added (admin's), and it is logged: `[net] interface 0 (52:54:..): by hand from /etc/network: 10.0.2.50/24, router 10.0.2.2, name server 10.0.2.3, 1 route`.
  - No DHCP is asked for it. A lease kept in the hold for it (dhcp-renew-1's `dhcp.N`) is forgotten, not resumed.
  - The first interface's name server becomes the machine's, as with `route address`.
- **Over a restart of net (K59).** The live setting comes back whatever the file says, because a restart is meant to be invisible (review S3).
  - Each fixed card's way, once it is for good, is kept in the hold as `manual.N` (20 bytes): by hand or DHCP's, the MAC, and for by hand the address, prefix, router and name server. It is written when an interface's way becomes for good:
    - AddressSet with no trial;
    - AddressConfirm keep;
    - a line applied.
  - It is forgotten when the card goes. It is not written for the cards that come and go (the USB adapter, the Wi-Fi station), as `keep_lease`: after a restart they are found again and `hot_changed` applies the file.
  - A service started again takes, for a card with the same MAC:
    - `manual.N` first: by hand, it is set; DHCP's, the file's line is skipped, so a live choice of DHCP over a kept line stays DHCP's (round 2, R2b);
    - then the file's line;
    - then dhcp-renew-1's `dhcp.N`;
    - then DHCP.
  - What it takes back from the hold is checked with `Manual::check` as anything else.
  - Hold writes are owed and sent at a deadline (K146). If net crashes just after a change, the record may be the one before. The file or DHCP then applies: harmless.
  - A trial running at the restart is lost: the hold has the setting from before it. This is the safe way, as a trial's end is.
  - The routes set are not in the hold. As before (K209), a restart keeps no route an admin set, except the kept ones from the file.
  - This also closes most of settings-net-1's "not kept across a restart of the service".
- **File service not answering.** The cards get DHCP as today, since the machine must not wait for ever. The file is tried again every 10 s (`WALL_AGAIN`) until it answers, once, like `/etc/firewall`. When it is read, each interface still DHCP's, and not taken from the hold at a restart, with a valid line is set by hand then, over its lease (its DHCP client let go; round 2, R2a).
  - **Not for ever** (round 2, R5). After 2 minutes unread, net gives up on the file for this run. It says so ("/etc/network not read in 2 minutes: nothing kept is applied until the network service starts again") and stops refusing changes. A machine whose file service never answers, with no disk or a dead files, keeps `route` working as before this step, only without its kept setting.
  - Until the file is read, every address and route change is refused TIMED_OUT after one more try of 100 ms (review S4) - unless that very try reads the file (and applies it), when the change is taken: nothing the file says can come over it then (the first code review), as firewall-1 refuses every rule change while `/etc/firewall` is waited for. The late read would otherwise overwrite them: `set_by_hand` lets an admin's router go, and `add_route` replaces a route to the same network. This covers AddressSet, ROUTE_ADD, ROUTE_REMOVE and GATEWAY_SET; KeepReady says why to the keeping clients.
- **A card that comes (USB adapter, Wi-Fi station).** After `hot_changed` has given it a clean interface, the file is read again (100 ms patience; the last one read if it does not answer). A line for its MAC sets it by hand, and no DHCP is asked.
  - The file is read afresh because a Keep made while the adapter was plugged is newer than the start's copy. If the file service does not answer within 100 ms, the last copy read is used: it may be older than a Keep made meanwhile, and the log says it is the last one read. A `save` on that card could then delete the newer line.
  - This is accepted (round 2, N-c): it needs the file service to stall at exactly that attach and an administrator's save right after, and the log says which copy was used.
  - Each attach can wait up to 100 ms, in the loop. A device flapping needs physical access, and each attach is logged (round 2, N-e).
  - This also closes settings-net-1's Not done 2: an adapter's address set by hand was let go when unplugged. Now a kept one comes back.
- **The Wi-Fi station.** Its line is skipped (see Wi-Fi above). An address set by hand live on the station is not kept in the file, and it stays on the station across networks joined, as settings-net-1 made it.
- **The file's reading is a small state machine** (`net::kept::Reading`: waiting with its next try, read, or given up; ready or not for a change), host-tested: the start, a try, an unreachable file, a late read, giving up. A boot cannot easily hold the file service back, so the late read is proven on the host (round 2, R4).
- **Invalid or unusable at boot.** A line that fails `Entry::check` is logged ("skipped: the router is not on the address's network; DHCP for it") and the card gets DHCP.
  - If the stack refuses a route (no room: 16 routes in all), that route is logged and left out. The address still stands, because the address is what reaches the network.
- **dhcp-renew-1.** An interface set by hand, kept or not, has no DHCP client (`drop_client`). Nothing renews, rebinds, ends or replaces its address, and its link coming back asks nothing (settings-net-1's `link` and `hot_dhcp`).

## What is not in this step

- IPv6 by hand; more than one address on an interface. These are settings-net-1's Not done.
- The page has no editor for static routes: they are `route`'s. The page keeps the routes that are set when it writes the card's line.
- Static routes on a DHCP interface are not kept.
- `route default X on N --keep`: not a command of its own, because the router is the address's setting, changed with `route address`. What is kept is the router in force (INTERFACES' gateway): after `route default X on N`, a later `--keep` on N keeps X. A prefix-0 route set on N makes a keep fail `Entry::check`, with its words.
- Wi-Fi by MAC and SSID.
- A by-hand router is shown with origin "dhcp" in ROUTES (`gateway_origin`). This comes from settings-net-1, not from this step.
- The readers go on reading past 8 KiB and drop the rest: memory is bounded, time is not. `Files::read` has no early stop. This is as `/etc/firewall`.
- A kept line for a card that is not plugged in has no interface number, so only an edit of the file removes it (round 2, N-a).

## Security

- **Writers.** Any program given `files` in an administrator's session, where `/etc` is writable, can write the file, and so decides the next boot's addresses and routes, a static route through a host of its choosing among them. That is net.admin's power at the next boot, the same trust as `/etc/firewall`. A user's session can neither write it nor ask net to change an address: AddressSet needs `net.admin`.
- **The reader.** net reads the file with `files.look` and gains no write right. Whatever the file says goes through the same checks as AddressSet (`Manual::check`) and ROUTE_ADD (`add_route`: network bits, neighbour router), so a hand-edited file can set nothing an administrator could not set by hand.
- **Parsing.** A fixed size limit (8 KiB, read up to the limit plus one byte), so a huge file costs no memory. No recursion, line and word counts bounded. It is fuzzed on the host, and garbage never panics.
- **Denial of service by the file.** The worst case is a valid line that sets a wrong but checkable address. That is exactly what the administrator could type, and it needs `/etc` write access.
  - The safety net for typing mistakes is the trial. `--keep` is refused on a change on trial, and the page keeps only after its trial.
  - `trial 0 --keep` is the exception, said above with its way back.
- **Privacy.** MACs and addresses are not secret on this machine: `netinfo` shows them to any program with `net`. The file is world-readable like `/etc/hosts`.

## Tests

- **Host:** `net::kept` tests.
  - Every word, order and refusal; a round trip through the printer.
  - Damage (with line numbers), duplicates, and limits.
  - Invalid entries skipped and the rest kept; `Entry::check`'s each refusal.
  - Save's refusals (another MAC with the same address), the canonical text.
  - 50 000 fuzzed byte strings and lines never panicking, and fuzzed valid files read back equal.
- **Boot:** `netkeep64-test`, on one disk.
  1. By hand through `route address 0 10.0.2.50/24 via 10.0.2.2 dns 10.0.2.3 trial 0 --keep` and a route kept. The page's Keep path is settingsnet64's, which also checks that the page writes the file.
  2. Reboot on the same disk: the log says it was taken from `/etc/network`. netinfo shows 10.0.2.50/24 by hand with its router, name server and route. `ping 10.0.2.2` is answered, a name resolves through 10.0.2.3, and no DHCP is asked.
  3. `/etc/network` damaged on the host (tfstool) and `.good` given an invalid line: the log says damaged (line N), the last good copy is used, the line is skipped, and interface 0 is DHCP's at 10.0.2.15.
  4. Back to a kept setting, then `route address 0 dhcp trial 0 --keep`: after a reboot, DHCP's.
  - Also covered (review S8):
    - `--keep` on a trial refused;
    - `netsurvive` (net ended and started, K59) on a by-hand machine: the same address after, from the hold;
    - the Wi-Fi refusal: a boot with `wifisim`, where `route address 1 ... --keep` on the station is refused and a line the host wrote for the station's MAC is skipped (logged);
    - moving a kept route to another card, then keeping (R1): host-tested in the client's merge, which is pure (`Kept::keep_card`);
    - a boot with another MAC on the virtio card and a USB adapter (QEMU's usb-net) whose line the host wrote: the virtio card is DHCP's, since the line is not its card's, and the adapter, attached after start, is set by hand from the file with no DHCP asked.
- **Also on the final code:** tcp64, firewall64, dhcp64, netinfo64, boot64, settingsnet64.

## Review

**Round 1** (an independent reviewer, with a security pass): 1 blocker, 8 should-fix, 8 nits.
- **Taken into the design:**
  - B1: KeepReady, so a keep is refused until net has read the file.
  - S1: Wi-Fi refused.
  - S2: `trial 0 --keep` said as it is, with the way back.
  - S3: `manual.N` in the hold.
  - S4: every address and route change refused while the file is unread.
  - S5: a route named twice is damage.
  - S6: the reasons for a file over a setting corrected.
  - S7: the start's order and wait.
  - S8: the boot test's restart, MAC and USB cases.
  - N1: the file read back after writing.
  - N2: the line count.
  - N4: INTERFACES asked again.
  - N5 and N6: said above.
- **Left:** N3, N7 and N8, under "What is not in this step".

**Round 2:** 1 close to a blocker, 4 should-fix, 5 nits. Taken:
- R1: the text read back with the reader before writing, and a route moved live moves its line;
- R2: the hold's `manual.N` records either way, and the late read leaves interfaces taken from the hold alone;
- R3: KeepReady's right checked first;
- R4: the Wi-Fi and moved-route tests, and the late read proven on the host;
- R5: giving up after 2 minutes;
- N-a, N-b and N-d: said above;
- N-c and N-e: accepted in writing.

**Round 3:** clean - no blocker, no should-fix; the security pass found nothing open. 4 nits, all taken:
- 1: once net has given up on the file, KeepReady answers UNREACHABLE (not TIMED_OUT), and the client says to start the network service again rather than "try again in a moment";
- 2: a router changed (`route default X on N`) on an interface set by hand for good refreshes its `manual.N`, so a restart keeps it;
- 3: `route del ... --keep` needs the route in the service's table; one the file names that the service lacks is dropped by `route address N save` (said in `route`'s help);
- 4: a malformed admin request can cost the 100 ms try before it is refused - admin only, left as it is.

**The first code review** (after the code; in the journal) changed the design in four small ways:
- a writer's copy has its own name (`.new.PID`). The read-back narrows the race between two writers but does not close it: two administrators keeping two cards in the same instant can still lose one line, and neither is told. A lock in the file service would close it; not in this step;
- a change whose extra try reads the file is taken;
- the kept routes follow the card's network (address and prefix), not its whole setting, at a restart and at a late read;
- `route ... --keep` checks that the setting can be kept before it changes anything.
