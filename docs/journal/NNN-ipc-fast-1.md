# A round trip taken apart, and a call's handle looked up once (ipc-fast-1)

*Journal entry #NNN · ipc-fast-1, written on TheJat-WSL, 2026-12-09, in the night the user asked for all of the day's items to be worked. K251 steps 0 and 1, in the `ipc` lane; stacked on lanes-1.*

## Why

K251 asks for IPC "as fast as seL4". Its row gives the figures: a small request and reply took 2.4-2.9 us on one CPU (entry 186) and 7-9 us across CPUs (entry 314); seL4 is about 0.1-0.3 us and 1 us, QNX 1-2 us. Entry 110's rule still holds: "A faster IPC that nobody measured is a guess". So step 0 measures where the time of one round trip goes, part by part, with the kernel's own clock, on a PC and on AArch64, on one CPU and on two. Step 1 is the first fast path those numbers point to that stays inside `ipc.rs`. The bigger parts belong to the scheduler, which is MaK-WSL's, and are written below as requests.

## What it is

**Step 0: the measurement.**

- **Two new kinds of trace event** (`abi/src/trace.rs`, the tracer of K139):
  - `ipc`: a step of a message's way through the kernel. Its value says which step: *looked up*, *copied*, *queued*, *woken* or *waiting*. The points are in `ipc.rs`: `call` after its handle lookup, `send_direct` after its one copy and after the wake-up, the queued path, and `receive_serving` just before it waits.
  - `return`: a system call returning, its number as the value. It is one line at the end of `syscall::dispatch`.
- **`abi::trace::round_trip`** takes one `channel_call` round trip apart from the events of every CPU. It is pure, needs no allocation and has host tests.
  - A round trip is 16 steps. Each step is timed from the step it depends on: the caller's call, its lookup, the copy into the waiting server, the wake-up, the switch to the server, the server getting the request, its program, its send, the copy back, the switch to the caller, and the caller getting the answer and returning.
  - The two switches are optional. On two CPUs a thread may not have stopped at all.
  - A request that was queued, not copied, is another path and is not counted.
  - The server is the first other process to receive after the request was copied.
  - The server's later steps must come before it receives again. So when an event is lost, the next round trip's event is never taken for it: that round trip is simply not taken apart. A host test checks this.
  - `whole()` adds up only the chain from the call to its return. Steps beside it, such as the caller going on to wait while the server already runs, are not added.
- **`trace -c`** keeps the events a round trip is made of and prints each step's median and 99th percentile, and the whole. Under `-c` it reads the rings every tick rather than every tenth of a second.
- **`ipcbench calls`** does the following:
  - starts `ipcbench serve` and checks the same requests both ways (below);
  - makes `channel_call`s for two seconds, 10 per tick, so that the trace's rings keep up;
  - times an empty system call (`process_id`), 100 at a time, because reading the clock is a system call too.
- **`make ipcparts64-test`** (`scripts/ipcparts-test.sh`) boots four machines at once: a PC under KVM and emulated AArch64, each on 1 and 2 CPUs.
  - Each machine runs `trace -s 4 -e 0 -c &` with `with programs ipcbench calls`, then `ipcbench calls` once more with tracing off.
  - It checks that the both-ways line is there, that both runs made their calls, that at least 100 round trips were seen and at least half were taken apart, and that all 17 medians were printed. It never checks how fast.
  - The table is written to `build/ipcparts64.log.summary`.
- `trace-test.sh` knows the two new kinds and the `-c` in the usage line.

**Step 1: the fast path, in `ipc.rs`.**

- **`channel_call` looks its handle up once.** That one lookup checks both rights, SEND and RECEIVE, as before. The channel end is then lent (`Known`) to the send's one copy and to the wait for the answer.
  - Before, the handle table was locked three times per call, with a reference count up and down each time: once in `call`, which only checked and threw the result away, once in `send_direct`, and once in `receive_serving`.
  - Now the table is locked once. The lent end is borrowed, not cloned.
