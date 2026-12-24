# ntp-slew-1 (K156): network time that stays right - slewed, and asked again each hour

*Journal entry · MaK-WSL, 2026-12-23. On k246-kept-1 (the M7 line, over M5). TheKernel: `kernel64/src/slew.rs` (new, host-tested), `kernel64/src/clock.rs` (the slew's state under a sequence lock; `adjust_realtime`), `kernel64/src/ipc.rs` and `syscall.rs` (CLOCK_SET's third word), `abi` (`clock::SET`, `ADJUST`, `STEPPED`, `SLEWED`), `scripts/tcp-test.sh` (the slew checked). TheTaaJ: `user/src/lib.rs` (`clock_adjust`), `user/src/bin/net.rs` (the server kept, asked each hour; the offset slewed).*

## Why

K156's "left": no slewing and no asking again. The clock was set once at boot from DHCP's time server, then drifted (a PC's clock gains or loses seconds a day). And every correction was a jump, which could put REALTIME back under a running program: a build's timestamps, a log's order, a one-second timeout. M7's manual test: "the clock is right in your time zone", after a day of use.

## Design

- **The kernel slews.** CLOCK_SET has a third word, `how`:
  - `clock::SET` (0, what every caller passed before) sets the time as K156 did.
  - `clock::ADJUST` moves it by a signed offset. Up to 128 ms (ntpd's step threshold) it is slewed: the clock runs at most 500 ppm fast or slow (Linux's `adjtime` rate) until the offset is in, so it never goes back. Larger offsets are stepped: slewed, they would leave the clock wrong too long (128 ms takes 256 s). The answer says which.
  - The arithmetic is `kernel64::slew`, host-tested: `how`, `taken` and `duration_ns`. A test walks both signs past the longest slew and checks that the clock never goes back and all of the offset is taken in.
  - A new adjust replaces a slew under way: the offset was measured against the clock as it reads now, slew and all.
  - The real-time clock (CMOS or PL031) is written for an adjust too.
- **The state** (EPOCH, the slew's total and its start) changes together under a sequence lock. A reader never mixes an old start with a new total, which could put the clock back.
  - A changer has interrupts off, so a reader on its CPU can't wait on it.
  - A reader gives up waiting after 10 000 tries, for an NMI that interrupted a change on its own CPU.
- **net** moves the clock by the offset NTP measured (`taaj::clock_adjust`), not to a time.
  - It keeps the server that last answered (DHCP's, or one `timesync` named) and asks it again every hour.
  - If an ask isn't answered, it tries again after 60 s, the gap doubling up to an hour.
  - The hourly ask goes into net's wait deadline (`next_timer`), so net wakes for it.
  - Its log line says "(slewed)" or "(stepped)".

## Bugs

None found.

## Tests

- **Host:** the kernel library's `slew::` tests, 3 passed. Kernel `cargo check --release` for x86-64 and AArch64, no warnings (forced recheck). `cargo check --release` of net and timesync, x86-64 and AArch64, no warnings.
- **To run:** `make tcp64-test`. Its second `timesync`, seconds after the first, must be slewed: "(stepped)" for the first, "(slewed)" for the second, and the kernel's "[clock] slewing ... never going back". The full test64 runs it on e1000e too.

## Not done

- The drift itself (the clock's rate) isn't learnt, as ntpd's frequency discipline does; asking each hour keeps it within the drift of an hour.
- No `adjtime`/`adjtimex` in libc yet.
- RISC-V and LoongArch don't write a real-time clock (as before).

## The goals

The clock stays right through a day and never goes back under a program. The kernel keeps the mechanism (a rate, bounded); net keeps the policy (when to ask, what to trust).

## Testing note

Start: `make run64` (QEMU's DHCP names no time server; use `timesync` with a server you run).

| Type | You should see |
|---|---|
| `timesync HOST:PORT` (a time far off) | `[net] ... the clock moved N ms (stepped)` |
| `timesync HOST:PORT` again | `[net] ... (slewed)` and `[clock] slewing ... never going back` |

Automated: `make tcp64-test`.
