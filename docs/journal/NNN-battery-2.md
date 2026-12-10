# The shell's `battery`: the BATTERY request on power's protocol (battery-2: K17)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `devpower-2`. battery-1 read the batteries; this branch shows them to the user. TheJat-WSL agreed (mailbox 15, answering my 45) that I add the request to the power protocol the usual way. Developed and host-tested by day; the boot test is tonight's.*

## Why

battery-1's `power` read the batteries every 2 s, but only its log showed them. A laptop's user asks "how much is left?".

## The design

- **The protocol (`idl/power.idl`, version 2):**
  - `request Battery 6`, from init to power;
  - `request Batteries 7`, power's answer. It is written as a request so that it has an op byte and init can tell it apart from the unasked Button, Hibernate and Woke. Its fields: `source`, `count`, `percent`, `state`, `rate_mw`, `minutes`.
  - lid-1's Hibernate (4) and suspend-1's Woke (5) are written down there too, now that they exist.
  - `make idl` appended the layouts to `idl/abi.lock`, and `make idl-check` passes.
  - `init_power.idl` now lists the texts init passes on to power: `lid`, `suspend`, `battery`.
- **`devices::acpi_battery::summary` (host-tested)** treats all the batteries as one:
  - percent of the sum of the remaining charge over the sum of the full charges;
  - the state bits of any battery;
  - the summed rate;
  - minutes to empty when discharging, or to full when charging. Not known when there is no rate, or when the battery is full.
- **Who does what:**
  - `power` answers Battery from the last reading;
  - init passes the shell's `battery` on as BATTERY, and passes Batteries back as it is;
  - the shell's new `battery` command prints, for example: `battery: 66%, discharging at 10000 mW, 3:00 left; on battery`. On a machine without a battery it prints `battery: none in this machine; ...`.

## What changed

- `idl/power.idl`, `idl/init_power.idl`, `idl/abi.lock`, and the generated `protocols/src`, `protocols/include` and `docs/protocols`. protocols' test checks the new op bytes against abi's, and Batteries' bytes.
- `devices/src/acpi_battery.rs`: `Summary`, `summary`, and a test.
- `user/src/bin/power.rs`, `init.rs`, `shell.rs` (`battery`, and its line in the help).
- TheKernel:
  - `abi::power::{BATTERY, BATTERIES, ASK_BATTERY}`;
  - `thermal-test.sh`'s boot 3 types `battery`.

## How I checked it

- Host tests: protocols 41, devices 42 and abi 62 pass, as does the whole `make kernel64-test` (79 test runs, all ok).
- `make idl-check` passes, and `make iso64` builds.

## Bugs

1. **The power protocol's test had not built since thermal-1.** `protocols/src/tests_nic_power.rs` builds `abi::PowerInfo` literally and checks that the IDL's Description writes the same bytes. thermal-1, ec-1 and gpe-1 each grew PowerInfo without updating either, and the fileserver's error (mailbox 63) hid this one in `make kernel64-test`. I found it while adding this request. *Fix:* the power protocol is version 2, whose Description is PowerInfo as it is on each branch. It is on thermal-1 (its journal's bug 6), ec-1 and gpe-1, and merged forward through the stack. *Proof:* `make kernel64-test` passes on this branch.

## Testing note

**Boot tests: for the night:** `make thermal64-test`. Boot 3, with a fake battery at 30000 of 45000 mWh discharging at 10000 mW and its adapter out, now types `battery` and checks `battery: 66%, discharging at 10000 mW, 3:00 left; on battery`.
