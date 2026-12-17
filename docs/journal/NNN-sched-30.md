# An answered caller held for 10 us, not for one system call (sched-30)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-17. On `call-reply-1`, whose benchmark it is measured with. K212, and K199's follow-up. call-reply-1 found that the kernel let an answered caller go to another CPU at the end of its server's next system call. When that call was a close rather than the wait, the caller paid a wake-up across CPUs a few microseconds before the server would have run it: 36 us a round trip on two CPUs where 15 us was possible.*

## What changed

- **K199's hold.** A server's answer sync-wakes its caller onto the server's CPU (`wake_all_answering`).
  - Until now the caller was held until the end of the server's *next* system call, then offered to other CPUs (`RELEASE_NEXT`), or at the tick if the server made no call.
  - Now it is held until the end of the first system call made **10 us or more** after the answer (`RELEASE_HELD`, `SYNC_HOLD_NS`), or the tick, as before.
  - A server that waits within that time runs its caller on this CPU, on the same cache, with no interrupt between CPUs. One that goes on working lets it go 10 us later at most.
- **The clock** (`now_ns`) is read only while an answer is held, at the end of each system call; the answer's own call never releases it.
- **Why 10 us:**
  - a wake-up across CPUs costs 20-56 us under KVM (entry 181, call-reply-1), and more on a PC whose other CPU sleeps deeply;
  - a server's few closing calls before its wait take 2-5 us here;
  - a server that goes on working (init's log line after a start costs 0.1-3 ms) delays its caller by at most 10 us, less than the wake-up the hold saves when it works.
- Only `threads.rs` changed; the policy's `sync_release` is called as before, only later.

## Measured (MaK-WSL, KVM, the PC boots alone)

The host was noisy while measuring (Windows' own load: the same kernel varied by up to 2 times between boots), and whichever kernel booted second in a pair was slower. So: 5 pairs base-first, then 4 pairs sched-30-first, medians of each set. Base is `call-reply-1`.

| ipcbench | base | sched-30 |
|---|---|---|
| 2 CPUs, init's shape (an answer channel each, the server closes then waits), `channel_call_reply` | 32.6 / 44.7 us | **13.2 / 16.4 us** |
| 2 CPUs, a pool of 1 thread, 4 clients, 50 us of work a request | 13871 / 11068 req/s | 16627 / 15316 req/s |
| 2 CPUs, a pool of 4 threads | 24627 / 20404 req/s | 28026 / 26335 req/s |
| 1 CPU, a pool of 1 thread | 16119 / 15539 req/s | 17116 / 17352 req/s |
| 1 CPU, a pool of 4 threads | 16350 / 15706 req/s | 20439 / 19498 req/s |

- **init's shape on two CPUs is 2.5-2.7 times as fast**: what the server's order cost in call-reply-1 is gone. It now costs what the server-waits-first shape costs.
- **The pool serves 14-38% more on two CPUs, and 6-25% more on one.** Its servers answer, then make a call or two before waiting at their port. On one CPU the old release offered the caller in the middle of that, an extra switch.
- **Paths the change does not touch** (a send and a receive, `channel_call`, two threads) followed the boot order, not the kernel: second was slower in both orders. No change there.
- **Program starts:** not measurable at this size. init's answer varies by milliseconds from boot to boot, and init logs (0.1-3 ms) after answering, so it releases its caller 10 us later than before, at most.

## Bugs

None found.

## Not done, and why

- **init logging after it answers:** its asker is released after 10 us and woken on the other CPU, as before. Moving init's log line after its next wait would let the asker run here. That's init, TheJat-WSL's (told in mailbox 330).
- **SYNC_HOLD_NS per machine** (measured at boot from the cost of a wake-up): a constant is enough until a real PC's numbers say otherwise (M-real tests).

## The goals

- **Speed (K212):** a wake-up across CPUs saved for every server that does a little before it waits.
- **No regression:** bounded. A caller waits at most 10 us longer behind a server that goes on working; a server that makes no system call holds it a slice at most, as before.
- **The microkernel's line:** the scheduler's policy only; no new call, nothing for programs to do.

## Testing note

Kernel host tests and the 4 targets' builds. Under KVM, ipcbench (9 pairs against `call-reply-1`, above), thread64, aarch64-thread, smp64, ipcparts64, boot64, aarch64, riscv64, race64, gui64, kill64 and top64.
