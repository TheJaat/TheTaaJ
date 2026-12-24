# battery-trip-1 (M7, K17): a battery's `_BTP` trip, and a boot with a battery that notifies

*Journal entry · TheJat-WSL, 2026-12-23. On tstates-apply-1 (432987a37); TheKernel battery-trip-1 on tstates-apply-1's (0c68518). K17 (battery and lid): the two things its row left - "a battery's `_BTP` trip; a boot with notifying tables (thermal-test.sh, TheJat-WSL's)". TheTaaJ: aml/src/eval.rs (two panics the new fuzz target found) and aml/src/tests.rs, devices/src/acpi_battery.rs (`trip`, `in_own_units`, `set_trip`, `Battery::mah_voltage`, `percent` without overflow), devices/src/odd_tables.rs (two more batteries), devices/testdata (ssdt-battery-trip.aml, README), user/src/bin/power.rs (`set_trips`), tools/fake-ssdt.py (`--drain`), fuzz (acpi_battery, new; Cargo.toml gains aml and devices), tools/fuzz.sh (its seeds), docs/items/mak-wsl.md (K17's row). TheKernel: kernel64/scripts/thermal-test.sh (boot 9). No kernel or ABI change; no .service or .manifest change.*

## Why

power reads each battery every LOOK_TICKS (2 s) and says it in 5 % steps. Since thermal-notify-1, a battery's Notify (0x80) also makes power read it at once. But firmware notifies on its charge only where it was asked to, through `_BTP` (ACPI 6.5, 10.2.2.8: "Battery Trip Point"), and nothing ever asked. On a real laptop the Notify path was therefore idle, and power kept its poll as the only way to see a step. With `_BTP` set, the firmware tells power at the step: that is what a poll misses when power sleeps longer, and what K17's "tell me when the charge reaches a level" asks for.

## What changed

- **devices `acpi_battery`**:
  - `trip(&Battery)`: the remaining capacity (mWh) where power's reading next moves.
    - Discharging: the level of the 5 % step the battery is in. The reading moves when the charge falls under it. The percent is rounded down, so what remains is never under that level already. The critical 5 % is a step too.
    - Charging: the next step above, and only if it is really above what remains.
    - None (`_BTP` 0, cleared) when the battery is neither charging nor discharging, when the charge is not known, when it is not in its bay, at a last full charge of 0, and under 5 %.
  - `in_own_units`: mWh back into the battery's own units, mAh at its design voltage where `_BIF` or `_BIX` counts in mAh. `Battery::mah_voltage` is that voltage, kept by `read`, and None for mWh or 0 V.
  - `set_trip`: runs `_BTP(level)`. It gives None where the battery has no `_BTP` (it is optional), and Some(false) where the method fails.
  - `percent` and the new arithmetic are done in u128. A firmware's capacity can be any 64-bit number, and `r * 100` could overflow.
- **power `Firmware::set_trips`**, called in `look_at_batteries` after each read:
  - `_BTP` is set only when the level moves. Each set is said: `[power] battery \_SB_.BAT0: the firmware asked to notify at 27000 mWh (_BTP: the next step, 60%)`.
  - A clear is said as `its trip cleared (_BTP 0: no next step)`.
  - A battery without `_BTP` is left to the looks, quietly. A failing `_BTP` is said once, and not tried again.
- **fake-ssdt.py `--drain MWH,FLOOR`**: a battery that notifies. Its `_BST` is a method:
  - each read takes MWH off the remaining capacity, down to FLOOR;
  - `_BTP` keeps its argument in BTPV;
  - when the remaining capacity falls under a trip that was set, `_BST` does `Notify (\_SB.BAT0, 0x80)` and clears the trip, as firmware does.
  - It notifies only if `_BTP` really stored a level, so the Notify proves the trip was set.
- **thermal-test.sh, boot 9**: that battery, at 30000 of 45000 mWh, draining 1000 a read down to 26000. The boot checks:
  - the first read (64 %);
  - the trip set at 27000 mWh (60 %), set once only;
  - the firmware's Notify taken (`the firmware notifies a battery's or an adapter's change - read at once`), after the trip was set;
  - the reading at 57 %;
  - the next trip at 24750 mWh (55 %);
  - no `_BTP` failure.
  - The boot ends with `poweroff` once the second trip is said.

## Bugs

