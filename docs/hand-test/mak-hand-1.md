# mak-hand-1: MaK-WSL's finished branches, together, for the user's hand test

*MaK-WSL, 2027-01-02.* One branch holding every MaK-WSL branch that was
finished and unmerged on 2027-01-02, merged (never rebased) onto main
(fab70a843; TheKernel dfa23ac3a), for the user's hand test in VMware.
TheJat-WSL merges it with its own branches and makes the VMware disk.
It is not a batch, and it is not for main: its one job is to be a correct,
bootable whole. Each merge merged the branch's kernel commit into
TheKernel's `mak-hand-1` too, and the superproject points at that merge.
The bootloader is 2e78afb42 on every branch: nothing to merge.

## The branches, in the order merged

| Group | Branch | Tip merged | Merge commit |
|---|---|---|---|
| 1 | test-robust-1 | 5d0e06199 | 24dfab456 |
| 1 | quick-tests-1 | c3482892d | 2bf13c108 |
| 1 | accept-keep-1 | e4eb7a356 | 010b733c2 |
| 1 | os-audit-1 | 4a4af81e3 | f4179544c |
| 1 | rows-fix-mak-1 | 189a80d43 | 1d493d179 |
| 1 | escape-newest-1 | 3b1f7abbf | f1e82c00c |
| 1 | k170-loong-1 | 517dcadb2 | 7f9bdfe1d |
| 1 | speed-read-1 | aeeb85de1 | 816528d81 |
| 1 | k180-hib-1 | ce4f01700 | e3daf6734 |
| 2 | look-1 (holds stack-batch-2) | 6b6d3d908 | 350010398 |
| 2 | look-2 | 637b8a2e9 | 302cd8175 |
| 3 | widgets-1 | 04572272c | 2d1649935 |
| 3 | installer-gui-1 | f14f44b53 | 00c857edb |
| 3 | contacts-1 | 7d7721e1e | 7ad3e6f4b |
| 4 | app-template-1 | 2bb0e2c00 | 657f86d11 |
| 4 | sdk-1 | 4bba02bf4 | be07f4665 |
| 4 | publishers-1 | e3658ff95 | 716d513d2 |
| 4 | ddk-1 | 714387278 | cc1a6180a |
| 4 | ddk-2 | 41fe5ccd0 | a253c77b2 |
| 5 | net-keep-1 (holds settings-net-1, firewall-1, dhcp-renew-1) | 8d2577fed | 20248f775 |
| 5 | wireguard-1 | 27ad37c77, then its fix ce65ae29b | 7fe3a95ce, 507f6eff2 |
| 5 | mdns-1 | d059dfd6a | ba29c2dc1 |
| 5 | smb-1 | 87fbe2349 | 1d88f49a3 |
| 5 | igb-1 | 3781f117c | ef5407f71 |
| 6 | appstore-1 | 2b2ad149d | 4154516d6 |
| 6 | pdf-1 | 521b9dea3 | 06afc68ed |
| 6 | backup-1 | 7be96b894 | 6d47f1725 |
| 6 | i18n-1 | 0fdb34f91 | 6ecc47529 |
| 7 | map-limit-1 | b019015c5 | ceea205da |
| 8 | libc-conf-1 (holds webkit-libc-2, random-failsafe-1, box-allowlist-1) | e069a18f0 | 2d0cbd6de |
| 9 | map-limit-1's own fix (its bug 8, its lane rows) | 5bfb6eea1 | 97e95bcbd |

speed-read-2, speed-write-1, settings-net-1, firewall-1 and dhcp-renew-1
were not merged on their own: those that are finished come inside the
branches above.

## What each merge resolved

Each merge commit's message says it in full. Here are the ones that took
more than keeping both sides.

- **accept-keep-1:** its commit says "No conflicts." That is wrong: there
  was one, in docs/who-does-what.md's rows, and both rows were kept.
