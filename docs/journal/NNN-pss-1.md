# The processors' P-states read and said (pss-1: K157's P-states, first step)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `idle-states-1` (025d83b58). TheKernel: branch `pss-1` (thermal-test's P-state lines), on idle-states-1's kernel (8f58ce7): e3db79d.*

## Why

K157 covers both halves of CPU power: idle states (C-states, done through `cst-1`, `idle-states-1` and Track A's `idle-loop-1`) and speeds (P-states). Where a CPU has no HWP (power-2 uses it where it exists), the firmware's `_PSS` is the only list of speeds the OS may ask for, and `_PPC` is how the firmware caps them (on battery, or when hot). As with `cst-1`, this first step only reads and says them. Which speed a CPU runs at is a policy for the scheduler's lane, to be agreed with Track A before anything reaches the kernel (the coordinator's condition).

## What changed

- **`devices::acpi_pstate` (new):**
  - `parse_pct` reads `_PCT`'s two Generic Register buffers. Intel's Functional Fixed Hardware means the MSRs; System I/O means a port and its width; anything else is kept as unknown.
  - `parse_pss` reads the states, fastest first: six integers each (MHz, mW, latency, bus-master latency, control, status). Numbers are clamped to u32 rather than wrapped. A wrong shape is refused with the reason, and so are more than `STATES_MAX` (64) states.
  - `read(aml, path, host)` returns None when a processor has no `_PSS`. It reports an error for `_PSS` without the `_PCT` the specification requires. `_PPC` may be a name or a method, and counts as 0 when absent.
  - `describe` writes e.g. `2400 MHz 35000 mW, 1800 MHz 20000 mW, 800 MHz 6000 mW (10 us); control the CPU's MSRs; _PPC 1: up to 1800 MHz`. A `_PPC` past the last state is said as ignored, as Linux ignores it.
  - It reuses `acpi_cstate::processors` (Processor objects and ACPI0007 devices).
- **`power`:** `say_pstates` runs after `say_cstates` at its start. It says each distinct table once, says a table that could not be read, and counts the processors with no `_PSS`.
- **`tools/fake-ssdt.py --pss 1`:** adds `_PCT` (both registers fixed hardware), `_PSS` at 2400/1800/800 MHz (35/20/6 W, 10 µs, control = the ratio in bits 15:8 as Intel's tables give it) and a `_PPC` method returning 1 to the fake processor `\_SB.CPX0`. The output of `--cst` alone is byte for byte unchanged; `cmp` against `ssdt-cstates.aml` confirmed it.
- **`devices/testdata/ssdt-pstates.aml`** and its README line.
- **`thermal-test.sh` (TheKernel):** boot 3's table is now made with `--cst 1 --pss 1`. Its checks now include the P-state line and the count of processors without `_PSS`.

## How I checked it

- **`devices` tests:** 56 pass, 3 of them new.
  - The fake table read through the AML interpreter, `_PPC`'s method included, and None for a processor without `_PSS`.
  - Every refusal: not a package, a state of the wrong shape, too many states, `_PCT`'s shape, a non-buffer register, and a short descriptor. Also huge numbers clamped, and I/O and unknown registers.
  - `_PPC` 0 and past the end.
- `cargo check --release --bin power`.
- **Boot tests: for the night** (`thermal64-test`, boot 3).

## Bugs

None found in this step.

## What is still missing

- **The design with Track A:**
  - who chooses a speed (the scheduler's load, or a governor in power);
  - how the kernel gets the table: like `IDLE_STATES`, a checked table on `system.power`, writing only IA32_PERF_CTL values the table holds, never a port;
  - how `_PPC` changes are followed (Notify 0x80 on the processor, which power already receives for other devices).
- **`_PSD`** (which CPUs share a speed) and **`_TSS`/`_PTC`** (throttling) are not read yet.
- **HWP machines** (power-2) ignore `_PSS`. The policy step must pick one of the two.

## Testing note

If `thermal64-test` fails only on the P-state line, look at what power said for `\_SB_.CPX0`. "could not be read (_PPC: ...)" means the interpreter failed on the `_PPC` method. That is the one new AML feature used here; the host test covers it with the same table. If the C-state lines fail as well, the table didn't load: check `fake-ssdt.py --cst 1 --pss 1`'s output.
