# The firmware's thermal-zone, battery and adapter Notifys acted on; each zone read at its own `_TZP`; the passive formula worked out (thermal-notify-1)

*Journal entry #1065 · MaK-WSL/devices, 2026-12-18. On `main` (63ee58680). K243 (temperature) and K17 (battery and lid), their follow-on: what thermal-1 (entry 659), battery-1 (660) and gpe-1 (662) left ignored. TheTaaJ only: devices/src/acpi_notify.rs, acpi_thermal.rs, odd_tables.rs; user/src/bin/power.rs. No kernel, ABI or IDL change; no file of TheJat-WSL's.*

## Why

thermal-1 read every thermal zone, battery and AC adapter every 2 s (`LOOK_TICKS`), whatever the firmware said. Three things the firmware says were dropped:

- **Its Notifys.** cpu-notify-1 took the interpreter's list of Notifys after each SCI and acted only on a processor's 0x80/0x81; a zone's "my temperature changed" (0x80), a battery's "my status changed" (0x80) and an adapter's "mains came or went" (0x80) were thrown away. A laptop's EC raises those the moment the charger is pulled; power saw it up to 2 s later.
- **`_TZP`,** a zone's own polling period in tenths of a second (ACPI 6.5, 11.4.21): 0 means "I notify, do not poll". Every zone was read every 2 s instead - on a real laptop, each read runs the firmware's `_TMP`, often through the EC, and some firmware asks for once a minute.
- **The passive formula** (11.1.5.1): while passive cooling is on, the firmware's `_TC1`, `_TC2` and `_TSP` say how much performance to take away, sampled every `_TSP`. thermal-1 had only on/off: the saver profile held.

## What changed

**devices/src/acpi_notify.rs.** `sort(notified, &Watched { processors, zones, batteries, adapters }) -> Notices`: every recorded Notify taken, each matched against its own kind's list of paths (`same_path`, padding-blind as before), and kept only if its value means something for that kind:
- processors: 0x80 (`_PPC`), 0x81 (`_CST`) - as before;
- a thermal zone: 0x80 (temperature), 0x81 (trip points), 0x82 (`_ALx` lists) - each "read this zone now", since `acpi_thermal::read` reads all of a zone every time; each zone once however often notified, in the order first notified;
- a battery: 0x80 (`_BST`) or 0x81 (`_BIF`/`_BIX`); an adapter: 0x80 (`_PSR`) - "read the batteries now";
- anything else dropped (a lid's 0x80 is read after every SCI anyway; a processor's 0x82, throttling, is not read yet).
`take` (the processors only) stays, as `sort` with empty lists.

**devices/src/acpi_thermal.rs.**
- `Zone` gains `polling` (`_TZP`), `tc1`, `tc2`, `sample` (`_TSP`) - read raw, not through the temperatures' sanity bound, since `_TZP` 0 means something.
- `Zone::period(slowed, per_second)`: no `_TZP` - every `POLL_DEFAULT_S` (2 s, thermal-1's rate kept); `_TZP` 0 - every `POLL_SAFETY_S` (30 s) all the same, as firmware that forgets a Notify is common and a missed critical trip is not a risk worth taking (Linux, by contrast, does not poll such a zone at all); otherwise `_TZP` bounded to `POLL_MIN_S`..`POLL_MAX_S` (1-60 s: each read runs AML, and a zone heats faster than once a minute). While passive cooling is on and the zone gives `_TC1` and `_TC2`, at most `_TSP` (bounded the same), so the formula is sampled at its own period. `period_text` says which.
- `Passive`: ΔP[%] = `_TC1` × (Tn − Tn−1) + `_TC2` × (Tn − `_PSV`), defined in kelvin; with ACPI's tenths of a kelvin the same sum is in tenths of a percent, so the cap is kept in those and nothing is lost to division. Bounded to `PASSIVE_FLOOR` (10 %) .. 100 %: a CPU held at nothing would never finish the work that heats it. The first sample has no Tn−1 (only `_TC2`'s term). Firmware integers past i64 are taken as i64's most, never wrapped to a negative (which would raise the cap where the firmware asked for less).

**user/src/bin/power.rs.**
- Each zone is a `ZoneWatch`: its policy, its passive state, when it is next read and when it was last. `look_zones` reads only the zones due; after each read the zone's next time is its `period` (with `_TSP` while slowed). The general look (EC poll, lids, batteries) keeps `LOOK_TICKS`; `watching()` no longer counts zones, and the loop's deadline is the earlier of the general look and the next zone.
- `on_notices` uses `sort`: a notified zone's next read is pulled to now - **but never within a second of its last read** (`soonest`). Firmware whose `_TMP` notifies its own zone (it happens) would otherwise make power read it in a loop: now at most once a second. A battery's or adapter's Notify pulls the general look forward by the same rule. Each is said once ("the firmware notifies it - read at once"), not at every Notify.
- While passive cooling is on and the zone gives `_PSV`, `_TC1` and `_TC2`, the formula's cap is worked out at each read and said when it changes ("the passive formula's cap: 81% ... said only"). **It is not applied:** the kernel's only thermal knob is ENERGY_INFO's THERMAL_SLOW (the saver profile held, thermal-1), which has no percentage; a cap needs the governor (K157) to take a performance ceiling. (Applied since by energy-cap-1, journal NNN-energy-cap-1: the governor's and HWP's ceiling, set by power.) The cap starts again at 100 % each time passive cooling comes on.
- Each zone's period is said once, on a line of its own after the zone's first line ("read every 2 s (no _TZP)"): thermal-test.sh matches the first line whole (`$`), and that script is TheJat-WSL's.