- **look-1:**
  - `user/src/bin/net.rs`: accept-keep-1's keeping of listeners and
    sockets put on net-fast-4's shards. Listener keeps `unkept` and
    `ringed`, Shared keeps `unkept` and `crashes`, and Service keeps
    `keep_again_at`. `keep_listener(&Shared, &mut Listener)` keeps the
    ringed sixth byte through `keep_checked`, and LISTENER_ACCEPT keeps
    look-1's several-at-once.
  - `kernel64/src/hibernate.rs`: look-1's order (keys before the
    snapshot), with k180-hib-1's `lock` in the header, and salt and lock
    both taken from the answer.
  - The fileserver's changes test and taajfs's volume test were combined.
    `idl/abi.lock` is the union of both sides.
- **installer-gui-1:** speed-read-1's u64 block counts were ported into
  the installer's engine, plan and encryption test.
- **app-template-1:** app-guide.md keeps both sections, and its "Not there
  yet" now points at widgets-1.
- **publishers-1:** the servicefile test expects mnt's 7 clean pages and
  packages' 5.
- **ddk-1:**
  - init's named table is 194.
  - `user/src/start.rs` refuses a publisher's packaged program as a
    driver.
- **ddk-2:** EXPECT_NAMES has mnt.release and drivers.admin.
- **net-keep-1:**
  - Socket has `unkept`, `admin` and `numbered`; Listener has `unkept`,
    `ringed` and `admin`.
  - bind sets `numbered` before the slot is filled.
  - The bound is `SOCKETS + LISTENERS + 2 * CARDS_MAX <= KEEPS_MAX`.
- **wireguard-1:**
  - The tunnel is a new kind of card: `abi::net::CARD_TUNNEL = 3`, shown
    as "WireGuard" on the Network page.
  - A tunnel card that comes back keeps its interface. Any other card
    comes back reset.
  - Its servicefile test was fixed later on wireguard-1 itself (bug 11)
    and merged in.
- **mdns-1:**
  - MDNS_BIND is request 30. The "next free request" note is 45.
  - KEY_MDNS is 12 and KEY_MDNS_SOCKET 13.
  - init's named table is 206.
- **smb-1:** init's named table is 212, and smb, smb.look and smb.admin
  are admin-only.
- **appstore-1:**
  - appstore-1 moved `pkg`'s add, remove, update and fetch into
    `common/pkgops.rs`, which the Software window's service uses too.
    publishers-1's rules were ported there:
    - a publisher's signature (`check_either`);
    - continuity: the same signer, never older, never a system name;
    - a system package's need never met by a publisher's;
    - an update or fetch chosen from the system's packages only
      (`system_only`, `newer`).
  - `pkg publisher add/remove` now take the packages' lock.
  - ddk-1's `drivers` name was given its words in appstore-1's
    `pkg::grants::WORDS`; the const assertion had stopped the build.
  - init's named table is 214.
- **pdf-1 and i18n-1: the toolkit's version.** widgets-1, pdf-1 and
  i18n-1 each took it from 3.2 to 3.3. Here the three are 3.3 (widgets-1),
  3.4 (pdf-1) and 3.5 (i18n-1). The history in app-guide.md says so, and
  the toolkit lock was rewritten by its test. libtaajui stays 1.4:
  widgets-1's, and the other two add nothing to it.
- **i18n-1:**
  - i18n-1's translations were carried into the code other branches
    wrote: Settings' Appearance and Network, Files' opening through the
    desk, the start menu (translated names, "Type to search"), and
    widgets-1's password field.
  - `locale/taaj.pot` was extracted again. `locale/de.po` has German for
    the 11 new strings, including the new apps' names: Kontakte,
    Software, PDF-Betrachter, TheTaaJ installieren.
- **map-limit-1:**
  - Its bounds were put on mem-fast-2's region tree and inline
    protection pieces. No allocation can fail after the room check.
  - ipc-fast-2's copy_between takes its page tables through
    `Process::tables()`, so they are counted.
  - `start.rs` has both HEAD's package names and map-limit-1's tied
    starts.
- **libc-conf-1:**
  - MEMORY_INFO 118 (webkit-1) and PROCESS_LIFELINE 119 (map-limit-1) sit
    side by side.
  - Reserving with an alignment goes through map-limit-1's bound.
  - The frozen .bss is asked in mem-fast-2's `fill_access`.
  - clib's test children and the J89 row were both kept.

### Fixes made after the merges, each its own commit

