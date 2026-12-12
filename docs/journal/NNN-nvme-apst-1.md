# NVMe disks go to their idle power states by themselves (nvme-apst-1: K83's first device, APST)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `ahci-ports-3`. TheKernel: branch `nvme-apst-1` (nvme-test's APST line), on ahci-ports-3's kernel.*

## Why

K83 is "devices put to sleep when idle". On a laptop, the NVMe SSD is one of the larger idle draws: a typical one takes 3-6 W in its working states, and about 5 mW in its deepest idle state. Until now TheTaaJ never told it to go there, so it stayed in PS0 for as long as the machine was on.

NVMe has a feature for this, APST (autonomous power state transition). The driver gives the controller a table once, and the controller then moves itself between states with no driver work and no wake-ups. It suits a microkernel well: the policy stays in the driver, and nothing runs while the disk is idle. power-2's journal had already named "NVMe's APST" as one of the device idle states to come.

## What changed

- **`nvme` crate:**
  - `identify_controller` now reads the controller's power states as well: NPSS (byte 263, one less than how many), APSTA (byte 265 bit 0: APST offered), and the 32-byte descriptors from byte 2048 (max power, non-operational flag, entry latency, exit latency). They go in `Controller::power_states`, `power_state_count` and `apst`.
  - `apst_table(states, latency_max_us)` builds the table. For every state, the target is the shallowest non-operational state deeper than it whose exit latency is within the limit, and the idle time before going there is (entry + exit latency) / 20 in ms, rounded up. That keeps the time spent switching under 5% of the time idle, which is Linux's rule. The limit is `APST_LATENCY_MAX_US` = 100 ms, Linux's default (`nvme_core.default_ps_max_latency_us`). It returns None when no state is both deep and quick enough.
  - `Disk::enable_apst(latency)` gives that table with SET FEATURES, feature 0x0C (`admin::FEATURE_APST`), with APSTE set. It returns Ok(None) when the controller doesn't offer APST or the table is empty.
  - A reset puts every feature back to its default, so `reset_failing` gives the table again after one when APST was on. If the controller refuses it then, APST stays off and the disk keeps working.
  - `ApstWords` writes the table for the log, e.g. `PS0-PS2 to PS3 after 71 ms; PS3 to PS4 after 500 ms`.
