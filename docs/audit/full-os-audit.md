# The full OS audit: what TheTaaJ has, and what it still needs to be an everyday OS

*Written 2027-01-01 on branch `os-audit-1` (main at fab70a843, entries up to 1592), for the user's question "what else is pending for a full-fledged OS?".*

Every state below was checked against the code on main, or against a branch on origin. A row in `docs/items` was not taken on its word. The branches were read from this machine's copy of origin, as last fetched on 2027-01-01. A fetch was not possible during the audit, so a branch pushed later is not seen here.

The comparison is with an everyday general-purpose OS: a Linux desktop, Windows or macOS, with Android and ChromeOS for reference.

## How to read the states

| State | Meaning |
|---|---|
| **has** | on main: the code exists there, and a journal entry or test covers it |
| **partial** | on main, but a part an everyday OS needs is missing (named in the row) |
| **branch** | built and pushed, not merged; the branch is named |
| **designed** | a design or a claim exists, but no code is pushed |
| **missing** | no code, no branch, and usually no row |
| **later** | the user has put it off ("later", or "on hold") |

"QEMU" means tested only in the emulated PC (or the emulated board). "Host" means tested only by host tests, or against a simulated device.

---

## 1. The summary

### What is strong

- **The core is complete and deep.** It is a capability microkernel with:
  - SMP to 256 CPUs, with per-CPU queues, EEVDF classes and scheduling contexts;
  - IPC measured faster than Linux's pipes;
  - POSIX signals and real-time calls, a pager, swap, copy-on-write, huge pages and memory-pressure reclaim;
  - IOMMU isolation of every DMA driver;
  - restartable services, init and the registry included, with S3 suspend and hibernate.
- **Storage is complete on its own disks.** TaajFS has copy-on-write, checksums, snapshots, clones, repair, compression, quotas, TRIM, resizing and per-user encryption. FAT, exFAT, ext4 and NTFS are read and written.
- **Security has been built in from the start:**
  - manifests for every program, and signed programs and packages;
  - Secure Boot with TheTaaJ's own keys, and the keys sealed to the TPM;
  - an audit log, users and log-in, and disk encryption unlocked at log-in;
  - post-quantum SSH key exchange;
  - fuzzers and sandbox-escape tests.
- **The developer platform works on TheTaaJ itself:** clang and LLVM 23, rustc and cargo, git, CMake and Ninja, Python 3.14, lldb and a profiler. The host-side self-build checks match byte for byte.
- **The desktop has the expected parts:**
  - a compositor and window manager, themes, notifications and a lock screen with a trusted path;
  - IMEs for CJK and Indic scripts, a screen reader, a magnifier and high contrast;
  - a file manager and a file chooser, the Settings app, a terminal with tabs and splits, and virgl/Mesa GL.
  - Qt 6 apps, NetSurf, FFmpeg video, WordGrinder and `sc` are ported.
- **Breadth:** nine architectures boot to a shell (x86_64, AArch64, RISC-V, PowerPC64, s390x, MIPS64, SPARC64, i686, ARMv7, plus RV32). LoongArch's shell is on a branch.
- **Testing:** `make test64` has 334 parts, and there are soak, fault-injection, fuzz and coverage tools.

### The top 10 gaps, ranked by how much each blocks "usable as an everyday OS"

