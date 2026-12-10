# The firmware's processor Notifys acted on, and the Notify list no longer grows (cpu-notify-1: K157)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `pss-1`. No kernel change (TheKernel stays at pss-1's e3db79d).*

## Why

A laptop's firmware changes a processor's idle states and speed limit while it runs. Unplugging the charger, a hot zone, or a docking station makes it run a method that ends in `Notify (\_SB.CPU0, 0x80)` (the `_PPC` limit changed) or `0x81` (the `_CST` states changed). Until now power read both only once, at its start. `idle-states-1` listed "sending again when `_CST` is notified" as missing, and P-states' step-2 design relies on `_PPC` being re-read.

## What changed

- **`devices::acpi_notify` (new):**
  - `take(notified, processors)` empties the interpreter's list of recorded Notifys and reports whether any processor among `processors` asked for its C-states (0x81) or its P-states (0x80) to be re-read.
  - Everything else is dropped: a lid's Notify is handled by `look_at_lids` after every SCI anyway, and a throttling 0x82 is not read yet.
  - `same_path` compares paths whatever their padding. The interpreter's names are four characters (`\_SB_.CPX0`), while AML may write `\_SB.CPX0`.
- **`power`:** at the top of each turn of its loop, `on_notices` runs. That covers whatever ran before it: an SCI's GPE method, an EC query's `_Qxx`, a look, or a suspend's methods. On 0x81 it says so and runs `say_cstates` again, which hands the new table to the kernel. On 0x80 it says so and runs `say_pstates` again. With nothing recorded it returns at once.
- **`tools/fake-ssdt.py --pss 1`:** the fake processor gains `Method (NTFY, 1) { Notify (\_SB.CPX0, Arg0) }` for the host test. `ssdt-pstates.aml` is regenerated, and its other contents and pss-1's test are unchanged.

## How I checked it

- **`devices` tests (58, 2 new):**
  - `a_processors_notifys_are_taken_from_what_the_firmware_ran`: the real interpreter runs the fake firmware's `NTFY` with 0x81, then twice with 0x80. Each time `take` reports the right change and leaves the list empty.
  - `other_notifys_are_dropped`: a lid's 0x80, a processor's 0x82 and an unknown processor's 0x81, plus the path comparisons.
- `cargo check --release --bin power`.
- **Boot tests: for the night.** No boot runs this path: QEMU can't make the firmware raise a GPE that runs `NTFY`. Thermal-test boot 3 shows that the start-up reading is unchanged.

## Bugs

- **The interpreter's Notify list grew for as long as power ran.**
  - **Evidence:** `aml::Interpreter::notified` is pushed by every `Notify` the AML runs (eval.rs, opcode 0x86). Nothing in the tree took from it: `grep -rn notified user/ devices/` found only the field itself.
  - **Cause:** the list was added with the interpreter (acpi-aml-1) for callers to read, and power, its only long-running caller, never read it. Real firmware notifies on every battery change, every lid change and every EC event, so a laptop running for days would keep a growing list in power's heap.
  - **Fix:** `on_notices` empties it at every turn of power's loop, through `acpi_notify::take`'s `drain`.
  - **Proof:** the host test asserts the list is empty after each `take`.

## What is still missing

- **A boot test of the Notify path:** it would need a way to raise a GPE in QEMU. The SCI path itself is tested by gpe-1.
- **0x82** (`_TPC`, throttling) is dropped until throttling is read.
- **The new `_PPC` limit** is only said here. Passing it to the kernel is part of P-states' step 2, which waits for Track A's review.

## Testing note

If a boot shows `C-states: the firmware says they changed` repeating, the firmware is notifying in a loop. power acts on each one, and gpe-1's storm guard disables a GPE that fires too often. Look at which GPE or `_Qxx` ran before the line.
