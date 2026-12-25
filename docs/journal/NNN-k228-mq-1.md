# k228-mq-1 (K228 step 4): the virtio card's several queue pairs, driven - a DMA memory and MSI-X entries per pair, VQ_PAIRS_SET, each connection on its pair

*Journal entry · TheJat-WSL, 2026-12-25 (M6, lane C). On m6-sched-1 (TheTaaJ ec85d5a38, TheKernel 3ea5861); TheKernel unchanged. TheTaaJ: `user/src/bin/nic.rs`, `user/src/nic_service.rs`, `virtio/src/multiqueue.rs`, `tools/nettap/tap-bench.sh`; for the opt-in, `user/src/bin/init.rs` and `Makefile`.*

## Before starting (no rework)

- **The row (K228, era-13.md):** steps 0, 1, 3 and 5 done; step 4's card side in m6-sched-1 (`virtio::multiqueue`: queue numbers, MQ with CTRL_VQ, the pair count, VQ_PAIRS_SET, `pair_for_flow`), host-tested, not used by `nic`. Left there: "nic taking several pairs (DMA per pair, MSI-X per queue, K203's threads), steps 2 and 6".
- **Journals read:** 1252 k228-tso64-1, 1253 k228-rx-1, 1291 k228-notes-1, and m6-sched-1's K228 part (NNN-m6-sched-1.md: "Not done: nic.rs still takes one pair").
- **Branches:** k228-1, k228-2, k228-tso64-1, k228-rx-1, k228-notes-1 and k228-step0-note are all in m6-sched-1. k79-nic-msix-1 (receive and transmit on MSI-X entries 0 and 1) is in it too. No other branch has multi-queue work.
- **In parallel:** K203 steps 1-2 (`k203-split-1`, lane F) change `user/src/bin/net.rs`'s state. This branch does not touch net.rs, net/, or the driver<->net protocol (`abi::nic`).

## Why

K228 step 4: "every CPU - K203's pool of threads, a queue per CPU on the card (multi-queue virtio, K79's MSI-X), each connection kept on one CPU". m6-sched-1 built the numbers; this is the driver using them, so that K203's threads can each take a pair later.

## Design

