# Switching off through the AML interpreter: `\_S5` evaluated, `\_PTS(5)` run (k13-s5-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `k135-kaslr-3`. The night's list, item 2 (K13's last part). The user's standing order for the night: develop, test each branch, push, no merges.*

## Why

K13, "an AML interpreter, enough for `_S5`, `_PTS`, `_PRT`", has been mostly built since `devices-acpi-2`:
- the interpreter (`aml`) routes PCI pins with `_PRT`;
- it runs `\_PTS(3)` and `\_WAK(3)` around a suspend;
- it reads lids, batteries, thermal zones and C-states.

The switch off was still the old way:
- `\_S5` was read by `acpi::sleep_type`, a scan of the DSDT's bytes for `Name (_S5_, Package ...)`. That misses a `\_S5` that is a method, a package whose elements are names, and one defined in an SSDT.
- `\_PTS(5)` was never run. ACPI has the OS run it before entering any sleep state, S5 included (ACPI 6.5, 7.4.1 and 16.1.6), and some firmware saves state or switches a LED there.

## What changed

- **`devices::acpi_sleep` (new), host-tested:**
  - `sleep_types(aml, host, n)`: `\_Sn` as the interpreter evaluates it, a package's first two numbers or the old one-number form, 3 bits each.
  - `prepare(aml, host, n)`: runs `\_PTS(n)` if the firmware has it.
  - `choose(by_aml, by_scan)`: the interpreter's types when it has them, the scan's otherwise. A disagreement is reported, and the interpreter's types win.
- **`power`:**
  - At start, after the AML is loaded, `\_S5` and `\_S3` are taken from the interpreter, with the byte scan as the fallback (a machine whose AML could not be loaded).
  - A disagreement is said as `[power] \_S5: the AML says a/b, the byte scan c/d`.
  - When switching off, `\_PTS(5)` runs first (`[power] switching off: \_PTS(5) run`). A failure is said and does not stop the switch off: a machine whose firmware cannot be told must still turn off.
  - AArch64 is unchanged: PSCI, through the kernel.
- **`tools/fake-ssdt.py --pts 1`:** a `\_PTS` that stores its argument in `\PTSA`. QEMU's DSDT has none.
- **`power-test.sh`:**
  - `pc-off` is given that SSDT, and must say `\_PTS(5) run` before its last line, the switch off.
  - No machine may report an `\_S5`/`\_S3` disagreement or a failed `\_PTS(5)`.
  - The Makefile passes the tool as `FAKE_SSDT`.

## Bugs

1. **`power64-test` stopped at once with `Syntax error: Unterminated quoted string` (line 221).**
   - **Cause:** my first version of the new line, `${FAKE_SSDT:?TheTaaJ's tools/fake-ssdt.py}`. The apostrophe opened a quote that never closed. Caught by the first run, before anything was pushed.
   - **Fix:** the message has no apostrophe. Checked with `sh -n`.

## Tests

All on MaK-WSL under KVM:

| Test | Result | What it showed |
|---|---|---|
| `devices` host tests | 87 passed | 6 new for `acpi_sleep`, among them a `\_S5` method the byte scan cannot read (7/6 from the interpreter), the old one-number form, `\_PTS` given 5, and `choose` |
| `power64-test` | passed (31 s) | `pc-off`: `[power] switching off: \_PTS(5) run`, then `sleep type 0/0 into PM1 control (ACPI S5)`. `q35-off` (no `\_PTS`) went straight to S5. No machine reported a disagreement |
| `aarch64-power-test` | passed | `power` still builds and switches off through PSCI |
| `suspend64-test` | passed | `\_S3` now comes from the interpreter |
| `thermal64-test` | passed | SSDTs loaded beside the change |

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