- **The trip was first one step too low at a step's exact level** (found by working through boot 9 before booting it). At 27000 of 45000 (60 % exactly), `trip` gave 55 % because it skipped a level not strictly under what remains. But the reading moves only when the charge falls under 27000. So the firmware would have been asked for 24750 while the step it should tell, under 60 %, went unnoticed until the next poll. In boot 9 no Notify would ever have come. Fix: the level of the step the battery is in, always. Test: `the_trip_is_the_charges_next_step`'s 27000 and 26999 cases, and `a_battery_that_notifies_at_its_trip` through the AML.
- **`Battery::percent` could overflow** (`remaining * 100` in u64) on a firmware's absurd capacity: a panic in a debug build, a wrong percent otherwise. It is now done in u128. Test: the `huge` battery, and the fuzz target.
- **A mAh battery with a design voltage of 0** would have divided by zero when its trip was turned back into mAh. `read` now keeps no voltage of 0, and `in_own_units` never divides by 0. Test: odd_tables' BAT4.
- **The AML interpreter panicked on two kinds of table** (found by the new acpi_battery fuzz target in its first 300 s: 162 crashing inputs, two places). A panic there takes down the power service, and with it the power button, the lid, the batteries and the thermal zones - on a laptop whose DSDT has such a method.
  - *A buffer whose PkgLength ends before its size term* (`Buffer` 0x11): the initialiser's slice `code.bytes[code.pos..end]` started after its end (eval.rs:1130, "slice index starts at 109 but ends at 102"). Fix: such a buffer is refused (`a buffer's size past its end`).
  - *A buffer field's byte index past 2^61* (CreateDWord/Word/Byte/QWordField): `index * 8` overflowed (eval.rs:1205). Fix: `checked_mul`, the field refused.
  - Test: aml's `a_buffer_or_a_field_that_runs_past_what_it_may_is_refused` (fails with the old eval.rs, at line 1130); every one of the 162 inputs replayed clean after the fix. aml is not this lane's crate: the change is two guards, nothing else.
- Mutation testing found that the mutants run had filtered out odd_tables' tests. The mutants were rerun with every test, and two cases were added (BAT4, BAT5).

## Tests

- devices: `cargo test`, 161 pass. New:
  - `the_trip_is_the_charges_next_step`: steps both ways, exact levels, 5 % and under, full, tiny and over-full batteries, unknowns, mAh, no overflow;
  - `a_battery_that_notifies_at_its_trip`: fake-ssdt's table in the AML interpreter - the first read, the trip, quiet over and at it, the Notify under it, the floor; a table without `_BTP`;
  - odd_tables' BAT2, BAT4 and BAT5: the mAh voltage kept, turned back, refused at 0 V, and not taken with a unit that is no number.
- Mutants (scratchpad mutants4.py): 15 on acpi_battery's new code, every one caught (after BAT4, BAT5 and the tiny and over-full cases were added).
- Fuzz: a new target, acpi_battery. The firmware's tables are loaded into the interpreter, each battery is read twice, and its trip is set. Every trip must be at most the last full charge, under or at what remains while discharging, and over it while charging. `tools/fuzz.sh run 300 acpi_battery` (FUZZ_JOBS=2): the first run found the two AML panics (Bugs); after the fix, every one of its 166 inputs replays clean, and a second 300 s run reached coverage 6814 and a corpus of 1865 with 0 crashes.
- power: `cargo check --release` for x86_64-unknown-none and aarch64-unknown-none, 0 warnings. Clippy finds nothing in the new lines.
- thermal-test.sh: `sh -n`, and boot 9's patterns checked against the lines the code prints.
- Not booted.

## What is still missing

- A thermal zone that notifies in a boot (journal 1065's proposal: `_TZP`, the passive formula's constants) - boot 9 is the battery's half.
- The poll is not lengthened where `_BTP` works. power still reads every 2 s; the trip makes it prompt, but saves nothing yet.
- `_BTP` on a battery that counts in neither unit (a power unit that is no number) is set in mWh, as the rest of its numbers are read.

## Testing note

Not booted.

- Host: `cd devices && cargo test acpi_battery odd_tables`; `tools/fuzz.sh run 300 acpi_battery`.
- Boots:
  - `thermal64-test`, boot 9: the five lines, the trip before the Notify, set once;
  - boots 1-8: unchanged. Their batteries have no `_BTP`, so nothing new is said.
- By hand, on a real laptop (K3), on battery: `[power] battery ...: the firmware asked to notify at N mWh (_BTP: the next step, NN%)` at boot. When the charge passes it, `the firmware notifies a battery's or an adapter's change - read at once`, then the new step and the next trip. A laptop whose firmware has no `_BTP` says nothing new.
