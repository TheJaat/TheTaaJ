# aml-fuzz-1 (M7, K17/K243 follow-up): the AML interpreter fuzzed as a whole, and two more panics it found

*Journal entry · TheJat-WSL, 2026-12-24. On battery-trip-1 (1d7602556); TheKernel at battery-trip-1's (317b70e), unchanged. TheTaaJ: fuzz/src/bin/aml_eval.rs (new), tools/fuzz.sh (its seeds), aml/src/eval.rs (`units`, `region_address`), aml/src/tests.rs. No kernel, ABI, .service or .manifest change.*

## Why

The AML interpreter (aml/src/eval.rs) runs the firmware's own byte code: a laptop's DSDT and SSDTs. That is outside input. power runs it for the batteries, the lid, the thermal zones and the sleep states, and dev runs it for the device list. A panic kills power or dev on every boot of a machine whose tables trip it.

battery-trip-1's new acpi_battery target found two panics in the interpreter, even though it only reaches the battery methods (`_BIF`, `_BIX`, `_BST`, `_BTP`). No target ran every method of a table: acpi_aml only looks for `\_S5`. So the interpreter as a whole had never been fuzzed.

## What changed

- **New fuzz target `aml_eval`:**
  - The input is a table, loaded into an `Interpreter`.
  - Then every method it defines (the first 64) is run with integer arguments 0, 1 and 2^64-1, then with none and with eight (wrong counts).
  - Then `devices()` is run: every `_HID`, `_ADR` and `_CRS`.
  - The host's registers answer with values drawn from the table's own bytes, so field, region and index-field code runs too, and they take any write.
  - The property: no panic, and the interpreter still answers afterwards (a name that cannot exist is an error).
  - Its seeds are every fake-ssdt table in devices/testdata: batteries, C/P/T-states, an EC, a lid, thermal zones and device power.
- **aml `units`:** a field's access units, first and last, worked out in one place for reads and writes.
  - A field of no bits is None: it reads as nothing (0) and writes nothing.
  - A field ending past 2^63 bits is refused (`Error::Type`), so none of the bit arithmetic in `read_field` and `write_field` can overflow. No region of any address space is that long.
- **aml `region_address`:** the region's offset plus the field's byte is checked. A region at the top of its space, with a field past its end, is refused instead of wrapping to address 0.

## Bugs

1. **A field of no bits panicked the interpreter.**
   - Evidence: `aml_eval`, within its first 300 s, `aml/src/eval.rs:922:49: attempt to subtract with overflow` (crash-11f54ac8…).
   - Cause: `read_field` and `write_field` took the last bit as `field.bit + field.bits - 1`. A FieldList may give a unit a length of 0, which ACPI allows.
   - Fix: `units` returns None for such a field: nothing is read or written, and the read gives 0.
   - Proof: `a_field_of_no_bits_or_past_its_space_is_no_panic`. With the fix, the zero-bit field reads 0, its write touches no register, and the next field is still where it was.
2. **A region near the top of its space panicked the interpreter.**
   - Evidence: `aml/src/eval.rs:848:27: attempt to add with overflow` (crash-c0b35f06…, and a third input, crash-d45f341b…).
   - Cause: `region_address` added the field's byte to the region's offset unchecked.
   - Fix: `checked_add`; past the space's end is an error.
   - Proof: the same test. A region at 2^64-1 with a field after its first byte is refused on read and on write, and the host is never asked.

   **On the old eval.rs the test panics at eval.rs:848**, which I checked.

**What these mean on a real machine:** release builds don't check overflow, so there these would have been wrong addresses, not panics:
- a zero-bit field reading 2^64/width units, which is a hang until the interpreter's budget ends it;
- a field at the top of memory read from address 0 and up.

Debug builds, and the fuzzer, panic. Either way, firmware decided what power touched.

## Tests

- aml: 24 pass, 1 new (the test above).
- All three crash inputs replay without a crash.
- `tools/fuzz.sh run 300 aml_eval` after the fix: about 40 million runs, coverage 7407, no crash, no timeout, no out-of-memory.
- Mutants: the two guards are each covered by the new test, which fails without them. `bits == 0` returning Ok(None), and the `checked_add`, each panic the test when removed.

## What is still missing

- The target runs methods with integer arguments only. Strings, buffers and packages as arguments are a later widening.
- Index fields and bank fields are reached only through the seeds' tables.

## Testing note

**Not booted.** Nothing here runs differently on a machine whose tables are well-formed: the guards only refuse what used to overflow.
- `make thermal-test` (fake-ssdt tables: batteries, thermal zones, T-states), `make boot64-test`, `make lid64-test` and `make aarch64-test`: as before.
- On the host: `cd aml && cargo test --release`, and `FUZZ_JOBS=1 tools/fuzz.sh run 300 aml_eval`. The second run after the fix ended with no crash.
