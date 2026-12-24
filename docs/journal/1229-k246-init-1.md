# k246-init-1 (K246, K83): a power profile's disk choices reach the system disk's driver - init's half

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1. TheTaaJ: `user/src/bin/init.rs` (the `power.profile` pair, `profile_line`, the main loop's profile arm, WATCHED_OWN), `user/services/power.service` (`grant power.profile send`), `devices/src/power.rs` (the place test now required).*

## Why

device-idle-2 (entry 1063) gave each power profile its disk choices as the drivers' own option words (`nvme.apst=`, `ahci.lpm=`). It made `power` send the profile, one byte, on `power.profile` handle 7, and made nvme and ahci take an `options` message at run time. The half between was left to init (agreed in mail 299, never built): grant the channel, and turn the byte into the drivers' options. Until now power said at every boot "no power.profile channel from init", and `profile saver` reached the CPU and the screen but not the disks. The M7/M8 audit of today names it as K246's and K83's remaining piece.

## Design

- **The channel.** init makes the pair `power.profile` and keeps the receiving end; power.service grants the sending end last, after `config.windows`, so it is handle 7 (`devices::power::PROFILE_HANDLE`). The devices test now requires the grant there, where before it allowed it to be missing.
- **A profile byte** (exactly one byte; anything else dropped, as `Profile::from_byte` says) becomes `"{profile's disk_options} {command line}"`. The command line's own words come last and so still win: a hand-written `nvme.apst=off` holds under any profile, as entry 1063 asked.
- **It goes to the system disk's driver** through `send_options`, only if that driver reads options (`DRIVERS_WITH_OPTIONS`: nvme, ahci; virtio's blk would take it for its description). It is said once per change: "[init] the NAME profile's disk choices sent to DRIVER".
- **The same words go to a driver started again** (`profile_line`, read by `launch`), so a restarted nvme keeps the profile.
- One handle more in init's wait (WATCHED_OWN 11; the build-time assert still holds).

## Bugs

None found. Two compile errors on the way (the named list's length; the main loop's own `line`, a buffer, shadowing the command line), fixed before anything ran.

## Tests

- Host: `cargo check --release` of init and power, x86-64 and AArch64, no warnings. `devices` 157 tests pass, among them `power_reads_the_profile_channel_where_the_service_file_puts_it`, now required. `servicefile` 54+5 pass.
- **To run:** `make nvme64-test` and `make ahci64-test`. QEMU's NVMe has no APST and its AHCI no partial or slumber, so the drivers stay silent. Expect power's "no power.profile channel" line gone, and init's line for the balanced profile at the start. Also `make power64-test` and `make boot64-test`.

## Not done

- **Second and further disks** (the installer's targets, `start_target`): init closes their description channels after the start, so they keep the command line's choices. Keeping those channels open is a change to their lifetime, which intremap64-test watches (entry note in `start_target`).
- A boot test typing `profile performance` and looking for init's line: QEMU's drivers change nothing, so the line is all there is to see.
- Real hardware (APST, link power) remains the real PC's K3 day.

## The goals

Battery life on laptops: `profile saver` now reaches the system disk. The microkernel's lines hold: the drivers know only option words, power knows profiles, and init holds the channels.

## Testing note

Start: `make run64 RUN_DISK_BUS=nvme` (an NVMe system disk).

| Type | You should see |
|---|---|
| `profile performance` | within 5 s `[init] the performance profile's disk choices sent to nvme` |
| `profile saver` | `[init] the saver profile's disk choices sent to nvme` |

Automated: `make nvme64-test` (boots with the channel; no line of it changes).
