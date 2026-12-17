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

## After TheJat-WSL's review (mail 250, 2026-12-17)

Two things asked for, in a second commit on this branch:

1. **The guard named the newest call, so it could not see one added after it.** `const _: () = assert!(NUMBERS > CHANNEL_CALL_REPLY + 4)` named call 97. A call at 98-103 would still be drawn, but one at 104 or above would compile and never be drawn: the very fault this branch fixed (calls 80-94 never drawn). Now:
   - **`abi::call::LAST`** (TheKernel), the highest call number, kept next to the newest call;
   - **abi's own test** (`last_is_the_highest_call_number`) reads abi's source, finds every `pub const NAME: u64 = N;` in `mod call` (96 of them; the numbers are not in order in the file), and fails unless the highest is `LAST`, saying which number to raise it to. Checked by setting `LAST` to 96: the test fails with "a call numbered 97 exists: raise call::LAST to it";
   - fuzz's assert names `LAST`.
2. **The pass rule (331, agreed):** `fuzz-test.sh` fails when fewer than 90 in 100 children make all their calls.
   - **It names the call.** A child's calls follow from its seed alone (the random numbers are never fed a result). So when too few finish, fuzz runs the first stopped seed once more with `trace` on, each call written to the log before it is made, given 20 s instead of 2 because every call now goes to the serial line first. The last call written is where it stood still. fuzz-test.sh prints its number and its name from abi's `call` module: "only 0 of 100 children made all their calls (90 in 100 needed): the stopped ones stood still in call 47 (SLEEP_UNTIL) - list it in fuzz.rs's WAITING if it waits".
   - **Proved both ways:**
     - with `SLEEP_UNTIL` taken out of `WAITING` (this branch's own bug put back), the test fails with exactly that message;
     - with the list as it is, it passes (counts in the Testing note).
   - **The rerun's child asks for the log right** as the whole run's `trace` does since this branch's first commit (`start`'s `trace` argument); a child fuzzed as usual still has none.
   - **How it was found to work:** the rule was first built on a tree without this branch's first commit, by mistake (fuzz-stops-1 starts from call-reply-1 beside onecpu-1, not under it). There it failed at once on both architectures, 0 of 100, and named `SLEEP_UNTIL`: the rule finding the bug this branch fixed, unprompted.

## The goals

- **Security, measured:** the system-call fuzzer probes what it says it probes again, every call number included (call-reply-1).

## Testing note

- `fuzz64-test` and `aarch64-fuzz-test` (seeds 1-100), and `fuzz-test.sh` by hand with seeds 101-500 (x86_64, KVM).
- Look for `fuzz: N made all their calls` with N near 100, not only for the test passing. (Since the review's commit the test itself fails below 90.)
- The review's commit (2026-12-17): `fuzz64-test` and `aarch64-fuzz-test` pass, 97 made all their calls on each; with `SLEEP_UNTIL` taken out of `WAITING`, `fuzz64-test` fails naming call 47 (SLEEP_UNTIL); abi's tests (85) pass, and fail with `LAST` set below the highest call.
