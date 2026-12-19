# wake-why-1: why the machine woke from S3 - PM1's wake bits and the wake GPEs, said as `[power] woke by: ...` (K18 step 2)

## Why

Step 2 of the plan in s3-steps-1's journal: "the wake's cause said". A laptop that wakes by itself in a bag, or a wake that does not come when the lid opens, can't be looked into if the system never says what woke it. The hardware keeps it:
- **PM1 status** (ACPI 6.5, 4.8.3.1): PWRBTN_STS, SLPBTN_STS, RTC_STS (the alarm), PCIEXP_WAKE_STS - and WAK_STS, set on every wake from a sleep state;
- **the GPE blocks' status** (4.8.4.1): the wake GPE that fired - the lid's, a USB controller's, a network card's - named by the devices whose `_PRW` gives it (devpower-1/2 read them).

power read neither after a wake. Worse, two things cleared them before anyone could: arming the power button again after the wake writes PWRBTN_STS (`acpi::arm_power_button`), and `Gpes::rearm` clears every GPE's status. And nothing cleared the wake bits *before* the sleep - ACPI asks for WAK_STS cleared before SLP_EN - so an old wake's bits could still be standing.

The kernel's SUSPEND (suspend-1, `arch/x86_64/suspend.rs`) touches only PM1 *control*, never status, so power, which owns the PM1 event block (K15), can do both ends.

## What changed

- **`acpi` (MaK-WSL's, K15):** `pm1::SLEEP_BUTTON`, `RTC`, `PCIEXP_WAKE`, `WAKE` and `WAKE_BITS` (those four and POWER_BUTTON). `clear_wake_status` writes `WAKE_BITS` to PM1a's and PM1b's status (write 1 to clear: only those bits; the timer's and the enables left). `wake_status` reads both, ORed, writing nothing.
- **`devices::acpi_gpe`:** `Gpes::set_status` - every GPE whose status bit is set, enabled or not (the wake leaves the enables lost but the status standing), in number order, nothing cleared.
- **`devices::acpi_wake` (new):** `reason(pm1, set, wakes, armed) -> Reason` and `Reason::describe`:
  - the fixed events set, said by name ("the power button", "the sleep button", "the RTC alarm", "a PCI Express wake");
  - each GPE set, with the devices whose `_PRW` names it; the GPEs armed for the sleep first, others marked "not a wake GPE";
  - nothing named: "nothing it names (WAK_STS set, no event's status)" - a wake with no status of its own; no PM1 block and no GPE: "not known";
  - PM1 read but WAK_STS clear: " - and WAK_STS is clear" added (it never slept, or the chipset keeps no WAK_STS).
  - `acpi` is only a dev-dependency of `devices`, so the five bits are repeated in `acpi_wake::pm1`, and a test holds them equal to `acpi::pm1`'s.
- **power's `suspend`:**
  - before the sleep: each wake GPE's status cleared before it is enabled; then PM1's wake bits cleared (`clear_wake_status`), just before the "to S3" line;
  - after it, first of all (right after "awake after N s", before ACPI mode, the button, `\_WAK`, `rearm`): PM1 status and the GPEs' status read, and `[power] woke by: ...` said.
  - x86 only for PM1 (the ports); the GPE part wherever there is firmware. No ABI, no kernel change.

## Bugs

None found in the existing code beyond what **Why** says (the status bits cleared before anyone read them, and never cleared before the sleep - not wrong for the sleep itself, only for saying why it ended). In my own work:
- A mutation run with `sed` failed on its own `|` delimiter and so changed nothing - caught because the "mutated" test still passed; redone with a script. The three real mutations below each fail a test.

## Tests

- `acpi`: 11 host tests pass, one new - `the_wake_bits_are_cleared_before_a_sleep_and_read_after_it`: only `WAKE_BITS` written, the timer's bit 0 and the enables kept; read twice, nothing written.
- `devices`: 107 host tests pass, 6 new:
  - `acpi_gpe::the_set_status_bits_are_read_without_clearing` (numbered from the block's base; nothing cleared, no enable touched);
  - `acpi_wake`: the RTC alarm (QEMU's wake), a wake GPE said by its devices with armed ones first, the buttons and a PCIe wake with a GPE (the timer's bit is no wake), "nothing named" against "not known" and the WAK_STS remark, and the bits equal to `acpi`'s.
- Mutations, each failing a test: no armed-first sort (1 fails); the fixed-event filter inverted (4 fail); WAK_STS taken as always set (1 fails).
- power: `cargo clippy --release` for x86_64 and `aarch64-unknown-none` - the same two old warnings in power.rs (lines 815, 831) before and after, none in the new lines.

## What is still missing

- **A boot.** None run. In QEMU the wake is the RTC alarm: QEMU sets WAK_STS and RTC_STS (`acpi_notify_wakeup`), so `suspend64-test` should show `[power] woke by: the RTC alarm` once per suspend. Requiring that line is for suspend-test.sh's owner to decide.
- **The GPE's own method on wake:** a wake GPE with an `_Lxx`/`_Exx` is still not run for the wake itself - `rearm` clears it. Linux runs the wake GPE's method once after resume (a lid's `_LID` notify). power reads the lids after the wake (`look_at_lids`), which covers the lid; other devices' wake methods are a later step.
- **PME:** a PCI device that woke by PME (PCIEXP_WAKE_STS, or PME# into a GPE) is not traced to the device (its PMCSR's PME_Status); that is the kernel's PCI side.
- The rest of s3-steps-1's plan: the per-CPU MSRs, the display mode after S3, the services' wait as a setting, the real PC.

## The goals

The user, 2026-12-09: TheTaaJ should be easy to understand and debug - a wake says what caused it, in one line, as Linux's `/sys/power/pm_wakeup_irq` and `dmesg`'s "ACPI: PM: Waking up from system sleep state S3" with the GPE do. The microkernel goal holds: all of it is in power, a program, reading ports it was given; nothing new in the kernel.

## Testing note

The boots: `suspend64-test` (1 and 4 CPUs; power gains one line after each wake, `[power] woke by: the RTC alarm` expected; its other lines and the kernel's `[acpi] suspend:` lines that the test reads are unchanged), `power64-test` (no suspend there: unchanged) and `boot64-test`. The lid's, the button's and a device's wake need the real PC (K3).
