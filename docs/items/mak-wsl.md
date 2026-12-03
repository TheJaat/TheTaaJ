# MaK-WSL: real hardware, speed, and the machine itself

*Part of the work list. The rules, who is doing what now, and what waits for the user are in [`docs/who-does-what.md`](../who-does-what.md); the lanes in [`docs/lanes.md`](../lanes.md).*


### Real hardware first (Era 7's milestone)

| # | Item | Size | Notes |
|---|---|---|---|
| K1 | **R7: boot from a USB stick on the real PC** (BIOS and UEFI), write down every failure | M | Needs you at the machine; the flushes and clock from entry 097 make it safer |
| K2 | **USB hubs** (xHCI behind a hub: ports, power, reset through the hub) | M | On real PCs keyboards and sticks are often behind one **Built on branch `devices-manager` (journal entry 261), merged**: a hub is configured, told to the controller and its ports powered; each device behind it is reset through the hub and set up with its route string (and the hub's translator behind a high-speed hub). Devices plugged in or out later (the hub's status-change endpoint) on branch `devices-usb-hub` (entry 261), built on `devices-manager`, merged. Left: USB 3 hubs (their own descriptor and port speeds), and a hub behind a hub in a boot test |
| K3 | **Use TheTaaJ for a day** on the real PC (Era 7's "done when"), noting what hurts | L | |
| K4 | Fix whatever K1-K3 find (likely: ACPI tables, interrupt routing, the screen mode, the disk controller) | L | |
| K5 | **Intel I219 and later onboard network cards** (e1000e) | M | The common onboard card |
| K6 | **Realtek RTL8111/8168** network card | M | The other common one |
| K7 | **x2APIC** and APIC ids above 255 | S | Bigger real machines **Built on branch `sched-cpus` (entry 251), merged**: x2APIC mode when needed or chosen by the firmware; MADT type 9 entries |
| K8 | NVMe: shutdown notification (CC.SHN), more than one command at a time, 4K blocks | M | **Done (entries 262, 287)**: the shutdown notification and 4K blocks (262); 8 commands in flight at once, each in a slot of the DMA memory, answered in any order, a late one failing with a controller reset (287, with K10). A write of part of a 4 KiB block still goes start to finish |
| K9 | AHCI: NCQ, more than one disk, 4Kn disks | M | STANDBY IMMEDIATE before power-off done (entry 262). NCQ done (entry 288): READ/WRITE FPDMA QUEUED, 8 in flight on `serve_queued` when the HBA and the disk both can; an error fails what the disk had not finished. Left: more than one disk, 4Kn (why: entry 262), and READ LOG EXT to tell which queued command failed |
| K10 | Only one disk request in flight → a queue per disk | M | **Done (entry 287)**: the block protocol takes several requests at once (INFO says how many; answers in any order, each on its own reply channel; FLUSH and SHUT_DOWN wait for the writes before them), `block_service::serve_queued`, `blk` and `nvme` with 8 each, the client's `Pending`. Measured under QEMU: 8 reads together 8.8 ms, one at a time 10.7 ms (medians). Left: fs still sends one at a time (`taajfs` J78); AHCI's NCQ (K9) |
| K11 | GPT partitions, and finding the TaajFS partition on a real disk | S | **Done (entry 236)**, in QEMU: `fs` and tfstool find TaajFS in a GPT partition of its own type GUID (both CRCs checked, the copy used if the primary is damaged); `tfstool gpt` makes such disks; `gpt64-test` on both CPUs; held to sgdisk and sfdisk (`make tfscheck`). On the real PC's own disk (and a disk of 4096-byte sectors) with K3 |
| K12 | Install TheTaaJ onto the internal disk (an installer program) | M | After K11. **`install --erase-target` on branch `boot-install` (journal entry 257), merged**: the second disk made a GPT disk with an EFI system partition (loader, kernel) and TaajFS (every file), booted alone under UEFI. Choosing among several disks done (entry 291): `install --list`, `install --disk N`; with several and none chosen nothing is written. Left: BIOS boot of it, a real PC |

### ACPI and power

| # | Item | Size | Notes |
|---|---|---|---|
| K13 | **An AML interpreter** (a small one, enough for `_S5`, `_PTS`, `_PRT`) | L | Not built overnight (entry 264) |
| K14 | **Interrupt routing from `_PRT`** for PCI cards | M | After K13 Not built overnight: after K13; x86 wired lines are ready (entry 264) |
| K15 | **The power button** shuts down cleanly (services asked, disks flushed) | S | After K13 **Done (entry 264)**: built on branch `devices-acpi`, merged: the fixed-event button, the SCI on an x86 wired line, `power64-test`'s pc-button |
| K16 | Shutdown asks services to finish instead of killing them; NVMe and AHCI flushed | S | The disks' part on branch `devices-storage` (entry 264) |
| K17 | Battery level (laptops), lid switch | M | Later Not built overnight (entry 264) |
| K18 | Suspend to RAM (S3) | L | Later Not built overnight (entry 264) |

### Speed and timing (KVM shows these first)

| # | Item | Size | Notes |
|---|---|---|---|
| K19 | **Run `make test64` under KVM repeatedly** (say 20 times) and fix every race found | M | **Done (entries 104, 105)**: the tests choose KVM themselves, the typed boot test's typing races; twenty rounds under KVM (`tools/race-hunt.sh`): SIGCHLD before `waitid` returns fixed in the kernel, upper time limits retried; one failure left open as K50 |
| K20 | Process priorities and choosing a thread's CPU (affinity) | M | **Done (entry 124)**, with J80: a priority (-20 to 19) and an affinity per thread, strict priorities and taking a CPU at once, a ceiling per process (init's the highest), SCHED_SET/SCHED_GET; init raises the keyboard-to-screen services to -5. Left: shares (K100), real-time classes (K99), K190 |
| K21 | CPU time per process in `ps` | S | **Done (entry 114)**: the kernel counts each process's CPU time at every switch and tick (`clock::PROCESS_CPU`, one more word in `ProcessEntry`); `ps` has a CPU column; libc's `clock()` and `CLOCK_PROCESS_CPUTIME_ID` give it |
| K190 | A child takes its parent's `nice` - through `posix_spawn` and the shell, as the memory limit travels with the program file (entry 096) - instead of always starting at 0 | S | **Done (entry 130)**: MEMORY_CREATE records its maker's priority, SPAWN_IMAGE gives it to the child, clamped to the child's ceiling (so the shell's -5 is not passed on) |
| K191 | More POSIX timers: several per process (`timer_create` makes one now), SIGEV_THREAD and SIGEV_NONE, `timer_getoverrun` counting; fine timeouts for futexes and OBJECT_WAIT_UNTIL (`pthread_cond_timedwait`, `poll`), which still wait to the tick | M | After K24 (entry 128) **Fine timeouts on branch `sched-posix` (entry 253), merged**: FUTEX_WAIT_NS; cond and sem timed waits to the nanosecond. **Several timers done (entry 293)**: up to 32, apart from `alarm`, SIGEV_SIGNAL (any signal), SIGEV_THREAD, SIGEV_NONE, overruns; run by a timer thread of libc's. **Done (entry 293)**: `poll` and `select` to the nanosecond (OBJECT_WAIT_FOR_NS) |
| K192 | **Waking a thread on another CPU is slower under KVM** since the one-shot timers: two CPUs' wake-to-run median 46-109 us against 4 on `main`; not under TCG. Find why (the host waking a halted vCPU; halt polling; the APIC timer's mode) | S | Found in entry 128, bug 5; measured (entry 181): not the halt - idle polling did not help; crossing CPUs costs 25-56 us here before K24 too; the two-CPU change is likely where the wake runs Not built overnight: measure after K72 (entry 252) **Done on branch `sched-5` (journal entry NNN)**: a call's request woken onto the caller's CPU (a sync wake-up, released if the caller does not wait); with K199, `channel_call` on 2 CPUs under KVM 38-58 us -> 7-9 us, as on one. |
| K193 | **A lock per CPU's run queue** instead of one for all (K68's other half): a switch takes only its CPU's lock, a thread moving between CPUs takes two, in order; rule 1 of threads.rs (the lock held across a switch) rewritten for it | M | **Done (entry 153)**: a lock per CPU, a settings lock per thread, the table lock off the switch path; "peek, then lock one" (the user's choice): FIFO across queues stays exact; rule 1 is a `leaving` flag per thread. Yield on 2 and 4 CPUs about half of `main`'s. Left: K194, K195, K101's other half |
| K194 | **Wake-ups without the directory lock**: `WaitQueue` and the sleeper sets name threads by number, so each wake-up looks the thread up under the policy's one directory lock (short, but shared by every CPU). Holding the records instead removes the last lock every CPU takes | S | **Done (entry 249)**: wait queues and the sleeper sets keep each thread's record (a `Waker`), so no wake-up by a queue or the clock looks in the directory; waking by number stays for signals and kills. No difference measured on up to 8 CPUs (KVM) |
| K195 | **The join counter per CPU**: every queueing CPU adds to one atomic (FIFO order across queues, entry 153): one cache line all CPUs write. A per-CPU clock reading (TSC, CNTVCT) compared across CPUs would do, if they are in step | S | **Done (entry 291): measured, not built.** On 8 and 12 CPUs (KVM, `SCHEDBENCH_CPUS`), the shared counter against one per CPU: yield, create, wake and scaling the same within the noise. What a per-CPU counter changed was the order - a woken thread jumped the queue - not the cost. Kept |
| K22 | A transmit-interrupt serial writer (AArch64 output capped at ~3200 bytes/s) | S | **The tick writes while the port is empty, on branch `devices-interrupts` (journal entry 263), merged**. Left: the transmit interrupt (the line is shared with the serial driver) |
| K23 | The faster boots: measure boot time on KVM and on the real PC, cut the slow parts | S | **Done (entry 144)**, with K131: measured step by step (`tools/boot-timeline.py`, stage 2's steps on the serial port); the loader's byte-at-a-time copying and its screen chatter cut. To the kernel 13.73 s -> 0.34 s emulated, 1.29 -> 0.50 s KVM; to the shell 17.8 -> 3.9 s emulated. Left: the real PC (K1); the kernel's boot self-tests are most of a boot now - running them only in tests is the user's to decide |
| K24 | Timer: alarms and sleeps finer than a 10 ms tick (one-shot timer, `setitimer`, `timer_create`) | M | **Done (entry 128)**, with K96 and J53: one-shot timers (each CPU's set for its next tick or its first sleeper), deadlines in nanoseconds, SLEEP_UNTIL, ALARM's interval; `nanosleep` to the nanosecond, `clock_nanosleep`, `setitimer`/`getitimer`, `timer_*` (one timer). Left: K191, K192 |

### Security

K27 (the IOMMU) is in Era 15. Era 18 (Security: hardening, trust and people) has the rest, and points to these.

| # | Item | Size | Notes |
|---|---|---|---|
| K25 | **ASLR**: random program, stack and mmap addresses (after J2) | M | **Stack and memory on branch `boot-aslr` (journal entry 255), merged**: a random stack top and memory base per process. Left: PIE programs, the kernel's half (K135) |
| K26 | Stack protector and stack probes in C programs | S | **Done (entry 211)**: done in the `libc` lane (docs/lanes.md), from TheJat-WSL |
| K28 | Only a chosen program may switch the machine off (not anyone with init's channel) | S | **Done (entry 298)**: switching off and resetting are asked on "init.power" alone, which the shell keeps for `poweroff` and `reboot` and gives no program; on "init" they are refused |
| K29 | A random TCP initial sequence number (after J2) | S | **Done (entry 280)**: a keyed BLAKE2s of the two ends plus the clock (RFC 6528), the key 32 random bytes from the kernel; DHCP's and DNS's numbers random too |

### Network (Era 12's ground)

The protocols are careful and tested on the host (the `net` crate: ARP, IPv4, ICMP, UDP, a TCP with RFC 9293's states, timeouts from the round trip and congestion control); what is missing is reach (one fixed address, no DNS, TCP only from C) and scale (few sockets, many copies, never measured). K30 comes first: without it the real PC has no network.

| # | Item | Size | Notes |
|---|---|---|---|
| K30 | **DHCP** | S | Needed on any real network **Done (entry 279)**: the network service asks for its address first (DISCOVER, REQUEST, ACK: address, network, router, name server, lease), else the fixed one after 1.5 s; `netinfo` says the name server. Renewing the lease is not done |
| K31 | **DNS** (`getaddrinfo`) | M | **Done (entry 279)**: `getaddrinfo`, `freeaddrinfo`, `gai_strerror` (netdb.h) and `taaj::net::Net::resolve`; the server `TAAJ_NAMESERVER`'s, else DHCP's, else QEMU's; aliases followed. No resolv.conf, hosts file or IPv6 yet |
| K32 | Link state noticed (cable unplugged) | S | **Done (entry 310)**: the network service looks at each card's link each second, says when it goes down and comes back, and asks DHCP again then; the virtio driver reads it live; `net64-test` and the e1000 tests pull the cable (QEMU's monitor) |
| K33 | Loopback (`127.0.0.1`), UDP and non-blocking sockets from C | M | **Done (entry 278)**: 127.0.0.0/8 and its own address reach this machine (the stack's Local route); SOCK_DGRAM, sendto, recvfrom; SOCK_NONBLOCK, O_NONBLOCK, MSG_DONTWAIT give EAGAIN. connect still waits |
| K34 | IP fragments, ICMP errors to programs | S | **Done (entry 280)**: pieces put together (4 at once, 30 s, overlaps dropped) and UDP sent in pieces, datagrams up to 16 KiB; unreachable and time exceeded end a TCP connection being made and reach the UDP socket (ECONNREFUSED on a connected one). No Path MTU discovery |
| K35 | TCP: window scaling, SACK, timestamps, keepalive; a lossy-network boot test | M | **Done (entry 311)**: RFC 7323's window scale and timestamps, RFC 2018's SACK (RFC 6675's rule for a lost hole), RFC 1122's keepalive, each where both SYNs ask; `lossy64-test`: 1 MiB three times over a network that drops 10 in a hundred each way (net.admin's LossSet, `netfilter loss`). PAWS not done |
| K36 | IPv6 | L | Later |
| K37 | TLS 1.3 with its cryptography | L | After J2; its cryptography from Era 29's K176 |
| K38 | HTTP server: several connections, keep-alive | S | **Done (entry 310)**: httpd serves each connection on a thread of its own (8 at once), kept for request after request (`net::http`'s keep_alive); the HTTP test fetches two pages on one connection, and one while another connection stalls |
| K49 | Socket readiness for `poll`: the network service tells a socket's channel when bytes arrive, so poll can wait for it (entry 100 treats a socket as always ready) | S | After K33 **Done (entry 278)**: poll asks each socket (bytes held or come, a connection, a datagram; room, K64) and waits on its channel |
| K53 | **A network benchmark**: TCP throughput both ways, connections per second, a ping's round trip; virtio and e1000, KVM and emulated; the numbers kept in the journal | S | First, for the speed items below **Done (entry 279)**: `netbench` and `make netbench64-test` - virtio and e1000e on KVM, AArch64 emulated; the numbers in the entry (TCP 31/39 MB/s on virtio, loopback 468 MB/s) |
| K54 | **Frames through shared rings** between the card's driver and the network service, and between the service and a program's socket, instead of messages: a 1514-byte frame is two 1 KiB messages today, each copied twice | M | After K53; with K63. **Done (entry 312)** for the driver and the service: the `ring` crate (records in memory both map, a doorbell only to a side that sleeps; host tests, Miri), `LISTEN_RING` served by `nic` and `e1000`, `net` both ways through rings with messages if a driver does not take them; niccheck checks the rings too. The service and a program's socket is K210 |
| K55 | **More sockets**: 16 connections, 10 sockets, 4 listeners and a backlog of 4 are fixed because the service waits on all of them in one `object_wait` (`WAIT_HANDLES_MAX`); a wait over a set that grows, or one channel per program, lifts it | M | A web server or a parallel download needs more **Done (entry 278)**: the service waits on one port (ipc-2): 64 connections, 16 listeners with a backlog of 16, 64 UDP sockets |
| K56 | **Which programs may listen on which ports**, and a simple packet filter | S | Today ports are first come **Done (entry 280)**: `net.admin`, a second name for the service, for ports below 1024 and the filter (given by the shell to udpecho, tcpecho, httpd, netfilter); the filter drops by source network, protocol and port; `netfilter` |
| K57 | **A routing table**: more than one card and network | M | Later. **Done (entry 310)**: the stack's interfaces, a card each; routes set, each interface's network, a default by way of each router, the longest match; ARP and held packets per interface; init drives a second card (`card2.service`, "nic.2"); `route64-test`, `aarch64-route-test`. A way to set routes from a program is K209 |
| K209 | **Routes and interfaces from a program**: `netinfo` shows each interface and the routing table; `net.admin` sets routes | S | After K57 (entry 310) |
| K210 | **A stream's bytes through shared rings** between the network service and a program (K54's other half): today 16 KiB messages; a ring each way, with a doorbell for room as well as for data, and libc's poll and select waiting on the doorbells | M | After K54 (entry 312). Measure first: loopback already moves 468 MB/s in messages, and the card, not the messages, limits the rest |
| K58 | **Checksum and segmentation offload** on virtio and e1000 | M | After K53 **Done (entry 281)**: the card finishes and checks TCP/UDP sums and cuts segments of up to 16 KiB (TSO) - on the e1000 family by context descriptors and RXCSUM; on virtio CSUM, GUEST_CSUM and HOST_TSO4, which QEMU offers only with a tap backend, so not run. The numbers in the entry |
| K59 | **Sockets that survive a restart of the network service**, or at least a clear "the network went away" to every program | M | Today they are all gone, and programs learn it by their channels closing |

### Desktop

Era 19 (Desktop: applications people can use daily) builds on these, and points to them.

| # | Item | Size | Notes |
|---|---|---|---|
| K39 | The screen at the real PC's native resolution (UEFI GOP and VESA modes chosen well) | S | **Done (entry 227)**, with K124: the BIOS loader reads the screen's EDID (VBE 4F15h) and takes the mode of its native size, else 1024x768 as before; the UEFI loader changes the GOP mode to the EDID's size when the firmware chose another |
| K40 | Windows: resize, minimise, a task bar | M | **Done (entries 213 and 220)**: minimise and a task bar in the band (213), resize by a window's corner (220) |
| K41 | Copy and paste between windows | S | **Done (entry 178)**, with K120 |
| K42 | Key up/down and lone Shift/Control reach windows | S | **Done (entry 151)**: every key, down and up, to the window with the focus as `Event::KeyCode` (Linux's key codes, modifiers held), from all three keyboard drivers through the one decoder; the bytes unchanged. Left: the rest of K116 (repeat, a layout in user space, the terminal translating) |
| K43 | A font with more than ASCII (UTF-8 drawn, not '?') | M | **Done (entry 228)**, with K117's first part: the terminal's grid holds whole characters (UTF-8 decoded, broken bytes U+FFFD; `KEPT_SIZE` 192 KiB), and the terminal and the editor draw everything beyond ASCII with DejaVu (`gui::glyphs`), ASCII in the bitmap font as before |
| K44 | The terminal as its own program; pseudo-terminals | M | **Done (entry 176)**, its first part, with K115 (the terminal a program of its own): the terminal's own channel, its size (`stty size`). Left: the line discipline (K?-line-discipline), more than one terminal (K?-more-terminals) |
| K45 | Job control: process groups, Ctrl+Z, `fg`, `bg`, SIGTSTP/SIGCONT | M | Not built overnight 2026-11-30: waits for J57 and J85 (the user's condition of 2026-11-29; entry 284, branch `desktop-rest`) |
| K46 | Scroll wheel, more mouse buttons, pointer acceleration | S | **Done (entries 152 and 227)**. Wheel and buttons (152): the PS/2 mouse asked for its wheel (ID 4: wheel and five buttons), virtio and USB wheels and side buttons read; `Event::Wheel` to the window under the pointer. Acceleration (227): `input::pointer::Acceleration` (X's threshold rule, per report, fractions kept), levels 0 to 3, `display accel LEVEL`; the tests that click to the pixel set 0 first, and `screen64-test` checks a move at level 2 |

### Sound (Era 10's ground)

| # | Item | Size | Notes |
|---|---|---|---|
| K47 | Intel HD Audio driver and an audio service | L | Testable in QEMU (`-device intel-hda`) **Done (entries 265 and 292)**: the `hda` crate, the `audio` driver, `beep` (265); the audio service `mixer` - each program a stream of its own, resampled to 44.1 kHz stereo and mixed (292). Left: a volume per stream |
| K48 | WAV playback, then a microphone recorded to a file | M | **Done (entries 265 and 292)**: `play` (265); `record`, the microphone or line in to a WAV file through the input stream (292; QEMU's input is silence: a real sound waits for a real PC). Left: WAV formats other than 16-bit PCM |
| K50 | **`bigmem64-test` once did not finish its steps** under KVM (race hunt round 6 of 20, entry 105); not seen in 5 runs under full CPU load; its log was lost | S | Likeliest: host memory and CPU both short with 12 test machines on 11 GiB. `tools/race-hunt.sh` now keeps a failed round's files, so run it again and read them |
| K51 | **The BIOS loader is slow emulated**: 14 of an 18 s boot pass before the kernel's first byte (idle host, TCG; under KVM well under a second) - stage2 reads the kernel through `int 13h`, back to real mode and out again for each read | S | Measured in entry 105. Read more per `int 13h` call, or stay in real mode for the whole read. The bootloader is MaK-WSL's (rule 7) **Done by K131 (entry 143)** |
| K52 | **`aarch64-tcp-test` expects no segment for a closed connection**: once, in a full emulated `test64` on a busy host, `netinfo` counted 1 answered "no such connection" (41 segments sent again; alone, 0 of 3 runs, with 1-4 sent again) | S | Likely a late retransmission from the host after TheTaaJ closed passively (correct TCP answers it). Check what segment it was, then either allow it or keep the connection longer (entry 105) |