- **Several pairs are opt-in** (after the A/B below): nic takes **one pair, exactly as before** - the same features, queues and MSI-X entries 0 and 1 - unless the kernel's command line says `nic.queues=N`. That follows the existing pattern for driver options (nvme-apst-1): init sends a driver in `DRIVERS_WITH_OPTIONS` (now nvme, ahci and nic) the line's words that begin with its name, as an `options` message before its description, at every start (`send_options`; for both cards' drivers). nic reads it (`devices::options_words`) and takes `multiqueue::queues_option`: the last `nic.queues=` word, digits only, 1 to 32768, else 1. On a PC the line comes from the loader's `menu.cfg` entry (`entry TheTaaJ | default | nic.queues=4`). `QUEUES=N make netbench-tap64` builds such a copy of the tests' ISO (`make nettap-iso64 QUEUES=N`, `build/nettap64/queues.iso`) and boots it over an N-queue tap. To become the default once K203's threads bind shards to pairs.
- **How many pairs** (`Plan::make`, `multiqueue::wanted_pairs`): the card's `max_virtqueue_pairs` (read only when MQ is offered), at most `PAIRS_MOST` = 4. Only with MSI-X (a line per queue; a polled card or one on its pin keeps one pair) and only on a card whose DMA sees the caches (`device::sync_queues` syncs one DMA memory, K164). The driver cannot ask the CPU count (no system handle): the driver's limit stands in, and one thread serves every pair anyway.
- **A DMA memory per pair.** Pair 0 stays in the memory init gives (`devices::NIC_DMA_PAGES`, unchanged: 272 pages). Each further pair gets the same layout - its two queues, 256 receive and 256 transmit buffers of 2 KiB - in DMA memory the driver asks of its device (`device::dma`, 272 pages, under DMA_PAGES_MAX), and the control queue gets 9 pages more. Memory refused: fewer pairs; none: one, as before. Each pair keeps its own descriptors' bookkeeping (`Carried`, `Sent`), free transmit buffers (`Slots`) and merged-buffer joiner (`Joiner`, k228-rx-1): nothing is shared between pairs but the registers.
- **The control queue** (`Control`): number `2 x max_virtqueue_pairs` (after every pair the card offers), no interrupt (NO_VECTOR / none), quiet. After DRIVER_OK the driver sends VQ_PAIRS_SET (4 bytes the card reads, 1 byte it writes) and waits for the answer, at most 100 ticks (QEMU answers inside the notify). ACK_OK: every pair set up is used (`Card::active`); refused or no answer: pair 0 alone, as before, and a log line says so. The other pairs' queues stay set up and idle.
- **An MSI-X entry per queue** (`multiqueue::vector`). The kernel raises entry n on CPU n (K79), so receive queues - the ones that interrupt - take entries 0..pairs-1, one CPU each, and transmit queues the next `pairs`. With one pair that is receive 0, transmit 1: exactly k79-nic-msix-1's. Fewer entries than queues: a pair's two queues share entry `pair`; fewer than pairs: all on 0. A card that refuses an entry: every queue on entry 0 from then on (legacy: per queue, as before for transmit; modern: the start again with one entry, as before). Entries are asked of the kernel up to 2 x pairs (`more_entries`); `nic_service::serve_lines` now waits on up to `LINES_MOST` = 8 lines (e1000's `LINES_MAX`, 3, unchanged: it asks for that many).
- **Transmit on the connection's pair** (`multiqueue::pair_for_frame`): the frame's flow - IPv4 or IPv6 addresses (IPv6's folded to four bytes by XOR, the same for both ends) and TCP/UDP ports - hashed by m6-sched-1's `pair_for_flow`, which orders the two ends, so both directions of a connection name one pair. Any IPv4 fragment, the first too, hashes with ports 0, so a datagram's fragments share a pair. ARP and anything else: pair 0. Which receive queue a frame comes in on is the host's choice: QEMU hands a frame to the pair of the tap queue it arrived on, and Linux's tap picks the queue by its own flow table and hash. In the mutant that sent everything on pair 0 (below), frames still came in on all four pairs - so the virtio specification's "a flow's frames come back on the pair it was sent on" is not what this host does, and K203's shards will have to take a connection's frames from whichever pair they arrive on (or the driver take RSS, below).
- **Receive from every pair**: each look at the card (`take_received`, `take_sent`) goes over the pairs in use. `transmit_full` is true while **any** pair in use has no room - the service does not know the next frame's pair, so it waits until every pair could take it; each full pair is asked to interrupt when a buffer comes back. Once, when every one of several pairs has had frames, the driver says `[nic] frames in on every queue pair (N)`, and once frames have gone out on every pair, `[nic] frames out on every queue pair (N)`: the proof in a log that every pair works both ways (the boots below look for both).
- **Notify registers** (modern card): one kept per pair queue, the control queue's in the last slot (its number is past every pair's).
- **Both interfaces.** QEMU's `virtio-net-pci` on the PC is transitional and is driven through the legacy ports (`Card::start`): MQ and CTRL_VQ are bits 22 and 17, inside the legacy 32 feature bits, and `max_virtqueue_pairs` is at configuration offset 8 there too. The modern card (`start_modern`, `disable-legacy=on`, and AArch64's PCI) takes the same plan. virtio-mmio (AArch64's `virt` machine, one interrupt) keeps one pair.
- **The driver<->net interface is unchanged.** net does not need to know the pairs to use them: the driver picks the pair from the frame. For K203's threads (one per pair) the additive step would be: INFO saying the pair count, and net putting a connection in shard `pair_for_flow(local, remote, pairs)` - the same function, from `virtio::multiqueue`, so that a shard and a pair match without any message per frame. Not added here (no user yet).
- `tools/nettap/tap-bench.sh`: with `QUEUES` > 1 the tap is made `multi_queue` (QEMU opens it once per queue; a single-queue tap refuses that). It is made in a network namespace of the user's own, so no root command is needed.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where further pairs' memory comes from | The driver asks its device (`device::dma`) | A bigger area from init: 4 x 272 pages is past DMA_PAGES_MAX (512) in one piece; changing init's table for one driver's option |
| Which pair a frame takes | Hashed from the frame in the driver | A pair number from net per frame: a protocol change, while K203 is changing net |
| `transmit_full` with several pairs | Full if any pair is | Full only if all are: a frame for the full pair would be refused by `send` |
| Entries' order | Receive 0..p-1, transmit p..2p-1 | Queue order (rx 0, tx 1, rx 2...): receive interrupts on every other CPU, and a CPU past the machine's for most of them |
| Several pairs on a card that does not see the caches | No: one pair | `sync_queues` with several memories: `sync_physical` names one memory |

## What changed

- `virtio/src/multiqueue.rs`: `vector`, `flow_of`, `pair_for_frame`, `wanted_pairs`; 5 tests.
- `user/src/bin/nic.rs`: `Pair` (a pair's queues, buffers' bookkeeping, joiner, memory); `Area`; `Control` (`pairs_set`); `Plan` (`make`, `features`, `control_queue`); `more_entries`; `max_pairs`; `Card` holds the pairs and `active`; the three start paths set every pair's queues and the control queue; `Registers::Modern`'s notify registers per queue; the log line says the pairs and their entries.
- `user/src/nic_service.rs`: `LINES_MOST` (8), the wait's room.
- `tools/nettap/tap-bench.sh`: a multi-queue tap for `QUEUES` > 1.
- Opt-in (follow-up): `multiqueue::queues_option` and its test; nic reads an `options` message before its description; `user/src/bin/init.rs`: `nic` in `DRIVERS_WITH_OPTIONS`, `send_options` for each card's driver; `Makefile`: `nettap-iso64`, and `netbench-tap64` boots its ISO when `QUEUES` > 1.

## Measured

`tools/nettap/tap-bench.sh taaj` (k228-1's: netbench against netbench-peer on a tap in a user namespace, 256 MiB each way), KVM, `TAAJ_CPU=host`, `-smp 4`, `-netdev tap,queues=4 -device virtio-net-pci,mq=on,vectors=10`, vhost off and on. A = m6-sched-1 (ec85d5a38: the same card, one pair used), B = this branch (4 pairs in use, every log said "frames in on every queue pair (4)"). Sides taking turns, 6 rounds each (two sets of 3; the host's load average was 16-21 from other lanes all along, so single runs swing by 2x).

| MB/s, median of 6 | A vhost off | B vhost off | A vhost on | B vhost on |
|---|---|---|---|---|
| TCP out | 871 | 850 | 1031 | 1016 |
| TCP in | 448 | 454 | 667 | 555 |

- Runs: TCP out A off 1007, 569, 888, 1322, 387, 854; B off 915, 1229, 741, 1507, 781, 784; A on 1357, 1045, 1018, 1057, 846, 1001; B on 1149, 813, 531, 1078, 954, 1164. TCP in A off 649, 360, 502, 783, 89, 395; B off 579, 213, 360, 813, 485, 423; A on 814, 630, 555, 751, 494, 704; B on 695, 402, 465, 590, 521, 680. Connections a second (200 made and ended) are within each other's range (A off 977-3397, B off 1224-3488).
- **No gain, as expected, and perhaps a loss for TCP in with vhost-net** (667 -> 555). netbench measures **one connection**: it lives on one pair whichever pair that is, and **one thread** (nic's) serves all four pairs, so a second CPU cannot help until K203 gives each pair a thread of its own. What multi-queue costs now is a look at four pairs instead of one per round, and receive interrupts arriving on the CPU of the connection's pair rather than CPU 0.
- **An experiment for the second cost (C):** this branch with every queue on entry 0 (`more_entries` asking for none), 3 rounds beside A and B: TCP in off 780, 555, 455 (A 783, 89, 395; B 813, 485, 423), on 894, 590, 707 (A 751, 494, 704; B 590, 521, 680); TCP out on 1627, 1058, 966. C was at or above B in every vhost-on round. So with one thread, per-queue entries on other CPUs probably cost a little (a wake-up across CPUs per interrupt); they are what K203's threads need, so they stay. If K203's threads are far off, the one-line change is to ask no further entries.
- **One pair, nothing lost:** QUEUES=1 (no MQ offered: B takes the old path), 2 rounds: TCP in A 428, 493, 387, 168; B 414, 503, 189, 410. And `-smp 1` with 4 pairs, 2 rounds: TCP in A 299, 218, 178, 299; B 238, 301, 299, 374 (every entry on the one CPU).
- **After the opt-in (the default is one pair again):** A = m6-sched-1, B = this branch without `nic.queues`, both on the same 4-queue tap (`queues=4,mq=on,vectors=10`, `-smp 4`, KVM, `TAAJ_CPU=host`), vhost on, 256 MiB, 3 rounds taking turns. B's log line is A's (one pair, entries 0 and 1). TCP out A 1570, 1745, 1815 (median 1745), B 1613, 1394, 1814 (1613); TCP in A 922, 942, 874 (922), B 1028, 929, 974 (974). The host was quieter than for the first A/B. B runs A's queue code; the only new step is reading an `options` message. The same boot with `nic.queues=4` (`build/nettap64/queues.iso`) still takes 4 pairs on the legacy and the modern card, with frames in and out on every pair.
- The multi-queue A/B that should show a gain - several connections, several CPUs, a thread per pair - is `QUEUES=4 SMP=4` with `netbench-parallel` once K203's threads exist (tools/netbench-parallel-test.sh boots QEMU's user network, which has one queue: it needs the tap).

## Bugs

1. **The boot check could not see which pair a frame was sent on** (a test's gap, found by a surviving mutant). The mutant that sent every frame on pair 0 still logged "frames in on every queue pair (4)": the host's tap chooses the receive queue by its own flow table, not by the pair a flow was sent on (Design). Fix: `Card::send` says once that frames have gone out on every pair, and the boots look for that line too. Proof: the mutant is caught; the unmutated boots print both lines.

No bug was found in the code itself: the first boot over a 4-queue tap worked (4 pairs, frames on every pair, netbench done). The measurement's possible TCP-in loss with vhost-net (above) is a cost of the design while one thread serves every pair, kept on purpose and written down with the experiment that points to it.

## Tests

- `cd virtio && cargo test --release`: 82 passed (5 new: `receive_queues_take_the_first_entries_one_cpu_each`, `a_frame_goes_on_its_connections_pair`, `frames_without_a_flow_go_on_pair_0`, `ipv6_flows_keep_one_pair_both_ways`, `several_pairs_only_with_msix_and_caches_seen`).
- **Mutations of `multiqueue.rs`** (each alone, in a copy of the crate, restored): 12 of 12 caught - transmit on the receive entry; a pair's entry needing more than `pairs` entries; no check of the pair number; MF not a fragment; IPv6 ports read from the wrong place; UDP not a transport; the IPv4 header length unchecked; a frame without a flow on pair 1; one end hashed twice (not both ends); MSI-X not needed; the caches not looked at; IPv6's high words dropped.
- **Mutations of `nic.rs`**, each built and booted over a 4-queue tap (16 MiB, vhost off; caught if netbench fails or "frames in on every queue pair (4)" is missing): 7 of 7 caught - the control answer's buffer not writable by the card (netbench failed); every pair in pair 0's DMA memory (netbench failed); every frame sent on pair 0 (caught only after the frames-out line was added: see Bugs); frames taken from pair 0 alone (netbench failed); the control queue numbered after the pairs set up instead of the card's (a card offering 8, `QUEUES=8`: the command went to a receive queue, one pair used); one pair fewer than wanted (3 pairs); the card's answer not needed (VQ_PAIRS_SET of 5, refused, yet 4 pairs used: frames in on pair 0 only).
- **Boots without mutations:** over the tap, 16 MiB, `-smp 4`, vhost off: the legacy card with `queues=4` and with `queues=8` (4 pairs taken of 8, the control queue at 16), and the modern card (`disable-legacy=on`) with `queues=4`: netbench done, 4 pairs, frames in and out on every pair. `make tcp64-test`, `net64-test`, `route64-test` (its check of "receive on entry 0 and transmit on entry 1": one pair, unchanged), `ip64-test` (a modern card, one pair), `e1000-64-tcp-test` (e1000 through the changed `nic_service`), `aarch64-net-test` (virtio-mmio: one pair, its log line as before), and `quickboot64-test` at the end: passed, the shell in 1.739 s. All passed.
- **The opt-in (follow-up):** `virtio` tests: `one_pair_unless_the_options_ask_for_more` (none, DMI words only, `nic.queues=4`, the last of two, 0, `+4`, empty, words, past 32768 and past u16, `xnic.`). Mutations of `queues_option`, 3 of 3 caught: the default not 1, the first word counting, out of range not refused. Mutations booted on the 4-queue tap with both ISOs (the tests' and `nic.queues=4`'s), 2 of 2 caught: nic ignoring its options as if `nic.queues=4` (the default ISO took 4 pairs); init sending nic no options (`nic.queues=4`'s ISO took one). A first driver-side mutant, the initial value of `allowed` set to 4, survived: on QEMU init always sends nic an options message (the machine's SMBIOS words), so the value was always replaced - the default now lives only in `queues_option` ("no words: 1"), where its mutant is caught. Unmutated: the default ISO one pair (entries 0 and 1), `nic.queues=4`'s ISO 4 pairs with frames in and out on every pair; `QUEUES=4 make netbench-tap64` (the Makefile's path, its ISO made by `nettap-iso64`): passed both runs, 4 pairs, frames in and out on every pair (TCP out/in 16 MiB: vhost on 906/489 MB/s; vhost off 40/62 MB/s, loopback 1174 in the same boot - a run starved by the host: no segment was sent again, and the same ISO gave 621/537 an hour before).
- **Boots after the opt-in:** on the last commit, `tcp64-test`, `net64-test`, `route64-test`, `ip64-test`, `e1000-64-tcp-test`, `aarch64-net-test` and `quickboot64-test` passed again (init now sends nic an options message before its description).
- `user/`: clippy of nic and e1000 for x86-64 and of nic for `aarch64-unknown-none`: nothing in the lines changed.

## Not done

- **K203's threads**, one per pair: the gain - and then several pairs by default (today only with `nic.queues=N`). The interface step for it is written above (INFO's pair count; net's shard = `pair_for_flow`), not built.
- **The CPU count**: the driver takes up to 4 pairs on any machine (QEMU's `mq=on` offers as many as `queues=`). With a system handle it could take no more pairs than CPUs (`multiqueue::pairs` already takes the count).
- **A restarted driver asks for its further pairs' memory again**, and the kernel does not give a device's DMA budget back when memory is freed (`DMA_DEVICE_PAGES_MAX`, 2048 pages): init's 272 pages and the first start's 3 x 272 + 9 count against it, and so does each restart's, so the second restart gets one pair (the fallback; its log line has no pairs). A kernel that counts memory freed back, or init keeping the further areas (K147's keeper, as it keeps pair 0's), would fix it.
- **RSS** (VIRTIO_NET_F_RSS: the driver gives the card the hash and a table from hash to receive queue, so that a connection's frames come in on the pair the driver chose) and **notification coalescing** are not taken. RSS is what would make a pair one connection's both ways on this host (Design: the tap chooses the receive queue today).
- **Real hardware**: the card is QEMU's. A real multi-queue card (Intel's, K79's 82574L has queues too) would need its own driver work.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Ready for a CPU per pair; today one connection is no faster (one thread) - measured and said |
| The card writes only into what it was given | Each pair's queues and buffers in its own DMA memory, mapped for the device (the IOMMU's domain, as `device::dma` does); the control queue's answer is one byte the card was given |
| The driver checks what the card says | Each pair's queues are checked as before (`check_queue`, every length by its buffer, merged counts by `Joiner`); the control answer is believed only as ACK_OK |
| Restartable services | A started-again driver resets the card and sets every pair up afresh (see Not done for the memory budget) |
| Nothing changes unless asked | One pair unless `nic.queues=N` (A/B after the opt-in: the default matches m6-sched-1); and even when asked, no MQ offered, no MSI-X, caches not seen, memory or the command refused: one pair, the old queues, the old log line |
| Other lanes' code | net.rs, net/ and `abi::nic` untouched; e1000 unchanged (`LINES_MAX` kept) |
| Portable | The modern path is the same code on AArch64's PCI; virtio-mmio keeps one pair |

## Testing note

Start: `make run64` (one pair: the default, and QEMU's user network has one queue). Over a tap with four pairs: `make nettap-iso64 QUEUES=4`, then `QUEUES=4 SMP=4 tools/nettap/tap-bench.sh taaj LOG build/nettap64/queues.iso DISK 16` (no root: the tap is made in a namespace of your own); or `QUEUES=4 SMP=4 make netbench-tap64`. Without `nic.queues=4` on the command line the same tap gives one pair.

| Type | You should see |
|---|---|
| (boot log, tap with QUEUES=4) | `[nic] virtio network card at 00:04.0: ... 4 queue pairs, MSI-X interrupts, receive on entries 0-3 and transmit on 4-7 ...`, then `[nic] frames in on every queue pair (4)` and `[nic] frames out on every queue pair (4)` |
| `netinfo` | the card up, as before |
| `netbench 10.0.2.2 ...` (tap-bench types it) | TCP out and in measured, `done` |

Automated: `cd virtio && cargo test --release`; the boots above.
