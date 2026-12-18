# device-idle-1 (K83/K246): the disks' idle choices by power profile - NVMe's longest wake and SATA's link policy, as the drivers' own option words

## Why

K246's profiles carried `device_idle_seconds` (30/120/600 s), and nothing read it: NVMe's APST was always given Linux's 100 ms limit (`nvme-apst-1`, entry 701) and SATA's link power management was always Linux's `med_power_with_dipm` (`ahci-alpm-1`, entry 702), whatever the profile. The saver should let the disks sleep deeper; the performance profile should keep them quick to answer.

`device_idle_seconds` itself does not fit these two: APST and link power management pick their own idle times, in milliseconds, from the drive's latencies (APST: (entry + exit) / 20, entry 701). What a profile can choose is **how deep**: the longest wake an idle state may take (Linux's `nvme_core.default_ps_max_latency_us`) and the link's policy (Linux's `link_power_management_policy`). So each profile now says those two, and `device_idle_seconds` stays for the idle states with a timer of their own (a disk's standby, a network card's power save, USB's selective suspend) - none has one yet.

## What changed

- **`devices::power`:** each `Profile` has `disk_wake_us` and `disk_link`, and `disk_options()` writes them as the drivers' own option words:
  - saver: `nvme.apst=250000 ahci.lpm=min_power` (a deepest state that wakes slower than 100 ms allowed; the link to slumber first);
  - balanced: `nvme.apst=100000 ahci.lpm=med_power_with_dipm` - exactly what the drivers did before (Linux's defaults), so a machine that never chose a profile changes nothing;
  - performance: `nvme.apst=5000 ahci.lpm=max_performance` (only the quick idle states, such as a typical SSD's PS3 and not its PS4; the link never sleeps).
  - `profile auto` keeps balanced's entry, as before.
- **`nvme`:** `nvme.apst=<microseconds>` is now the longest wake allowed (`ApstOption::Latency`, `apst_latency`), as Linux's `default_ps_max_latency_us`; `0` is `off`, as in Linux. Digits only: `+5`, `5ms`, an empty value or a number past u32 is unknown, said and ignored (u32's parse would take a leading `+`). A number leaves the quirk list as the default does: a NoApst drive stays off, only `force` passes it. The driver gives the table for that limit, and "no idle state wakes within ..." says the limit it used (`nvme::Wake`: "100 ms" as before, or microseconds when not whole). The reset path already re-gives the table with the latency it was first given.
- **`ahci`:** `ahci.lpm=` takes Linux's three names: `max_performance` (= `off`), `med_power_with_dipm` (= the default), and the new `min_power`: the same plan with `slumber_first` - PxCMD.ASP set with ALPE in one write, so an idle link goes to slumber rather than partial (deeper, slower to wake). Only with HIPM (ASP means nothing without ALPE) and slumber allowed by the HBA (AHCI 1.3.1 3.3.7: ASP chooses slumber over partial); a quirk still wins, only `force` passes it. Otherwise ASP is left as the firmware set it, as before. A link error's fallback (`link_awake`) already clears ASP with ALPE. The driver's start line names the policy it came to (`min_power` or `med_power_with_dipm`).
- No ABI, IDL, kernel, init or service-file change; no test script's matched line changed (ahci-test's "no partial or slumber state" and nvme-test's "not offered" and Lenovo lines are untouched).

## Bugs

None found in the old code. In my own review:
- My first `enable_lpm` cleared PxCMD.ASP for the default policy too. That would have changed every SATA disk's behaviour where the firmware had set ASP - against "balanced changes nothing", and against what ahci-alpm-1 chose ("ASP left as it is, as Linux's medium policy does"). Fixed before committing: ASP is only set for `min_power`, never cleared there; the existing test `lpm_is_set_up_in_linux_order` still checks ASP stays clear on the simulated HBA.
- A comment claimed 250 ms covers "every idle state of the SSDs Linux lists" - not something I could check; reworded to what the number is for.

## Tests

- `ahci` crate: 56 pass (2 new). `the_profiles_policies_by_linux_names`: the three names read, the last word counting; min_power gives `slumber_first` with HIPM and slumber, not with partial only, not without HIPM; a quirk still wins. `min_power_sets_aggressive_slumber_with_alpe`: ALPE and ASP set on the simulated HBA, and a link error clears both.
- `nvme` crate: 35 pass (1 new). `the_longest_wake_is_an_option`: numbers, 0 as off, the last word, five bad values unknown, `apst_latency`, quirks as the default; the laptop-like states give a table without PS4 at 5 ms and with it at 250 ms; `Wake`'s two forms.
- `devices`: 98 pass (1 new): each profile's words exactly, balanced = the drivers' default, the saver allowing the longest wake, auto = balanced.
- Mutations, each seen failing then restored: `slumber_first` always false (2 ahci tests fail); `nvme.apst=0` read as a latency of 0 instead of off (the nvme test fails).
- Builds: clippy release of `nvme`, `ahci`, `power`, `shell` for x86_64 - the same warning counts as main (19, 20, 21, 29), none new; `cargo check --release --target aarch64-unknown-none` of nvme, ahci, power: no errors.
- Not booted (night tests are TheJat-WSL's).

## What is still missing

- **Handing a profile's choice to a running driver.** Today the words work from the kernel's command line (`nvme.apst=5000 ahci.lpm=min_power`, forwarded by init at the driver's start as before). For `profile saver` to reach the disks at once, something must tell the running drivers; neither `power` nor the shell holds a channel to them (init starts them and keeps their channels), and the drivers have no system handle to read the kernel's profile (ENERGY_INFO) - nor should a disk driver get one. The least new surface I see: **init forwards an `options <words>` message to the disk drivers when the profile changes** - the same message and parser the drivers read at start (`devices::options_words`), with `disk_options()`'s words. The drivers would then read options messages at any time (not only before the description), re-plan (APST: a new SET FEATURES; SATA: `enable_lpm` again, or `link_awake` for max_performance). Who tells init the profile changed is the open part - `power` (which already applies `profile auto`'s source changes) asking init on a channel init gives it. That is init's and the IDL's side - TheJat-WSL's - so it is a proposal, not built.
- `device_idle_seconds`: still read by nobody; it waits for a device with an idle timer (a hard disk's standby, ATA's STANDBY timer; USB's selective suspend - K83's `usb.power` has its own).
- A real drive's APST and a real SATA link's slumber have never run here (QEMU offers neither); the real PC's K3 day.

## The goals

Battery life on laptops (K246's saver really saving at the disks), with no change for anyone who never picks a profile; Linux's names and numbers kept, so what a Linux user knows works here.

## Testing note

- No boot shows the new paths: QEMU's NVMe has no APST and its AHCI no partial or slumber, so `nvme64-test` and `ahci64-test` (and their AArch64 runs) should pass unchanged - their matched lines ("APST: not offered by the controller (1 power state(s))", "link power management: the controller has no partial or slumber state") are untouched.
- By hand, on a real PC with an NVMe SSD and a SATA disk: boot with `nvme.apst=5000 ahci.lpm=min_power` on the command line; the log shows `[nvme] APST: ...` without the deepest state, and `[ahci] port N: link power management on (Linux's min_power): ...`. With `nvme.apst=+5`: "is not known (off, force, or the longest wake in microseconds) - ignored".