1. **Nothing has ever run on a real PC.** `docs/milestones/real-pc-list.md` says so: "Nothing on this page has been done on a real PC yet". K1 (boot from a stick), K3 (a day's use) and K4 (fix what they find) have no progress. Every driver named below has run only in QEMU or against a simulated device. This includes the I219 and RTL8168 network cards, Intel graphics, the I2C-HID touchpad, the TPM on PTT, S3 wake and AMD-Vi. **Only the user can start this.**
2. **No Wi-Fi card driver** (K218). The whole 802.11 layer is on main: WPA2, WPA3-SAE, EAP, fast roaming and the `wlan` service. It has run only against `wifi::sim`. No radio is driven; the AR9271 and iwlwifi drivers are a design only (entry 613). Bluetooth (K219) is complete in protocol terms, but has run only against a simulated controller. A laptop is therefore limited to Ethernet on the I219 or RTL8168, and neither card has ever been run.
3. **Graphics on real machines.** Intel generations 9-12 have mode setting, tested on a simulated engine only (1393, 1476). **AMD and NVIDIA have no driver**; those machines get the firmware framebuffer. There is no hardware video decoding.
4. **The web browser runs no JavaScript.** On main there are `browse` and NetSurf. WebKit WPE (K235, TheJat-WSL) has only its groundwork pushed: `webkit-libc-1` and `tls12-1`. `webkit-1` itself is not pushed, and its owner estimates "weeks".
5. **The installer is a command that erases a whole disk** (`install --erase-target`, K12):
   - it has no window, and cannot install beside Windows or Linux;
   - it does not ask for the first user;
   - the default encrypted install (K109 decision 3, `k109-3`, `install --plain`) is designed in `docs/design/disk-encryption.md` but never built;
   - Secure Boot works only with TheTaaJ's own keys (no shim, no Microsoft-signed loader), so a stock PC needs its keys enrolled or Secure Boot turned off;
   - AMD's firmware TPM (K296) is refused by the kernel.
6. **Sound on real laptops** (K241): Intel's audio DSP (Sound Open Firmware), used by most laptops since about 2019, has no driver. HDA codecs have only a quirk table, and no real codec has been tried.
7. **Everyday applications are thin:**
   - no PDF viewer;
   - no presentation app;
   - no contacts app;
   - no graphical mail client (`mail` is shell-only);
   - the word processor (WordGrinder) and the spreadsheet (`sc`) run only in the terminal;
   - no window for installing apps: `pkg` is command-line only;
   - no backup tool;
   - the user interface is not translated into any language.
8. **About 50 finished branches are not merged, and M4's finish line is unproven:**
   - batch 2 (`stack-batch-2`, 17 branches) stopped at 330 of 334 with two audio failures not looked at;
   - batch 3 waits for the next test: the graphical log-in, pools, big volumes, durable saves, look-1/2, the SDK, the app template, TLS 1.2 and others (section 14);
   - `self-build-test` and `self-build-again-test` (J97/J25, "TheTaaJ builds itself") have no recorded pass, and their AArch64 forms never ran;
   - the soak test has never run longer than 20 minutes (K213; 24-72 h is planned).
9. **Networking for an everyday machine:**
   - no VPN (wireguard-1 is assigned to MaK-WSL, not started);
   - no mDNS, no printing, no SMB client (mdns-1 and smb-1 likewise assigned, not started);
   - no network page in Settings: everything is `netinfo`, `route`, `wifi` and `netfilter` at the shell;
   - the DHCP lease is never renewed (K30's "Left");
   - no DHCPv6, and the firewall is a stateless filter of incoming traffic only.
10. **Compatibility with existing software:**
    - `fork` is ENOSYS by design, and there is no Linux binary layer (K276: "none for now", the user's U10);
    - libc-test passes 274 of 423 (x86_64) and 269 of 423 (AArch64);
    - apart from Python there are no other popular runtimes (Lua, Perl, Go, Node);
    - GTK is not ported (Qt is);
    - so each program must be ported.

### What only the user can do

- **Go to a real PC** with `docs/milestones/real-pc-list.md`: K1, then K3, at least once. It unblocks gap 1, and shows which of gaps 2, 3 and 6 matter on that machine. Tell a session the PC's exact model first.
- **Call the next full test**, then give the merge yes for batch 2 (on hold since mail 649) and batch 3. Then run `self-build-test` for M4's line.
- **Say when the soak runs** (K213's 24-72 h) and J95's 50 rounds, which need the host and free space on C:.
- **Decisions still open, or put off:**
  - speed work and architecture work are **on hold** (the user, 2027-01-01);
  - K250's outside review is "later, before a public release";
  - a Linux layer is "none for now" (U10); E6 and K215's Windows half are "later";
  - K174 and U6 (real boards) are only if wanted;
  - K217 (AMD and NVIDIA) is parked until there is hardware;
  - whether a Microsoft-signed shim is wanted, so that Secure Boot works out of the box (not asked so far);
  - whether the UI should be translated (no row exists);
  - the quick-test rule proposed in mail 664: every branch passes its quick test before joining a batch.
- **The hand tests** M0-M2 (`docs/milestones/Mn-manual-test.md`), and look-1's list in mail 658. The only milestone tag on main is `m0`.

### Count of items in the tables below

| State | Count |
|---|---|
| has | 117 |
| partial | 32 |
| branch | 12 |
| designed | 5 |
| missing | 20 |
| later | 3 |
| **Total** | **189** |

The rows are counted by the state given first. A row that is "has" with a part on a branch counts as "has". "later" counts only the rows the user put off by name (K250, K276, K174). Speed and architecture work, on hold as a whole, keep each row's own state.

---

## 2. Boot, install, update and recovery

| Item | State | Evidence | Owner / note |
|---|---|---|---|
| BIOS and UEFI loaders, kernel of any size | has | TheBootloader; K130 (146), K131 (143) | QEMU only |
| Installer (K12) | partial | `user/src/bin/install.rs`: `--list`, `--disk N`, `--erase-target`; the installed disk boots by UEFI and SeaBIOS (257, 291, 316; `install64-test`) | Whole disk only; no window, no install beside another OS, no first user asked |
| Encrypted install by default (K109 decision 3) | designed | `docs/design/disk-encryption.md` plans `k109-3` and `install --plain`; `install.rs` has no encryption code | No branch |
| A/B kernels (K132), boot menu (K133) | has | 256, 258; `ab64-test`, `uefi-menu64-test` | K133 left: the BIOS menu's line editor |
| Package updates and repository (J101) | has | `pkg source/update/fetch/rollback` in `user/src/bin/pkg.rs`; 798; `repo64-test` | - |
| System updates and automatic rollback (J102) | partial | `pkgboot.rs` (849), kernel resealing (1344, 1500), the kernel inside a package update (1560) | Left: who runs `kernels try --sealed` in an update; the kernel's version tied to the TPM |
| Recovery mode | partial | a `recovery` word on the boot line: no network, kernel not marked good (`user/src/bin/init.rs`, "a recovery start") | Not the minimal rescue shell K133's row promises; whether it skips log-in is unverified |
| Secure Boot (K107) | partial | the loader checks the kernel's Ed25519 signature against a built-in key and measures it into PCR 9 (349; `bootloader/src/boot/uefi/verify.h`) | Own keys only: no shim or Microsoft-signed loader. Release key waits on K106/K250 |
| TPM 2.0: TIS and CRB start method 7 | has | `tpm2/`, `tpmd.rs`; 886, 894, 1495 | QEMU and swtpm only |
| AMD fTPM, CRB start methods 2 and 8 (K296) | missing | the kernel refuses them: `kernel64/src/tpm2.rs`, "needs ACPI's _DSM ... (not driven yet)" | TheJat-WSL's row, not started |
| Relocatable kernel and kernel ASLR (K135) | has | random slide every boot, from EFI_RNG (316, 854-863, 1053, 1478) | - |
| ASLR for programs and PIE (K25) | has | 255; aslr-c-1 | - |
| Crash record kept through a power-off (K188, K224) | has | 164, 390 | Loader and firmware half QEMU-tested |
| Boot time (K259) | has | desktop 1.15 s, shell 1.16 s under KVM, UEFI, quick self-test (1331) | No Linux figure beside it; speed on hold |

## 3. Kernel and core

| Item | State | Evidence | Owner / note |
|---|---|---|---|
| Processes, ELF loading, spawn | has | `kernel64/src/{process,exec,elf}.rs`; `posix_spawn` | `fork` is ENOSYS by design (`libc/src/system.rs`); `chroot` too (namespaces instead) |
| Threads, TLS, futexes (in shared memory as well) | has | J1, K70 (253), K211 | - |
| Virtual memory: COW, pager, zero page, 2 MiB pages, >512 MiB objects | has | K87, K88, K91-K93, K201 (270-273, 305, 307) | - |
| Swap (encrypted), memory pressure, reclaim | has | E5, K89, K183 (268, 307, 313); `kernel64/src/reclaim.rs` | Not done from 1592: a general guard against reclaim thrashing |
| Kernel objects charged to their maker; no panic for want of memory | has | K85, K103 (268) | - |
| Scheduling: priorities, EEVDF classes, scheduling contexts, group fairness | has | K20, K97-K100 (124, 254, 308, 315) | - |
| SMP: up to 256 CPUs, x2APIC, per-CPU locks, NUMA and offline CPUs | has | K7, K74, K102 (251), K193 (153), K256 (689, 1479, 1480) | K255 (P- and E-cores): partly |
| IPC: channels, ports, call/reply, direct copy | has | K61-K64, K199 (269, 275, 302, 314); ipc-direct-1 (1590) | - |
| Capabilities, rights, device handles | has | `kernel64/src/cap.rs`; K75, K77 (171, 172) | - |
| Signals: POSIX, per-thread, queued real-time, sigqueue | has | `kernel64/src/{signals,sigqueue}.rs`; 1165, 1210 | - |
| Job control and process groups | partial | K45 (1386, 1387): groups that libc starts, Ctrl+Z/C to the job | Each other process is its own group; `setpgid` on a running child is EPERM |
| Time: one-shot timers, clocks, RTC, NTP, time zones | has | K24 (128), K156 (281), J103 (219) | - |
| S3 suspend and resume (K18, K158) | has | 664, 665, 670, 1326; `suspend64-test` | QEMU/KVM only; wake on a real PC untried |
| Hibernate (K245) | has | `kernel64/src/hibernate.rs`; sealed image, several CPUs, resume at that user's log-in (656-681, 954, 1236, 1547, 1592) | Branch `k180-hib-1`: an image made while locked, sealed with ML-KEM. Left: an administrator's session; the resume shown at log-in |
| Hardening: SMEP/SMAP/PAN, separate kernel tables, speculation mitigations, overflow checks | has | K84 (185), K94 (274), K110 (274), K277 (368), K278 (369) | - |
| Shared libraries, `dlopen` | has | `libc/src/dynamic.rs`; K216 and J90 (750-767, 1184, 1186) | - |

## 4. Hardware

"Real?" says where each has run. **Nothing has run on real hardware** (`real-pc-list.md`).

| Item | State | Real? | Evidence | Note |
|---|---|---|---|---|
| AHCI/SATA (NCQ, 4Kn, ALPM, standby) | has | QEMU | `ahci/`; K9 (262, 288, 698-707) | - |
| NVMe (queues, APST) | has | QEMU; APST host | `nvme/`; K8 (262, 287), 701 | - |
| virtio-blk, virtio-net, virtio-gpu, virtio-sound, virtio-console | has | QEMU | `virtio/`; K81 (180) | virtio-input only over MMIO (no PCI on x86) |
| USB: xHCI, EHCI, hubs, selective suspend | has | QEMU | `usb/src/{xhci,ehci}.rs`; K2 (261), 631, 632, 1548 | - |
| USB mass storage, auto-mount | has | QEMU | `usbstorage.rs`; K78 (640-644) | - |
| SD/eMMC (SDHCI) | has | QEMU | `sdhci/`; 620, 625 | - |
| e1000 / 82574L | has | QEMU | `e1000/`; 1549 | - |
| Intel I219 (K5) | has | host only | `e1000/src/pch.rs`, `i219.rs` (737) | QEMU has no model; never run |
| Realtek RTL8168 (K6) | has | host only | `rtl8168/` (738) | 8168B and C/CP only; never run |
| USB network (RNDIS, usbnet) | has | QEMU | `usb/src/{rndis,usbnet}.rs` | - |
| Other common NICs (igb, Realtek 8125, Intel I225/I226) | missing | - | no driver | - |
| HDA sound, HDMI/DP audio | has | QEMU; HDMI host | `hda/`; K47 (265, 292, 722), 1529 | - |
| Sound on real PCs: codecs, Intel SOF DSP (K241) | missing | - | quirk table only (725); no SOF code | K241's later |
| USB audio, speaker and microphone | has | speaker QEMU; microphone never tried | `usbaudio.rs`, `usb/src/mic.rs` (1413) | Audio recording mismatch in batch 2, open (mail 649) |
| Bochs and virtio-gpu mode setting, EDID | has | QEMU | 235, 405, 1073, 1074 | - |
| Intel graphics, generations 9-12 (K217) | partial | host (simulated engine) | `devices/src/intel_display`, `igfx.rs` (1393, 1476) | "Never run on a real Intel display" |
| AMD and NVIDIA graphics | missing | - | K217 "Left" | Parked until hardware (mail 649) |
| PS/2, USB HID keyboards and mice | has | QEMU | `kbd.rs`, `usbhid.rs` | - |
| I2C-HID touchpad, GPIO interrupt (K220) | has | host only | `hid/src/{i2c,touchpad,gpio}.rs` (1278, 1516, 1517) | Never met real hardware |
| Wi-Fi: 802.11 layer, WPA2/3, EAP, roaming (K218) | partial | simulated radio | `wifi/`, `wlan.rs` (1242, 1360, 1361, 1496, 1551-1553) | **No card driver**: AR9271 and iwlwifi design only (613) |
| Bluetooth: HCI over USB, LE SC, bonds, HOGP, classic HID, A2DP (K219) | partial | simulated controller | `bluetooth/src/*` (626-639, 1256-1265, 1471-1473) | Never met a real adapter |
| Camera (UVC) | partial | host only | `usb/src/uvc.rs`: descriptors and frames | No program, no streaming to the screen |
| Printers | missing | - | no code, no row | mdns-1's IPP part assigned (mail 692), not started |
| Sensors: ACPI thermal zones, fans, SCMI (K243) | has | QEMU with fake SSDTs | `acpi_thermal.rs` (659, 1065, 1558) | - |
| ACPI: AML interpreter (K13), `_PRT` routing (K14) | has | QEMU + fuzz | `aml/` (614, 709-711, 990-992, 1279) | - |
| Power button, lid, battery (K15, K17, K159) | has | QEMU with fake SSDTs | `acpi_{battery,lid,ec}.rs` (264, 660-671, 867, 1274) | - |
| CPU C-, P-, T-states (K157) | partial | QEMU + host | `acpi_{cstate,pstate,cppc}.rs` (674-678, 1066, 1273, 1489) | Left: a P-state policy, per-domain caps |
| Device power states (K83), power profiles (K246) | partial | QEMU; APST host | 701, 702, 631, 1549; 655, 1062-1064 | Left: PME, other NICs, `_S0W` |
| IOMMU: VT-d, AMD-Vi, SMMUv3, RISC-V (K27, K221) | has | QEMU | `kernel64/src/{vtd,amdvi,smmuv3,riscviommu}.rs` (317, 435-439, 1403, 1518) | AMD-Vi remapping "not confirmed by the hardware" |
| Hardware watchdog (K223), USB 3 debug port (K226) | has | QEMU | 735, 619 | Debug port needs a real PC (QEMU has none) |
| The real-PC test (K1, K3, K4) | missing | - | `docs/milestones/real-pc-list.md`; no progress in the rows | **The user's** (U4) |

## 5. Storage

| Item | State | Evidence | Owner / note |
|---|---|---|---|
| TaajFS: COW, checksums, directories by hash, free map on disk, 64-bit | has | J72-J75 (230, 282) | - |
| Snapshots and clones (J114) | has | 472, 805, 806; `snap.rs` | Left: promoting a clone |
| Repair and scrub (J116) | has | 473; `scrub.rs` | - |
| Compression, quotas, TRIM (J117) | has | 475, 476 | - |
| Grow and shrink, online too (J118) | has | 474, 478, 481, 812, 813 | - |
| Attributes, indexes, live queries (J111-J113) | has | 358, 471, 468 | - |
| Per-user and whole-disk encryption (K109, K184) | has | 802-804, 842, 843, 1131-1133, 1337, 1338 | Installer half designed only (section 2) |
| Pools across disks: mirrors, stripes, resilver | branch | `fs-pool-1` (83 commits, holds `fs-big-1`) | TheJat-WSL, for batch 3 |
| Volumes to 8 EiB, files to 16.4 PiB | branch | `fs-big-1` (52 commits) | TheJat-WSL, for batch 3 |
| Durable saves (write, then rename) | branch | `durable-saves-1` | TheJat-WSL, for batch 3 |
| Small files as fast as ext4 (J115) | partial | stat 14.8 µs against Linux's 0.59; small read 68 against 1.3 (1590) | speed-read-1/2 and speed-write-1 on branches; speed on hold |
| FAT12/16/32 (J68) | has | `fat/`, read-write (248, 320) | - |
| exFAT, ext4, NTFS (J119) | has | read-write, read-only when dirty or hibernated (`mnt.rs`; 488, 650-652, 808-810) | - |
| Removable media, auto-mount (J67) | has | sticks at `/mnt/usb` on plug-in (644); other disks (1339) | - |
| Files kept through a disk driver restart (K186) | has | 328 | - |
| Backup tool | missing | no program, row or branch | - |
| Network file systems (SMB, NFS) | missing | smb-1 assigned to MaK-WSL (mail 692), no branch | MaK-WSL |

## 6. Networking

| Item | State | Evidence | Owner / note |
|---|---|---|---|
| TCP/IP: window scale, SACK, keepalive, fragments, routes, offload, rings | has | `net/`; K35 (311), K57 (310), K58 (281), K54 (312, 503), 1585, 1586 | - |
| IPv6 with SLAAC, DAD, ND | has | `net/src/stack6.rs` (319); AAAA (505) | - |
| DHCP (K30) | partial | `net/src/dhcp.rs` (279); asked again when the link comes back (K32, 310) | **The lease is never renewed** (no renew code in `net/` or `net.rs`) |
| DHCPv6 | missing | - | - |
| DNS, `/etc/hosts`, getaddrinfo | has | `net/src/{dns,hosts}.rs` (279, 505) | - |
| NTP | has | `net/src/ntp.rs`, `timesync.rs` (281) | - |
| Firewall | partial | `netfilter.rs` (280): incoming by network, protocol, port | Not stateful; no outgoing rules |
| TLS 1.3, Mozilla roots, expiry checked | has | `tls/` (323, 508, 509, 788, 898) | No OCSP or CRL revocation |
| TLS 1.2 and ALPN | branch | `tls12-1` (7 commits) | TheJat-WSL, for WebKit |
| SSH client and server, PQ key exchange (K185) | has | `ssh.rs`, `sshd.rs`, `logind` (797, 910-919, 1155-1177, 1554); `ssh/src/kex.rs` mlkem768x25519 | sshd starts when asked, not at boot; `ssh-pq-tests-1` (tests) on a branch |
| HTTP client and server | has | `http/`, `httpd.rs` (K38, 310) | - |
| Accept kept across a net restart | branch | `accept-keep-1` (2 commits; 128 of 128) | MaK-WSL |
| Faster TCP (net-fast-3/4/5), connections (speed-conn-1) | branch | `net-fast-3`, `-4`, `-5`; `speed-conn-1` | Speed on hold |
| Wi-Fi configuration | partial | `wifi`, `wlan` commands | No card (section 4) |
| VPN (WireGuard) | designed | brief in mail 692, assigned to MaK-WSL | Not started |
| mDNS / DNS-SD | designed | mail 692 | Not started |
| Proxy settings | missing | - | - |
| Network settings page in the GUI | missing | `settings.rs` has no network page | Shell only: `netinfo`, `route`, `netfilter` |

## 7. Security

| Item | State | Evidence | Owner / note |
|---|---|---|---|
| Users and text log-in (K108) | has | `shell/login.rs`, `logind.rs` (839-852, 1160, 1172) | - |
| Graphical log-in screen, Log off, Shut down/Restart | branch | `login-screen-1` (10 commits), `login-followups-1` (15) | TheJat-WSL, for batch 3 |
| Lock screen, trusted path (K125) | has | `gui/src/{trusted,limits,idle}.rs` (1240, 1412, 1510) | - |
| File permissions | partial | owner, group and mode stored (J76, 282); access is by the file service's views per user (`docs/design/users.md`) | Mode bits are not enforced, by design |
| Capabilities and manifests per program (K105) | has | 147 manifests in `user/manifests/` (298) | - |
| App sandboxing | has | manifests, a per-program namespace (J62, J63) | No portal-style per-request grants |
| Signed programs and packages (K106, J98) | partial | `/bin/signed`, developer keys, release root, revocation list (851-909, 1123, 1124, 1340) | Left: an offline root, certificate expiry, revocation carried by updates, a publishers' key list (sdk-1's question) |
| Update trust chain | has | signed index and packages, no downgrades, kernel signed and measured, keys sealed to PCRs 0/4/7/9 (J101, J102, 1500) | - |
| Audit log (K113) | has | `auditd.rs` (301) | - |
| Key service sealed to the TPM (K182) | has | 327, 852, 885, 887 | - |
| Encrypted swap (K183), hibernate image sealed | has | 313; 680, 681, 1547 | ML-KEM for a locked image: branch `k180-hib-1` |
| Post-quantum: SSH, TLS, package signatures, keyring | has | `ssh/src/kex.rs`; pkgsig-pq-1, keyring-pq-1 | Our own ML-KEM/ML-DSA taking over is later (K180, the user) |
| Fuzzing: system calls, parsers, sandbox escape (K104, K189, K248) | has | `fuzz.rs`, about 60 host targets in `fuzz/`; 387-1118 | Branch `escape-newest-1` (2 commits, 2026-12-18) is in no row |
| Linux's past bugs checked (K249) | has | `documentation/16-security.md`; 387 | - |
| Outside security review (K250) | later | the user, 2026-12-29: before a public release; `docs/security/review-packet.md` | - |

## 8. Desktop

| Item | State | Evidence | Owner / note |
|---|---|---|---|
| Compositor and window manager | has | `wm.rs`, `display.rs`, `gui/src/{wm,compose,desktop}.rs` (175) | - |
| GPU-drawn screen (virgl, K229) | has | `virtio/src/virgl.rs` (1375, 1376, 1411, 1531) | QEMU |
| OpenGL (Mesa softpipe and llvmpipe) | has | `ports/mesa` (1370-1373, 1519) | - |
| Vulkan | partial | lavapipe static (1392, 1519) | No loader; no AArch64 llvmpipe |
| Themes: dark/light, wallpaper, subpixel text | has | `gui/src/{theme,look,animation,wallpaper}.rs` (K231) | - |
| Accent, shadows, glass, animations, theme packs, cursor and icon themes | branch | `look-1`, `look-2` | MaK-WSL, for batch 3 |
| Toolkit: label, button, field, list, tree, grid, menu, dialog, form; C API | has | `gui/src/{widgets,toolkit}.rs`, `libc/include/taaj/ui.h` (231; K275) | - |
| Toolkit: drop-down, radio, tabs, progress, slider, spin box, tooltip, toolbar, status bar, pickers | designed | "Not there yet" in the app guide on `app-template-1`; `widgets-1` claimed (mail 661) | MaK-WSL; no branch pushed |
| App template and guide | branch | `app-template-1` (`tools/new-app.py`) | MaK-WSL |
| Accessibility: keyboard-only, high contrast, magnifier, sticky/slow keys | has | K127 (229, 239, 240, 1077) | - |
| Screen reader | partial | `speech/`, `say.rs`, `gui/src/spoken.rs` (352) | English only |
| Input methods: Chinese, Japanese, Korean, Indic | has | `ime.rs`, `imedict/` (409-606, 1307, 1409, 1474) | Left: conversion quality |
| Fonts: DejaVu, Noto CJK and Indic on demand | has | `ttf/`, `fonts/` (K117, 243) | - |
| UI translated into other languages | missing | no gettext or catalogues, no language setting, no row | - |
| Notifications | has | `notify.rs` (229) | - |
| Settings app | has | `settings.rs`, `settingsd.rs` (301) | No network or users page |
| File manager | has | `fileman.rs` (320, 1401) | Opening through the desk: `files-launch-1` in batch 2 |
| File chooser (K279) | has | `chooser.rs` (594-604, 1402, 1506) | - |
| Multi-monitor and HiDPI (K232) | partial | 227, 1394, 1395, 1474, 1544 | Left (1544): toolkit drawing at scale, removing a middle monitor, touch placement |
| Qt 6 apps | has | `ports/qt` (1528, 1564) | - |
| GTK apps | missing | - | "Later" in K275 |

## 9. Applications

| Item | State | Evidence | Owner / note |
|---|---|---|---|
| Terminal (tabs, splits, scrollback, search, mouse) | has | `term.rs`, `console/` (K269-K274, 521+) | - |
| Text editor | has | `edit.rs`; `notes` (C) | - |
| Web browser without JavaScript | has | `browse.rs`; NetSurf (`ports/netsurf`, 1266-1269) | - |
| Web browser with JavaScript (WebKit WPE, K235) | branch | groundwork only: `webkit-libc-1`, `tls12-1`; `webkit-1` not pushed | TheJat-WSL; "weeks" (mail 689) |
| Audio player | has | `play` (WAV, FLAC, Opus, Vorbis, MP3, AAC, MIDI); `player` window (WAV) | - |
| Video player | has | `video` (MJPEG, 592); `vplay` over FFmpeg: H.264, VP9 (1491-1493) | Software decoding only |
| Image viewer, paint | has | `view.rs`, `paint.rs`; PNG, JPEG | No GIF, WebP or BMP in `image` |
| PDF viewer | missing | - | - |
| Word processor | partial | WordGrinder in the terminal (1527); `docread` reads ODT/DOCX (1536) | No windowed word processor |
| Spreadsheet | partial | `sc` in the terminal (1391) | - |
| Presentation app | missing | - | - |
| Calculator, clock, calendar | has | `calc.rs`, `clock.rs`, `calendar.rs` | - |
| Mail | partial | `mail.rs`: SMTP and IMAP over TLS, shell only | No window |
| Contacts | missing | - | - |
| App store / package window | missing | K236's "window for installing programs" left; `pkg` is command-line only | - |
| Backup app | missing | see section 5 | - |

## 10. Developer

| Item | State | Evidence | Owner / note |
|---|---|---|---|
| clang, lld, libc++ (LLVM 23) on TheTaaJ | has | `ports/llvm`; J14 (340), J110 (1153) | aarch64-clang/-llvm/-rustc skipped in batch 1's test ("not built") |
| rustc, std, cargo | has | `ports/rust`, `ports/rustc`, `ports/cargo`; J15, J21, K261 (515, 1512-1514) | - |
| tcc, nasm | has | `ports/tcc`, `ports/nasm` (334) | - |
| TheTaaJ builds itself (J97, J25) | partial | repro and selfbuild steps merged (1167, 1190-1200, 1206); host plan tests 246/246 and 236/236 byte for byte | **`self-build-test` and `-again` never passed**; AArch64 forms never ran |
| Python 3.14 (K264) | has | `ports/python`; 84% of the host's test cases (513, 1201, 1202, 1485) | - |
| Other languages: Lua, Perl, Go, Node | missing | not in `ports/` | - |
| git (K260), CMake and Ninja (K263) | has | `ports/git`, `ports/cmake`, `ports/ninja` (385, 386, 876, 899) | - |
| Debuggers: kernel gdb stub, lldb native and remote (K142, K198, K262) | has | 170, 184, 519, 1152, 1348, 1541 | - |
| Profiler, tracing, `top` (K139-K141) | has | 167-169 | - |
| SDK | branch | `sdk-1` (on look-1): `make sdk`, the `taaj-sdk` command, sysroots for both CPUs, samples, `sdk-test` | MaK-WSL. Left: std for apps, AArch64 `run`, non-Linux hosts, a stable API promise |
| DDK (driver kit) | designed | `ddk-1` claimed in mail 664; not pushed to origin | MaK-WSL, in progress |
| Documentation | has | `documentation/01-19`, `docs/using-taaj.md`, `docs/protocols/` | - |

## 11. Compatibility

| Item | State | Evidence | Note |
|---|---|---|---|
| POSIX libc | partial | libc-test 274 of 423 (x86_64), 269 of 423 (AArch64): `tools/conformance-*.txt` (2026-12-04); 92 do not build (for example no `aio.h`) | - |
| `fork` | missing | ENOSYS by design (`libc/src/system.rs`) | Programs must use posix_spawn |
| Shared libraries, `dlopen` | has | K216, J90 | - |
| termios, pseudo-terminals, job control | has | J85 (341), pty-2 (1157), K45 | - |
| Linux binary compatibility (K276) | later | U10, the user, 2026-12-09: "none for now" | - |
| Ported software | has | `ports/`: bearssl, cargo, cmake, docread, expat, ffmpeg, git, hacl-blake2s, llvm, mesa, minizip, mldsa-native, mlkem-native, monocypher, nasm, netsurf, ninja, pdcurses, pdpmake, python, qt, rust, rustc, sc, tcc, wordgrinder, zlib | Each port is by hand |

## 12. Reliability

| Item | State | Evidence | Note |
|---|---|---|---|
| The full test (`make test64`) | has | 334 parts (`docs/stack/stack-batch-1.md`). Batch 1: 332 of 334, then fixed and merged (1583-1592) | Batch 2: 330 of 334, on hold (mails 646, 649) |
| Host tests, Miri, coverage, unsafe lint | has | K187 (134), J96 (137), K112 (121) | - |
| Soak test (K213) | partial | `make soak64` (382) | Never longer than 20 min; 24-72 h waits for the user |
| Faults injected (K214) | partial | `soak-faults-1` (828), `faults64` 10 runs | 500 runs not done |
| Crash reports: kernel panic, programs, crash record | has | K137 (122), K138 (165), K188 (164), K224 (390) | - |
| Service restarts, init and the registry too (K143-K148, K204, K59) | has | 296-300, 323, 404, 585 | accept-keep-1's Not done: display, term and the registry under load |
| Flaky tests (J95, K50, K52) | partial | fixes merged | J95's 50 rounds not run |
| Known open failures | partial | audio recording mismatch (batch 2); a paced click ~15.5 ms early (mail 658) | - |

## 13. Performance against Linux (the user: speed work on hold, 2027-01-01)

| Item | State | Latest figures (TheTaaJ against Linux) | Journal |
|---|---|---|---|
| Program start (K212) | has | posix_spawnp+waitpid 267 against 346 µs: faster | 1589, 1590 |
| IPC (K251) | has | pipe between threads 4.7 against 11.3 µs; between processes 10.4 against 11.4 µs: faster | 1590 |
| TCP throughput (K228) | partial | 2 CPUs on the tap: out 1920 against 2082 MB/s, in 2496 against 2555; new connections 4090 against 7107 per s; 1 CPU without vhost 1.6-2.6x behind | 1586; net-fast-3/4/5 branches |
| Small files (J115) | partial | stat 14.8 against 0.59 µs; small read 68 against 1.3 µs; append 4 KiB 365 against 1.09 µs | 1590; speed-read-1 brings small read to 21.4 µs (branch) |
| Thread wake on a busy machine (K252) | partial | kernel part merged (1368, 1369, 1569) | PCID tags wait for real-hardware numbers |
| Boot (K259) | has | 1.15 s to the desktop under KVM | 1331; no Linux figure |

## 14. Platforms (the user: architecture work on hold, 2027-01-01)

| Platform | State | Shell / disk / desktop | Evidence |
|---|---|---|---|
| x86_64 (Tier 1) | has | yes / yes / yes | QEMU only |
| AArch64 (Tier 1) | has | yes / yes / yes | QEMU only (K168: not every Tier 1 test yet) |
| RISC-V 64 (K169) | has | yes / yes / screen and input (432); desktop unverified | 423-441, 864; six boot tests in test64 |
| LoongArch64 (K170) | branch | kernel on main (442, 1356); user space and shell only on `k170-loong-1`; no disk | MaK-WSL; on hold |
| PowerPC64 LE (K171) | has | yes / yes / no | 1357, 1447-1449 |
| s390x (K172) | has | yes / virtio-ccw / no | 1426, 1429, 1438-1444 |
| MIPS64, SPARC64 (K173) | has | yes / yes / no | 1427-1445, 1462 |
| i686, ARMv7, RV32 (K175) | has | yes / yes / no | 1423-1456 |
| Real boards (K174) | later | - | U6: only if the user wants them |

## 15. What is waiting on branches

These are the branches that main does not contain, pushed since 2026-12-26, and what each brings:

- **Batch 2, frozen and on hold** (`stack-batch-2`, the 17 branches of mails 666-667): gaps-1, wordgrinder-doc-1, files-launch-1, swap-readahead-1, net-fast-3, net-fast-4, fs-meta-1, fs-bulk-1, fs-bulk-2, fs-small-1, mem-fast-1/2/3, ipc-fast-2, crypto-fast-1/2, gui-fast-1. Its fixes are in batch2-files-fix-1, batch2-gui-fix-1 and batch2-swap-fix-1.
- **Batch 3's candidates, finished:**
  - TheJat-WSL's:
    - login-screen-1 and login-followups-1;
    - fs-big-1 and fs-pool-1;
    - durable-saves-1 and swap-restart-1;
    - paged-hang-fix-1 and webkit-libc-1;
    - tls12-1, ssh-pq-tests-1, fs-cache-1 and wake-fast-1.
  - MaK-WSL's:
    - look-1 and look-2;
    - app-template-1 and sdk-1;
    - quick-tests-1, test-robust-1, accept-keep-1, k180-hib-1 and k170-loong-1.
- **Unfinished, or on hold:** speed-read-1, speed-read-2, speed-write-1 (4 of 12 boots run), speed-conn-1, net-fast-5, boot-fast-1 and boot-fast-2.
- **Older and unlisted:** escape-newest-1 (2026-12-18), which no row mentions.
- **Claimed or assigned, nothing pushed:** webkit-1 (TheJat-WSL), widgets-1 and ddk-1 (MaK-WSL), wireguard-1, mdns-1 and smb-1 (MaK-WSL, mail 692).

## 16. Rows whose status disagrees with the code

### 1. "Unmerged" branches that are on main

53 rows in `docs/items` still call a branch "unmerged" (or "Built, unmerged") when its journal has a number on main. The check: each branch named beside "unmerged" in a row, against `docs/journal/<number>-<branch>.md`. 42 rows have no note saying so:

J25, J57, J59, J67, J97, J102, J110, J115, K13, K27, K45, K76, K80, K94, K106, K109, K133, K180, K184, K185, K211, K216, K217, K221, K223, K229, K234, K248, K252, K253, K254, K256, K261, K262, K264, K268, K269, K270, K271, K274, K279, K284.

The other 11 carry the 2026-12-23 note that "older 'unmerged' notes above are stale": K17, K79, K83, K157, K158, K220, K236, K243, K245, K246, K272.

For example: J97 and J25 list repro-1, repro-2 and selfbuild-1 to -7 as unmerged; they are entries 1167 and 1190-1200. K284 lists hwcap-1; it is entry 980.

### 2. Other disagreements

| Row | The row says | The code says |
|---|---|---|
| K219 Bluetooth | "Left: pairing (LE SC), bonds, HOGP, classic HID, A2DP, vendor firmware" | all of them on main: `bluetooth/src/{smp,bonds,hogp,hidp,classic,a2dp,sbc,firmware}.rs` (1256-1265, 1471-1473) |
| K217 graphics | the 2026-12-23 audit line: "Left: Intel/AMD/NVIDIA drivers" | Intel mode setting on main (1393, 1476); AMD and NVIDIA are indeed missing |
| K235 browser | "Left: NetSurf in a window, over TheTaaJ's TLS, images and fonts" | on main: `ports/netsurf/taaj-{fetch,image,font}.c` (1266-1269) |
| K236 applications | "Left: ... an office suite"; office-1 unmerged | sc, WordGrinder and docread on main (1391, 1527, 1536) |
| K275 toolkit | "Left: ... GTK/Qt" | Qt on main (1528, 1564); only GTK is missing |
| K232 monitors | "Left: per-monitor scale, drawing at scale, placement, hotplug" | most merged (1394, 1474, 1544); only 1544's Not done remains |
| K12 installer | "Left: BIOS boot of it" | done in boot-3 (316): `install.rs` calls `bios_boot`; `install-test.sh` boots it by SeaBIOS |
| K109 encryption | "Built" | the installer half its design plans (`k109-3`, `install --plain`) was never built |
| K133 boot menu | a recovery entry is "a shell with nothing started but what is needed" | the recovery start is a normal start with no network and the kernel not marked good |
| J76 / K108 | J76: "Nothing enforces them yet (K108)" | K108's design does not enforce mode bits; views do. The note suggests work that will not come |
| J89 conformance | 12.9% (x86_64), 13.1% (AArch64) | `tools/conformance-*.txt`: 274 and 269 of 423 (about 65%) |
| K31 DNS | "No resolv.conf, hosts file or IPv6 yet" | `net/src/hosts.rs` and AAAA lookups (505) exist; resolv.conf unverified |
| K105 manifests | 39 manifests | 147 in `user/manifests/` (out of date, not wrong) |
| J119 | the title says ext4 and NTFS "read-only" | the body, and the code, say read-write |
| K212 | k212-shared-images-1 "unmerged", k212-images-2 "not booted" | both merged (1233, 1289) |
| `real-pc-list.md`, step 2 | "A touchpad has no driver yet"; "a third USB controller is not driven" | `i2chid` and `gpio` merged; `devices/drivers.table` has `kind usb 4` |
| K231 themes; widgets | "nothing of the row is left" | true, but look-1/look-2 and widgets-1 are in no row (only the mailbox) |

### 3. Work that has no row

- look-1 and look-2 (themes);
- widgets-1 (the missing toolkit elements);
- sdk-1 and ddk-1;
- wireguard-1, mdns-1 and smb-1;
- fs-pool-1 and fs-big-1;
- escape-newest-1;
- UI translation;
- a backup tool;
- a PDF viewer, a presentation app and contacts;
- DHCPv6 and proxy settings.

## What could not be verified

- Whether each QEMU test named in a journal passed in the last full test; test logs were not read.
- Whether a recovery start skips the log-in.
- Whether RISC-V runs the whole desktop.
- The final numbers in net-fast-5's journal.
- Whether `vplay` plays sound-only files in a window.
- Anything pushed to origin after this machine's last fetch on 2027-01-01.
