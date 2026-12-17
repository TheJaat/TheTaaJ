# A request on a shared channel, its answer at another end, in one call (call-reply-1)

*Journal entry #926 · MaK-WSL/sched, 2026-12-17. On main (089c935f6). K212 (start programs faster than Linux). spawn-7 measured init's answer to a start: 57-79 us on one CPU, 144-416 us on two, the gap being two wake-ups across CPUs. `channel_call` (K61) wakes its server onto the caller's CPU and the answer back (K192, K199), but it needs one channel for both ways. libc asks init on a channel every program shares, and takes the answer at a channel of its own whose far end the request carries, so it used a send and then a receive. TheJat-WSL agreed to the new call and set its rules in mailbox 244: exactly a send then a receive_until; the reply end needs RECEIVE; sync wake-ups both ways; a new number; every error case tested against the two-call form; libc uses it; spawn's numbers on one and two CPUs.*

## What changed

- **`CHANNEL_CALL_REPLY` (system call 97)**: `channel_call_reply(channel, request, reply_end)`.
  - `request` points at 10 words: `channel_call`'s nine (the request, its handles, the reply buffers, a deadline), then a word the kernel writes.
  - It sends on `channel` (SEND needed), then waits for the next message at `reply_end` (RECEIVE needed).
  - **Both handles are looked up, and their rights checked, before anything is sent.** This is the one place it differs from a send and a receive: those would send the request and only then find that the reply end cannot receive, leaving a request nobody waits for.
  - **The tenth word says whether the request was sent.** An error can come before the send (the channel's peer gone, its queue full: nothing moved) or after it (TimedOut, Interrupted, the server dropping the answer channel: the request and its handles are gone). The caller must know which, so that it neither sends twice nor closes handles it no longer holds. The kernel writes 1 *before* the send and puts 0 back only if the send fails.
    - Nothing is written after a successful send. So a word that cannot be written (the program unmapped it meanwhile) can only fail *before* anything is sent, or leave 1 after a failed send. That leaks the handles; it never makes the caller close numbers that may already name another thread's new handles.
    - My first version wrote 0, sent, then wrote 1. A failed last write there said "not sent" for a sent request. Changed before the push (review).
  - The request lends the caller's priority (K65), so the waiting server is woken onto this CPU (K192), and its answer wakes the caller back (K199), as `channel_call`'s do.
- **`taaj::call_reply`** returns `Result<(usize, usize), CallReplyError { error, sent }>`.
- **libc's `ask_init`** (every `posix_spawn`, `system`, `popen`) uses it:
  - not sent: everything is still the caller's, closed, EIO, as before;
  - sent and interrupted by a signal: the answer is still coming, received at `mine` (never asked twice);
  - any other error after the send: returned as before.
- **escape**: a probe that waits at a send-only end for a call's reply; it must be refused.
- **fuzz**: draws numbers below 104, not 80, and counts `PROCESS_WAIT_EVENTS` and `CHANNEL_CALL_REPLY` among the calls that may wait. A compile-time check keeps `NUMBERS` past the newest call.
- **ipcbench** times init's shape: a shared request channel and a new answer channel for each request, as a send and a receive and as one `channel_call_reply`, against a server that closes the answered end at once (as init does) and one that waits first.

## Bugs

1. **The fuzzer had stopped drawing new system calls since call 80** (found in this review, pre-existing).
   - Evidence: `const NUMBERS: u64 = 80` since K104. Calls 80 to 94 (`IDLE_STATES` to `MEMORY_STOP`, 15 calls) were added later and never fuzzed. 95-97 would not have been either.
   - Fix: `NUMBERS = 104`, with a compile-time check against the newest call. Every call from 80 up that could do harm takes a system or process handle, and the fuzzer's children have none.
   - Proof: `fuzz64-test` and `aarch64-fuzz-test` pass with the wider range: the kernel survives 100 children of 3000 calls on both.

## Measured (MaK-WSL, KVM, the PC boots alone)

`ipcbench`, three boots each, medians (the three agree within about 1%):

| Round trip, two programs, 16 bytes | 1 CPU | 2 CPUs |
|---|---|---|
| one channel: send + receive / `channel_call` | 8.5 / 9.7 us | 46.6 / 9.9 us |
| init's shape, the server closes then waits: send + receive / `channel_call_reply` | 13.4 / 15.0 us | 54 / 36 us |
| init's shape, the server waits then closes: send + receive / `channel_call_reply` | 13.4 / 14.9 us | 35-41 / 15.0 us |

- **On two CPUs** the call is 1.5 times as fast as two calls in init's order, and 2.5 times with the wait first. With the wait first it costs what `channel_call` costs, plus making and closing the answer channel (about 5 us, the one-CPU difference between the shapes).
- **On one CPU** it is 1.6 us slower than two calls. That's the price of lending the caller's priority (K65) and the sync wake-ups; `channel_call` pays the same (1.2 us over a send and a receive). It buys priority inheritance: a server less important than whatever keeps the CPU busy still runs for a caller that waits.
- **Why the server's order matters on two CPUs** (found here, open): the kernel holds an answered caller on the server's CPU only until the end of the server's *next* system call (K199's RELEASE_NEXT). The rule assumes that call is the wait for the next request, as it is in `channel_call`'s shape. A server that closes the answer channel first lets the caller go to the other CPU, which costs a cross-CPU wake-up (about 20 us under KVM) before the server waits a moment later. init does exactly that: it closes, and logs, after answering. Proposed next, in the sched lane: hold an answered caller until the server waits or a short time has passed, instead of for one call (`sched-30`).
- **Program starts** (12 `chello` starts, `TAAJ_SPAWN_TIMES`, the new `sh` and `chello` put on the disk, two boots each against main built the same way):
  - 2 CPUs: `time` of 12 starts 0.03-0.05 s on this branch, 0.05-0.06 s on main. init's answer varies from 0.16 to 7 ms on both, with no clear difference: init's own work between request and answer, and its close and log line after it, outweigh the wake-ups saved.
  - 1 CPU: the same on both (0.15-0.17 s); init's answer grows from 0.1 to 19 ms over the 12 starts on both, the CPU-bound cost of starts noted in cache-data-2's journal.
  - So libc's starts get the mechanism now, and its gain on spawn waits on the rule above.

