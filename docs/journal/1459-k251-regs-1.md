# k251-regs-1 (K251): register messages - a small call and its answer with no memory copied

*Journal entry · TheJat-WSL, 2026-12-25 (M6). On main 831046758 (TheKernel e5ffca9), with my unmerged `ipcbench-ways-1` merged in first (both repositories). TheKernel: `abi/src/lib.rs` (`call::CHANNEL_CALL_REGS` = 112, `call::CHANNEL_REPLY_RECEIVE_REGS` = 113, `abi::regs`), `kernel64/src/ipc.rs` (`call_regs`, `reply_receive_regs`, `send_regs`, `put_back`; `Waiting`'s words; `send_direct` and `receive_serving` for a receiver in registers), `kernel64/src/channel.rs` (`Channel::put_back`), `kernel64/src/syscall.rs` (`dispatch_returning_args`, `returns_args`), the four CPUs' system call entries (`arch/x86_64/syscall.rs`, `arch/aarch64/vectors.rs`, `arch/riscv64/traps.rs`, `arch/loongarch64/traps.rs`), `kernel64/scripts/ipcbench-test.sh`. TheTaaJ: `user/src/lib.rs` (`syscall6_regs`, `call_regs`, `reply_receive_regs`, `RegsReceived`, `call_in_memory`; `call` picks registers), `user/src/bin/ipcbench.rs`, `user/src/bin/fuzz.rs`.*

## Before starting (no rework)

- **K251's row** (`docs/items/era-13.md`): steps 0-2, reply-and-receive (102), the direct switch (k251-switch-1, MaK-WSL), `ipcparts`' replying way (k251-parts-1) and the port form (107, k251-port-1) are built and merged (entries 379, 1120, 1234, 1254, 1290). Left in the row: "register messages, steps 3 and 4". MaK-WSL's mail 552 gave me "K251 (register messages, steps 3-4): it is ipc".
- **Journals:** 379 ("4. Small messages in registers ... no copy from user memory") and 1120 ("5. Small messages in registers. Not started"). No design beyond that sentence.
- **Branches:** `origin/k251-1`, `k251-switch-1`, `k251-parts-1`, `k251-port-1`, `ipcparts-line-1`, `net-rings-1` are in main. Unmerged: `ipcbench-ways-1` (mine; `ipcbench all` ends with `ways`) - merged into this branch first, its one conflict (`ipcbench-test.sh`'s list of required lines) joined by hand; `ipcparts-fix-1` - its content (`ways` out of `calls`) is already in main's `ipcbench.rs`, so nothing to take; `k252-wake-1/2` (MaK-WSL's K252) - its only line in `ipc.rs` is in `ioports_enable`, none of the functions this changes, so it was **not** merged.
- **Step 3** (rings for every stream): sockets have theirs (K210, entry 503). Files: the request path is `fileserver`'s, claimed by MaK-WSL's J115 (fileserver request paths, files.rs) - not touched here. **Step 4** (cheaper wake-ups across CPUs) is K252's, MaK-WSL's, in progress (`k252-wake-1/2`). Neither is in this branch; see Not done.
- **Call numbers:** 108-111 are taken on unmerged branches (108 k100-weight-1's SCHED_GROUP_WEIGHT, 109 k45-k253-1's JOB_TERMINAL, 110 k88-restart-1's MEMORY_ATTACH, 111 kept for jit-1), so these two are 112 and 113. `call::LAST` = 113; fuzz's NUMBERS 118.

## Why

A round trip of 16 bytes by `channel_call` reads nine words of request from the caller's memory, copies the request from the caller's memory into the server's (both processes' page tables walked and locked, `copy_between`), and the answer back the same way. seL4's small messages never touch memory: they go in registers. Entry 379 asked for the same.

## Design

- **The ABI** (`abi::regs`): a message of at most 32 bytes in four registers, byte i in byte i % 8 of word i / 8 - the bytes a little-endian CPU has in memory, so a message sent in registers and received in a buffer is the same message. The registers are the system call's arguments 2-6 - the length, then w0-w3 - and **the kernel writes its answer back into the same registers**:

  | CPU | length | w0 | w1 | w2 | w3 |
  |---|---|---|---|---|---|
  | x86_64 | RSI | RDX | R10 | R8 | R9 |
  | AArch64 | x1 | x2 | x3 | x4 | x5 |
  | RISC-V 64 | a1 | a2 | a3 | a4 | a5 |
  | LoongArch | a1 | a2 | a3 | a4 | a5 |

- **`channel_call_regs(handle, length, w0..w3)` (112):** channel_call with no handles and no deadline: the request sent, the answer waited for at the same end. Returns the answer's length; its bytes come back in w0-w3, and the length's register says SENT (1) or NOT_SENT (0) - whether the request went, as channel_call_reply's tenth word does.
- **`channel_reply_receive_regs(handle, length, w0..w3)` (113):** a server's answer sent on `handle` and its next request taken at the same end (the shape of every server of channel_call), both in registers; a length of `NO_ANSWER` sends none (a server's first wait). SENT also when there was no answer to send; NOT_SENT with the answer's error, and nothing waited for.
- **What does not fit is never lost:** an answer (or request) longer than 32 bytes or carrying handles is left at the end with BufferTooSmall, for a channel_receive with room - the refusal channel_call already gives a buffer too small. A request too long is refused (InvalidArgument) before anything moves.
- **No byte past a message travels.** The sender's words are unpacked to `length` bytes and packed again (`send_regs`), so whatever a program leaves in its registers past its message is never seen by the receiver.
- **The fast path:** a register message to a receiver already waiting goes into the receiver's `Waiting` - four words in the channel's state - under the channel's lock, no copy of anyone's memory, no allocation, its wake-up left to the sender's own wait (`Deferred`, k251-switch-1's direct switch). The receiver puts them in its registers on its way out.
- **Mixing ways is allowed, and each gives the same answers:**
  - a register message to a receiver waiting with a buffer: delivered into the same words; the receiver writes them to its buffer itself as it wakes, in its own address space (no second process's pages locked). If its buffer cannot take them (a page the program made read-only, or unmapped, while it waited), the receive fails as a queued one would, and **the message is put back first in its inbox** (`Channel::put_back`), charged to the receiver, so the next receive gets it - as a queued message stays where a receive into a bad buffer leaves it;
  - a message from memory to a receiver in registers: the sender reads its own bytes onto its stack (`copy_from_user_to`, its own pages only) and delivers them into the words;
  - no receiver waiting: queued as any message, charged to its sender (K103), and taken from the queue into registers, or into a buffer.
- **Every rule of the microkernel kept** (K251's condition): SEND and RECEIVE checked as channel_call checks them, the handle looked up once; a message carries no handle, so nothing moves between tables (K66 needs no check); a queued message is charged to its maker (K103); a call's request lends its caller's priority (K65), and the server's loan is given back as in reply_receive (K199, entry 308); the direct switch as k251-switch-1 made it; the order of messages kept (straight in only when nothing is queued before it).
- **Only CPUs that return the registers get the calls.** `syscall::dispatch_returning_args` is what the four CPUs' entries now call; they write `args[1..6]` back only after these two calls (`returns_args`), before a signal's entry is made (so a handler's saved context holds the answer). Plain `syscall::dispatch` is kept, and refuses the two with UnknownCall - for the CPUs being ported on other branches (i686, ARMv7, s390x, MIPS, SPARC), which call it until their entries return the registers.
- **User side:** `taaj::syscall6_regs` (x86_64, AArch64, RISC-V: the five registers are in-and-out operands); `taaj::call_regs(channel, request, reply)`, `taaj::reply_receive_regs(channel, answer, buffer)` (`RegsReceived::Request(n)` or `TooBig`, the request left for a receive; waits again after a signal, with nothing to send). **`taaj::call` now picks registers itself** when the call fits - no handles either way, request and answer buffer at most 32 bytes, no deadline - and falls back for good on the first UnknownCall (an older kernel); `taaj::call_in_memory` is the old way, kept for measuring both.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Size | 4 words, 32 bytes | 6 words (rbx, rbp, r12-r15 on x86): a different register set per CPU and a syscall stub that saves callee-saved registers; seL4's 4 message registers on x86 for the fast path |
| Where the answer comes back | The argument registers it came in, written by the CPU's entry after `dispatch` | A per-thread slot read by the entry: one more load on every system call's way out; a per-CPU slot: lost if the thread is preempted between the call and its return |
| Server's answer end | The same end it receives on (channel_call's server) | A separate `reply_end` as in 102: one more argument register, and the message would shrink to 3 words |
| A register message to a receiver in memory | Delivered into words, written by the receiver; put back on a bad buffer | Queued (an allocation and two copies: slower than the memory path it replaces, for every client moved before its server); a kernel-to-other-process copy (a second `copy_between`) |
| A bad buffer after delivery | Put back, charged to the receiver | Lost (a change of meaning from the queued path); charged to the sender (unknown by then, and it was the receiver's buffer) |
| `taaj::call` | Registers when the call fits | Leave every caller to opt in: the services' small calls (all `taaj::call`s with 32-byte answers) would never move |

## The numbers

Under KVM with `TAAJ_ACCEL=kvm TAAJ_CPU=host` (the PC) and emulated (AArch64, **TCG: emulation's figures, saying nothing of real ARM speed**), on TheJat-WSL with about 14 other lanes building - each first boot's numbers thrown away is not possible here (one boot, one measurement each), so every figure is the median of several boots, and the comparison that counts is the one made **in turn within one boot**.

**In turn** (`ipcbench`'s new line: a call in registers to a server answering in registers, then a call through memory to a server - a second program - answering with channel_reply_receive, 5000 times each, alternating, so a busy host slows both alike), each boot's median, 5 boots (the fifth is the final `ipcbench64-test`'s):

| Machine | CPUs | In registers | Through memory | Difference |
|---|---|---|---|---|
| PC (KVM) | 1 | 4211, 4288, 4327, 6387, 6394 ns | 5496, 5278, 5651, 8248, 8399 ns | **-19 to -24%** each boot |
| PC (KVM) | 2 | 4203, 5367, 5741, 5772, 8552 ns | 5479, 6996, 7545, 7178, 11317 ns | **-20 to -24%** each boot |
| AArch64 (TCG) | 1 | 82192, 87712, 88368, 92400, 93184 ns | 106192, 113056, 113568, 118912, 120512 ns | -22 to -23% |
| AArch64 (TCG) | 2 | 70688, 88800, 90720, 93584, 101808 ns | 89872, 114128, 117344, 117424, 132672 ns | -20 to -23% |

The register call is always measured first and the memory call second, in each pair; their order was not swapped.

**Before and after, across boots** (`ipcbench-test`, 6 boots of main and 6 of this branch, alternated; medians of the boots' medians): the existing lines move only with the host's load - the PC's `channel_call` through memory 5863 ns before, 5291 ns after on 1 CPU (6573 / 9864 ns on 2), within the spread of single boots (4.7-14.5 us); on AArch64 122352 / 108080 ns (134032 / 104664 on 2). Across boots, the PC's register calls (5595 ns on 1 CPU, 4684 ns on 2) are not separable from the memory calls (4882 / 5949 ns to the server answering with channel_reply_receive): the host's load swings single boots by 2-3 times, which is why the in-turn line was added. On AArch64 (TCG) the register calls are 79176 / 73984 ns against 101808 / 98864 ns.

What it saves, by its design: the request words read from the caller (9 words), the caller's request copied into the server and the answer back (`copy_between`: both processes' mappings and tables locked, pages walked, twice a round trip), and the answer's words read; what is left is the two entries, the switches, and the lookup.

## Bugs

None found in the boots. Found while writing: `ipcbench`'s first request maker could produce a byte asking for one of the server's test edges (0xf3 for 22 bytes); its bytes are kept below 0x80.

## Tests

- **Host:** `abi`: 105 passed (new: `bytes_go_in_as_a_little_endian_cpu_has_them_in_memory`, `a_message_comes_out_as_it_went_in_and_no_further`; `last_is_the_highest_call_number` with 113). `kernel64` (`cargo test --lib`, host): 769 passed, 3 ignored (new: `a_message_put_back_is_the_next_received_even_in_a_full_inbox`). The kernel builds with no warnings for x86_64, AArch64 and LoongArch; RISC-V checked by its boot.
- **`ipcbench`'s checks** (`ways`, run by `all` on every `ipcbench64-test` boot, and so on x86_64 and AArch64, 1 and 2 CPUs): "register messages gave the same answers as messages in memory, 0 to 32 bytes, to a server in registers and to one in memory, and the same refusals; ...". For each length 0-32: a call in registers, a call through memory and `taaj::call` to the server in registers; a call in registers to a server in memory. Then: 3 bytes sent with every other bit of the four registers set, answered with all 32 bytes as the server got them (none past the third); 33 bytes refused, not sent; an answer of 100 bytes and one with a handle left for a receive (BufferTooSmall, sent); a request with a handle and one of 100 bytes to the server in registers, taken by its receive; a request queued while the server slept, taken into registers; a request in registers to a server waiting with a read-only buffer: refused, then received (put back); a send-only and a closed handle refused alike both ways.
- **Hand mutants** (below).
- **Boots:** see the Testing note.

Each made alone, checked (host tests for H, a build and `ipcbench-test` - x86_64 and AArch64, 1 and 2 CPUs, under KVM - for B), and undone; the source afterwards as committed (each original line checked present).

| # | The bug made | Caught? |
|---|---|---|
| H1 | `regs::unpack` takes byte i from bit 8 * (i % 7) | **Yes:** `a_message_comes_out_as_it_went_in_and_no_further` |
| H2 | `regs::pack` takes 33 bytes | **Yes:** the same test (a word past the four) |
| H3 | `Channel::put_back` puts the message last | **Yes:** `a_message_put_back_is_the_next_received_even_in_a_full_inbox` |
| B1 | x86_64's entry writes back RSI-R8, not R9 (w3) | **Yes:** "the two ways differ: register messages: memory to registers: not its request" (bytes 24-31) |
| B2 | AArch64's entry writes back x1-x4, not x5 | **Yes:** the same line, on AArch64 only |
| B3 | `returns_args` leaves out CHANNEL_REPLY_RECEIVE_REGS | **Yes:** "the round trips in registers failed: an answer was not its request" |
| B4 | `call_regs` takes 33 bytes | **Yes:** "a request of 33 bytes in registers" |
| B5 | `send_regs` puts the sender's words in as they came | **Yes:** "bytes past a message in registers travelled" |
| B6 | the queued take into registers checks a buffer at address 0 | **Yes:** "a queued request taken into registers" |
| B7 | no `put_back` after a buffer that cannot take an inline message | **Yes:** "a request in registers lost to a buffer that could not take it" |
| B8 | `send_direct` to a receiver in registers does not mark the words delivered | **Yes:** "an answer was not its request" |
| B9 | `call_regs` never says SENT | **Yes:** "bytes past a message in registers travelled" (its SENT check) |
| B10 | a receiver in memory does not write an inline message to its buffer | **Yes:** "an answer was not its request" |
| B11 | a receiver in registers takes queued messages up to 16 KiB | **Yes:** "an answer too long for registers" |

14 of 14 caught. While running them, a failing boot hung to its limit: `ways` left the server's channel open on an error, so the server never heard QUIT; `both_ways_regs` and `regs_round_trips` now close it whatever the outcome.

## The goals

Every rule still holds for a register message as for any other: rights, charges, lent priorities, order, and the same answers either way (`ways`). Nothing of the scheduler's was changed.

## Not done

1. **Real servers on `reply_receive_regs`.** `taaj::call` moves every small call of every client at once; a server moves only where all its requests fit in 32 bytes, else each bigger one costs a second call (TooBig, then a receive). The candidates are their owners': MaK-WSL's services, and `taaj::pool` (a port form of register messages would be needed: k251-port-1's call with registers).
2. **Register messages on a port** (`port_reply_receive` with registers), for the pool servers.
3. **K251 step 3, files:** a stream ring for files as K210's for sockets. `fileserver`'s request paths are MaK-WSL's J115 claim; a design for after J115 is pushed.
4. **K251 step 4:** cheaper wake-ups across CPUs is K252 (MaK-WSL, `k252-wake-1/2`), in progress.
5. **The CPUs being ported** (i686, ARMv7, s390x, MIPS, SPARC, PowerPC) get UnknownCall until their entries call `dispatch_returning_args` and write the five registers back; `taaj` falls back by itself.
6. **The in-turn measurement with its order swapped**, and on a quiet host.

## Testing note

On TheJat-WSL, 2026-12-25, of the committed code (TheKernel `k251-regs-1` 0afa55df, TheTaaJ `k251-regs-1` 98e9870aa), each boot under the shared boot slots, with `TAAJ_ACCEL=kvm`:

- `cd kernel/abi && cargo test`: "105 passed". `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: "769 passed; 0 failed; 3 ignored".
- `make ipcbench64-test`: "ipcbench64-test passed" - all four boots (PC and AArch64, 1 and 2 CPUs) printed "ipcbench: register messages gave the same answers as messages in memory, 0 to 32 bytes, ..." and both new measurement lines; the table in `build/ipcbench64.log.summary`.
- `make ipcparts64-test`: "ipcparts64-test passed" (its traced `calls` still through memory: `call_in_memory`).
- `make quickboot64-test`: "quickboot64-test passed". `make boot64-test` (with `smp64-test`): "boot64-test passed" - every program's small `taaj::call`s now in registers.
- `make aarch64-test`: "aarch64-test: all passed". `make riscv64-test`: "riscv64-test: all passed" (its programs built with RISC-V's `syscall6_regs`; no boot there runs `ipcbench`, so RISC-V's write-back is built and booted but not checked by `ways`). `make loongarch64-test`: "loongarch64-test: all passed" (no programs run on LoongArch yet: its entry's write-back is built only).
- The 14 mutations above, each with its own build and `ipcbench-test`.

Boot steps for MaK (x86_64): `make run64`, then `with programs ipcbench all`; before `done in`, the line "ipcbench: register messages gave the same answers as messages in memory, ..." and, earlier, "ipcbench: round trip, two programs, one channel, 16 bytes, in turn: in registers both ways median ... ns; through memory ... median ... ns". Automated: `make ipcbench64-test`.
