# top-idle-1 (K157, K247): `top` says what the CPUs did while idle

*Journal entry · MaK-WSL, 2026-12-23. On lock-blank-1 (the M7 line, over M5). TheTaaJ: `devices/src/idle_stats.rs` (`interval`, a host test), `user/src/bin/top.rs` (the idle line each refresh). TheKernel: `scripts/thermal-test.sh` (boot 3 runs `top -n 2`).*

## Why

K157's and K247's "left": `top`'s C-state column. `energy` says the idle states' counters since boot, but a battery's question is "what are the CPUs doing now": whether they reach their deep state between the busy moments. `top`, refreshed every few seconds, is where that is looked at.

## Design

- **A line, not a column:** the idle states are the CPUs', not each program's, so it is one line above the table, beside "interrupts" and "power": `idle: C1 120 entries; C2 812 entries, 52.3% of the CPUs' time`.
  - Each state's entries over the interval, all reported CPUs together.
  - For a state the kernel times (mwait's), its share of all the CPUs' time. A halt's sleep ends inside its interrupt, so it isn't timed, and only its entries are said.
- **The arithmetic** is `devices::idle_stats::interval`, host-tested:
  - per mille of the CPUs' time, at most 100%, since a reading's microseconds can run past the interval;
  - None when the two readings are of different tables (the power service handed a new one between them), when there is no table (halt only), when there is no interval, or when there are no CPUs;
  - counters that went back give 0, never an underflow.
- **The reading** is ENERGY_INFO's longer reply (idle-stats-1), taken with each sample for as many CPUs as `energy` asks (256): one more system call per refresh.

## Bugs

None found.

## Tests

- Host: devices `cargo test --release idle_stats`, 3 passed. The new one is `top_says_each_states_share_over_the_interval`: 2 CPUs over 2 s with 1 s in C3 is 25.0%; the 100% cap; and None for no interval, a new table, no table and no CPUs; and counters going back.
- `cargo check --release` of top, x86-64 and AArch64: no warnings.
- **To run:** `make thermal64-test`. Boot 3 (the fake processor's `_CST`) runs `top -n 2`. Where the kernel took the table (KVM with cpu-pm), `top` must say `idle: C1 ... entries; C2 ... entries, N.N% of the CPUs' time`. Where it refused it (TCG, most KVM guests), `top` must say no idle line.

## Not done

- Per CPU: the line is all CPUs together; `energy` has them one by one.
- What each item saved (K247's other "left"): an A/B measurement, not a display.

## The goals

What uses power is seen where the user looks. Nothing new in the kernel.

## Testing note

Start: `make run64` on a host whose KVM passes MWAIT (`-overcommit cpu-pm=on`), with an SSDT that has a `_CST`. Without one, `top` shows no idle line, as it should.

| Type | You should see |
|---|---|
| `top -n 2` | `idle: C1 N entries; C2 N entries, N.N% of the CPUs' time` above the table |

Automated: `make thermal64-test` (boot 3).
