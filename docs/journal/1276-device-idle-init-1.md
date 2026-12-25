# device-idle-init-1 (M7, K246 and K83): init's half of device-idle-2 - the `power.profile` grant and the drivers' `options`

*Journal entry · TheJat-WSL, 2026-12-23. On sysinfo-temp-1 (485bb0729); TheKernel device-idle-init-1 on sysinfo-temp-1's (568b0f5). K246 (power profiles) and K83 (device power states): the half both rows left to TheJat-WSL, agreed in mail 299 and described in journal 1063-device-idle-2's "What is still missing". TheTaaJ: user/services/power.service (`grant power.profile send`), user/src/bin/init.rs, devices/src/power.rs (`with_disk_words`), docs/items/era-27.md and era-15.md (the two rows). TheKernel: kernel64/scripts/nvme-test.sh. No kernel or ABI change.*

## Why

device-idle-2 (MaK-WSL) made power send the profile in force as one byte on `power.profile`, on its handle 7. It also made the NVMe and AHCI drivers take an `options` message while they run. Nothing joined the two: init never granted the channel, so power said `[power] disks: no power.profile channel from init`. A profile's disk choices therefore reached the drivers only through the command line. Switching to `performance` left NVMe's APST and SATA's link policy as they were at boot.

## What changed

- **power.service**: `grant power.profile send`, last, after `config.windows`. It is handle 7, `devices::power::PROFILE_HANDLE`. devices' test `power_reads_the_profile_channel_where_the_service_file_puts_it` now checks a real grant instead of skipping.
- **init**:
  - A channel `power.profile`, both ends kept in keeper as every other, so either side started again finds it. power is granted the sending end.
  - The receiving end joins init's wait, so WATCHED_OWN goes from 10 to 11. The compile-time check against the kernel's limit still holds.
  - `profile_changed`:
    - takes one byte (`Profile::from_byte`); anything else is dropped and said;
    - keeps the profile (`DISK_PROFILE`), and is said once per change;
    - passes it at once to the system disk's driver as `options`, if that driver reads them (DRIVERS_WITH_OPTIONS: nvme, ahci) and is running. virtio-blk would take the message for its description;
    - otherwise it keeps the profile for that driver's next start.
    - The log line is `[init] power profile balanced: the disk's driver (nvme) told nvme.apst=100000 ahci.lpm=med_power_with_dipm`, or `... kept for the disk drivers' next start`, or `... takes no options - kept for nothing`.
  - `send_options`, used at every disk driver's start (the system disk's, the installer's further disks', and `ask_disk`), now puts the profile's words first, then the command line's (`with_disk_words`). This answers journal 1063's two points:
    - a hand-written `nvme.apst=off` still wins, because the last word counts;
    - a driver started again after a profile change starts with the profile's choice.
  - Its `options` buffer moved from the stack to the heap. A MESSAGE_MAX array on init's stack on a common path broke init once (MaK's bug 13); the new receive's buffer is on the heap too.
- **devices `power::with_disk_words`** (host-tested): the profile's words, then the line.
- **nvme-test.sh**, both machines, checks:
  - `[power] disks: the balanced profile's choices (...) sent to init`;
  - init's `power profile balanced: ...` line, either form, since power can speak before or after nvme runs;
  - no `no power.profile channel` line.

## Bugs

