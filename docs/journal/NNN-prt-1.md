# PCI interrupt links the firmware left unset are set, not routed to line 0 (prt-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-18 (K13, the last item of the user's development order: K212, prepared images, K254, K13 `_PRT`; an hour of development only, tested tonight). On `k14-bridge-prt-1` (6c4b985a4), which also changes `aml/src/routing.rs`. aml only; TheKernel unchanged.*

## Why

K13's `_PRT` part was built in `devices-acpi-2` and K14's (`k14-prt-1`, bridges in `k14-bridge-prt-1`): `aml::routing` evaluates each root's `_PRT`, and for an entry naming a link device it takes the link's `_CRS`. That's right for links the firmware has set. It was wrong for a link the firmware left unset, which real boards do, and Linux has handled it since 2.6 (`drivers/acpi/pci_link.c`):

- **Line 0 taken as a line.** QEMU's PIIX board (`-machine pc`) says "disabled" with a `_CRS` holding line 0 (its `IQCR`: the interrupt descriptor with 0 in it, when the PIRQ register's bit 7 is set). `link_interrupt` took the first line as it was, so every slot behind such a link was routed to global interrupt 0, the timer's.
- **`_STA` not looked at.** A link whose `_STA` says present but not enabled (QEMU's 0x09) was used as if enabled.
- **No `_PRS`/`_SRS`.** Nothing chose a line and set it, so a board relying on the OS for that (as ACPI allows) had no route for those slots.

## What changed

**aml/src/routing.rs:**
- **Unset**, for a link: `_STA` without bit 1 (enabled), or a `_CRS` with no interrupt descriptor, no line, or line 0.
- **Setting one**, as Linux does: the lines of the first interrupt descriptor in its `_PRS`. The one with the smallest penalty is chosen, ties going to the last listed (Linux walks the list from its end, taking only a smaller one, so the higher lines away from ISA devices win). It's asked for by `_SRS`, then taken as set. Linux reads `_CRS` back only to report a firmware answering otherwise, because boards whose `_CRS` misreads the register still route the line asked for.
- **Penalties** (Linux's `acpi_irq_penalty`, in its order of size):
  - lines the PC's own devices always have: 0, 1, 2, 8, 13;
  - lines usually taken: 3, 4, 6, 12, 14, 15 (TheTaaJ's serial console is COM1's 4);
  - then each link already on a line.
- **`Links`**, kept across every bridge of one `routes`:
  - each link's answer, so a link named by several `_PRT` entries is set once;
  - how many links are on each line. It starts from every enabled link device (`_HID` PNP0C0F) already on a line, read from the `_CRS` that `devices()` evaluates anyway, so the first link set doesn't take the line of a link a later entry names.
- A `_CRS` that can't be read is still the answer (an error), as before: an `_SRS` through the same registers would fail the same way. A link left unset with no `_PRS` is an error saying so, instead of line 0.
- `bridge_routes` (public) keeps its signature, using a fresh `Links`.

**aml/src/resource.rs:**
- `interrupt_template(possible, line)`: the `_SRS` template. It's the first descriptor of the `_PRS` that offers the line, in the same form: a legacy IRQ descriptor with only that bit in its mask (its flags byte kept, if it has one), or an extended descriptor with only that line, without its resource source. Then an End Tag with checksum 0, which ACPI 6.4.2.9 allows.
- The form matters because firmware reads the template at that form's offsets (QEMU: `CreateDWordField (Arg0, 0x05, PRRI)`).

## Bugs

1. **Slots behind an unset link were routed to global interrupt 0** (the bug this entry fixes, found by reading the code against QEMU's PIIX tables and Linux's `pci_link.c`).
   - **Evidence:** in `link_interrupt`, `lines.get(index).or(lines.first())` returned 0 for QEMU's `Interrupt (...) {0}`, and `_STA` was never evaluated.
   - **Cause:** only set links were considered.
   - **Fix:** as above.
   - **Proof:** with the fix mutated away (line 0 accepted, `_STA` ignored), `unset_links_are_set_from_prs_each_once_on_the_least_used_line` fails with `[Some(0), Some(0), Some(0), Some(11), Some(0)]` against `[10, 5, 5, 11, 11]`. With it, all 22 aml tests pass.

## Tests

aml's host tests: 22 (3 new), all pass. The devices crate's 94 also pass, and `power` builds. aml's clippy isn't installed for its pinned toolchain (1.97), so it wasn't run.

- `unset_links_are_set_from_prs_each_once_on_the_least_used_line`: a PIIX-shaped board, built in AML with QEMU's own link logic. There's an ISA bridge at 00:01.0 with PIRQ registers 0x60-0x63; the links have `_STA` 0x09/0x0B, `_CRS` from the register (0 when bit 7 is set) and `_SRS` writing it.
  - Set-up: LNKA, LNKB and LNKD disabled; LNKC on 11; LNKB named by two entries.
  - Results: LNKA gets 10 (11 already has LNKC), LNKB gets 5, LNKD gets 11; LNKC stays on 11. Signalling is level and active high, from the descriptor.
  - Exactly three configuration writes, one per link set. A second `routes` gives the same routes with no writes.
- `an_unset_link_without_prs_is_an_error_not_line_0`.
- `the_srs_template_is_in_the_prs_descriptors_form`:
  - legacy with and without flags;
  - extended after an I/O descriptor, its resource source dropped;
  - a line not offered gives None;
  - what's made parses back as asked.
- The existing q35, virt and bridge tests are unchanged and pass: q35's GSI links have a fixed `_CRS`, so nothing is set there.

## What is still missing

- **TheTaaJ's power service can't run such firmware yet.** Its AML host (`devices/src/acpi_ec.rs`, `Board`) serves only the embedded controller's space. A link whose `_CRS`/`_SRS` reads or writes the chipset's PIRQ registers (PCI configuration space, as QEMU's `pc` board and most real chipsets do) fails at the `_CRS`, and that root's routes fail as before. A service can read only its own device's configuration (`taaj::device::config_read`); there's no write. Serving it needs a kernel call or device operation to read and write the ISA/LPC bridge's configuration (an ABI change, announced to TheJat-WSL first) and power's grant in `power.service` (TheJat-WSL's). Then `Board` gets PCI configuration (and SystemIO, for boards whose links use ports). This part is written in aml and tested; it takes effect once that path exists.
- **The SCI's line** isn't penalised. Linux adds the FADT's SCI_INT; power has the FADT, and could pass it once there's an API for it.
- **One failed link still fails its whole root** (unchanged): Linux skips only that entry, and the device falls back to its pin's legacy line.

## The goals

- **Microkernel:** the firmware's routing is worked out in a service (power, through aml), not the kernel. The kernel applies the answer.
- **Real PCs (M-milestones' part B):** boards that leave links to the OS get routes, once power can reach their registers.

## Testing note

Tonight, nothing here boots on its own path (power's host refuses the registers, and q35's links are fixed), but these boots run aml: `prt64-test` (K14's routing, all four boots), `power64-test`, `boot64-test`, `smp64-test` and `aarch64-test` (virt's `_PRT`). Host: `cd aml && cargo test` (22) and `cd devices && cargo test` (94), both passed on 2026-12-18.
