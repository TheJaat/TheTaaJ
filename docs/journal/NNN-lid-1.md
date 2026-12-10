# The lid switch (lid-1: K17's rest)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `gpe-1`. battery-1 did K17's battery; this is its lid. `power` finds the lid (an ACPI device, PNP0C0D) and reads `_LID` after every SCI and every 2 s. It acts on a close as a setting says, which the shell's `lid` shows and sets: nothing, suspend, hibernate or switch off. The default is suspend where the machine can, else nothing, and never switching off: that loses unsaved work (the coordinator's decision, 2026-12-10). Developed and host-tested by day; its boot test is tonight's.*

## The design

- **`devices::acpi_lid`** (host-tested):
  - `lids` finds the PNP0C0D devices;
  - `open` reads `_LID` (0 is closed);
  - `Watch::step` turns readings into changes. Only a change acts, and the first reading only sets the state, so a machine started with its lid closed (docked, with an outside screen) is left alone;
  - `Action` is the setting, with `DEFAULT = Suspend`.
- **When the lid is read:** a real lid's firmware sends a Notify from a GPE's `_Lxx` or the EC's `_Qxx`, which gpe-1 now runs by the SCI. So `power` reads every lid at the end of each SCI (`on_sci`), and also every 2 s in its look, the fallback.
- **What a close does today:**
  - **nothing:** it is said;
  - **suspend** (the default): there is no S3 or s2idle yet (K18), so nothing is done, and the log and `lid` say so. Once K18 exists, this does it where the machine can and stays "nothing" where it cannot;
  - **hibernate:** not reachable from `power` yet (see "What is still missing"), so nothing is done, and said;
  - **off:** `power` sends init the button, so init stops the services in order, then S5. This is the path the button and thermal-1's critical trip take.
- **The setting: `lid [nothing|suspend|hibernate|off]` in the shell.**
  - It goes on the channel `poweroff` uses (`init.power`); init passes it to `power` and the answer back. The setting is `power`'s, kept while it runs.
  - Service files take no program arguments (`servicefile` is TheJat-WSL's), so the setting is not in `power.service`.
  - It is not kept across a restart. That needs a settings file `power` can read, and `power` starts before the file service.

## What changed

- `devices/src/acpi_lid.rs` (new), `devices/src/lib.rs`, `devices/testdata/ssdt-lid-closing.aml`, and the testdata README.
- `tools/fake-ssdt.py`: `--lid-closes-after N`, a lid whose `_LID` method reads 1 for N calls and 0 after (`Increment`, `LGreater`, `If`), since QEMU has no lid to close.
- `user/src/bin/power.rs`: the lids, `look_at_lids`, `lid_setting`, the `lid` request, and a message buffer of 32 bytes (was 8).
- `user/src/bin/init.rs`: `lid` passed to `power`, and its answer passed back.
- `user/src/bin/shell.rs`: `lid`, and its help line.
- TheKernel's `scripts/thermal-test.sh`: boot 6.

## How I checked it (by day: no boots)

- **Host tests:** `devices` 34 passed, including `acpi_lid`'s 3:
  - the fake lid is found and read through the interpreter, its close is acted on once, and later closed readings do nothing more;
  - started closed it is left alone, an unreadable reading changes nothing, and opening is seen;
  - the settings and the default, including a check that the default is not switching off.
- **Builds:** the x86_64 ISO and AArch64's programs build with no warnings.

## Boot tests: for the night

1. **`make thermal64-test`**: boots 1-5 (gpe-1's list), and **boot 6**: a lid open for 30 readings (about a minute), closed after. Checks:
   - `[power] lid \_SB_.LID0: open; on close: suspend - this machine cannot suspend yet (K18): nothing is done`;
   - the shell's `lid` shows the same;
   - `lid off` answers `on close: off - the machine is switched off, through init`;
   - the close is said and switches the machine off (S5).
2. **`make power64-test`** and **`make boot64-test`**: init's power channel and power's request loop changed.

## Bugs

None found by day; the boot test is tonight's.

## Testing note

`thermal64-test` gains boot 6, about 70 s: the lid closes after about a minute, so `lid off` can be typed before it does.

## What is still missing

- **Suspend (K18).** When S3 or s2idle exists, `Action::Suspend` calls it where the machine supports it (`_S3` in the DSDT, or s2idle). The default is already right for that.
- **Hibernate from the lid.** `hibernate image` is a program that runs with the file service and the disk. `power`, a service, cannot start it, and init has no "run this program" request for it. Next step: a request on `init.services` that runs `hibernate image`, which init owns.
- **An outside screen.** Linux ignores a close while an external display is the only screen in use, and so should TheTaaJ. Knowing that is not easy today: the display service does not tell internal from external outputs (no EDID or connector type is read), and `power` cannot ask it. A follow-up, once the display knows its connectors.
- **The setting is not kept** across a restart of `power` or the machine: see "The setting" above.
- **Notify is not routed:** `power` reads the lids after every SCI rather than when the firmware notifies the lid. That works, at the cost of one `_LID` evaluation per SCI.
