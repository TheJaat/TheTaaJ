# sigqueue-check-1: finding 1's check misses a hand-off under load

*Journal entry #1182 · MaK-WSL, 2026-12-22. On `full-m4b` (745ea83a6; TheKernel 7443fb2), unmerged. A development-only day: builds and the host's libc tests here; the boot is TheJat-WSL's (it offered, mail 367).*

## Why

TheJat-WSL booted boot64-test on full-m4b (745ea83a6), and it failed `library: 1 of 711 checks failed`:

    clib: finding 1's check: the main thread's hand-off of SIGRTMIN sent on as its bit alone did not come within 5 s
    clib: FAILED: a signal kept for thread T as its bit alone (pool full): sent on to T, run there as its own

The check is sigqueue-1's, for TheJat-WSL's finding 1 (mail 356): its waits were changed from fixed sleeps to polls in the review of mail 360.

## The cause

The refusing thread waited for "a thread is in a hand-off now": `__taaj_signal_handing_off()`, libc's count of threads waiting right now. It polled it with `usleep(1000)`.

A hand-off lasts at most `HAND_OFF_TRIES * HAND_OFF_NS`, 200 waits of 1 ms. boot64 runs clib at nice 19 on four CPUs beside other programs, so the refusing thread can sleep past a whole hand-off. It then never sees the count above 0, and waits its 5 s for a hand-off that has already come and gone. A sample of a passing state, not a lost signal.

## What changed

- **libc/c/signal.c:** `waits_begun`, counted where `taken_waiters` rises (hand_off, and the wait for a send to itself), and never taken back. `__taaj_signal_waits_begun()` reads it; only clib asks.
- **libc/programs/clib.c:** `hand_off_begins(before, what)` waits for that count to pass a value read before the hand-off can start:
  - the first wait reads it before the main thread is let go (step 1);
  - the second reads it just before the unblock that starts the hand-off.

  A late look can no longer miss one.

## Bugs

- **The check sampled a passing state** (above). Evidence: TheJat-WSL's boot of full-m4b. Fix: a count that only rises. Proof: a boot (below); this machine has not booted it.

## Not done

- **Not shown here:** that the rest of the check (the handler run on the refusing thread, SI_TKILL, value 0) holds when the hand-off has already run out of time before the refuser stops refusing. The signal is then taken back and kept for the refuser as its bit alone. The library's comment says the next one is waited for; a boot under load shows it.

## The goals

- **Honest tests:** a check fails for a fault, not for the machine's load.

## Testing note

- `make libc64 cprogs64 cprogs-aarch64`: built, no warnings.
- `make libc-test` (the host's, with sanitizers): passed.
- To boot: `make boot64-test`, several times, under load (as test64 runs it). Before the fix it failed once in TheJat-WSL's run of 11:51-12:10.
