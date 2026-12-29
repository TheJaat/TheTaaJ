# K264, pipe-capacity-1: a pipe holds 64 KiB, as Linux's - stream channels, small writes joined in the kernel

*Journal entry · TheJat-WSL, 2026-12-25. From k264-6 (TheTaaJ 43003de46, TheKernel 5cc7205b), branch `pipe-capacity-1` in both. TheKernel: abi/src/lib.rs (channel_flags, stream::CAPACITY), kernel64/src/channel.rs (stream channels), ipc.rs (channel_create's flags, the queued send), account.rs (one charge for a joined message), syscall.rs. TheTaaJ: user/src/lib.rs (`channel_create_stream`), libc/src/pipes.rs (pipes are stream channels), libc/programs/clib.c (`pipe_capacity`, `pipes_nonblocking` for a pipe of bytes), documentation/12-the-c-library.md, K264's row.*

## Step 0: what was there before

- **k264-6's journal** ("Pipe capacity", section 5) designed this and built none of it: `abi::CHANNEL_QUEUE_MAX` (32) counts messages and a pipe's write of 2 bytes is one, so test_io's test_reentrant_write_buffered (100 writes of 2 bytes, each flushed, before any read) filled the pipe at the 33rd and hung; libc cannot join writes itself (a write that returned must be readable at once, and the queue is the kernel's). Its design: a *stream* flag at channel_create, a send without handles joined to the last waiting message when the first bytes (the tag) match and both fit in MESSAGE_MAX, readers unchanged.
- **How pipes work** (libc/src/pipes.rs): a pipe is a channel; a write is stream DATA messages of up to `DATA_MAX` (16383) bytes - `interrupt::write_stream` blocking (waits for `WRITABLE` on QueueFull), `write_now` with O_NONBLOCK (EAGAIN if the first message finds no room) - and a read receives one message into `Held` (a MESSAGE_MAX buffer) and hands out what is asked, keeping the rest. So a partial read is libc's already; the kernel's receive takes whole messages (`receive_serving`: peek and take under one lock hold, BufferTooSmall for a buffer smaller than the message). Every stream reader (libc's `Reader`, taaj's stdin, the shell's `take_output`, spawn.rs's `forwarded`) receives into MESSAGE_MAX bytes.
- **The limits**: MESSAGE_MAX 16 KiB, MESSAGE_HANDLES_MAX 8, CHANNEL_QUEUE_MAX 32 messages an end (512 KiB at most), each queued message charged to its sender's MessageBytes (K103, 4 MiB a program). channel_create took one argument; taaj's wrapper and escape.rs already pass 0 in the second register, so a flag there needs no new call number.
- **Branches**: no pipe-capacity branch anywhere (`git branch -r | grep -i pipe`: pipe-nonblock-1 and pipebench-1, both merged). The channel files in the unmerged K251/K45 branches, `git log origin/main..origin/<b> -- channel.rs ipc.rs abi syscall.rs`:
  - **k251-regs-1** (mine, 0afa55df): channel.rs gains `Channel::put_back` (a message put back first, past the capacity); ipc.rs's `Waiting` gains register fields, `send_direct` and `receive_serving` change, `call`'s callers get one more argument. Overlap: textual only around `send_direct` and the Channel impl; none in the lines changed here. `put_back` needs nothing from this branch: a stream's bytes are counted from the inbox when asked (`queued_bytes`), so a message put back is counted without a counter to keep in step.
  - **k252-wake-2** (MaK, 69d5c897): one line in ipc.rs near `ioports_enable`. No overlap.
  - **k45-k253-1** (MaK, bc750c4a, 200ff5d2): abi (job_terminal, startup flags, call 109), ipc.rs (spawn_from, sched_set/get). No overlap (abi: different modules; the new `channel_flags` module sits after CHANNEL_QUEUE_MAX).
  None of their code is rewritten here.

## What was done

### Stream channels (TheKernel)