- **d6572fa12: a WireGuard tunnel's address is never kept in
  /etc/network.**
  - The problem: the tunnel's card has one fixed MAC, and its address
    comes from its configuration. `route address N ... --keep` on it
    wrote a line that then set the tunnel's interface by hand at every
    tunnel up, over a changed configuration.
  - It is now refused at every layer, as the Wi-Fi station is:
    - `net::kept` refuses the line and skips one written by hand;
    - `keep_interface` and `route ... --keep` refuse the tunnel card.
  - Host test: `the_tunnels_card_is_never_kept`.
- **58b4ba9af: KEY_WG_INFO is 11.** wireguard-1 gave it 10, the number of
  net-fast-4's KEY_CONNECTS. They never met, because they are on
  different ports. It now has a number of its own, and the distinctness
  assertion lists both.
- **5ce29eb9 (kernel), 0de06748b: conflict lines left in process.rs.** The
  merge of map-limit-1's kernel was committed with one copy_between
  conflict still marked. The marked block (map-limit-1's old body, which
  ipc-fast-2 had moved) was taken out.
- **979eccd0f: conflict lines left in who-does-what.md.** Four merges left
  twelve conflict lines in docs/who-does-what.md. Every row stays.
- **fd9e6496a: the Makefile's .PHONY line.** libc-conf-1's merge put its
  six tests after the line's continuation backslash, and make stopped.
- **e24402b2 (kernel), bbc833b2a: a zero page read past the bound.**
  The independent review of the merges found that ipc-fast-2's
  `zero_page_read` made page tables without asking map-limit-1's bound
  first (K299). It now calls `tables_refused` first, as every other path
  does.
- **05aec5c85: the Software window's service checks publishers too.**
  The same review found that softwared's install and update compared
  the window's list with `pkgops::system_only` of the list alone. A
  publisher's package could then be taken for a system one. Both now
  pass the publishers in use
  (`system_only(&list, &published_in_use(files, &list))`). The window
  itself does not know the publishers yet. If the two lists differ, the
  service refuses with "look again" rather than act on the wrong one.
- **5983d469c: bigger test disks.** The merged programs (16.9 MB of disk
  programs and 14.9 MB of C programs) did not fit the 32 MiB test disk.
  boot64-test stopped at "pkgtool: bin/xargs: no free blocks". The boot
  test disks are now 64 MiB (16384 blocks), the HTTP and GUI test disks
  80 MiB, and the languages disk 64 MiB.
- **4f511aabb: boot64-test's sector past the end.** It read sector 99999
  to see "no such sector". That was past the 32 MiB disk, but inside the
  64 MiB one, so it read zeros. It now reads sector 9999999.
- **d32aabb3 (kernel), 3991a25fd: lang64-test reaches the Sound page.**
  i18n-1's test pressed Shift+Tab four times from Settings' first button
  to reach Sound. settings-net-1's Network and look-1's Appearance
  buttons come after it, so four reached Wallpaper. It now presses six.
- **b617dafcd: a package's refusal is said once.** publishers-1 checks
  every package again when the keys or the policy change, and emptied
  the list of refused packages to do it. packages64-test's
  `echo hybrid > /packages/policy` then said broken's refusal a second
  time. The list is now kept and marked stale. A refusal is said again
  only if its reason is new. publishers-1 alone had not run
  packages64-test.
- **88fbc8267: netsurvive takes two handles.** accept-keep-1's step 5
  received each handed-over connection with room for one handle. Since
  net-fast-4, `tcp_listen` makes ringed listeners, and net hands over the
  stream's channel and its rings' memory together. Every handover was
  refused ("0 of 128"), and tcp64-test and netkeep64-test failed.
- **4a35c833 (kernel), e7b486dae: wireguard-test opens the tunnel's
  port.** firewall-1's default policy drops anything from outside to a
  port opened through "net", and wireguard binds its port that way. When
  Linux's wg0 moved to port 51822, the firewall dropped it
  (`[net] firewall: dropped in udp 10.0.2.2:51822 > 10.0.2.15:51820 on 0
  (policy)`), and the machine never followed it. The test now types
  `netfilter in accept udp port 51820` first, as lldb-test and
  git-ssh-test do for their ports. A tunnel that breaks by default when
  its peer moves is a product gap. The real fix admits the wireguard
  service's own port, like mDNS's built-in rule, and comes in a branch of
  its own.