- **The call's nine request words are read into an array** (`words_from_user`), not collected into a second `Vec`.
- **Nothing else changed:**
  - Rights are still checked, with SEND and RECEIVE both checked for a call.
  - A queued message is still charged to its maker: the queued path is untouched.
  - The priority is still lent (entry 308, K65) and the client's budget still carried (K98): `priority` and `client` go through as before.
  - Cycles are still refused (K66): a call with handles takes the queued path, as before.
- **The same answers both ways.** `ipcbench calls` sends the same requests, 0 to 16 bytes, by `channel_call` (the fast path) and by a send followed by a receive (the general path). The answers must be the same byte for byte. The refusals must be the same too: a duplicate with only SEND is refused alike by a call and a receive, and a closed handle alike by a call and a send. The boot test requires its line: `ipcbench: a call and a send with a receive gave the same answers, 0 to 16 bytes, and the same refusals`.

## Where the time goes

`make ipcparts64-test`, before step 1 (the kernel at the measurement commit) and after it, on TheJat-WSL with the PC under KVM. Medians in ns. Each table is one run of the four machines. "Before" and "after" were run alternately, twice each (V1 V2 V1 V2), so that a busier host does not look like a change.

| Step (median ns) | PC 1 CPU, before | PC 1 CPU, after | PC 2 CPUs, before | PC 2 CPUs, after | AArch64 1 CPU, before | AArch64 1 CPU, after |
|---|---|---|---|---|---|---|
| caller: call entered -> its handle looked up | 305 | 304 | 313 | 321 | 5280 | 4656 |
| caller: -> the request copied into the waiting server | 300 | 266 | 303 | 285 | 4912 | 4176 |
| caller: -> the server woken | 245 | 253 | 253 | 262 | 3824 | 3808 |
| caller: -> waiting for the answer | 89 | 61 | 89 | 61 | 1280 | 800 |
| the server woken -> its thread switched to | 802 | 750 | 816 | 781 | 11264 | 10464 |
| server: -> has the request | 493 | 501 | 495 | 526 | 9152 | 8768 |
| server: -> back in its program | 158 | 160 | 159 | 159 | 2976 | 2784 |
| server: its program, from the request to its answer | 431 | 409 | 435 | 419 | 2752 | 2688 |
| server: send entered -> the answer copied into the caller | 272 | 278 | 282 | 276 | 4416 | 5008 |
| server: -> the caller woken | 204 | 209 | 209 | 211 | 2784 | 2800 |
| server: -> send returns | 101 | 104 | 102 | 104 | 944 | 1264 |
| server: its program, from the send to its next receive | 360 | 367 | 367 | 370 | 1104 | 1040 |
| server: receive entered -> waiting | 227 | 225 | 232 | 236 | 2448 | 2432 |
| the caller woken -> its thread switched to | 1413 | 1392 | 1409 | 1402 | 13488 | 14016 |
| caller: -> has the answer | 365 | 361 | 382 | 381 | 6704 | 6480 |
| caller: -> call returns | 189 | 172 | 190 | 173 | 3648 | 2864 |
| **the whole round trip, kernel and both programs** | **5185** | **5048** | **5265** | **5219** | **71424** | **68800** |
| the round trip from the program, traced | 6047 | 5917 | 6143 | 6105 | 76800 | 73456 |
| the round trip from the program, not traced | 5104 | 5035 | 5598 | 5324 | 61136 | 61840 |

Across the four alternate runs, the whole traced round trip on the PC with 1 CPU was 5118 and 5185 ns before, and 5129 and 5048 ns after. Untraced it was 5043 and 5104 before, 5004 and 5035 after. The steps the change touches moved the same way in every run:

- *copied*: -10 to -34 ns;
- *waiting*: -28 ns;
- *call returns*: -17 ns;
- the server's plain *send*, which now looks its end up in `send_lending` rather than in `send_direct`: +6 to +9 ns.

**Step 1 is worth about 1% of a round trip, about 70 ns of 5 us.** That is honest and small. The table says why: the handle table was never where the time went.

