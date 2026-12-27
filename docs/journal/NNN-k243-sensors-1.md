# k243-sensors-1 (M7, K243): ACPI fans by `_FPS`'s trip points and `_FIF`'s notification, fans in `sysinfo`, and an SCMI sensor client for ARM

*Journal entry · TheJat-WSL, 2026-12-27. On stack-night-2 (9171fd579); TheKernel on stack-night-2's (08de3a2d). K243 (temperature), the parts that need no hardware. TheTaaJ: devices/src/acpi_thermal.rs, acpi_notify.rs, odd_tables.rs (tests), power.rs (`temperature_line`); devices/testdata/ssdt-fan-levels.aml (new) and README.md; tools/fake-ssdt.py (`--fan-levels`); user/src/bin/power.rs, sysinfo.rs, temp.rs; idl/power.idl (a comment) and what `make idl` writes from it; docs/items/era-27.md (K243's row). TheKernel: abi/src/lib.rs (`thermal::SENSOR_SCMI`); kernel64/src/scmi.rs (new), dtthermal.rs, thermals.rs, lib.rs, main.rs, arch/aarch64/thermal.rs; kernel64/scripts/thermal-test.sh (boot 11), aarch64-test.sh (job `scmi`), dtb-thermal.py (`--scmi`).*

## Before starting (no rework)