- **hibernate-test's machine is 320 MiB.** The kernel's snapshot needs
  as many free frames as used ones, and 4 MiB more. Before the image,
  k180-hib-1 alone used 26555 pages (104 MiB); the merge uses 29097
  (114 MiB). Under UEFI only 225 of 256 MiB is usable, so
  hibernate64-uefi-test's first boot said "the kernel made no snapshot
  (OutOfMemory)". The test's machines are now 320 MiB, and its checks
  read a "31x MiB machine" (9640e4ad in the kernel, 08fea1ff7).
- **call::LAST** (in libc-conf-1's kernel merge): it is raised to
  PROCESS_LIFELINE. map-limit-1 alone leaves it at TIME_PAGE, which abi's
  own test refuses.

### Found, not the merges', left as they are

- pdf-1's viewer starts its renderer with `start`, not map-limit-1's
  `start_tied`. The renderer can outlive a crashed viewer. This is a small
  follow-up for pdf-1.
- The rest of the independent review's findings. Each is safe as it
  stands and worth a follow-up:
  - The Software window is stricter than `pkg update` about taking back
    a name a publisher held: it refuses with "look again".
  - dhcp's and the Network page's keeps use `hold.keep`, not
    `keep_checked`. That is safe under the bound, but a failed keep is
    not tried again.
  - The estimate of the protection pieces' share of the kernel heap is
    low.
  - webkit's `FrozenImage::freeze` uses `with_capacity`, which cannot
    fail softly.
  - `ask_init` would leak `own` if a session were given too. No caller
    does that.
  - `pkg publisher add` takes the packages' lock before it parses its
    arguments.

## The checks

- `make idl-check` passes.
- No two requests of any protocol share a number (net: 24-28, 30, 32-34,
  40-44).
- No two system calls share a number.
- cargo check is clean for user, libc and taajui.
- Host tests that pass:
  - net (342 + 13), pkg (181), pkgtool, servicefile (92 + 10);
  - the installer (37), gui (593 and the toolkit lock);
  - i18n (`make i18n-host-test`), abi (184);
  - kernel64's regions and protections.
- `tools/journal-check.py` and `tools/lanes-check.py` pass. lanes-check
  passes since map-limit-1's fix put K299-K301 in a lane.

## The boots

`make iso64` built the merged tree. `make stick64` made
build/stick64.img. Each boot ran alone, under KVM, through the test
lock (`boot2.sh`), never as test64.

| Boot | Result |
|---|---|
| boot64-test | passed, after 5983d469c and 4f511aabb. Its self-tests include map-limit-1's: "[selftest] mappings: ... reads of reserved memory that made tables refused at its limit; nothing leaked", and "[selftest] lifelines: ..." |
| bigmem64, escape64, raceescape64, kill64, swap64, jit64, pages64 | passed |
| gui64, firewall64, appstore64, contacts64, installer-gui64, pdf64 | passed |
| lang64-test | passed, after d32aabb3 |
| netkeep64-test, tcp64-test (accept-keep-1's netsurvive) | passed, after 88fbc8267 ("128 of 128 connections ... handed over") |
| packages64-test | passed, after b617dafcd |
| wireguard64-test | passed, after 4a35c833 (with `WG=` pointing at wireguard-tools' `wg`) |
| settingsnet64, dhcp64, mdns64 (with `AVAHI_ROOT`) | passed |
| signcheck64, repo64, update64 | passed |
| hibernate-user64-test | passed |
| hibernate64-test, hibernate64-uefi-test | passed, after 9640e4ad (320 MiB machines): 31126 pages (121 MiB) of a 319 MiB machine under BIOS, 32381 (126 MiB) of 318 under UEFI |
| stick64-test | passed: BIOS and UEFI from a USB stick, and the loader reading a SATA CD |

mapflood's read check (the zero-page read fix, e24402b2), in boot64's
log: "mapflood: 9 windows of reserved memory read, then
Some(OutOfMemory); its account 6224 KiB, its limit 6220 KiB". The last
page table may take the account one table past the limit; the self-test
allows that.

## What to try by hand

Log in as the administrator unless a step says otherwise.

- **The look (look-1, look-2):**
  - Settings > Appearance: the accent colour, transparency, corners.
  - At the shell: `display accent green`, `display accent #c0392b`,
    `display transparency off`, `display icons mono`,
    `display cursor dark 3`.
  - The start menu (Ctrl+Escape) should open at once.
- **The UI elements (widgets-1):** in any form, drop-downs, tabs, check
  boxes, sliders and tooltips. Contacts uses most of them.
- **Contacts (contacts-1):** the menu's "Contacts":
  - make a contact;
  - find it, change its phone;
  - export to a .vcf and import one.
- **Software (appstore-1):** the menu's "Software", as the administrator.
  - With no repository set, Ctrl+R says it could not reach one.
    `pkg update SOURCE` at the shell sets one.
  - Install, update and remove a program. `pkg list` agrees.
- **Publishers (publishers-1):** `pkg publisher list`,
  `pkg publisher add NAME FILE` (shows the fingerprint and changes
  nothing), then `... --fingerprint ID`. A publisher's package shows
  "[published by NAME]" in `pkg list`.
- **The PDF viewer (pdf-1):** open a .pdf from Files (or the menu's "PDF
  Viewer"). Try moving through pages, zoom and search.
- **Translations (i18n-1):**
  - `setting set language de`: Settings, Files, the panel and the menu
    come up in German.
  - `setting set language en@pseudo`: every translated string is marked.
  - `setting set language en`: English again.
- **The firewall (firewall-1):** incoming connections are refused by
  default.
  - For SSH: `netfilter in accept tcp port 22`.
  - Then `netfilter` (the list), `netfilter flows`, `netfilter delete N`.
- **The Network page (settings-net-1):** Settings > Network shows the
  interfaces. Set an address by hand on trial, then keep it or let it go
  back.
- **Settings kept across a boot (net-keep-1):**
  - `route address N ADDRESS/PREFIX router R dns D trial 0 --keep`, or the
    page's Keep. Reboot: the address is there again.
  - `route add ... on N --keep`.
  - A Wi-Fi interface or a WireGuard tunnel is refused ("not kept").
- **DHCP (dhcp-renew-1):** `netinfo` shows the lease. Leave it running
  past half the lease: it is renewed.
- **WireGuard (wireguard-1):**
  - `service start wireguard` first: it starts only when asked.
  - For now, run `netfilter in accept udp port 51820`. Without it the
    firewall drops a peer that starts the handshake or moves.
  - `wg import NAME FILE.conf`, then `wg up NAME`, `wg show`, `wg down`.
- **mDNS and printing (mdns-1):**
  - `dns-sd -B _services._dns-sd._udp` lists what the network offers.
  - `ping NAME.local`.
  - `print -l` lists the printers found, and `print FILE` prints to an
    IPP Everywhere printer.
- **SMB shares (smb-1):** `smb mount //SERVER/SHARE user NAME` (the
  password on standard input), shown under /mnt/smb; then `smb list` and
  `smb unmount NAME`.
- **Backups (backup-1):**
  - `backup init REPO` on a spare disk's folder, then `backup run REPO`
    (or `backup run REPO --if-older 24h`), `backup list`,
    `backup compare`;
  - `backup restore REPO latest --to /home/NAME/restored`.
- **The installer (installer-gui-1): on a spare disk only.** It erases the
  disk it is given. Use the menu's "Install TheTaaJ".
  - The disk is chosen and confirmed by name.
  - The first user is made.
  - The disk is encrypted by default.
- **Hibernate (k180-hib-1):** lock the screen, then hibernate. The image
  is sealed while locked; waking asks for the password.
- **The SDK, DDK and app template (sdk-1, ddk-1, ddk-2, app-template-1):**
  on the host, for developers. Nothing new on the machine but packaged
  drivers' `drivers` service.
- **igb (igb-1):** in VMware the card is an e1000 or vmxnet3. On real
  Intel 82576-family hardware, `netinfo` shows an igb card.
- **The rest** (test-robust-1, quick-tests-1, escape-newest-1,
  speed-read-1, map-limit-1, libc-conf-1, accept-keep-1) shows nothing
  new: tests, speed, limits and fixes. A program that maps without end
  gets OutOfMemory and the system stays up. After
  `service restart net`, a program waiting in `accept` still gets its
  connection.