## Bugs

**Bug 1 (found in my review, before the commit): the period appended to the zone's first line would have failed thermal-test.**
- *Evidence:* kernel/kernel64/scripts/thermal-test.sh lines 91 and 143 match `[power] thermal: \_TZ_.TZ00 at 70.0 °C, critical ... (\_SB_.FAN0)$` and `... cannot be read (_TMP)$`, anchored at the end; my first version added " - read every 2 s (no _TZP)" to both.
- *Cause:* the period put on the existing line without looking for who reads it.
- *Fix:* the period on a line of its own; the two lines as they were, with a comment saying why.
- *Proof:* `grep -rn "power\] thermal" kernel/kernel64/scripts` - only thermal-test.sh, and every line it matches is printed unchanged.

**Bug 2 (found in my review): a firmware integer past i64 would have raised the cap.** `tc1 as i64` for `u64::MAX` is −1, so a firmware asking for an absurd reduction would have got an increase. Fixed by `i64::try_from(..).unwrap_or(i64::MAX)`; the test's last line (`u64::MAX` constants) stays at the floor, and was seen failing with the plain cast.

- **The passive formula was stepped at every read, not every `_TSP`** (found by an independent review of the pushed branch, 2026-12-18). Evidence: `Zone::period` reads a slowed zone at `min(_TZP, _TSP)`, and `look_zones` called `Passive::step` at every read - so a zone with a `_TZP` of 1 s and a `_TSP` of 10 s took a sample each second, counting `_TC2`'s term ten times over, and each Notify's read took another. ACPI 11.1.5 defines the formula per `_TSP`. Cause: the read period and the sample period were one thing. Fix: `Passive::sample(now, every, ...)` keeps when the next sample is due and steps only then; reads in between update nothing, and Tn-1 is the last sample's temperature; `Zone::sample_ticks` is `_TSP` bounded as `_TZP` is, and `period` uses it. Proof: `the_passive_formula_is_sampled_only_every_tsp` - read every second for 30 s, three samples (cap 82 %); a Notify's read between samples moves nothing; the next sample's Tn-1 is the previous sample's (69 %).
- **The period was said in whole seconds but read in tenths** (the same review). Evidence: `period_text` said "read every 1 s" for a `_TZP` of 15, which `period` reads every 1.5 s. Fix: both use the exact tenths, bounded the same (`bounded_ticks`); the line now says "read every 1.5 s (_TZP 15)", and "(_TZP N, bounded to 1-60 s)" when bounded. No test script matches the line (grep of kernel/kernel64/scripts). Proof: the period test's new cases (15 and 3 tenths).


## Tests

- devices: 101 host tests pass (97 before; new: `zones_batteries_and_adapters_are_sorted_by_kind`, `a_zone_is_read_as_often_as_its_tzp_says_within_bounds`, `the_passive_formula_moves_the_cap_by_its_two_terms` - worked by hand, each step's arithmetic in its comment - and odd_tables' `a_zones_polling_and_passive_constants`: `_TZP`/`_TC1`/`_TC2`/`_TSP` read, a `_TC1` that is a string and a `_TSP` that fails taken as absent).
- Mutations, each seen failing a test, then restored: `_TZP` 0 polled at the default instead of the safety period; the plain `as i64` cast; a zone notified twice kept twice.
- power: clippy release build for x86_64, 0 errors and the same 21 warnings as before the change (none in the new lines); `cargo check --target aarch64-unknown-none` clean.
- Not booted (the night tests are TheJat-WSL's).

## What is still missing

- **The cap applied.** The governor (K157, `sched`'s energy code) needs a performance ceiling it takes from power - a new ENERGY_INFO word, an ABI change to announce first. Until then the saver profile is held, as before.
- **A boot that notifies.** No QEMU machine has thermal zones; thermal-test.sh loads tools/fake-ssdt.py's tables (TheJat-WSL's tool). A table whose method does `Notify (\_TZ.TZ00, 0x80)` from a GPE, and one with `_TZP` 0, would boot all of this. Proposed for thermal-test.sh (theirs), boot 5: a zone with `_TZP 100` and `_TC1 4, _TC2 3, _TSP 20, _PSV` under its temperature; require `read every 10 s (_TZP)`, then `the passive formula's cap: 94%` (first sample: 3 × (T − `_PSV`) with T − `_PSV` = 2.0 K).
- Throttling (`_TSS`/`_PTC`, a processor's Notify 0x82) is not read.
- A battery's `_BTP` (a trip on the remaining capacity, which makes the firmware notify at a level) is not set.

## The goals

Safety first: a critical zone is still read at least every 30 s even when its firmware says it notifies, and a misbehaving firmware cannot make power spin. Less work on a real laptop (no 2 s polling where the firmware asks for a minute), and a charger pulled is seen at once instead of up to 2 s later. Everything new is host-tested; the one part that would need a kernel change (applying the cap) is left as a stated next step rather than guessed.

## Testing note

- Host: `cd devices && cargo test` (acpi_notify, acpi_thermal, odd_tables).
- Boots: `thermal64-test` (its four boots' lines unchanged; the new period line appears after each zone's first line), `power64-test`, `suspend64-test` (power's loop and deadline changed), `boot64-test` (power on a machine with no zones: the general look as before).
- By hand on a real laptop (K3): the log's `[power] thermal:` lines say each zone's period; pull the charger and see `[power] battery: the firmware notifies ...` once, and the source change within a second.