- **K243's row read in full** (docs/items/era-27.md). Its last "left" (m7-power-1): "an ARM sensor driver; `_FPS`/`_FIF`; AMD on a real PC". The brief asked to "parse `_FIF`, `_FPS` and `_FST`, and set the level with `_FSL`". **That was already built and merged:** fan-speed-1 (1068) reads `_FIF`/`_FPS`, drives `_FSL` and reads `_FST`; fan-shared-1 (1091) and fan-shared-2 (1093) share fans between zones and keep them across a suspend. m7-power-1's line "`_FPS`/`_FIF` ... not started" is stale. The row's own earlier wording says what was really left: "`_FPS`'s trip field, `_FIF`'s notification". So this lane builds only those, and does not redo the reading.
- **Journals read:** 659 thermal-1, 1065 thermal-notify-1, 1068 fan-speed-1, 1091 fan-shared-1, 1093 fan-shared-2, 1094 devpower-3, NNN-sysinfo-thermal-1, NNN-m7-power-1 (its K243 part: AMD's sensors, the device tree's `thermal-zones` read by `dtthermal`, aarch64-test's `thermal` job).
- **Branches searched** (`git branch -r | grep -i -E 'k243|thermal|fan|scmi|sensor|power'`): m7-power-1, sysinfo-thermal-1, fan-speed-1, fan-shared-1/2 and thermal-notify-1 are all ancestors of stack-night-2. No SCMI or sensor branch exists. k157-cpu-power-1 (K157, built in parallel) is not on the remote yet.
- **K157 is another lane's** (CPU idle, P-states, a cpu-power right and a policy service). This lane leaves the idle loop and the P-state code alone. It only marks the hook where the thermal policy would ask K157's policy to throttle (below).

## Design (reviewed before the code)

### 1. ACPI fans: what fan-speed-1 left

- **`_FPS`'s trip point field.** Each `_FPS` state may name the active level (`_ACx`'s x) it goes with. 0xFFFFFFFF (`NO_TRIP`) means none. fan-speed-1 read the field but mapped levels onto states proportionally. Now:
  - `acpi_thermal::level_of(active, fan, demand)` turns the policy's demand (rank r of the n levels listing the fan, hottest first) back into the level's x.
  - `FanSpeeds::speed_at(demand, level)`: where a state names that level, that state is used. If several name it, the fastest of them. With fine grain control the state's control is a percent (ACPI 6.5 11.3.3), and the speed is that percent, at most 100. A level no state names, or a firmware that leaves every field at NO_TRIP (QEMU's tables, most laptops), falls back to `speed`. So every boot of before behaves exactly as before. A host test checks every demand and level against `speed` for such a table.
  - The result is still a state index (or a percent), so `Demands` still compares the zones' wants: a zone mapped by trip points and another mapped proportionally ask in the same units.
  - power's first line for the fan says the named states only where there are any: `[power] fan \_SB_.FAN1: variable speed (0 RPM, 1200 RPM, 2400 RPM, 4800 RPM); by _FPS's trip points: _AC1 1200 RPM, _AC0 4800 RPM; it notifies a low speed (_FIF)`.
- **`_FIF`'s low speed notification, and a fan's Notify 0x80.**
  - `FanSpeeds::low_speed_notify` keeps `_FIF`'s fourth word.
  - `acpi_notify` sorts a fan's Notify 0x80 (`FAN_STATE_CHANGED`) into `Notices::fans`. The watched fans are the ones power drives. Linux's fan driver reads `_FST` again on the same Notify.
  - power (`fan_notified`) reads `_FST` again and keeps the speed for `sysinfo`. It says, once per change of what it says: `[power] fan \_SB_.FAN1: the firmware says its state changed (Notify 0x80) - level 1, 1150 RPM - slower than its state's 1200 RPM (the firmware's low speed notification, _FIF)`. `acpi_thermal::fan_notice` writes that line, host-tested. It adds "not the level N set" where `_FST`'s control differs from the level power gave.
  - Nothing is set again in answer. A firmware whose `_FSL` notifies (as the boot's does) would loop, and asking again does not help a fan that cannot turn.
- **The fans in `sysinfo`.** sysinfo-thermal-1 left the fans out ("power's business"). The brief asks for fan state and level through the thermal service, so:
  - power's ThermalZones answer carries them after the zones. `encode_thermal(zones, fans)` writes `encode_zones`'s bytes, then, only where power drives a fan, a count (1 to `FANS_TOLD_MAX`, 16) and each fan: its path, a flags byte (driven, on, variable, percent), its level and its RPM.
  - With no fan the bytes are exactly those of before. The IDL's message is unchanged (`zones: bytes`); only its comment says the longer layout. `abi.lock` is unchanged, and `make idl` regenerates only the comment.
  - The longest answer (32 zones and 16 fans, every path 255 bytes) is 12946 bytes, under a message's 16 KiB. A test checks the number.
  - `decode_thermal` refuses: a fan count of 0, a count over 16, a short fan, flags not known, "on" without "driven", a path not UTF-8, a byte left over. `decode_zones` reads past the fans, so its callers are unchanged.
  - `sysinfo` prints a line a fan under the zones: `  fan          \_SB_.FAN1 on, level 1 (1150 RPM)`, `... \_SB_.FAN0 on`, `... off`, `... on, 70 %`, `... as the firmware left it`.
  - `fans_now` runs no AML: it reports what power last did and what `_FST` last said.
- **The hook for K157** (`look_zones`, `Action::Slow`): passive cooling asks the kernel's profile today (THERMAL_SLOW/NORMAL), and the passive formula's cap goes through `apply_cap`. When K157's policy service owns the CPU's speed, the thermal policy asks it there: throttle and let go, one request at each change, with the cap. On ARM the same request goes to SCMI's PERFORMANCE_LIMITS_SET (`kernel64::scmi::limits_set`, below), which the kernel offers but nothing calls yet. Only a comment was added. No K157 file was touched.

### 2. ARM sensors: an SCMI client

- **Where.** In the kernel, beside x86's sensors (thermals.rs, THERMAL_INFO), so that `temp` and `sysinfo` show an ARM board's temperature as they show Intel's and AMD's. The transport rings by SMC/HVC, an EL1 instruction, so a user-space driver would need a new right. The kernel already makes these calls for PSCI.
- **kernel64/src/scmi.rs (new, host-tested, touches no machine):**
  - Message headers, and the shared memory transport (SMT, DEN0056 5.1) behind a `Mailbox` trait: the area's words, `ring`, `pause`. `Channel::call` works as follows:
    - It waits for the channel free (bounded: `POLLS`, 100 ms with the 10 us pause), writes flags 0 (polled), the length, the header (a fresh 10-bit token) and the payload.
    - It marks the channel busy, rings, and waits for free again.
    - It checks the error bit, that the answer's header is the command's, and that the length is at least 8 bytes and within the area. Then it takes the status and the words.
    - Every failure is a value, not a wait: Busy, NoAnswer, Transfer, WrongAnswer, Short, TooLong, Status(n) with SCMI's names.
  - The base protocol: version, the protocols list (paged, four ids to a word; a page of none stops rather than asking forever).
  - The sensor protocol (0x15): attributes, SENSOR_DESCRIPTION_GET page by page. Each page's count and remaining are honoured, and a page of none is refused. Version 2+ descriptors with bit 31 carry six more words of extended attributes. Unit, and the signed 5-bit scale, are read. SENSOR_READING_GET (synchronous) gives the 64-bit value. `millicelsius(value, scale)` is floored like the trips, and None past an i32.
  - The performance protocol (0x13, small): the domains (name, whether limits or level may be set, sustained level and kHz), PERFORMANCE_LEVEL_GET, PERFORMANCE_LIMITS_SET (min over max refused unsent). This is the actuator for K157 on SCMI machines. Only discovery runs at boot.
  - `find(tree)` reads the device tree's SCMI node:
    - `arm,scmi-smc`: `arm,smc-id`, `shmem` pointing at an `arm,scmi-shmem` area of at least 128 bytes, word-aligned. The `protocol@15` node's phandle (what a zone's `thermal-sensors` names) and whether `protocol@13` is there are read too.
    - `arm,scmi` (a mailbox controller: MHU, a driver of its own), `linaro,scmi-optee`, `arm,scmi-virtio` and `arm,scmi-smc-param` are said and not driven.
    - ACPI gives no SCMI channel (ARM ACPI machines use PCC and CPPC), so only the tree is read.
- **arch/aarch64/thermal.rs:**
  - `probe` runs at boot, after the memory manager. It finds the node, maps at most 64 KiB of the area as device memory, and rings by the conduit PSCI uses (Linux's smc transport uses SMCCC's conduit too). It asks the base version and the protocols, says the performance domains (for K157), and describes the sensors.
  - For each device-tree zone whose `thermal-sensors` names the sensor protocol node, the specifier is the sensor id. A temperature sensor is read; another kind, or an id the platform does not describe, is said and left.
  - `start` runs once threads run. It spawns "scmi sensors", which reads each such zone once a second. The first zone's reading goes into THERMAL_INFO (`thermals::board_reading`). A call is a firmware call and a wait: never at a tick, never with interrupts off.
  - A platform that stops answering costs a call's whole 100 ms. Then the round stops and the next is 10 s later. Each zone's first reading, and each failure, is said once.
- **dtthermal:** `Zone::sensor_phandle`, and `limit_millicelsius` (the lowest hot or critical trip). kernel_main's zone line says "read through SCMI (sensor N, name)" where it is. Elsewhere it still says "no driver reads its sensor yet", so the `thermal` job's line is unchanged.
- **abi `thermal::SENSOR_SCMI` (3):** the board's reading as the package's, its limit the zone's trip in °C (0: none), no per-core readings. `devices::power::temperature_line`, which `sysinfo` and now `temp` use, says `board 41 °C (SCMI sensor); limit 90 °C`. Near the limit the kernel warns in the zone's own words ("near its zone's limit"), not TjMax's.
- **What QEMU can show.** `virt` has no SCMI server and no thermal sensor. Its PSCI answers PSCI_VERSION and nothing beyond PSCI, and any other HVC id is an undefined instruction there. So the boot job `scmi` uses:
  - a tree (`dtb-thermal.py --scmi`) whose `arm,scmi-smc` node rings with PSCI_VERSION's id;
  - the shared memory in a reserved top MiB, marked free by QEMU's generic loader, as a platform's firmware does at its start;
  - and a `soc-thermal` zone naming the sensor protocol.

  The kernel maps the area, writes the base version request, rings by HVC (QEMU answers it as PSCI and leaves the area), finds the channel never free, says so, reads nothing, and boots on. That runs the real tree reading, mapping, doorbell and timeout. The protocol itself is the host tests' (a fake platform). No generic ARM thermal path QEMU offers was found (no `thermal-zones`, no sensor device in `virt`), so none was wired.

## Bugs

1. **A test platform's answers overran its own shared memory.** *Evidence:* found by reading before the first run. The fake platform's area was 128 bytes (the binding's minimum, 25 payload words). A page of two version-3 descriptors with extended attributes is 28 words. *Cause:* the extended descriptor is 13 words, not 7. *Fix:* the fake's area is 256 bytes, and the "too long" cases were moved to match (a 0x100 length, a 60-word message). *Proof:* `sensors_are_described_page_by_page_and_read` and `a_platform_that_misbehaves_is_said_never_waited_on` pass. The kernel's own reader keeps the platform's length within its mapped area (`Error::WrongAnswer` when `SMT_HEADER + length` is past it).
2. **A silent platform would have held the reader thread most of every second.** *Evidence:* by reading the first `start`. Each zone's failed call waits its whole 100 ms, so with several zones a dead platform busy-waited n × 100 ms a second. *Fix:* after NoAnswer or Busy the round stops, and the next is 10 s later; it is said once. *Proof:* by reading, since QEMU's `scmi` job fails at the probe and never starts the thread.
3. **The warning near a board's limit would have said "TjMax".** *Evidence:* by reading `thermals::say`, whose Hot line names the CPU's TjMax and says "it will slow itself down", wrong for a board zone's trip. *Fix:* `board_reading` has its own Hot and Cooled lines ("near its zone's limit of N °C").

4. **A variable fan with nothing to switch it would have been "off" in `sysinfo`.** *Evidence:* found re-reading the diff before committing. `fans_now` took `SharedFan::driven`, which for a variable fan is its `powered` flag. A fan with neither `_PR0` nor `_PS0` is never "powered" by power, yet runs at the level `_FSL` gave it. *Fix:* such a fan with a level is told as on. *Proof:* by reading, since every table with a variable fan here has `_PS0` (boot 11 shows "on, level 1").
5. **A mutant survived: a protocols list that gives nothing.** *Evidence:* hand mutant M14, which removed `given == 0` from `Channel::protocols`'s check, passed every test. Had a platform done that, the loop would have asked forever. *Fix:* the fake platform's "empty page" now covers BASE_DISCOVER_LIST_PROTOCOLS too, and `a_platform_that_misbehaves_is_said_never_waited_on` checks `protocols()` gives Short. *Proof:* M14 now hangs the test until its timeout (killed).

## Tests

- **devices:** `cargo test`: 339 passed (338 before this lane's last test, 0 failed). New:
  - `fps_trip_points_choose_the_state_of_the_level_on`: `level_of` (ranks to x, no such rank, None, another fan's levels); `speed_at` against the guess (state 1 by the field, state 2 by the guess), the fastest of two naming one level, a level no state names, no level, no demand; a NO_TRIP table equal to `speed` for every demand and level; fine grain (40 %, 250 % taken as 100 %, the guess rounded to the step).
  - `the_fans_go_with_the_zones_to_sysinfo`: six fans through `encode_thermal`/`decode_thermal`; the zones' bytes first; `decode_zones` reading past the fans; every `fan_line` form; no fan giving the bytes of before and no fan line.
  - `fans_that_are_not_one_answer_are_refused`: short, a byte too many, count 0, an unknown flag, on without driven, a path not UTF-8, 18 fans cut to 16, a count of 17 refused, the longest answer's 12946 bytes, values over u32 told as not known.
  - `a_fans_notice_says_what_fst_says_against_what_was_set`: exact, faster, slower with and without `_FIF`'s notification, another level, speed not said, nothing set yet, fine grain, an on/off fan, no `_FST`.
  - `the_boots_fan_with_levels_is_driven_by_its_trip_points`: thermal-test's boot 11 table (`ssdt-fan-levels.aml`) through the real interpreter: the zone's two levels, `_FIF`, the states with their trips, `fan_powered`, the policy's first step, `_FSL` 1 not 2, the Notify recorded, `_FST` 1150, 4750 and 0 at levels 1, 3 and 0.
  - odd_tables `a_fan_whose_fps_names_its_levels_and_that_notifies`: a hand-built table whose `_FPS` is listed out of order with trips. The policy warms through `_AC1` and `_AC0` and cools back (levels 0, 1, 3, 1, 0), five Notifys sorted to the fan once, and the slow `_FST` said.
  - acpi_notify's `zones_batteries_and_adapters_are_sorted_by_kind`: a fan's 0x80 once however often, the padding left out, 0x81 dropped.
  - `power`'s `temperature_line`: the SCMI header with and without a limit.
- **kernel64:** `cargo test --lib --target x86_64-unknown-linux-gnu`: 1322 passed. New in `scmi`:
  - `the_headers_and_the_shared_memory_are_den0056s`;
  - `sensors_are_described_page_by_page_and_read` (version 3 with extended attributes, two to a page; version 1, one to a page; a negative 64-bit reading; NOT_FOUND);
  - `readings_in_millidegrees_by_their_scale`;
  - `performance_domains_their_levels_and_limits` (DENIED; min over max not sent);
  - `a_platform_that_misbehaves_is_said_never_waited_on` (silent, busy before, transfer error, another token, a length under 8, past the area, a status only, a page of no descriptors, too long to send, an unknown protocol);
  - `the_trees_scmi_node_is_found_with_its_transport` (`arm,scmi-smc` whole; an area under 128 bytes; no `arm,smc-id`; `arm,scmi` said; no node).
  - dtthermal's test checks `sensor_phandle` and `limit_millicelsius` (critical over passive; a hot trip; a sensor not in the tree is none).

- **Hand mutants** (each applied alone, the file restored and compared after). All 16 killed:
  - devices: M1 the fastest of two states naming a level taken as the slowest (`rposition` to `position`); M2 fine grain's 100 % cap removed; M3 `level_of` off by one; M4 a fan count of 0 taken; M5 "on but not driven" taken; M6 the 16-fan cap removed; M7 "slower" at equal speed; M8 a fan notified twice listed twice; M9 `_FIF`'s low speed word dropped.
  - kernel64: M10 the answer's header not checked; M11 extended attributes not skipped; M12 millidegrees truncated rather than floored; M13 the scale's sign not extended; M14 a protocols page of none taken (survived first: Bugs, 5); M15 a passive trip taken as the limit; M16 an answer without its status taken.
- **Boots:**
  - `make thermal64-test`: boots 1 to 4 pass, boot 1 with its new `  fan          \_SB_.FAN0 on`. Boot 11 (new) passes; its lines are in the design above. The whole run failed four times, each at boot 5 ("the button was not seen on the shared SCI") or boot 6 ("the close was not seen"). This is not this lane's: the stack's own build (this lane's devices, power, sysinfo, temp and fake-ssdt changes stashed, the same disk recipe) fails the same boots under KVM 4 times in 4. Both builds pass them under TCG (the lane's: the whole old script, boots 1 to 10, and boots 5 and 6 alone 4 times in 4). In each failure the machine does switch off through init. Every line from the press or the close until logd's end is missing from the serial log: power's "telling init", and init's stops before logd. The console only comes back at `[log] the log service ... ended: the console is the serial line again, from ring place N`. So, under KVM, logd's SIGTERM drops what it had not yet written. That is for the stack (m4-all-1 bug 36's CARRIED path, vconsole-2's console thread). See the Testing note.
  - `make aarch64-test`: all passed, the new `scmi` job among them: `[scmi] scmi (smc id 0x84000000, shared memory at 0x5ff00000, 4096 bytes): the platform did not answer (the channel stayed busy) - no SCMI sensors`, then both zones said, then the boot goes on. The `thermal` job's line is unchanged.
  - `make sysinfo64-test` (BIOS and UEFI), `make boot64-test` (and its `smp64-test`), `make quickboot64-test` (the shell in 3.4 s): passed.
  - `make idl-check`: passed (only the comment changed: docs/protocols/power.md, protocols/include/taaj/power.h, protocols/src/power.rs). user64 and user-aarch64 build with no warning. The x86 kernel's first build warned `board_reading` unused, so it is now AArch64's alone.

## What is still missing

- **Real hardware:** an SCMI board (Arm Juno, an i.MX9, a Rockchip RK3588 with TF-A's SCMI, a Qualcomm laptop) to read real sensors. A SoC's own sensor drivers (Broadcom on a Raspberry Pi 4, Rockchip's TSADC, Qualcomm's TSENS). A laptop whose `_FPS` fills in the trip field, or whose `_FIF` notifies a slow fan.
- SCMI's other transports (MHU mailboxes, OP-TEE, virtio, smc-param), its completion interrupt, and per-protocol channels (a `protocol@15` with its own `shmem`: the base channel is used).
- power acting on the device tree's trips on ARM (fans and passive cooling, as on ACPI); `sysinfo`'s zone lines for device-tree zones (the board's reading is in its Temperature line).
- The thermal policy asking K157's policy to throttle (the hook is marked; K157 decides the interface), and `limits_set` called on SCMI machines.

## Testing note

- Reviewed: the whole diff of both repositories, read as a reviewer would, before each commit. Checked: the bounds of every shared memory offset (the payload, the answer's length within the area), the token wrap, every wait being bounded, no SCMI call with interrupts off or at a tick, the reader thread's backoff, `decode_thermal`'s refusals and the message size, the policy unchanged for firmware without trip fields, no new right or ambient authority (the fans' bytes go on the existing `power.watch` answer; the firmware call is the kernel's own). Found: Bugs 2, 3 and 4. No debug output was left.
- thermal-test's boots 5 and 6 fail under KVM on stack-night-2 itself, with or without this lane (Tests, Boots): logd ends on SIGTERM without writing its last lines. The stack's full test will show the same. It needs a fix in logd's stop (or init waiting for logd's CARRIED before going on), not in power.
- Host: `cd devices && cargo test`; `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` (scmi, dtthermal, thermal).
- `make thermal64-test` (boot 11 new: the fan with levels; boot 1 checks `sysinfo`'s fan line).
- `make aarch64-test` (job `scmi` new: a platform that never answers, said; `thermal` unchanged).
- `make sysinfo64-test`, `make boot64-test`, `make quickboot64-test`.
- By hand (real hardware): an SCMI ARM board - the log's `[scmi] ...: SCMI 2.0, protocols 0x13 0x15 ...`, `[scmi] sensor protocol ...`, `[thermal] zone soc-thermal: N °C (SCMI sensor ...)`, then `temp` saying `board N °C (SCMI sensor)`. A laptop with ACPI 4.0 fans - `[power] fan ...: variable speed (...)`, and, where its `_FPS` names levels, the levels it names.