What the table says, on the PC with 1 CPU after step 1:

- **The two switches are the biggest part.** The switch to the server takes 750 ns. "The caller woken -> its thread switched to" is 1392 ns, but it is timed from the moment the server wakes the caller. So it includes the server's send returning, its program and its receive entered (104 + 367 + 225 ns), which leaves about 700 ns for the switch itself. Together the switches are about 1.45 us, 29% of the round trip.
- **Then each side getting its message after the switch: 501 and 361 ns** (17%). The scheduler's switch point is written before the address space changes, so this includes the change of page tables. K94's separate tables for programs (Meltdown) make that change dearer. It also includes the wait loop's second look and taking the message.
- **The system calls themselves: an empty one is 350-360 ns from a program** (KVM). A round trip makes three of them: the call, the server's send and the server's receive.
- **The rest:** the lookup, the copies and the wake-ups are 200-300 ns each.
- **Two CPUs cost the same as one.** Since entry 314 a call's request and its answer are woken on the caller's CPU, so the server runs where the caller is.
- **Emulated AArch64 is 13 times slower everywhere,** with the same shape. Each atomic operation is dear there. Run to run it moves by ±10%, more than step 1's effect.

**Against seL4.** The row's figures: seL4 about 0.1-0.3 us on one CPU, about 1 us across CPUs. Here a round trip is 5.0 us untraced on the PC under KVM, on one CPU or two.

- Pacing is not the reason it is slower than entry 186's 2.4-2.9 us. `ipcbench64-test` on the same branch, 5000 calls back to back, gave `channel_call median 4982 ns` and a round trip between two programs of 5251 ns on the PC with 1 CPU. Since entry 186 the kernel gained K94's separate page tables for programs (Meltdown), which make every change of address space dearer. I have not measured how much of the difference that is (Not done).
- The program's own timing includes a clock system call (about 350 ns).

The difference from seL4 is mostly in the parts that are not `ipc.rs`'s: two trips through the scheduler, two changes of address space, and three system calls where seL4 has two (`Call`, `ReplyRecv`). That is where steps 2-4 and the requests below point.

## The trace point at every system call's end

The point added at the end of `dispatch` runs on every system call. While tracing is off, it must cost nothing measurable.

**By reading the code.** `tracing::point` loads `TRACE` (Acquire: a plain `mov` on x86-64, `ldar` on AArch64), tests it for null, then asks `Trace::on`, a Relaxed load of the rings' on-word, and returns.

- **Review found a call where there should have been none.** `Trace::on` is in `abi`, another crate, and was not marked `#[inline]`. In the x86-64 kernel, `dispatch` called `<abi::trace::Trace>::on` for every point. It is now `#[inline]`, as is `word`.
- After that, `objdump -d` of `kernel64::syscall::dispatch` shows the point at its end as: `mov TRACE(%rip),%r12; test %r12,%r12; je ...; mov (%r12),%rax; mov 0x18(%rax),%rax; ...`, then a test and a branch. That is three loads and two branches, no call.

**By measuring.** `ipcparts64-test` times an empty system call 100 at a time, with tracing on and with it off. The kernels compared:

- V0: no new points, the kernel at lanes-1's 870cad6;
- V1: the measurement commit;
- V2: with step 1.

They were run alternately (V0 V1 V2 V0 V1 V2, then V1 V2 V1 V2). Medians in ns:

| An empty system call | V0 | V1 | V2 |
|---|---|---|---|
| PC (KVM) 1 CPU, tracing off | 360, 358 | 360, 358, 346, 358 | 363, 365, 349, 350 |
| PC (KVM) 1 CPU, tracing on | 431, 426 | 472, 473, 474, 473 | 476, 478, 476, 477 |
| AArch64 (emulated) 1 CPU, tracing off | 910, 909 | 944, 948, 949, 984 | 960, 945, 948, 954 |

On the PC, with tracing off, there is no difference: 346-360 ns before, 349-365 ns after.

