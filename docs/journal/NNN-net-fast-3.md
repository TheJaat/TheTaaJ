# net-fast-3: TCP out sent in whole segments - a 1 MiB send buffer, a program's records sent together, one doorbell a write

*Journal entry · TheJat-WSL, 2026-12-29 (M6, speed). On net-fast-2 (ef3fe7d45); TheKernel unchanged (742ec868). TheTaaJ: `net/src/stack.rs` (TCP_BUFFERS, `Stack::tcp_write_held`, `Stack::tcp_flush`), `user/src/bin/net.rs` (`StreamRings::send_out`, `send_out_held`, SEND_HELD_MAX, a lazy `carry`, `Card::send_with`'s clock), `user/src/net.rs` (`TcpStream::write_pieces`, `ring_owed`, `hold_bell`, a lazy `held`), `user/src/bin/netbench.rs` (`-o`, `-c`).*

## Why

After net-fast-2, TheTaaJ trailed Linux on the tap (`netbench-tap64`'s setup) in three rows: connections a second (about 4100 against 6200-7100), everything on one CPU (about half), and TCP out on two CPUs (92%). The order was to profile first, cut the cross-process steps per connection, batch doorbells, and look at TSO send sizes and TCP out's window. The card's driver stays in its own process and IBPB stays on at every switch (the user's decisions).

## What was measured first

- **net-fast-2 merged with ipc-direct-1** (in a throwaway tree): no difference beyond the host's noise in any row, on one CPU or two.
- **Connections**, from a kernel trace of `netbench -c` (new: connections alone, with where each one's time goes):
  - About 140 us to make one, 120 us until the other side's end and 14 us to close, against a ping of 55-65 us.
  - About 99 system calls and 6 switches per connection, across netbench, net and nic.
  - The host's own part (its accept, a thread, its close) is about 110 us of that.
  - The rest is spread over the hops (program to control thread, control thread to shard, card interrupt to nic to net, net to program), at 5-20 us each. No one step is large.
  - Two other changes measured no difference within the noise: taking the stream rings' 256 KiB from a pool made ahead, and making `carry` and `held` only when needed. (The host was at load 15-30 from other lanes all session.) The pool was dropped; the lazy buffers were kept for the memory they save (below).
- **TCP out**, with `netinfo` after each run: 2 GiB went in about 65 500 frames, whatever the buffers were set to. Each segment was exactly 32 KiB, one stream record (STREAM_RECORD_MAX). The service wrote each record into the connection and sent it at once (`tcp_write_with` flushes), so every segment ended at a record's end, and each segment brought back an acknowledgment of its own.

## What changed, and what each was worth

Measured with `netbench -o` (new: TCP out alone), 2 GiB, the builds alternated under the perf lock, frames counted by `netinfo` (host load 10-20).

1. **Send buffer 1 MiB** (TCP_BUFFERS; 256 KiB before; it still starts at 16 KiB and grows).
   - Two CPUs: 1.2-2.4 GB/s became 2.5-2.9.
   - One CPU: **slower**, 610-870 MB/s became 380-690. More acknowledgments came back (40 000-58 000 against 25 000-45 000), and each one is a wake of nic and of net on the one CPU.
   - 512 KiB fell between the two on both counts.
2. **A program's records sent together.** `send_out` writes them with `tcp_write_held` and flushes once: at the end, after SEND_HELD_MAX (256 KiB), or when the carry path's `tcp_write` sends.
   - Two CPUs: frames fell from 65 500 to 43 000 (segments of about 49 KiB), and 2.5-2.9 GB/s became 3.1-3.2.
   - One CPU: unchanged. There the program rang the service after every record, and the service woke and sent that one record.
3. **One doorbell per write.** `write_pieces`, in the program's library, rings the sleeping service after every second record of a write and after the last, not after each. Before any wait for room it rings the bell it owes. C's `send` (libc's `try_write`) gets the same.
   - One CPU: back to the 256 KiB build and a little above it (815-1445 against 816-1416), with acknowledgments back to 27 000-45 000.
   - Two CPUs: 3.8-4.0 GB/s.
4. **The clock read only once the frame ring is full** (`Card::send_with`), not for every frame sent.

Tried and not kept: holding a TSO segment that the windows cut short until a whole one fits (Linux's `tcp_tso_should_defer`). With the changes above it changed neither the frame count nor the speed, so it was not worth its stall risk.

## Before and after, against Linux

The full `netbench-tap64` run (`compare.sh`), 1 GiB, two rounds, builds and Linux alternated under the lock. The host was at load 17-19 from other lanes' tests, and Linux's own numbers moved by up to 40% between rounds.

**2 CPUs, vhost on** (MB/s; connections a second):

| | before (net-fast-2) | after | Linux |
|---|---|---|---|
| TCP out | 1502 / 1147 | 2481 / 2652 | 3076 / 3278 |
| TCP in | 2142 / 2012 | 1259 / 2341 | 4409 / 3235 |
| connections | 1871 / 2053 | 1537 / 1994 | 2878 / 4071 |
| loopback | 2447 / 2231 | 2163 / 2453 | 2559 / 2576 |

**1 CPU, vhost off:**

| | before | after | Linux |
|---|---|---|---|
| TCP out | 594 / 614 | 750 / 813 | 2652 / 2523 |
| TCP in | 1184 / 1217 | 1340 / 1298 | 2749 / 3007 |
| connections | 1539 / 1684 | 1525 / 1954 | 3257 / 3166 |
| loopback | 715 / 762 | 1066 / 1247 | 3788 / 2706 |

In the quieter stretches earlier (load 8-11, `netbench -o`), TCP out on 2 CPUs was 3.8-4.0 GB/s, against net-fast-2's 1.4-2.4 and Linux's 2.2-2.6 in the same hour. This entry did not change TCP in or connections; their rows move with the load.

## Memory

- A connection's TCP send buffer may now hold 1 MiB. It grows from 16 KiB only while data waits and is given back when idle, but a connection to a slow reader can pin four times what it could before.
- The service no longer makes a connection's 32 KiB `carry` unless a record found too little room. The program no longer makes its 64 KiB `held` unless a record or message was read in pieces. That is about 96 KiB less for most connections.

## Not done

- **Connections a second.** The trace shows no single large step: the cost is the hops between three processes, 5-20 us each, on a loaded host. Cutting them is structural:
  - a program's CONNECT going straight to the shard that will own the connection, with no control-thread hop;
  - the connect answered with the stream rings in the same message, with no second round.

  Both change the net protocol (idl/net.idl, abi::net) and libc's socket calls, which are another lane's code, and need their own entry.
- **One CPU** stays at about a third to a half of Linux. Every acknowledgment still costs an interrupt, a nic wake and a net wake. A NAPI-style budget (nic keeps polling with interrupts off while frames keep coming) is the next lever; not tried here.
- **TCP in** was not worked on.

## Bugs

1. **One CPU slower with the 1 MiB send buffer** (build E against D2). Found by counting acknowledgments with `netinfo`. Fixed by the single doorbell per write (change 3), measured as above.
2. **Review, round 1** found four items, all fixed:
   - C's `send` (`try_write`) still rang once per record. The hold now covers it too (`write_pieces`).
   - A write longer than the ring left the service asleep until the ring filled. The owed bell is now rung after every second record.
   - A bell owed when the ring was found broken would have gone out on the message channel. It is cleared there now.
   - Two doc comments were unclear; reworded. Round 2 found one more doc nit (`write_pieces`), also reworded.
3. **Measurement runs stuck.** Another lane's 20-CPU boot held the machine's boot slots, so the tap runs waited past their timeout and left no log. Measured again once the slots were free.

## Tests

- Host, release: `net` 226 + 13 (new: `writes_held_go_out_together_at_the_flush`).
- Mutants, each alone and restored: `tcp_write_held` taking nothing, and `tcp_flush` sending nothing: 2 of 2 caught. While the deferral was in, its test caught its mutant too.
- Coverage (`tools/coverage.py net virtio`): net 97.3% (floor 97), virtio 95.7% (floor 92).
- An independent review: round 1 found the items in Bugs 2; round 2 was clean but for one doc nit.

## Boots

On the final code (apart from one doc-comment rewording after round 2), one at a time: net64-test (niccheck: 1192 checks, and the 9 of the driver's restart), tcp64-test, kill64-test, netescape64-test, netstress64-test, virtio-modern64-test, prt64-test, sshd64-test, http64-test, iommu64-test, e1000-64-tcp-test, netdebug64-test, netdebug-cards64-test, netbench-parallel64-test, quickboot64-test, boot64-test, netbench64-test, aarch64-net-test, riscv64-net-test, netbench-tap64: **all 20 passed.**

## Testing note

To see the change, run `make netbench-tap64` with 2 CPUs (SMP=2) and vhost on, and compare "TCP out" with net-fast-2's build. `netbench -o HOST SINK SOURCE CLOSE 2048` followed by `netinfo` shows the frames out: about 43 000 for 2 GiB with 2 CPUs, against 65 500 before.
