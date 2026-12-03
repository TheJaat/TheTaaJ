# The firmware's AML, run: PCI pins from _PRT, GPEs, the lid and the battery (K13, K14, K16, K17, K159, K83)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-03. The plan agreed with TheJat-WSL that day: the first branch built while the night test of MaK's five ran.*

## Why

- **K13, an AML interpreter.** The DSDT and SSDTs describe the machine in AML, ACPI's byte code: how to switch off (`\_S5`, `\_PTS`), where each PCI slot's interrupt pins go (`_PRT` and the link devices' `_CRS`), whether the lid is shut (`_LID`), how full the battery is (`_BST`), what a general-purpose event means (`\_GPE._Lxx`). Until now `power` read one constant, `\_S5`, by its byte pattern (entry 141), and nothing else of the firmware could be known.
- **K14, PCI pin interrupts.** A card with no MSI - the 82540EM, many real PCs' older cards - was polled, because only `_PRT` says where its pin goes.
- **K16's rest:** `\_PTS (5)` before switching off, which ACPI asks for (some machines turn off what would wake them there). The services' half is K149 (`services-1`); the disk's is entry 264.
- **K17, K159, the battery, the lid, buttons as events.** All of them reach the operating system as GPEs, through the AML - on a laptop through the embedded controller.
- **K83, device power states:** `_PS0`/`_PS3` and the power resources they need.

## What changed

### K13: the interpreter (`acpi/src/aml/`)

A new module of the `acpi` crate (no_std, with `alloc`), run in `power`, in user space:

- `namespace.rs`: the tree of named objects, in one vector, with ACPI's search rules (a single name is looked for in the scope, then in each above it).
- `value.rs`: integers, strings, buffers and packages (shared, `Rc<RefCell>`: a write through `Index` or a buffer field changes the object), references, fields, regions.
- `interp.rs`: the byte code. Two phases, as ACPI has it: loading a table declares its objects and runs its top-level code; methods run when asked. A term that fails while loading is skipped (if it says how long it is) and noted, so that one thing this interpreter cannot do does not lose the rest of the table. The opcodes are split into group functions (`data_term`, `math_term`, ...), each `#[inline(never)]`, so that a nested expression costs little stack (bug 3).
- `field.rs`: fields, index fields, bank fields, in memory, I/O, PCI configuration space (the function from `_ADR` and `_BBN`) and the embedded controller.
- `resource.rs`: resource templates (interrupts, I/O ports). `pci.rs`: `_PRT` (K14). `events.rs`: GPEs, the embedded controller, `_REG`, lids, batteries, AC adapters (K17). `device_power.rs`: K83.

**Built to be safe with firmware that is buggy or hostile** - every limit a test shows:

| What | Limit |
|---|---|
| Steps | 20 million (`BUDGET`) per operation: one evaluation, or all of `initialize`, all of `pci_routes`, one GPE's method (bug 4) |
| Calls | 48 deep (`MAX_DEPTH`) |
| Nesting of terms, and of fields reached through fields | 160 (`MAX_NESTING`); a level costs ~6-10 KB of stack in a debug build, ~1.5-2.5 KB in release; programs have 8 MiB |
| Packages | 16 deep; no references in their initializers; a reference followed at most 16 times |
| Names | 100 000 (`MAX_NODES`) |
| What is printed of a value | sizes, never contents (a package that holds itself) |

What it cannot do is an error that names it: `Load`, data table regions, references to locals, GPIO and serial-bus fields.

The host tests (`acpi/src/aml/tests.rs`) assemble AML by hand - each test says the ASL it stands for - and run it against a simulated machine: control flow, every kind of field, the i440fx's and the q35's routing, `_INI` in order, nonsense (3000 random tables), a method that never ends, recursion, nesting deeper than any stack. An ignored test runs QEMU's own DSDTs (8.2.2 and 10.2.1, pc and q35, dumped with `-machine dump-...`, set `TAAJ_QEMU_DSDT` to their directory): all four load with nothing skipped, `_INI` and `_STA` run, `\_S5` is (0, 0), 128 routes, the GPE methods run.

### How `power` reaches the machine (`kernel/kernel64/src/firmware.rs`)

The AML reads and writes wherever its authors chose, so each access is asked of the kernel - `abi::power::ACCESS` on a power handle the kernel sends init in a message of its own ("acpi": the `power` message is at its 8 handles), which init passes to `power` after its description (`protocols::power::Firmware`, a new reply in `idl/power.idl`; `abi.lock` gained a line). The kernel refuses what is someone else's:

- **ports:** its own (PICs, PIT, PS/2, RTC, COM1, PCI's 0xCF8-0xCFF) and every PCI I/O BAR;
- **memory:** anything outside the regions the memory map gives the firmware (reserved, ACPI NVS), and inside them the LAPIC, the I/O APICs, the IOMMU, the HPET, ECAM and every BAR; at most 32 pages are ever mapped (a mapping is for good). One exception, reads only: the HPET's capabilities and id register, which QEMU's `HPET._STA` reads (bug 6);
- **PCI configuration space:** reads anywhere; writes only to a bridge's own registers (class 6, offset 0x40 up, outside its MSI and MSI-X capabilities), with narrow byte or word writes.

`TABLE` copies the DSDT and the SSDTs, and (index `TABLE_FADT`) the FADT, for its GPE blocks.

### K14: PCI pin interrupts

`power` evaluates every root bridge's `_PRT` (and those of bridges below that have one): each entry gives a global interrupt, or a link device whose `_CRS` says which (ISA IRQs in the PIIX's case, mapped through the MADT's overrides). `ROUTES` hands them to the kernel. A driver that asks for `WIRED` (abi::device) gets its pin's line: the kernel reads the pin (config 0x3D), looks up its route - behind a bridge without its own `_PRT`, the pin swizzled by the slot, as the PCI bridge specification wires it - programs the I/O APIC (level, polarity from the route) and clears INTx-disable. Refused: a shared interrupt, and the kernel's own ISA inputs (0, 1, 2, 4, 8, 12); the card then polls. Before `power` has handed the routes on, the answer is TimedOut ("later"), quietly; after, NotFound is an answer for good, said once (bug 7). On AArch64 `WIRED` for a PCI card is NotFound: the driver polls (bug 8).

`e1000` asks for MSI, then its pin; init starts `power` last, so the 82540EM first finds no routes and polls, and asks again every second for 30 s (`nic_service::serve`, `Card::interrupt_later`): "[e1000] interrupts on: the card's pin, routed by the firmware's _PRT".

### K16's rest

`\_PTS (5)` before S5, if the firmware has one ("[power] \_PTS (5) run"); its failure does not stop the switch. `\_S5` is now read by the interpreter (a method returning the package too), the byte pattern kept for when that fails.

### K17, K159: GPEs, the embedded controller, the lid, the battery, the AC adapter

- **GPEs** (`acpi/src/gpe.rs`): the FADT's GPE blocks (GPE0, GPE1, the 64-bit X_ forms when they name ports; odd lengths, overlaps and memory blocks refused). At start every event is disabled and cleared - firmware may leave some on - and those with a `_Lxx`/`_Exx` method enabled. On the SCI, each pending event's method runs (an edge event cleared first, a level one after). An event pending with no method is disabled; one that comes back more than 200 times in 2 s (its method does not quieten its source) is disabled and said: either would otherwise hold the SCI up for ever (bug 5).
- **The embedded controller** (`acpi/src/ec.rs`): found by its id (PNP0C09), its ports from `_CRS`, its GPE from `_GPE`; the AML's `EmbeddedControl` space carried through its protocol (RD_EC, WR_EC; QR_EC for its events, whose `_Qxx` methods run, at most 32 after one SCI). Every wait is bounded: a controller that stops answering is an error, not a hang. A controller whose `_GLK` asks for ACPI's global lock is left to the firmware (this system does not take that lock yet, and reaching the controller without it could cut into the firmware's own transaction).
- **`_REG`:** run for every scope with a region of the spaces always there (memory, I/O, PCI) before `_INI`, and for the embedded controller's once it is connected: firmware keeps off a space until told.
- **The devices:** lids (PNP0C0D, `_LID`), batteries (PNP0C0A, `_STA` bit 4, `_BIF` or `_BIX`, `_BST`: percent, charging or not, critical), AC adapters (ACPI0003, `_PSR`), power buttons the AML reports (PNP0C0C). Their state is said at start and on each `Notify` - a battery only when it changes (present, charging, or a tenth of its charge). A power button's `Notify (..., 0x80)` is told to init as the fixed button's press is. Other notifications are said as "not acted on"; at most 40 lines about events in all.

### K83: device power states (`acpi/src/aml/device_power.rs`)

D0 and D3 (hot), as ACPI's chapter 7 says: to D0, `_PR0`'s resources on, then `_PS0`; to D3, `_PS3`, then `_PR3`'s on and `_PR0`'s let go. Power resources are counted - every present device starts in D0 holding its `_PR0` - and turned off only when nothing needs them. Nothing in the system asks for it yet: the mechanism, tested, for drivers that will put an idle device to sleep (K?-device-idle).

### Not built: K18, K158 (suspend to RAM and resume)

S3 needs far more than the AML (from which `\_S3`'s sleep type can now be read, and `\_PTS (3)` and `\_WAK` run): the FACS's waking vector and a real-mode entry for it; every CPU's state saved and the others started again; the I/O APICs, the local APICs, the HPET, the PIT and the IOMMU programmed again; and every driver told to stop and to start its device again, since the devices lose their state. That is a branch of its own (boot and sched lanes together), not a corner of this one.

## How I checked it

On MaK-WSL, under the test lock, while the night test ran (KVM for the PC):

| Test | Result |
|---|---|
| host tests, `acpi` | 53 passed (and the ignored test of QEMU's four DSDTs, run by hand: passed) |
| host tests, the kernel and `abi` | 327 and 60 passed (a new one: a PCI route round-trips, ACCESS's `how`) |
| `power64-test` | passed twice: before and after the checks of the AML, the routes and the hot-plugged card's GPE were added (the q35's GPE block: 0x620, 16 bytes) |
| `e1000-64-82540em-test`, `e1000-64-82574l-test` | passed; the 82540EM's pin routed (twice, the second after bug 7's fix: no "no route" line) |
| `boot64-test` | passed |
| `aarch64-e1000-test`, `aarch64-pci-test` | passed (after bug 8's fix) |
| `unsafe-check`, `idl-check` | passed |

`power-test.sh` now checks, on every ACPI machine: the AML loaded with nothing skipped and nothing failed; 128 routes given to and taken by the kernel; QEMU's two GPE methods (PCI and CPU hot-plug) enabled; no embedded controller, lid or battery seen. On the button machine a card is first hot-plugged through QEMU's monitor (`device_add pci-testdev`): GPE 1 raises the SCI, `power` runs `\_GPE._E01`, whose `PCNT` notifies the slot - "[power] \_SB_.PCI0.S80_: Notify 0x1 - not acted on" - and only then is the button pressed.

## Bugs

### Bugs 1 and 2: found by the host tests while the interpreter was written

- **Bug 1:** `Buffer`'s size operand was evaluated twice (once to find where the initial bytes begin, once for the size): an operand with an effect - a method call, `Local0++` - had it twice. **Fix:** one cursor over the operand, read once (`interp.rs`, `op::BUFFER`). **Proof:** the host tests; QEMU's tables load.
- **Bug 2:** `SizeOf (DerefOf (...))` was refused, "not a place": `SizeOf` took only a name or a local, and an expression's value is neither. **Fix:** `Place::Value`, a computed value as a place that is only read. **Proof:** the host test of a package element's size.

### Bug 3: deep AML overflowed the stack

- **Evidence:** the host tests of nested terms crashed with a stack overflow; measured, one level of nesting took ~38 KB of stack in a debug build: the one big `match` of every opcode had every arm's locals in one frame. Then, with that fixed, a field read through an index field read through another, a bus number found through a parent's `_BBN` through its parent's, a reference to a reference, and printing a package that holds itself each recursed without bound.
- **Cause:** the single dispatch function; and recursion that `MAX_NESTING` did not count.
- **Fix:** the opcodes split into `#[inline(never)]` group functions (~6-10 KB a level in debug, ~1.5-2.5 KB in release); field and bus recursion counted against `MAX_NESTING` (`enter`/`leave`); references followed at most 16 times; packages at most 16 deep and never holding references at creation; `Debug` printing sizes only; `Namespace::remove` iterative.
- **Proof:** `terms_nested_without_end_are_stopped_within_a_small_stack` (100 000 levels refused, on a 4 MiB thread, half a program's stack), `a_long_chain_of_index_fields_is_stopped`, `a_self_referring_element`, `nested_packages_by_a_loop`.

### Bug 4: a step budget per evaluation let hostile firmware hang `power`

- **Evidence:** the fuzz test took 16 ms a round in `pci_routes` alone; reading why: each `_STA`, `_PRT`, `_CRS` evaluation had its own 20 million steps, so a table with a thousand link devices each spinning could take 20 billion steps - hours, with `power` (and so switching off) stuck.
- **Cause:** the budget was reset at every evaluation, not every operation.
- **Fix:** `operation()`: one budget for everything an operation evaluates (`initialize`, `pci_routes`, a GPE's method, a battery read, a device power change).
- **Proof:** `one_budget_for_all_routes` (a table whose link devices all spin: stopped within one budget), and the fuzz test's rounds no longer take 16 ms each.

### Bug 5 (from K15): a GPE the firmware left on could hold the SCI up for ever

- **Evidence:** found by reading, not seen on QEMU (whose firmware leaves every GPE off). `power` armed the SCI for the power button and, when it came, looked only at the button's bit. The SCI is level-triggered: a GPE the firmware enabled and that fired would keep it raised, and `power` would wake, find no button, and wait again - at once, for ever, a CPU busy.
- **Cause:** nothing owned the GPEs.
- **Fix:** `Gpes::start` disables and clears every event before the SCI is waited for, and the dispatch disables an event pending without a method, or one that storms.
- **Proof:** `gpes_start_with_only_their_methods_enabled`, `gpes_are_dispatched_cleared_and_disabled_when_they_misbehave`.

### Bug 6: QEMU's `HPET._STA` failed at every boot

- **Evidence:** `power64-test`'s logs: "[power] AML: 1 _INI/_STA failed, the first \_SB_.HPET: the kernel refused the access (not the firmware's to make) (HPTM)".
- **Cause:** `_STA` reads the HPET's capabilities register to see whether the timer is there; the HPET is the kernel's, all of it refused.
- **Fix:** reads of its first 8 bytes - a read-only register - let through (`firmware.rs`); the checks moved out from under the firmware state's lock (the devices' lock is taken inside `bar_overlaps`, and the devices code takes the firmware's in `route_for`: one order only).
- **Proof:** `power64-test` checks that nothing failed (passed).

### Bug 7: "no route from _PRT (yet)" said up to 30 times

- **Evidence:** the 82540EM's log: the line on each of the driver's retries before the routes came.
- **Cause:** the kernel could not tell "not yet" from "never".
- **Fix:** TimedOut until `power` has handed the routes on (said nowhere: the driver asks again), NotFound after (said once; the driver stops asking). `claim_pci` takes TimedOut as "none for now", as it takes NotFound - else the driver would have ended at start.
- **Proof:** `e1000-64-82540em-test` (passed).

### Bug 8: an 82540EM on AArch64 would have ended its driver

- **Evidence:** found by reading the change: `e1000` now asks for MSI, then `WIRED`; on AArch64 the kernel answered `WIRED` for a PCI card with InvalidArgument, which `claim_pci` returns, and `e1000` ends ("the card's registers or interrupt"). No test boots an 82540EM on AArch64 (`aarch64-e1000-test` has the 82574L, which has MSI).
- **Fix:** NotFound there: the card polls, as before.
- **Proof:** `aarch64-e1000-test`, `aarch64-pci-test` (passed).

### Bug 9: a table shorter than 4 bytes would have panicked `power`

- **Evidence:** reading `load_aml`: the message for a table that would not load named it by `&bytes[..4]`.
- **Fix:** `bytes.get(..4)`, "?" if it is shorter.
- **Proof:** by reading; the kernel never hands a table under 36 bytes, so it could only come from a broken firmware.

## What is still missing

- **K18, K158: suspend and resume** (above).
- **ACPI's global lock**, for embedded controllers whose `_GLK` asks for it (left to the firmware for now), and AML's `Acquire` of `\_GL`.
- **Lid, battery and AC state for programs:** said in the log; a protocol for the desktop to show them (and to suspend on a shut lid, once K18 is done) is K?-power-status.
- **K?-device-idle:** drivers putting idle devices in D3 through K83.
- **PCI hot-plug:** a plugged card's `Notify` is said, not acted on.
- **GPE block devices** (`ACPI0006`) and more than 256 GPEs.
- **PCI pin routing on AArch64** (the device tree's `interrupt-map`).

## Testing note

- `power64-test`'s PC and q35 machines say: "[power] AML: 1 table(s), N names", "[power] _PRT: 128 PCI interrupt routes given to the kernel", "[acpi] 128 PCI interrupt routes from _PRT, for cards without MSI", "[power] GPEs: 2 event(s) enabled, of 2 with a method; blocks at 0xafe0 (4 bytes)" (the q35's block differs). The button machine hot-plugs a `pci-testdev` before the button.
- `e1000-64-82540em-test`: "[pci] 00:04.0: INTA to global interrupt 11 (level, active high), as _PRT says" and "[e1000] interrupts on: the card's pin, routed by the firmware's _PRT" (a second or so after boot, once `power` has started).
- The `acpi` crate's tests build with `opt-level = 1` (its `Cargo.toml`): the fuzz and nesting tests took a minute unoptimized, 3 s now.