- **abi**: `channel_flags::STREAM` (1) and `KNOWN`, channel_create's second argument (0: a channel of messages, as before; an unknown bit: InvalidArgument); `stream::CAPACITY` = 64 KiB, Linux's pipe.
- **channel.rs**: `Channel::new_stream`. A stream channel counts its room in bytes of data (each message's bytes after the tag) as well as in messages, and `send` first tries `join`: the message is appended to the last one waiting at that end when
  - both are data of the same kind - the same first byte, the stream's tag, and more than the tag (a message of the tag alone is kept, so no message vanishes);
  - neither carries handles, lends a priority or a scheduling context;
  - both are charged to the same account (`Charge::same_payer`; the joined message's charge `absorb`s the new one's count, and gives all of it back when it is received or dropped);
  - the two fit in one message (MESSAGE_MAX), and the stream has room for the new bytes.
  Its bytes go whole into that message or not at all, so a message is never split: a write of up to PIPE_BUF bytes (DATA_MAX, one message) is never divided between messages nor mixed with another writer's - each send is one step under the channel's lock. Otherwise it is queued in a place of its own, if a place and its bytes fit (`can_queue`). A message already taken is out of the inbox, so nothing joins a message being received; the direct hand-off to a waiting receiver (K62) is unchanged (it needs an empty queue). A joined message grows by doubling, capped at MESSAGE_MAX: a byte at a time is not a copy of the whole each time.
- **Writable** (`can_send`, which abi::wait::WRITABLE, `kernel_can_send` and `send_direct` ask) on a stream channel: a place, and room for a whole message's data (DATA_MAX). So a writer told there is room is never refused - libc's blocking write waits for WRITABLE after QueueFull and must not spin - and POSIX's poll rule for a pipe holds: writable when PIPE_BUF bytes fit. A send can be accepted when WRITABLE says no (a byte into 4 bytes of room); never the other way.
- **Readable** is unchanged: a message waiting is at least one byte.
- **A reader takes what it asks for** (`Channel::receive_up_to`, `peek_up_to`; bug 1 below): on a stream channel, a receive into a buffer smaller than the data message waiting - and big enough for the tag and a byte - takes the tag and as many bytes as fit; the rest stays first in the inbox, its tag in front again, for the next receive by any reader. The part delivered gives back its share of the sender's charge (`Charge::give_back`). A plain channel, a message with handles, or a buffer of one byte: as before, BufferTooSmall and nothing taken. This is k264-6's design's one gap: it kept "readers change nothing", and joined messages broke a pipe with several readers.
- **ipc.rs**: `create(out, flags)`; `channel_with(account, room, stream)`; the queued send checks `can_queue` before moving handles only for a message with handles (which never joins), and otherwise lets `send` say - a refusal comes back with the message, its charge given back after the locks are let go. Plain channels: one more test of a bool in `send`, the same `can_queue` as before.

### Pipes (TheTaaJ)

- `taaj::channel_create_stream()`; libc's `pipe` (and so `pipe2`, the shell's, `system`'s and `popen`'s private pipes) makes a stream channel. Socketpairs and spawn.rs's forwarding channel stay plain: a socketpair is k264-5's libc sockets (another lane's), and a SOCK_DGRAM pair must keep its boundaries.
- **Reads ask for no more than they want** (`asked_room`): `Reader::read` and `read_now` receive into the tag and the bytes asked (at least one, at most DATA_MAX), so on a pipe the kernel hands over that much and keeps the rest for whichever program reads next. On any other channel (standard input from a program, a socketpair) the kernel refuses the small buffer, BufferTooSmall, and the read takes the whole message into `Held` as before - one more system call for the first read of each such message bigger than the read.
- **`Reader::ready`** (poll and select) no longer takes a message in: a receive into one byte takes only a one-byte message (a pair's PAIR_SHUT, an empty DATA) and is refused by one with bytes, which says "readable" and leaves them in the channel. Taking them in made them this process's alone.
- `F_GETPIPE_SZ`: libc has no `F_GETPIPE_SZ`/`F_SETPIPE_SZ`, so none was added (a GET without SET would only half-satisfy CPython's test_fcntl_f_pipesize).

### Checks

- **Kernel host tests** (channel.rs, 12 new): small messages joined; a plain channel never joins; 65536 one-byte sends fit and the 65537th is QueueFull and comes back, every byte read back in order, no message past MESSAGE_MAX; writable only with room for a whole message, a send of what fits taken, of more refused whole; two writers' 3000-byte messages read back as whole runs, a message too big for the last one's room not split to fill it; handles, a lent priority, another tag and the tag alone never joined; a stream still counts messages; charges join only from the same account and are given back whole; a closed reader refuses and joins nothing; a reader takes what it asks for (two tasks joined, one taken, the rest left with its tag, the charge given back part by part); only a stream's data message is taken in part (not a plain channel's, not one with handles, not into one byte).
- **clib `pipe_capacity`**: 65536 one-byte writes into an O_NONBLOCK pipe, all taken; the 65537th EAGAIN; poll not writable; all read back in order; writable again. The same on a blocking pipe - none waits - and the 65537th waits until a SIGALRM handler without SA_RESTART ends it (EINTR, one alarm). Two threads writing 40 runs each of 100, 4096 and PIPE_BUF bytes into one pipe while a third reads in odd sizes: every run whole, 40 of each.
- **clib `pipes_nonblocking`** changed with the pipe: four PIPE_BUF writes fill 65532 bytes, so the 4 left take one-byte writes (it said a full pipe refused even one byte after the PIPE_BUF writes - true of 32 messages, not of 64 KiB); the check is now that the pipe holds exactly 65536, then one byte is EAGAIN; the drained count is counted in bytes, not in PIPE_BUF reads.

## ipcbench before and after

`ipcbench-test.sh` (what `make ipcbench64-test` runs) under KVM (the PC) and emulated (AArch64), from copies of k264-6's images and of this branch's last build, in turn, two rounds each, so both ran on the same host at the same time (load average 11-30 from other lanes). Before (k264-6), round 1 then round 2:

| Machine | CPUs | Round trip, two programs (median, 99%) | Round trip, two threads | Messages, 1 KiB | Shared memory | 4 clients: a server of 1 thread, of 4 (requests/s) | 4 clients, no work: plain calls 1, 4 threads; port_reply_receive 1, 4 (requests/s) |
|---|---|---|---|---|---|---|---|
| PC (kvm) | 1 | 5802 ns, 15621 ns | 5342 ns, 12518 ns | 257 MB/s | 12157 MB/s | 16972, 17116 | 96663, 111651; 144539, 143110 |
| PC (kvm) | 2 | 16494 ns, 40564 ns | 16326 ns, 43002 ns | 414 MB/s | 8461 MB/s | 17350, 31712 | 93090, 145522; 119019, 174009 |
| AArch64 (emulated) | 1 | 99440 ns, 320992 ns | 41360 ns, 121072 ns | 12 MB/s | 839 MB/s | 5210, 3207 | 2731, 4755; 4464, 4436 |
| AArch64 (emulated) | 2 | 118752 ns, 265184 ns | 135216 ns, 689376 ns | 109 MB/s | 842 MB/s | 7432, 9041 | 9619, 10264; 7730, 10787 |
| PC (kvm) | 1 | 5667 ns, 48461 ns | 5907 ns, 15534 ns | 122 MB/s | 10529 MB/s | 14796, 16100 | 128598, 88904; 154071, 125621 |
| PC (kvm) | 2 | 12491 ns, 8169948 ns | 27148 ns, 97289 ns | 289 MB/s | 6567 MB/s | 15852, 26648 | 59053, 111838; 95523, 123623 |
| AArch64 (emulated) | 1 | 131376 ns, 2358208 ns | 45280 ns, 134784 ns | 13 MB/s | 811 MB/s | 4755, 4200 | 6871, 6627; 7362, 6256 |
| AArch64 (emulated) | 2 | 179792 ns, 494432 ns | 93232 ns, 349104 ns | 109 MB/s | 863 MB/s | 7783, 9177 | 11449, 12665; 13631, 12921 |

After (this branch, its last build), round 1 then round 2:

| Machine | CPUs | Round trip, two programs (median, 99%) | Round trip, two threads | Messages, 1 KiB | Shared memory | 4 clients: a server of 1 thread, of 4 (requests/s) | 4 clients, no work: plain calls 1, 4 threads; port_reply_receive 1, 4 (requests/s) |
|---|---|---|---|---|---|---|---|
| PC (kvm) | 1 | 5910 ns, 9247 ns | 5249 ns, 91366 ns | 197 MB/s | 7514 MB/s | 10473, 18729 | 43596, 27198; 164711, 55773 |
| PC (kvm) | 2 | 16447 ns, 43488 ns | 20926 ns, 494017 ns | 350 MB/s | 8187 MB/s | 16131, 27997 | 89175, 102489; 130169, 150690 |
| AArch64 (emulated) | 1 | 107104 ns, 406880 ns | 43536 ns, 189568 ns | 11 MB/s | 761 MB/s | 4694, 4683 | 6654, 6140; 6932, 6592 |
| AArch64 (emulated) | 2 | 155904 ns, 438816 ns | 123632 ns, 309488 ns | 99 MB/s | 827 MB/s | 7046, 9147 | 10180, 11015; 11671, 12718 |
| PC (kvm) | 1 | 5360 ns, 14473 ns | 6402 ns, 17394 ns | 251 MB/s | 9536 MB/s | 16970, 19718 | 112184, 105283; 134894, 134994 |
| PC (kvm) | 2 | 15787 ns, 42538 ns | 16982 ns, 44465 ns | 412 MB/s | 10404 MB/s | 17188, 30632 | 104720, 142169; 125113, 100083 |
| AArch64 (emulated) | 1 | 95824 ns, 334064 ns | 37984 ns, 157472 ns | 14 MB/s | 975 MB/s | 5283, 5073 | 6573, 7385; 7620, 7223 |
| AArch64 (emulated) | 2 | 108224 ns, 242080 ns | 64240 ns, 205056 ns | 112 MB/s | 990 MB/s | 8568, 9639 | 11753, 10711; 11914, 12632 |

Read: each build's two rounds differ from each other by as much as the builds differ (the PC's one-CPU round trip between two programs: 5.8 and 5.7 us before, 5.9 and 5.4 us after; two CPUs 16.5 and 12.5 before, 16.4 and 15.8 after; 1 KiB messages 257 and 122 MB/s before, 197 and 251 after). No regression shows on the message path, and none is expected: a plain channel's send tests one more bool and keeps its queue check; its receive asks `splits`, which stops at the same bool. ipcbench makes no pipes, so the stream path is not in these numbers (clib's checks are its proof). Two earlier rounds each, with the branch's first build (before bug 1's fix) on a busier host (load 23-41), said the same (the PC's one-CPU round trip 11.0 and 12.1 us before, 6.1 and 11.9 after). One run before those, by mistake under TCG (the script run without the Makefile's TAAJ_ACCEL), had "every reply its own request's, no client served by two threads at once: NO" on the PC with 2 CPUs in the 4-client pool - on k264-6's own images, before any change here; not seen in the eight KVM runs. Noted for K251's lane.

