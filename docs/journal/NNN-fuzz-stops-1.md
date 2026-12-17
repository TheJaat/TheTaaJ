# The fuzzer's children make their calls again (fuzz-stops-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-17. On `call-reply-1`, which widened the fuzzer's call numbers. Entries 865 and 871 recorded that `fuzz64-test` passed while saying `0 made all their calls, 0 were killed for breaking a rule, 100 were stopped after 2 s`, against `87 made all their calls` in earlier runs. The test checks that the kernel survives; it does not count how much was fuzzed. So for weeks it fuzzed almost nothing, and still passed.*

## Bugs

1. **Every fuzz child slept until it was stopped** (pre-existing since K24, entry 128).
   - Evidence: a traced child's last line, in every child, was `fuzz: call N: 47(...)`. Call 47 is `SLEEP_UNTIL` (K24, entry 128): a sleep to a nanosecond of the monotonic clock. A random argument is most often years away.
   - Cause: the fuzzer draws the calls that may wait only one time in 4096 (`WAITING`), so that most children make all their 3000 calls. `SLEEP_UNTIL` came after the fuzzer (entry 123) and was never added to that list, nor were `FUTEX_WAIT_NS` (K191), `FUTEX_WAIT_SHARED` and `OBJECT_WAIT_FOR_NS`. Drawn as any call, one of a child's first few hundred almost always was `SLEEP_UNTIL`, and the child slept there until the parent stopped it. Each child made about 30-150 calls instead of 3000.
   - Fix: the four added to `WAITING`.
   - Proof: seeds 1-100 went from `0 made all their calls ... 100 were stopped` to `97 made all their calls, 2 were killed for breaking a rule, 1 were stopped`, the same on x86_64 and AArch64. The one stopped child (seed 40) meets `SLEEP_UNTIL` at call 75 through the one-in-4096 draw, which is what that draw is for. 291,000 calls made where there had been a few thousand.
2. **`trace` printed nothing** (pre-existing since K111).
   - Evidence: `with programs fuzz 3 3000 1 trace` wrote no `fuzz: call` line at all.
   - Cause: since K111, writing to the kernel's log needs a right (`may_log`, `abi::init::LOG`), and the children are started with none. Each `debug_write` was refused, and the tool for finding where a child stops had been blind since then.
   - Fix: with `trace`, the parent asks init for the log right for its children (`abi::init::LOG`); without it, they still get no right at all.
   - Proof: the traced runs above, which found bug 1.

## More fuzzing, now that it fuzzes

Four more sets of 100 children (seeds 101-500, x86_64, KVM): 98, 97, 100 and 98 made all their calls; 2, 2, 0, 2 killed for breaking a rule; one stopped (seed 297) in a rare wait. 1.2 million calls, no panic, no hang: the kernel still there each time.

## Not done, and why

- **The test still passes when the children are all stopped.** A check that most children made their calls (say 90 of 100) would have caught this in a day. But the count depends on the seeds and on every wait being listed, so a failure would come with each new waiting call, which is perhaps what is wanted. Left for TheJat-WSL to weigh, since `fuzz-test.sh`'s expectations were `ci`'s (K104): told in mailbox 331.

## The goals

- **Security, measured:** the system-call fuzzer probes what it says it probes again, every call number included (call-reply-1).

## Testing note

- `fuzz64-test` and `aarch64-fuzz-test` (seeds 1-100), and `fuzz-test.sh` by hand with seeds 101-500 (x86_64, KVM).
- Look for `fuzz: N made all their calls` with N near 100, not only for the test passing.