- **`nvme` driver:** right after the start line it switches APST on and says one of:
  - `[nvme] APST: <the table>`
  - `[nvme] APST: no idle state wakes within 100 ms: not used`
  - `[nvme] APST: not offered by the controller (N power state(s))` (QEMU's case)
  - `[nvme] APST: <why> - the disk works without`
- **An off switch and the known-bad drives** (step 2, asked by the coordinator: APST has never run on a real drive here, and Linux keeps a quirk list for drives that hang with it):
  - **`nvme.apst=off`** on the kernel's command line turns APST off, like Linux's `nvme_core.default_ps_max_latency_us=0`. **`nvme.apst=force`** turns it on despite a quirk, like `nvme_core.force_apst=1`. If the word appears twice, the last one counts. An unknown value is logged and ignored. (`nvme::apst_option`.)
  - **The command line reaches the driver** like this:
    - init sends the disk driver its words, the ones that begin with its name and a dot, as one message `options nvme.apst=off ...` ahead of the description (`devices::driver_options`). It does this at every start, and also for the installer's extra NVMe disks (`start_target`).
    - Only drivers listed in init's `DRIVERS_WITH_OPTIONS` (just `nvme` for now) get it, because any other driver would read it as its description.
    - The driver reads messages until the description arrives (`devices::options_words`).
  - **`nvme::APST_QUIRKS`** lists 13 drives. These are every APST quirk in Linux's `drivers/nvme/host/pci.c` (`nvme_id_table`, keyed by PCI IDs) and `core.c` (`core_quirks`, keyed by vendor and model), as of torvalds/linux 15e8f9651c20 (2026-12-10), with each entry's source in a comment:
    - **Without the deepest state** (`NO_DEEPEST_PS`): Intel 600P/P3100, the two generic Silicon Motion IDs, Sandisk SN550, ADATA SX8200PNP, Kingston SKC2000 and A2000, ZHITAI TiPro5000 and TiPro7000, Solidigm P44 Pro, and the Samsung Portable SSD X5 (matched by model, because it shares the 970 Evo Plus's PCI IDs).
    - **No APST at all** (`NO_APST`): Toshiba THNSF5256GPUK (Ubuntu bug 1678184) and Kioxia CD6-V / HPE PE8030.
  - **Not included: Linux's quirks that also match the machine** through DMI (Samsung 144d:a802 on the Dell XPS 15 9550 and Precision 5510, 144d:a804 on two ASUS boards, any drive on a Lenovo N60z). TheTaaJ doesn't read SMBIOS yet; `nvme.apst=off` covers those machines.
  - **The decision** comes from `nvme::apst_plan` (the switch, then the quirk). `apst_table(.., no_deepest)` never targets the last state, and a reset gives back the same table.
  - **The log says which applied:**
    - `[nvme] APST: off (nvme.apst=off on the command line)`
    - `[nvme] APST: off - the <drive> is known to fail with it (Linux's quirk list); nvme.apst=force turns it on`
    - `[nvme] APST: the deepest power state left out - the <drive> drops off the bus from it (Linux's quirk list)`
    - `[nvme] APST: forced on (nvme.apst=force), though the <drive> is known to fail with it`
- **`nvme-test.sh` (TheKernel):** checks the "not offered ... (1 power state(s))" line on both machines. QEMU's controller has one power state and no APSTA, so the line also proves that nothing was asked of it.

## How I checked it

- **`nvme` crate tests (32, 7 new):**
  - `the_apst_table_goes_to_the_shallowest_idle_state_quick_enough`: a Samsung 970-like set of states (PS0-PS2 working, PS3 at 0.21 ms in and 1.2 ms out, PS4 at 2 ms in and 8 ms out). It checks the table at 100 ms (PS0-PS2 go to PS3 after 71 ms, PS3 to PS4 after 500 ms) and at 5 ms (PS4 left out). It also checks the cases with no table: nothing quick enough, no idle state, no states. Last, the 24-bit cap on the idle time.
  - `apst_is_read_from_identify_and_given_to_the_controller`: the simulated controller's IDENTIFY carries the states and APSTA. The driver reads them back exactly, the table the controller receives is the one returned, I/O works after it, and a reset gives the table again.
  - `without_apst_nothing_is_asked`: QEMU's case (one state, no APSTA), and states without APSTA. In both, no SET FEATURES for APST is sent.
  - `the_deepest_state_can_be_left_out`; `known_drives_are_found_by_pci_ids_or_by_model`: a drive matched by PCI IDs, one by model with its space padding, the X5 told apart from the 970 Evo Plus that shares its IDs, QEMU's drive matching nothing, and no key listed twice.
  - `the_switch_and_the_quirks_decide_together`: every combination of option and quirk.
  - `a_quirked_drive_is_given_the_table_without_its_deepest_state`: the X5 through a simulated IDENTIFY, and again after a reset.
- `devices` test `a_driver_gets_only_its_own_words_from_the_command_line` (53 pass).
- `cargo check --release --bin nvme --bin init`.
- **Boot tests: for the night** (`nvme64-test`, which now has the APST line).

## Bugs

None found in this step.

## What is still missing

- **Real hardware:** QEMU's NVMe has no power states, so only the "not offered" path runs in a boot. The table path is host-tested only, until a laptop SSD runs it.
- **A boot check of the switch:** `nvme64-test` boots through BIOS with no command line, so `nvme.apst=off` is host-tested only. `uefi-menu-test`'s way of giving a command line could carry it in a later step.
- **SMBIOS:** Linux's machine-matched quirks need the DMI names.
- **A setting:** the latency limit is fixed at 100 ms. power-2's profiles have `device_idle_seconds`; a later step can scale the limit by profile (saver: deeper states; performance: APST off), told to the driver by `power`.
- **Non-operational states and I/O:** while a controller is in a non-operational state, a command wakes it, so nothing is needed in the driver. Some old SSDs are known to fail at deep states (Linux keeps a quirks list). TheTaaJ has none yet: the next step, if one shows up.
- **The other devices of K83:** AHCI's link power management (ALPM, slumber), USB's selective suspend, and e1000's power save. Each takes its own small step.

## Testing note

If `nvme64-test` fails only on the APST line, look at the driver's log: if it shows a table or "refused" under QEMU, either QEMU started offering APSTA (a newer QEMU) or IDENTIFY's bytes 263/265 were read wrong. If the disk check fails right after the start, the SET FEATURES for APST was sent and the controller was left in a bad state: QEMU should answer "invalid field" to an unknown feature, so look at `enable_apst`'s APSTA check first.