## Bugs

1. **A pipe read by three programs lost tasks once small writes joined** (found by clib's `shared_readers`, k264-6's Pool check, on this branch's first boot64-test).
   - **Evidence:** "clib: FAILED: a pipe read by three programs in turn: every task taken once, each answered" - "clib: 33 of 40 tasks answered".
   - **Cause:** the parent writes each task as two small writes (a 4-byte length, a 4-byte task), which now join into one message holding several tasks; a child reading 4 bytes received the whole message into its own `Held`, kept the tasks after its own, and the other children never saw them. Each message was one task before, so a whole-message read took exactly one. k264-6's design said "readers change nothing": not so with several readers.
   - **Fix:** the kernel hands a stream reader only what it asks for (`receive_up_to`), libc asks for only what the read wants (`asked_room`), and `ready` peeks instead of taking.
   - **Proof:** `shared_readers` passes on the fixed build (below); the host tests `a_stream_reader_takes_what_it_asks_for_and_leaves_the_rest` and `only_a_streams_data_is_taken_in_part`, mutants k14-k18.

(The TCG baseline's "NO" in the ipcbench section is k264-6's, not this branch's.)

## Tests

On the host:
- `cargo test --lib` in kernel64 (779 passed, the 12 new among them) and `cargo test` in kernel/abi (103 passed).
- `make libc-test`: passed.

Hand mutants of the queue (each applied alone, the channel and account tests run, restored; tools in the scratch script):

| # | mutant | caught by |
|---|---|---|
| k1 | never join | holds its capacity, joins small messages, charges join |
| k2 | a message with handles joined | handles, priorities and other tags never joined |
| k3 | joined onto a message with handles | the same |
| k4 | no MESSAGE_MAX bound on a join | never split or mixed; writable only with room; holds its capacity (a message past MESSAGE_MAX) |
| k5 | a join past the stream's room | holds its capacity (the 65537th taken) |
| k6 | `can_queue` ignores bytes | writable only with room; holds its capacity |
| k7 | writable with room for one byte | writable only with room for a whole message |
| k8 | the tag counted as data | writable; joins; holds its capacity (65536 do not fit) |
| k9 | any payer joins | charges join only from the same account |
| k10 | `absorb` drops the count | the same (the account given back less than it was charged) |
| k11 | the tag not compared | handles, priorities and other tags never joined |
| k12 | a lending message joined | the same |
| k13 | the tag alone joins (vanishes) | the same - survived the test's first form, which sent the tag alone only after another tag; the test now sends it after a data message |
| k14 | a stream's message never taken in part | takes what it asks for; only a stream's data taken in part |
| k15 | the part delivered not taken out of the message | the same |
| k16 | the part delivered still charged | takes what it asks for (the account's count) |
| k17 | a one-byte buffer splits a message | only a stream's data taken in part (libc's `ready` relies on this) |
| k18 | a message with handles split | the same |
| l1 | libc's read takes the whole message (the branch's first build) | boot64-test: `shared_readers`, 33 of 40 tasks (bug 1) |

On TheTaaJ, through the shared boot slots, on the last build, all passed:
- `make boot64-test`: "library: 794 checks, all passed" (780 before: `pipe_capacity`'s 14 among them; `shared_readers`, bug 1's, passes).
- `make eintr64-test`: "EINTR (x86_64): 23 checks passed" (a pipe's read and write ended by a handler without SA_RESTART).
- `make python64-test`: passed, its Pool line the host's ("py: pool ... [0, 1, 4, 9, 16, 25, 36] ... 0").
- `make python64-suite PYTHON_SUITE=test_io`: "test_io: ran 667, failures 0, errors 2, skipped 18" - test_reentrant_write_buffered and test_reentrant_write_text ok; k264-6 ran 665 with those two left out. The two errors are k264-6's test_large_file_ops ("too big for a file").
- `make quickboot64-test`.
- `make aarch64-test`: "all passed" on its second run; the first failed its smp8 boot's early `[selftest] serial: ... transmit interrupts` line (eight emulated CPUs on a host at load 30, before any program or channel; the boot went on to its prompt), and passed whole when run again.
- ipcbench (`ipcbench-test.sh`, above): every measurement, both machines, 1 and 2 CPUs, eight runs.

## What is left, and why

- **test_reentrant_write_*** pass now; they can come off the whole suite's ignore list (k264-6's runs left them out).
- **Socketpairs** (SOCK_STREAM) could be stream channels too (one flag in sockets.rs's socketpair); left for k264-5's lane, which holds libc's sockets. A SOCK_DGRAM pair must stay plain.
- **F_GETPIPE_SZ / F_SETPIPE_SZ**: libc has neither; a pipe's size is fixed at 64 KiB here.
- **Readers outside libc** (taaj's standard input for Rust programs, the shell's output reader, spawn.rs's forwarding thread) still take whole messages, up to MESSAGE_MAX: right for a pipe's only reader, which each of them is today; a Rust program sharing a pipe with other readers would keep what it did not ask for, as libc did before bug 1's fix. taaj's `Input::read` can ask for what it wants the same way when that is needed.
- **Writable** stays a whole message's room (16383 bytes), as POSIX allows (writable when PIPE_BUF fits); Linux says writable with one free page.

## Testing note

- `cargo test --lib --target x86_64-unknown-linux-gnu -- channel:: account::` in kernel/kernel64: the stream channel's tests.
- `make boot64-test`: clib's `shared_readers` (several programs reading one pipe: each takes what it asks for) and `pipe_capacity` ("a pipe holds 65536 bytes written one at a time", "the 65537th waits", "two writers of ... every run whole") and `pipes_nonblocking` ("the full pipe holds 64 KiB, as Linux's").
- `make ipcbench64-test`: the message path; compare with the tables above, on a quiet host.
- `make eintr64-test`, `make python64-test`, `make quickboot64-test`, `make aarch64-test`.

## The goals

A pipe that holds what POSIX programs expect of one - 64 KiB however it is written, PIPE_BUF writes whole - made where the queue is, in the kernel, without more memory and without a change to any reader or to channels that are not streams.
