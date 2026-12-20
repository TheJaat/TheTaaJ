# Every line of `devices/` run by its host tests again (devices-cover-1)

*Journal entry #1147 · tests only. Written on MaK-WSL/sched, 2026-12-20. On `mak-1222` (d6dec55d2). TheTaaJ only: devices/src/odd_tables.rs, devices/src/acpi_pstate.rs and devices/src/acpi_thermal.rs, in their test code. No code outside the tests changed; no kernel change.*

## Why

TheJat-WSL's full-1222 night run (mail 336) failed its coverage step:

```
devices            99.1%   96.8%     2131    100        8  BELOW ITS FLOOR
coverage: FAILED - a crate's tests failed or were skipped, or it fell below its floor
```

`devices` has a floor of 100% (tools/coverage-floor): every line of its `src/` run by its host tests. mak-1222's items fan-shared-1, fan-shared-2, devpower-3 and devpower-4 and the T-state and fan-speed work before them added code whose rarer branches no test reached. Lowering the floor would hide exactly what the floor is there to show, so I wrote the missing tests.

## What changed

I listed the lines from the same counts `tools/coverage.py` reads (`llvm-cov export` over `build/coverage/raw/devices/merged.profdata`, test items left out, as its `count()` does). 19 lines were not run. Each is now run by a test that checks what the line does:

| Lines | What they do | The test |
|---|---|---|
| `acpi_power.rs:99` (`resources_for`'s D1) and `:364` (`_PS1`) | devpower-4: a device put in D1 for a sleep | new `odd_tables::a_device_put_in_d1_for_a_sleep`: DEVJ wakes from S3 with `_S3D` 1 and no `_S3W`, so exactly D1. Steps checked: `PJ1R._ON_` (its `_PR1`), `DEVJ._PS1`, `PJ0R._OFF` (its `_PR0`, let go); its PSTA 1. The wake back: `PJ0R._ON_`, `_PS0`, `PJ1R._OFF`, all as at the start |
| `acpi_power.rs:248` | a `_PRW` element after the first two that is not a resource name is left out | the same test: DEVJ's `_PRW` is `{0x0E, 3, 7}`; its `wake` is `(0x0E, 3)` and its `wake_power` empty |
| `acpi_power.rs:213-217` | a device some thermal zone lists in an `_ALx` is a fan even without the fan `_HID`, and its `_PR0` is left to the fan policy | new `a_fan_only_a_thermal_zone_names_keeps_its_resources_out`: FANX in `_AL0`, FANY in `_AL2` (no `_AL1`), DEVM with the same `_PR0` named by no zone. FANX and FANY are listed with `_PS0`/`_PS3` and no `_PR0`; DEVM keeps its one |
| `acpi_power.rs:271` | `hold_at_start`: a device whose `_PR0` is not all on is not in D0 and holds nothing | new `a_resource_that_will_not_turn_on_and_one_off_at_the_start`: DEVL's `_PR0` is PL1R (on) and PL2R (off); it holds nothing, and its sleep's `_PS3` turns neither off |
| `acpi_power.rs:290` | `take`: a resource whose `_ON_` fails is not held | the same test: DEVK wakes from S3 with `_PR3` PKR_, whose `_ON_` fails. The steps are `PKR_._ON_` (with its error), `DEVK._PS3`, `DEVL._PS3`; DEVK holds nothing; PKR_ stays off |
| `acpi_power.rs:312-314` | `is_resource_step`, which power's log uses to say resource switches apart from device methods | the same test: the steps partition into `["_ON_"]` and `["_PS3", "_PS3"]`; `_OFF` is a resource step, `_PSW(1)` and `_PS0` are not |
| `acpi_pstate.rs:428` | `describe_tstates` names a `_PTC` status register that differs from the control one | `acpi_pstate::tests::t_states_are_parsed_and_checked`: control I/O 0x410, status I/O 0x411 gives `control I/O 0x410 (4 bits), status I/O 0x411 (4 bits); _TPC 0: all allowed` |
| `acpi_thermal.rs:131-132` | `period_text` without `_TZP` and with `_TZP` 0 | `acpi_thermal::tests::a_zone_is_read_as_often_as_its_tzp_says_within_bounds`: `read every 2 s (no _TZP)` and `notified (_TZP 0), read every 30 s all the same`, beside the periods (200 and 3000 ticks) the same zone is read at |
| `acpi_thermal.rs:729`, `:739`, `:740` | `read_fan_speeds`: `_FIF` that fails, `_FPS` that fails, `_FPS` that is no package | new `odd_tables::fan_speeds_whose_methods_fail_or_answer_wrong`: `_FIF: NotFound("NONE")`, `_FPS: NotFound("NONE")`, `_FPS is not a package` - each a reason, so the fan is switched on and off |

None of the 19 needed restructuring: every one is a branch real firmware can take.

## Bugs

None found. Each new test passed the first time it checked the code's behaviour. (Two of my own expectations were wrong at first, not the code: `devices()` lists by path, so DEVM comes before FANX; and I printed the two `NotFound` errors once to write their exact text in.)

## Tests

- `python3 -I tools/coverage.py devices`: before, `devices 99.1% 96.8% 2131 100 BELOW ITS FLOOR`; after, `devices 100.0% 97.0% 2131 100`, `coverage: every crate at or above its floor`.
- Regions (llvm-cov's own report, `odd_tables.rs` left out; it still counts the `mod tests` inside the other files, which the line figure leaves out): 97.95% before (190 of 9288 missed), 98.27% after (161 of 9299).
- `cd devices && cargo test -q`: 157 pass (153 before). `cargo test -q --release`: 157 pass.
- Mutation checks, each made, run and put back - every one failed a test:
  - `resources_for`'s D1 giving `pr2`: `a_device_put_in_d1_for_a_sleep` fails;
  - `take`'s `return` after a failed `_ON_` removed: `a_resource_that_will_not_turn_on_and_one_off_at_the_start` fails;
  - `hold_at_start`'s `if all_on` made `if true`: the same test fails;
  - `is_resource_step` also matching `_PS3`: the same test fails;
  - `devices()`'s `fans.extend(...)` dropped: `a_fan_only_a_thermal_zone_names_keeps_its_resources_out` fails;
  - the `_PRW` filter taking integers as names: `a_device_put_in_d1_for_a_sleep` fails;
  - `describe_tstates`' `status != control` made `false`: `t_states_are_parsed_and_checked` fails;
  - `_FPS` that is no package taken as an empty list: `fan_speeds_whose_methods_fail_or_answer_wrong` fails.
- No code outside the tests changed, so no `user/` check was needed. Not booted: host only.

## What is still missing

- Functions are at 97.0%, not 100%: the ones not run are test helpers (the `Nothing` hosts' `read`/`write`, which tables without regions never call, and a few closures in tests). The floor counts lines.
- `tools/coverage.py` has no option to list the lines not run; I read them from its `build/coverage` files by hand. A `--lines` option would make the next such fix quicker.

## The goals

A floor that stays where it is. Every branch of the power and thermal code - a resource that will not turn on, a device half on at the start, a fan named only by a zone, D1 - is now run and checked on the host, so a change that breaks one fails `cargo test` before any boot.

## Testing note

coverage, host only:

- `python3 -I tools/coverage.py devices` - you should see `devices 100.0% ... 2131 100` and `coverage: every crate at or above its floor`.
- `cd devices && cargo test -q` and `cargo test -q --release` - 157 passed.
- No boot: nothing outside the tests changed.