## Not done, and why

- **The K199 rule change** (`sched-30`): a scheduler policy change for every server. Its own branch, with its own measurements.
- **init waiting before it closes and logs** would also help, but init is TheJat-WSL's (told in mailbox 329).
- **The fuzz children all stopped at 2 s** (`0 made all their calls, ... 100 were stopped after 2 s`), recorded in entry 871 with the old `fuzz.rs` as a control: pre-existing, and the next item after this one.

## The goals

- **Speed (K212):** one wake-up fewer across CPUs per request in init's shape, measured above. No new copy, no new allocation.
- **The microkernel's line:** still a send and a receive in the kernel, with the same checks; only the order of the checks and one word more.
- **Security:** both rights checked before the send; escape's probe refused (a mutation that dropped the RECEIVE check gave an ESCAPE for every seed); fuzzed.

## Testing note

- threadcheck's `call_reply` cases (thread64-test, aarch64-thread-test), each against a send and a receive:
  - answered;
  - refused before sending in four ways (no SEND; no RECEIVE on the reply end; a bad channel; a bad reply end), with nothing left at the server and the carried handle still the caller's;
  - the peer gone (PeerClosed, not sent);
  - the queue full (QueueFull, not sent);
  - timed out (sent, the request still there for the server);
  - dropped unanswered (PeerClosed, sent);
  - an answer too big (BufferTooSmall, sent, the answer kept for a bigger buffer).
- Mutations, each caught: the RECEIVE check dropped (escape64-test: ESCAPE); "sent" written and never put back on a failed send (thread64-test).
- Kernel host tests 643 passed, 3 ignored. Builds for x86_64 (main's one warning), aarch64, riscv64, loongarch64 with none new.
- Under KVM: fuzz64, aarch64-fuzz, escape64, aarch64-escape, thread64, aarch64-thread, boot64, aarch64, riscv64, smp64, ipcparts64 and ipcbench64.
