# random-failsafe-1: libc's random bytes fail safe - arc4random ends the program, getrandom and getentropy give every byte or -1

*Journal entry · TheJat-WSL, 2027-01-01. On main (fab70a843, TheKernel dfa23ac3); branch `random-failsafe-1`, not pushed, not merged. The libc fix of webkit-1's b8bd78fa6, carried to main on its own so it need not wait for WebKit.*

## Why

The JavaScriptCore review on webkit-1 found it: arc4random_buf and arc4random ignored a failed RANDOM call and handed back whatever the buffer held - zeros, or old bytes. A caller taking a key, a nonce or a hash seed from them could get a predictable one with no sign of it. The library's own secrets did the same: AT_RANDOM's 16 bytes stayed zeros, the lock-owner key looped for ever on a failing call, the stack guard kept its fixed value, and mkstemp's names were all 'a' on failure.

RANDOM never fails for want of entropy (the kernel seeds its generator before the first program), but it does fail: BadAddress for memory that is not the program's, and OutOfMemory when the machine has no frame for the buffer's page or the program is at its own memory limit.

## What changed

- **libc/src/random.rs**: `fill_slice` asks for each piece (abi::RANDOM_MAX, a megabyte) whole; OutOfMemory (and Interrupted, TimedOut) is asked again up to 8 times, a tick apart; BadAddress and anything else end it at once. All the bytes filled, or an error - the kernel's partial write of a failed piece is never returned.
  - getrandom gives `length` or -1 (EFAULT; EAGAIN when the kernel kept failing; EIO for anything else), never a short count. getentropy gives 0 or -1 (EFAULT, EIO).
  - arc4random and arc4random_buf (so arc4random_uniform) end the program by SIGABRT, saying why on standard error, as OpenBSD's do.
  - `fill_or_end` for the library's own secrets: AT_RANDOM's bytes (dynamic.rs) and the lock-owner key (descriptors.rs, no longer an endless loop).
  - `fill_at_start` for the stack guard (stack.rs, first thing in `_start`): the process ends with exit status 127, without a word - never the fixed guard.
- **libc/c/temp.c**: mkstemp's names from arc4random_uniform.
- **Headers**: stdlib.h and sys/random.h say what fails and how.
- **clib's `ports` part** (libc/programs/clib.c `random_failures`): a buffer whose last page is read-only. getrandom and getentropy give -1 EFAULT, also when only the second megabyte piece fails; getentropy up to that page works; arc4random_buf into it ends a child (`clib random-unfilled 0|1`) by SIGABRT with the reason, for both pieces. Also in clib's full run.
- **Makefile**: libcports64-test and aarch64-libcports-test (in TEST64_PARTS), through **tools/clib-part-test.sh** (eintr-test.sh's way, for any clib part), both from webkit-1. On main the part holds only random_failures; webkit-1's library ports add their checks to it.

Adapted from webkit-1: only the include of sys/random.h and the random functions were taken from clib.c; webkit-1's other ports checks (libintl, GLib gaps, futexes, shared memory, descriptor passing) stay there. random.rs, stack.rs, dynamic.rs, descriptors.rs, temp.c and the headers applied unchanged, with one doc line added (EAGAIN also when signals cut every try short, the review's note). Nothing in the fix uses a webkit-only function.

## Bugs

1. **arc4random_buf and arc4random returned bytes the kernel did not fill** when RANDOM failed. Fixed: they end the program.
2. **AT_RANDOM's bytes stayed zeros and the stack guard kept its fixed value** on a failed RANDOM. Fixed: the program ends (SIGABRT; exit 127 for the guard).
3. **The lock-owner key looped for ever** on a failing RANDOM. Fixed: at most 8 tries a piece, then the program ends.
4. **mkstemp's names were predictable** (all zeros' letter) on a failed getrandom. Fixed: arc4random_uniform.
5. **getrandom could not tell a passing OutOfMemory from a lasting one**: every error was EFAULT. Now it tries again, and says EAGAIN if it kept failing.

## Not done

- The getrandom and getentropy EFAULT checks pass on the old code too (taaj::random failed the whole call there); they guard against a future short count. The two arc4random_buf cases are the ones that catch this fix's regression.
- After 8 Interrupted answers running, getrandom says EAGAIN, not EINTR (a signal storm while the kernel waits for a frame): said in its comment.
- A kernel that loses a page 8 rounds running in its own copy could answer BadAddress for valid memory; arc4random would then end the program. Kernel-side, theoretical.

## Tests

- `make libc-test` (host): passed.
- libcports64-test and aarch64-libcports-test: 11 checks passed each.
- The mutant: arc4random_buf's error ignored again (`let _ = fill(...)`): libcports64-test failed its 2 arc4random_buf checks; restored, it passes.
- conformance64-test: passed.
- boot64-test: passed.
- An independent security review of the diff (no path returns unfilled bytes; the abort paths early in start-up - stack::init runs after threads::init, abort.c works whether SIGABRT is caught, blocked or ignored, process_key runs after the descriptor table's lock is let go; every retry bounded): clean, nothing blocking; its notes in Not done.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Better: no random bytes, and none of the library's secrets, are ever ones the kernel did not fill |
| Fast | Unchanged on success: one call a megabyte, as before |
| Reliable | A failing RANDOM ends the program at once, with its reason, instead of handing out predictable bytes |
| Small kernel | Nothing in the kernel |

## Testing note

This branch's build, on TheJat-WSL, 2027-01-01, all passed: libc-test, libcports64-test, aarch64-libcports-test, conformance64-test, boot64-test.

For the full test: libcports64-test and aarch64-libcports-test (new). In clib's full run two children now end by SIGABRT on purpose (`clib random-unfilled 0` and `1`); their abort is expected, and a "signal 6" line for them is not a failure. A `clib: FAILED: random: arc4random_buf ...` line is this fix undone.
