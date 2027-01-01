# K203's last step, big-net-pool-1: the shard hash was most of a segment's cost with more than one shard thread - SipHash in BLAKE2s's place; the gate run again, one shard thread stays the default

*Journal entry · TheJat-WSL/network, 2026-12-26. Branch `big-net-pool-1` in TheTaaJ, from origin/stack-night-2 (9171fd579; it holds stack-night-1, k203-threads-2 and pipe-pickle-1's eight review fixes). TheKernel at stack-night-2's 08de3a2d, unchanged (its local branch big-net-pool-1 has no commit of its own). TheTaaJ: `net/src/siphash.rs` (new), `net/src/stack.rs`, `net/src/lib.rs`, `docs/design/net-per-connection.md` (step 2's hash), K203's row (docs/items/era-13.md).*

## Step 0: what was there before

- **K203's row** (era-13.md), read in full. "On a port" has been done since net-1 (K55, entry 278). The night of 2026-12-04 (`ci-2`, entry 329) left the threads, for two reasons:
  - a pool around the one `Stack` would have to copy, unlock, send, lock again and consume, in order for each connection;
  - nothing measured showed the service to be the limit.
- **What has happened since then.**
  - k203-1 (entry 1125) measured the one thread full through loopback.
  - `design-j78-k203-1` (`docs/design/net-per-connection.md`) chose shards over a pool: each connection is owned by one thread, picked by a keyed hash of its ends. That removes the first reason, because nothing is unlocked and locked again, and a connection's bytes are never reordered. One connection is one shard, one queue each way.
  - k203-split-1 built steps 1-2, k203-threads-1 step 3 (a control thread and a shard thread), and k203-threads-2 steps 4-5: up to four shard threads (`TAAJ_NET_SHARDS`), both ends of a loopback connection on one shard, and a send ring to the card for each shard thread.
  - The step 4 gate failed twice: one connection was 1.4 to 1.7 times slower with four threads. k203-threads-2's "Not done" ends with: "a profile of net with four shard threads under loopback load, to find the per-frame cost that four threads pay and one does not".
  - pipe-pickle-1 fixed k203-threads-2's eight review findings, and found `Mutex::try_lock` freeing its holder's lock (trylock-fix-1).
- **Branches.**
  - None of k203-threads-2, pipe-pickle-1 or k228-mq-1 is on origin/main. All three are on origin/stack-night-2, the frozen stack of round 2, and stack-night-1 is an ancestor of it.
  - A merge of pipe-pickle-1 into stack-night-1 conflicted in six files that stack-night-2 had already resolved. So this branch starts from stack-night-2.
  - Nothing of this step is on any other branch: `git branch -r | grep -i 'k203\|pool\|shard'` lists only the branches above.
- **So the "last step" is step 4's gate**: make N shard threads pay, or show why they do not.

## The design (written before the code)

What is per connection and what is shared, the locking, and how the port's events reach the threads without reordering a connection's bytes. All of this was built by the earlier steps, and is said here as it stands:

- **Per connection, owned by one shard thread.**
  - The connection itself (`Slot`: TCP state, buffers, timers), its stream channel and rings to its program, and its deferred ACKs.
  - Its shard is `shard_of(key, shards, local port, remote address, remote port)`, with the two ports taken in order, so that both ends of a loopback connection agree.
  - The connection never moves. Every event of its own reaches that one thread:
    - its program's doorbells, because its stream channel is bound on the shard thread's own port;
    - its segments: from the card, the control thread hands each one to the shard's queue by the same hash; through loopback, the sender puts it on the queue of the other end's shard;
    - its timers.
  - One thread and one FIFO queue in each direction keep its bytes in order. No lock is taken per connection.
- **Shared, and how.**
  - `Tables` (routes, interfaces): an `Arc` the control thread replaces. Shard threads take the new one at the start of a turn (a generation number).
  - `Neighbours`: a reader-writer lock, read per frame sent to a card.
  - The loopback and hand-on queues: one spin lock for each queue.
  - The port table, the listened ports, and held ports: locks taken only at connect, listen and close.
  - The IPv4 identification: an atomic.
  - The lock order is documented in `stack::Common`. No lock is held across a system call.
- **The question left**: what does a shard thread pay for each segment when there are four shards that it does not pay when there is one?
  - The thing that depends on the count is `shard_of` itself. With one shard it returns 0 at once. With more, it was a keyed BLAKE2s of 25 bytes, run two or three times for every segment:
    - the queue for a segment to this machine;
    - the shard for each segment received;
    - for a frame from a card, `away` on the control thread.
  - net is built for size (`opt-level = "s"`, user/.cargo/config.toml).
- **The plan, checked before writing code**: measure whether the hash is the cost (an unkeyed stand-in, one build), and if it is, put in a keyed hash made for short messages.
  - **SipHash-2-4**. It is the hash-table PRF that languages use against hash flooding, which is what the shard's key is for: nobody outside picks ports that land on one shard.
  - Its key comes from the service's secret through BLAKE2s, once at `seed`. The secret itself stays BLAKE2s's key for the first sequence numbers, and only for them.
  - A segment from a connection to its own loopback peer goes on its own shard's queue with no hash at all. Both ends hash alike by construction whenever the other end's remote address is this end's.
  - The gate is then run again. If it passes, the default changes, to N from the CPU count, at most 4. If it fails, N stays 1, and what is left is said.
- **Review of the design against the row's old reason.** That reason was copy, unlock, send, lock again, for each connection. It does not hold for shards: a connection's state is never touched by two threads. Nothing here changes a lock, a queue or the order of anything. The step is a pure function changed, plus one shortcut that is equal to the hash by construction, so it can be done safely in a day.

## What was found

**The hash was the per-segment cost.** All runs below are under KVM with `TAAJ_CPU=host`, on 4 CPUs. **The host was shared and loaded** (load average 16 to 30, 12-14 other lanes building and booting), so the same build's runs differ by up to 2 times. Every number here is noisy, and builds were booted in turns.

- `netbench -p 1 -l`, 8 GiB through loopback, with `netinfo` typed twice meanwhile (`build/bnp-i-*`):

| build | MB/s | TCP segments in between the two netinfo |
|---|---|---|
| stack-night-2, `TAAJ_NET_SHARDS=1` | 1727 | 205 k |
| stack-night-2, `TAAJ_NET_SHARDS=4` | 1050 | 101 k |
| `=4`, `shard_of` an unkeyed FNV (an experiment, not kept) | 2262 | 224 k |

- In all three, net was at 99% of one CPU, and both ends of the connection were on one shard ("connections 2, 0, 0, 0"). With BLAKE2s, a segment cost the shard thread about twice as much. The cause was BLAKE2s at "s": a hash of 25 bytes took about 1-2 µs there, against 0.25 µs at the host's release build (`bnpbench`, 200 000 hashes).
- That also explains k203-threads-2's measurements: one connection 1.4-1.7 times slower with four threads, and four threads carrying no more than one.

## What changed

- **`net/src/siphash.rs`** (new): SipHash-2-4, written from the paper (Aumasson and Bernstein, 2012).
  - Checked against the paper's Appendix A example, the reference implementation's vectors for 0, 1, 7, 8 and 63 bytes, and the standard library's own SipHasher (also 2-4) for every length from 0 to 64 under two keys.
  - No `unsafe`, no allocation.
- **`stack::shard_of`** hashes the remote address and the two ports (in order) with SipHash-2-4, under `shard_key`.
  - The input is unchanged apart from the "shard" prefix, which BLAKE2s needed to keep the hash apart from `first_number`'s; SipHash has its own key.
  - The length still tells IPv4 from IPv6.
- **`shard_key`**: BLAKE2s of "shard" under the secret, made once at `Stack::seed` (and from a zero secret before it) and copied into each split stack. `Way` carries it beside the secret.
- **`Shard::flush`**: a segment to this machine goes on this shard's own queue, without the hash, when its source address is its remote address. That is every loopback connection to 127.0.0.1, ::1 or the card's address: its two ends hash alike (step 4). Otherwise, for 127.0.0.2 answered from 127.0.0.1, the hash says where.
- **Not changed**:
  - the threads, queues, locks, the protocol, abi.lock, and `TAAJ_NET_SHARDS`;
  - the default of one shard thread (below);
  - with one shard, `shard_of` returns 0 before any hash, as before.

## The gate, again

The gate is the design's step 4: keep N > 1 only if 4 loopback connections carry over 1.3 GB/s **and** more than one thread does, and one connection is no more than 5% slower. Measured with `tools/netbench-parallel-test.sh` (`build/bnp-g-*`), builds of `=1` and `=4` with this branch's code booted in turns. MB/s.

**512 MiB per connection, 3 rounds** (1 and 4 connections through loopback, then the card):

| | 1 shard thread | 4 shard threads |
|---|---|---|
| loopback, 1 connection | 2351, 1573, 1894 | 1850, 1306, 1652 |
| loopback, 4 connections | 2299, 1918, 1834 (net 99%) | 2257, 2101, 1905 (net 172-179%) |
| card (virtio, user net), 1 out / in | 147/220, 70/132, 81/95 | 148/232, 83/113, 109/169 |
| card, 4 out / in | 176/199, 130/191, 149/213 | 126/252, 114/180, 155/257 |

**1 connection, 1024 MiB, 5 rounds**, with a third build: one shard and 3 more threads in net that only wait (an experiment, not kept), to see whether more threads alone cost anything:

| | runs | median |
|---|---|---|
| 1 shard thread | 2455, 2000, 1440, 1922, 2168 | 2000 |
| 1 shard thread + 3 idle threads | 2029, 1126, 1728, 2032, 1986 | 1986 |
| 4 shard threads | 1638, 1119, 1667, 2209, 1781 | 1667 |

**Before this branch** (stack-night-2, 64 MiB, 2 rounds): one connection 2218, 1016 against 403, 355 with four threads; four connections 1900, 1845 against 1588, 1565.

- **One connection with four threads is now 0.83-0.87 of one thread** (medians 1652 against 1894, and 1667 against 2000). Before this branch it was 0.2-0.6. That is still outside the gate's 5%. The idle threads did not explain it (1986 against 2000), so some per-segment cost that depends on the number of shards is still there. It is smaller than the noise of a single run, and finding it needs a profile.
- **Four connections with four threads**: medians 2101 against 1918, a gain of about 10%, which is within the noise. Not the clear gain asked for.
  - net was no longer the limit. `netinfo` during 4 pairs (4 GiB each) said "connections 2, 2, 2, 2": one pair on each shard, as `port_for` steers them.
  - net used 180% and the whole machine 60% of its 4 CPUs, yet each pair carried 533 MB/s, against about 1.9 GB/s alone. Neither net's threads nor the CPUs were full, so the next limit is outside net: the wake-ups between netbench's 8 threads and net's 4 across the kernel, and the host's own load on 4 virtual CPUs.
- **Through the card**: the virtio driver is at 77-90%, and net at 48-83%. The driver and QEMU's user network limit, as k203-1 found, so four threads change nothing there.
- **So the gate fails again, and one shard thread stays the default** (`SHARDS` 1). `TAAJ_NET_SHARDS=2..4` stays the build option, now without the hash's cost.

## Bugs

1. **With more than one shard, the shard hash took about as long as the rest of a segment's work through loopback** (above; k203-threads-2's "per-frame cost that four threads pay and one does not").
   - Cause: a keyed BLAKE2s of 25 bytes, two or three times per segment, in a build optimised for size.
   - Fix: SipHash-2-4 under a key made from the secret once, and no hash at all for a loopback segment to its own shard.
   - Proof: one connection through loopback with four shard threads went from 403-1050 MB/s to 1306-2209 MB/s, and the unkeyed stand-in carried 2262. Mutants 1-14 below.

## Tests

**Host** (`cd net && cargo test --release`): 199 tests (plus http_client's 13), all pass; 5 are new:
- `siphash::tests::the_papers_example_and_its_reference_vectors`, `as_the_standard_librarys_siphasher_says` (every length 0-64, two keys), `every_byte_and_the_key_matter`.
- `stack::tests::the_shards_key_comes_from_the_secret_and_is_not_it`: different secrets give different keys, and one secret always the same. The key is not the secret's bytes, and not the unseeded key.
- `stack::tests::a_segment_to_itself_goes_to_the_other_ends_shard`: a connection to 127.0.0.2, answered from 127.0.0.1, so the ends do not hash alike. Each SYN goes on the queue of the other end's shard, which differs from its own for some of 40 ports.
- The existing `a_loopback_connections_two_ends_are_on_one_shard` already checks the shortcut's case: the SYN is on its own shard's queue for 127.0.0.1, the card's address and ::1.
- The concurrency was not changed (no lock, queue or thread). The crate's thread tests (`threads_check`: real threads, every byte checked, loopback across shards) pass unchanged. A loom-style model was not written, because there is no new interleaving to model.

**Mutants, by hand** (`bnp-mutants.py`: each applied alone to net/src, the crate's tests run under MemoryMax=3G and a timeout, the file put back; the tree compared after):

14 in all, all caught:
1. the ports not in order (caught by both loopback shard tests);
2. always shard 0;
3. the address left out of the hash (`a_segment_to_itself_goes_to_the_other_ends_shard`);
4. the key left out (`the_shards_share_out_connections_evenly_and_by_a_secret`);
5. SipHash's rotation 13 made 12;
6. no length byte in the last word;
7. two final rounds, not four;
8. no `v[2] ^= 0xff`;
9. the key's halves swapped (the paper's vectors);
10. the shard key the secret's own bytes;
11. `seed` leaving the shard key as it was;
12. a split stack without the key (`threads_check::a_segment_goes_to_the_queue_of_its_shard`, `one_answer_sends_what_every_shard_held_for_the_address`);
13. the shortcut's queue always shard 0 (the loopback tests);
14. the shortcut for any address of this machine (`a_segment_to_itself_goes_to_the_other_ends_shard`).

Mutants 5-9 were run again after siphash.rs moved to `as_chunks` (clippy's `chunks_exact_to_as_chunks`), and all were still caught.

**Boots** (KVM; the host loaded):

- **The default build** (one shard thread):
  - `quickboot64-test` passed, first and last (1.344 s to the shell);
  - `net64-test`, `http64-test`, `netstress64-test` (4 CPUs, 8 threads of 100 connections, through loopback and the card, every byte checked: 702 whole, 0 failed, "connections left [0]");
  - `netbench-parallel64-test` (1, 4 and 8 at once);
  - `ipcbench64-test` (PC and AArch64; its summary in build/ipcbench64.log.summary).
- **`TAAJ_NET_SHARDS=4`**, the path this branch changes:
  - `netstress64-test`, the SMP boot under load. It ran on 4 CPUs, 800 connections over 8 threads, with "shards 4, connections left [0, 0, 0, 0]" and 0 failed;
  - `net64-test` and `http64-test` passed.
  - `tcp64-test` **failed two checks, and fails them the same on stack-night-2's own `=4` build** (booted with the same disk), so neither is from this branch:
    - "tcpsend did not connect from the first free port": `port_for` steers a connect to its least-loaded shard;
    - cnet self's "non-blocking connects ... until nobody takes more".
  - Both assume one shard (see Not done).
- **The gate's 40 boots**, and the base and experiment builds' boots, are above.

## Not done

- **N > 1 by default**: the gate fails. One connection with four threads is 0.83-0.87 of one thread, and four connections carry about 10% more, within the noise. What is left:
  - the remaining per-segment cost that depends on the number of shards. Under KVM, `profile` lost 99.9% of its samples to the trace ring (803 413 lost of 804 292 in 4 s), so it could not say where the time goes. A profile that keeps its samples is a kernel tracing matter (k203-1's bug 4 noted the same);
  - the limit with four connections: neither net nor the CPUs were full (net 180%, the machine 60%). It is in the wake-ups between programs and net's threads, in the kernel's scheduler and IPC, not in the network service;
  - the gate measured on a quiet host. On this one, single runs of the same build differ by up to 2 times.
- **Before N > 1 can be the default, tcp64-test must allow for shards.** Its two checks fail with `TAAJ_NET_SHARDS=4` on stack-night-2 as on this branch:
  - "tcpsend did not connect from the first free port": with shards, a connect takes the first free port that lands on its least-loaded shard;
  - cnet self's non-blocking connects to a listener with a backlog of 1 "until nobody takes more" (errno 115, EINPROGRESS): with shards, how many a listener takes before the next one waits is not what the check expects. This one is to be understood before the default changes: either the test or the backlog's meaning across shards.
- **Seen once, not again**: in one `netbench-parallel64-test` on the default build, the third count (8 at once) carried 11 MB/s in from the host and then 85 MB/s through loopback, with logd at 13%. Two more runs of 8 at once on stack-night-2's build and two on this branch's carried 1391-2018 MB/s. It is in the default build's path, where this branch changes nothing (one shard: no hash). Its log is in build/netbench-parallel64.log until the build directory is cleaned, and it is noted here in case it comes back.
- **RSS** (the card's receive queues steered to the shard) and **e1000's one queue**: as in k203-threads-2.
- **Connections to 127.0.0.2** never complete (answered from 127.0.0.1): as before.

## The goals

- Nothing changed for programs, or for the default build's behaviour: one shard thread, and `shard_of` returning 0 before any hash. abi and `idl/abi.lock` are unchanged.
- The shard hash stays keyed with a key from the kernel's random secret, so no remote host can aim connections at one shard. SipHash-2-4 is the standard choice for exactly that.
- No `unsafe`, no new lock, no new thread.

## Testing note

Automated: `cd net && cargo test --release` (199 tests: SipHash-2-4 against the paper's and the reference's vectors and the standard library's SipHasher; the shards' key from the secret; a segment to this machine on the queue of the other end's shard, with no hash for a loopback connection's own). Boots: `make quickboot64-test net64-test http64-test netstress64-test netbench-parallel64-test ipcbench64-test`, and with `TAAJ_NET_SHARDS=4`: `make netstress64-test net64-test http64-test` (4 CPUs: "shards 4, connections left [0, 0, 0, 0]"). Measured, not judged (the host loaded, runs noisy): `tools/netbench-parallel-test.sh` with builds of `TAAJ_NET_SHARDS=1` and `=4` booted in turns, KVM, `TAAJ_CPU=host`, 512 and 1024 MiB a connection. By hand: `netbench -p 1 -l 10.0.2.2 1 2 3 8192 &`, then `netinfo` twice, with `TAAJ_NET_SHARDS=4`. Expect "shards 4, a thread each; connections 2, 0, 0, 0" (both ends on one shard) and loopback at about the one-thread build's rate, not half of it. With `-p 4`, expect "connections 2, 2, 2, 2".

Reviewed: the whole diff, read as a reviewer would.
- The shard key is made at `seed`, which net calls before `split`, and it is copied into each split stack (mutant 12).
- No connection's shard can change while it lasts: the key is set once, before the first connection, and `shard_of`'s input is unchanged apart from the hash.
- The shortcut is exact. `source == remote` means that the other end's remote is this end's, and the ports go in order, so the hash would give this shard.
- No overflow: the message is at most 20 bytes, and the length's low byte is SipHash's own rule.
- No `unsafe`, no lock, no allocation, nothing ambient.
- Found and fixed:
  - two doc comments still saying BLAKE2s (`Stack::shard_of`, and the design note's step 2);
  - clippy's `chunks_exact_to_as_chunks` in siphash.rs.