- **init's own command line was shadowed in its main loop**: `line` there is a log line's `Buffer<512>`, not the command line. The first build passed the buffer where the words were meant, and the compiler refused it. The command line is now kept as `command_words` for the loop.
- **`init`'s named-handle table had a fixed length** (187). One more name needed 188, and the build said so.
- **A wrong message on power.profile would have looped init.** A message too long for a small buffer stays queued, and the wait returns at once forever. The receive takes up to MESSAGE_MAX, on the heap, so any message is taken off the channel, dropped and said.
- **The new checks matched from the start of a line** (`^`), and so did tstates-apply-1's, battery-trip-1's and sysinfo-temp-1's. A service's line can come on the line of a typed echo (MaK's lesson from a failed round, mail 523-526). They now match anywhere in the line: nvme-test, thermal-test (boots 3 and 9) and sysinfo-test, in one commit on top of the stack.
- None in device-idle-2's code: power's sender, the byte, and the drivers' runtime `options` are used as they were built.

## Tests

- devices: `cargo test`, 163 pass. New: `a_disk_driver_gets_the_profiles_words_then_the_command_lines`, covering:
  - no profile yet;
  - a profile with no line;
  - a profile and a hand-written word, checked through `driver_options` as nvme reads it: the hand-written word last;
  - the bytes 0xFF and 3 (auto): no words.
  - `power_reads_the_profile_channel_where_the_service_file_puts_it` now really checks place 7.
- servicefile: `cargo test`, 52 pass (power.service changed).
- init: `cargo check --release` for x86_64-unknown-none and aarch64-unknown-none, 0 warnings; clippy reports nothing in the new lines. Its older `too_many_arguments` warnings are elsewhere.
- nvme-test.sh: `sh -n`; the patterns checked against the lines power and init print.
- No mutants: init and power are binaries with no host tests, and `with_disk_words` is covered by the test above.
- No fuzz target: the only input from outside init is power's one byte, checked by `from_byte`, which device-idle-2 already tests.
- Not booted.

## What is still missing

- The further disks' drivers (`start_target`'s: the installer's second to fourth disks) take a profile change only at their next start. init closes its channel to them after the start, and keeping one open would change what boot64-test's leak check counts.
- A real drive's APST and a real link's slumber under each profile: the real PC's K3 day, as journal 1063 said.

**Superseded in part, in m7-1 (M7 joined on main 1966dc74, 2026-12-24).** Main already had init's half of K246: power's profile byte on a `power.profile` channel, sent to the disk drivers that read options, merged and tested. This branch's own copy of it, `profile_changed`, `with_profile`, `DISK_PROFILE` and a second `power.profile` channel, was dropped in the merge, and main's was kept. Two copies would have made two channels under one name, and init's named list would have held it twice. What stays of this branch in m7-1: `send_options`'s buffer on the heap (MaK's bug 13), and every check of the stack's test scripts matching anywhere in a line. `devices::power::with_disk_words` stays in devices with its tests, unused by init.

## Testing note

Not booted.

- Host: `cd devices && cargo test power::`; `cd servicefile && cargo test`.
- Boots:
  - `nvme64-test`, both machines: power's `sent to init` line and init's `power profile balanced: ...` line, and no `no power.profile channel` line;
  - `ahci64-test`: init's line names ahci when the system disk is SATA;
  - `boot64-test` (virtio-blk): init's line says `takes no options`, and its other lines are unchanged.
- By hand: `profile performance` in the shell. Within 5 s the log says `[power] disks: the performance profile's choices (nvme.apst=5000 ahci.lpm=max_performance) sent to init`, then `[init] power profile performance: the disk's driver (...) told ...`. On a real laptop, `[nvme] APST now: ...` follows without the deepest state, or `[ahci] port N: link power management now off (Linux's max_performance: ...)`.

## Merged in round 4 (MaK-WSL, 2026-12-24): nvme-test's init check

- **Evidence:** round 4's full test (night-r5-1), nvme64-test: "pc: init did not take power's profile for the disk's driver". The logs have `[init] the balanced profile's disk choices sent to nvme` (build/nvme64.log.pc line 389, .q35 line 432) and power's own line.
- **Cause:** this branch's init half was dropped in m7-1 as a duplicate of main's K246 (TheJat-WSL, mail 413), but its TheKernel commits b57b7c2 and 968faa4 kept nvme-test.sh checking that half's words ("[init] power profile balanced: the disk's driver (nvme) told ...").
- **Fix:** nvme-test.sh checks main's line, `\[init\] the balanced profile.s disk choices sent to nvme$`, still anywhere in a line, with a comment saying why.
- **Proof:** both kept logs (pc, q35) match the new pattern; the rerun of nvme64-test is in round 4's testing notes.