With tracing on, a system call costs about 45 ns more, because one more event is written. That is the point of the point.

On emulated AArch64, with tracing off, the difference is 35-75 ns of 910 (4-8%). The emulator turns `ldar`, an acquiring load, into a barrier, and every point has one. A real ARM CPU does not pay that. A Relaxed load of `TRACE` would avoid it, but it would weaken how the rings' address is published to other CPUs, so I left it (Not done).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How the parts are timed | Trace points at each step, timed with the kernel's monotonic clock (TSC, cntvct), and the events taken apart afterwards | Counters inside `ipc.rs`: they would time only the kernel's half and not the switches; and they would be another mechanism next to K139's tracer |
| Where the analysis lives | `abi::trace::round_trip`, pure, with host tests | In `trace.rs` only: it could not be tested on the host |
| Which program reads the trace | `trace -c`, which has the trace handle by its manifest | `ipcbench` reading the trace: `with programs` gives files, tmp, dev, proc and init, not trace, and no manifest gives init |
| Pace | 10 calls per tick, rings read every tick | As fast as possible: the rings (4096 events per CPU) would come round between reads |
| Lost events | Allowed. A round trip with a lost event is not taken apart; the test needs at least half taken apart | Failing on any loss: a program starting through fs writes thousands of events in one tick, and the test would fail for that |
| The fast path | One lookup per call, the end borrowed by the send and the receive | A direct switch to the waiting server: it is `threads.rs`'s, MaK-WSL's (requested below) |
| The first version of step 1 | Replaced: it cloned the end for the send and the receive | Kept: on emulated AArch64, where each atomic operation is dear, the lookup step was 400 ns slower (V2's first runs). Borrowing removed the regression |
| A handle closed during a call | The call goes on with the end it looked up | Looking it up again for the receive: a receive already waiting does not stop either when its handle is closed |
| What the boot test checks | That both ways agree, the calls ran and the steps were taken apart | How fast: a busy host or an emulated CPU is slower, and that is not a failure (entry 186) |

## Bugs

1. **The 2-CPU PC boot reset during the selftests in the first run** ("CPU 0 had no tick for 290 ms", then a triple fault). It happened once, with four machines booting at once on a loaded host. Every run after it, 18 runs of the four machines, booted.
2. **`trace -c` lost a third of its events.** The rings were read every tenth of a second. Under `-c` they are now read every tick. Loss still comes in bursts while a program starts, so lost events are counted and allowed (see the table above).
3. **A lost event could have been matched to the next round trip.** The server's later steps were looked for up to twice the round trip's span. They are now bounded by the server's next receive. Proof: the host test that removes the server's *copied* event gets `None`.
4. **The server was found as "the first other process to receive"**, which could be any service. It is now found only after the caller's request was copied.
5. **`Trace::on` was a function call at every trace point** (found while checking the cost of the new point). It is now inlined.
6. **The first step 1 was slower on emulated AArch64**: the lookup step was +400 ns and the server's send +700 ns. The end was cloned for the send and again for the receive. It is now borrowed. The server's plain send is still a little slower, +6 ns on the PC.
7. **"An empty system call" first measured two system calls**: `monotonic_ns` is a system call too. It is now 100 calls between two clock reads.

## How I checked it

- **Host tests:**
  - `cd kernel/abi && cargo test`: 63 passed. They include `a_round_trip_is_taken_apart_step_by_step` (one-CPU events; a missing step; a queued request; no switch on two CPUs; a lost answer not matched to the next trip; `whole`) and every kind named.
  - `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: 333 passed.
- **Measurement:** `make ipcparts64-test`, 18 times on four machines (15 of them alternating the kernels as above).
- **Boot tests,** one at a time under `flock /tmp/taaj-test64.lock`: the ones `tools/touched-parts.py origin/lanes-1` picks (`boot64-test`, `aarch64-test`, `ipcparts64-test`), and IPC's: `ipcbench64-test`, `thread64-test` (a server lent its client's priority, K65), `pipe64-test`, `aarch64-pipe-test`, `kill64-test`, `smp64-test`, `trace64-test`, `aarch64-trace-test`. Results in the Testing note.

## Not done

**Requests for MaK-WSL (the scheduler, `threads.rs` and `sched`):**

1. **A direct switch for a call.** This is the first fast path the numbers point to: 29% of a round trip is the two switches.
   - The hook: `threads::wake_and_wait(wake: &WaitQueue, wait: &WaitQueue, still_empty: impl Fn() -> bool)`. It wakes the one waiter of `wake` and blocks the current thread on `wait`, if `still_empty`. If the woken thread may run on this CPU and nothing more important is ready, it switches straight to it: no run queue pick, and the time slice handed over.
   - Otherwise it does what `wake` followed by `wait_while` does now.
   - Priority lending (K65, entry 308) and the client's budget (K98) must hold for the thread switched to, as they do when it is woken.
   - `ipc.rs` would call it in `call`, for the send's wake-up and the wait for the answer. It would also call it in a server's receive, for the answer's wake-up and the next wait, if (3) below comes.
   - `make ipcparts64-test` measures it: the steps "the server woken -> its thread switched to" and "the caller woken -> its thread switched to".
2. **A trace point after the address space changes,** in the switch. "Has the request" (500 ns) and "has the answer" (360 ns) begin at the scheduler's switch point, which is written before the switch. A second point, after the page tables change, would split the change of address space (K94's separate tables) from the rest of the way back.

**Needs a new system call (no number taken):**

3. **Reply and receive in one system call** (seL4's `ReplyRecv`). A server's send and its next receive would be one call: one entry and exit fewer per round trip (about 350 ns), and the "send returns" and "receive entered" steps gone.
4. **Small messages in registers.** A request or answer of up to a few words would be passed in the system call's registers, with no copy from user memory.

**Mine, for later:**

5. **The empty system call's off cost on emulated AArch64** (35-75 ns): a Relaxed load of `TRACE` behind a one-time publication would avoid the `ldar`. It needs an argument for the publication's ordering first.
6. **Why a round trip is about 5 us now against entry 186's 2.4-2.9 us.** K94's separate tables are the likely cause, but this is not measured. A boot with them off, if the CPU allows it, would tell.
7. **Linux's pipes and Unix sockets on the same machine,** which K251's step 0 also names. They are not measured here.
8. **K251's steps 2-4** (the general path's single copy, rings for streams, cheaper wake-ups across CPUs) are untouched.

## What I learned

- A trace point's cost while off is easy to assume and easy to measure, and the reading found something the assumption missed: a cross-crate function that was not inlined.
- On an emulator, timing measures what the emulator finds dear. An atomic increment that costs nothing on the PC cost 400 ns there. That made the emulated AArch64 numbers useful for spotting atomic operations, even though they say nothing about real ARM speed.

## Testing note

- `cd kernel/abi && cargo test`: "63 passed". `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: "333 passed".
- `make ipcparts64-test`: "ipcparts64-test passed", with the table in `build/ipcparts64.log.summary` and the line `ipcbench: a call and a send with a receive gave the same answers, 0 to 16 bytes, and the same refusals` on all four machines.
- `make boot64-test aarch64-test` (from `tools/touched-parts.py origin/lanes-1`): "boot64-test passed", "aarch64-test: all passed".
- `make ipcbench64-test`: "ipcbench64-test passed". `channel_call median 4982 ns` on the PC with 1 CPU.
- `make thread64-test`: "threads on TheTaaJ (x86_64): 59 checks of pthreads on 4 CPUs passed"; "thread64-test passed".
- `make pipe64-test aarch64-pipe-test`: "119 checks of pipes, file actions, system, sh, popen and the environment passed" on both.
- `make kill64-test smp64-test trace64-test aarch64-trace-test`: each "... passed". The trace tests show the new kinds `ipc` and `return`, and the usage line has `[-c]`.
- Each test was run alone under `flock /tmp/taaj-test64.lock`, after the fast path's commit.
