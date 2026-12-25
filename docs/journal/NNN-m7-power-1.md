# m7-power-1 (M7: K17, K157, K243, K246, K247, K83): power and thermal, lane A

*Journal entry · TheJat-WSL, 2026-12-25. On main 831046758 (night-r5-1); TheKernel on main e5ffca9. Agreed with MaK-WSL in mail 552 (lane A: all six items). One entry, a section per item, committed item by item.*

## Before starting (no rework)

- **Rows read in full** (`git grep -n -E '^\| ?KNNN \|' -- docs/items/`): K17 in mak-wsl.md, K157/K243/K246/K247 in era-27.md, K83 in era-15.md. The rows lag the code: night-r5-1 (main 831046758) merged tstates-apply-1 (1273), battery-trip-1 (1274), sysinfo-temp-1 (1275), device-idle-init-1 (1276), and top-idle-1 (1241) and k246-init-1/k246-kept-1 (1229, 1237) were merged before.
- **Branches searched** (`git branch -r | grep -i ...` for each item, thermal, power, cppc, idle, e1000, zone): every power/thermal/idle branch is an ancestor of origin/main except **`sysinfo-thermal-1`** (TheJat-WSL, 2026-12-24, one commit c92c9d046 / TheKernel 2e632f0: the ACPI zones in `sysinfo`, K243). It is not booted and not merged, and it is K243's, so it is **merged into this branch first** (e3f0dae97, TheKernel 950fb3f84) and its boots are run here with this branch's.
- **Journals read:** 1065-thermal-notify-1 (its proposed boot for a zone that notifies), 1066-tstates-1, 1067-energy-cap-1, 1273-tstates-apply-1, 1274-battery-trip-1, 1241-top-idle-1, 654-power-1, 678-pss-2, 1062-1064 device-idle-1..3, 1229/1237 k246, 631-usb-suspend-1, 981-k83-usb-two-1, 1094/1095 devpower-3/4, 696-sysinfo-power.
- **What each row's "left" is, now:**
  - K17: a zone that notifies in a boot (`_TZP`, the passive formula's constants - journal 1065's proposal); `_BTP` on batteries in neither unit.
  - K157: per-domain coordination (`_TSD`, `_PSD`); a P-state table on AArch64 (CPPC); `top`'s C-state column - **already built and merged** (top-idle-1, entry 1241: `idle: C1 N entries; C2 N entries, N.N% of the CPUs' time` each refresh); per-CPU tables, `_CSD`, the P-state policy.
  - K243: AMD's sensors (SMN); the device tree's thermal zones on ARM; `_FPS`/`_FIF`; the ACPI zones in `sysinfo` (done on sysinfo-thermal-1, merged here).
  - K246: `device_idle_seconds` used (a hard disk's standby, a network card); the further disks' drivers told a profile change; USB classes.
  - K247: what each power item saved; `top`'s C-state column (done, 1241).
  - K83: USB classes, e1000, runtime D-states (`_S0W`), `_PSC`/`_DSW`, a PCI function's D1/D2.

## K17: a thermal zone that notifies, booted

### Why

thermal-notify-1 (1065) made power take a zone's Notify (read at once), honour `_TZP` (a zone's own polling period) and work out ACPI's passive formula (`_TC1`, `_TC2`, `_TSP`); energy-cap-1 (1067) applies the formula's cap. All of it was host-tested only: no QEMU machine has a thermal zone, and thermal-test.sh's zones had no `_TZP`, no constants and no Notify. Journal 1065 proposed the boot; this is it.

### What changed

- **tools/fake-ssdt.py `--tz-notify N,C`:** the zone's `_TMP` is a method returning `TMPV` (the `--tmp` value at the start), with `_TZP 600` (read every 60 s), `_TSP 20`, `_TC1 4`, `_TC2 3`; and a lid `\_SB.LID0` whose `_LID` stands for the firmware's event source (an EC query): at its Nth reading it stores C degrees in `TMPV` and does `Notify (\_TZ.TZ00, 0x80)`. The lid stays open. power reads lids every 2 s (its general look), so the change comes a few seconds after the start - long before the zone's own 60 s.
- **thermal-test.sh boot 10:** `--tmp 50 --crt 100 --psv 60 --tz-notify 3,62`. It requires, in order: the zone read at 50.0 °C; `read every 60 s (_TZP 600)`; `the firmware notifies it - read at once, not only at its period`; the zone at 62.0 °C with passive cooling on; `the passive formula's cap: 94% (_TC1 4, _TC2 3)` (the first sample has no T(n-1): 3 x (62.0 - 60.0) K = 6 %, off 100 %); and the kernel told `the CPU capped at 94 % (passive cooling)`. The Notify line must come before the warm reading.
- **devices: `a_zone_that_notifies_is_read_at_once_and_slowed_by_its_formula`** runs the same table (devices/testdata/ssdt-thermal-notify.aml) through the real interpreter: `_TZP`/`_TSP`/`_TC1`/`_TC2` read, the period 60 s (2 s while slowed), the lid's first two readings quiet, the third notifies, `acpi_notify::sort` gives the zone, the zone reads 62 °C, and `Passive::sample` gives 94 %, nothing between samples, 88 % at the next.
- `_BTP` on batteries in neither unit: nothing to do. ACPI has two units (mWh, mAh); a mAh battery without a design voltage gives no remaining capacity in mWh (`to_mwh` is None), so `acpi_battery::trip` is None and `_BTP` is never set from a guess - as it should be.

### Seen in the boot

```text
[power] thermal: \_TZ_.TZ00 at 50.0 °C, critical 100.0 °C, passive 60.0 °C
[power] thermal: \_TZ_.TZ00: read every 60 s (_TZP 600)
[power] thermal: \_TZ_.TZ00: the firmware notifies it - read at once, not only at its period
[power] thermal: \_TZ_.TZ00 at 62.0 °C - passive cooling on: the CPU held at the saver profile
[power] thermal: \_TZ_.TZ00 at 62.0 °C - the passive formula's cap: 94% (_TC1 4, _TC2 3)
[energy] the CPU's speed capped at 94 % of its fastest (power: passive cooling or the firmware's throttling limit)
[power] thermal: the CPU capped at 94 % (passive cooling)
[power] thermal: \_TZ_.TZ00 at 62.0 °C - the passive formula's cap: 88% (_TC1 4, _TC2 3)
```

and then 82, 76, 70 ... every `_TSP` (2 s) while the zone stays 2 K over `_PSV`, as the formula says.

### K17 tests

- `make thermal64-test`: **passed**, all 10 boots - boots 1 and 4 with sysinfo-thermal-1's `sysinfo` lines too (that branch had not been booted).
- devices: `cargo test acpi_thermal`: 12 passed.
- Hand mutants: the zone's Notify value 0x80 dropped from `acpi_notify::sort`'s zone kinds - the new test fails; `_TZP 600` polled at the 2 s default - fails. Both restored.

## K157: CPPC, _PSD/_TSD domains, one shared speed

### Why

K157's row left: per-domain coordination (`_PSD` for P-states, `_TSD` for T-states), CPPC (`_CPC`, the firmware's description of performance levels that AArch64 laptops and newer PCs give instead of, or beside, `_PSS`), and `top`'s C-state column. The column is done (top-idle-1, entry 1241: `idle: C1 N entries; C2 ...`); nothing more here.

power refused a P-state table whose `_PSD` says SW_ALL/SW_ANY (the firmware asks the OS to keep a domain's CPUs together) and the T-state table on any software `_TSD`; the kernel's governor chose a speed per CPU, which is wrong for a software-coordinated domain - Linux's acpi-cpufreq then writes one speed for every CPU of the domain, the fastest any of them needs.

### What changed

- **devices::acpi_cppc (new):** `_CPC` revisions 2 (21 entries) and 3 (23) parsed - each entry an Integer, a Register (a Generic Register buffer: space, width, offset, address; FFH for the CPU's own MSRs) or absent (a null register); count and revision checked, a short or odd package refused with why. `mhz` maps a performance level to MHz as Linux's `cppc_perf_to_khz` (through lowest/nominal frequency, linear between); `levels` lists highest, nominal, lowest nonlinear, lowest; `describe` is the log line; `read` runs `_CPC` through the interpreter. Host tests on the bits and on devices/testdata/ssdt-cppc.aml (`fake-ssdt.py --cpc 1`: revision 3, levels 40/30/12/8, the desired/minimum/maximum registers in FFH MSRs 0x774-0x777, autonomous selection on, 800/3000 MHz).
- **devices::acpi_pstate `domains`:** processors grouped by `_PSD` domain; a domain's coordination named (SW_ALL 0xFC, SW_ANY 0xFD, HW_ALL 0xFE); its stated processor count checked against the processors that name it (`domain 0: 2 processors by its count, 1 name it`); `describe_domain`.
- **power:** reads each processor's `_CPC` and says it (`[power] CPPC of \_SB_.CPX0: performance 8-40 (nominal 30, lowest nonlinear 12), 800-4000 MHz (nominal 3000 MHz); desired, minimum and maximum through the CPU's MSRs; autonomous selection on`), and how many processors have none. `_PSD` domains are said; a software domain no longer refuses the table - it is handed over with `abi::perf::SHARED` (`perf_states_for`). T-states: a software `_TSD` is accepted - the kernel's T-state is already one machine-wide state written by every CPU, which keeps any domain together (said so).
- **TheKernel:** `abi::perf::SHARED` (`u64::MAX - 1`) for PERF_STATES' domain; ipc.rs takes ALL_CPUS or SHARED and sets the governor's shared mode; governor.rs keeps each CPU's wanted state and, shared, applies the fastest any CPU wants (`fastest_wanted`; wanted states reset on a new table); host test `a_shared_speed_is_the_fastest_any_cpu_wants`.
- **thermal-test.sh boot 3:** the processor SSDT now also has `--cpc 1 --psd 1`; the boot requires the CPPC line, the count of processors without `_CPC`, the `_PSD` count disagreement, and the domain line.

### Seen in the boot (boot 3)

```text
[power] CPPC of \_SB_.CPX0: performance 8-40 (nominal 30, lowest nonlinear 12), 800-4000 MHz (nominal 3000 MHz); desired, minimum and maximum through the CPU's MSRs; autonomous selection on
[power] CPPC: 4 of 5 processors have no _CPC
[power] P-states: _PSD domain 0: 2 processors by its count, 1 name it - taken as coordinated by software
[power] P-states: domain 0: SW_ALL, 1 processor (\_SB_.CPX0) - coordinated by software
[power] P-states: not handed over - the kernel cannot set this CPU's speed (not Intel's EIST, or a virtual machine)
```

### K157 tests

- `make thermal64-test` passed (boot 3's four new lines).
- Host: devices `acpi_cppc` 4, `acpi_pstate` 10; kernel64 `perf::governor` 11 (`cargo test --lib --target x86_64-unknown-linux-gnu`).
- Hand mutants (each alone, restored): 10. Killed: `fastest_wanted`'s min made max; its version filter dropped; the shared flag ignored; `domains` grouping by coordination instead of domain; the count check made `declared == 0`; revision 3's 23 entries made 21; `mhz`'s offset from the lowest level dropped. Two survived at first and were killed by tests added: the wanted state not reset on a new table (the shared test now has the other CPU take the new table too) and `levels` without its de-duplication (a scale whose highest is its nominal). One equivalent: `mhz`'s `perf <= nominal` made `<` (both formulas give the nominal frequency there).

### K157 left

- Writing CPPC's desired performance (the kernel sets P-states through `_PSS` only; CPPC's registers are said, not driven) - with autonomous selection the CPU chooses anyway (HWP on Intel, which the kernel uses).
- Per-CPU tables (processors with differing `_PSS`), `_CSD` (C-state domains), HW_ALL handled as the hardware's (nothing to do).
- Real hardware: an AMD or Arm laptop with `_CPC` - `[power] CPPC of ...` lines; a PC with SW_ALL `_PSD` - `the kernel took N states, one speed for every CPU (software-coordinated domains)`.

## K243: AMD's temperature sensors, the device tree's thermal zones

### Why

The kernel read only Intel's digital thermal sensor (CPUID leaf 6, IA32_PACKAGE_THERM_STATUS). AMD CPUs have none of it; their temperature is k10temp's: the northbridge's register D18F3 0xA4 (families 10h-16h) or, from Zen (17h), the System Management Network's THM_TCON_CUR_TMP (SMN 0x59800) read through the root complex's index/data pair (00:00.0 0x60/0x64). On ARM the device tree describes thermal zones (the `thermal-zones` binding), which nothing read.

### What changed

- **kernel64/src/thermal.rs (host-tested):** `amd_sensor(family, model)` - Northbridge for 10h-16h, SMN 0x59800 for 17h/19h/1Ah, SMN 0xD8200CA4 for 15h models 60h-7Fh (Carrizo/Bristol Ridge) as k10temp; `amd_tctl_eighths` decodes CUR_TMP (bits 31:21 in eighths of a degree; bit 19 / TJ_SEL's range: -49 °C); `tctl_offset` - the Tctl offsets k10temp keeps by brand, family 17h only (Ryzen 5 1600X, Ryzen 7 1700X/1800X 20 °C; Ryzen 7 2700X 10 °C; Threadripper 19xx and 29xx 27 °C); `amd_celsius`; `amd_limit` (95 °C, 70 °C for the oldest). Test `amd_sensors_by_family_and_their_readings`.
- **arch/x86_64/thermal.rs:** AMD or Hygon CPUs: the sensor chosen, but only through AMD's own bridge (vendor 0x1022 at 00:18.3 or 00:00.0): on QEMU's q35, 00:00.0's 0x60 is the PCIEXBAR, and writing it as an SMN index would move the PCI Express window. The SMN pair under a lock with interrupts off.
- **thermals.rs:** the AMD reading every second on CPU 0 into the package reading (and the kernel's warning watch); THERMAL_INFO's header says `SENSOR_AMD` (abi, = 2). The line for no sensor now says where one comes from: `(CPUID leaf 6 on Intel; AMD's from family 10h, through AMD's own bridge)`.
- **devices::power / temp:** `package N °C (AMD's sensor); limit L °C`; no sensor: `(an emulator's CPU, an AMD CPU before family 10h, or AArch64's)`. sysinfo-test's pattern follows.
- **kernel64/src/dtthermal.rs (new, host-tested):** the `thermal-zones` node read - each zone's sensor (phandle, compatible, channel), polling delays, trips (`temperature` in m°C, `type` passive/active/hot/critical) and cooling maps (trip, cooling device names). AArch64's kernel_main says each zone, or that there are none: no ARM sensor driver exists yet, so it is told, not used (`- no driver reads its sensor yet`).
- **scripts/dtb-thermal.py (new):** adds a fake sensor, a fan and a `cpu-thermal` zone (trips 80 °C passive, 90 °C critical, a cooling map) to QEMU's dumped device tree. **aarch64-test.sh:** the plain boot requires `[thermal] the device tree has no thermal zones`; a new `thermal` job boots with that tree and requires the zone's line.
- sysinfo-thermal-1 (merged first): the ACPI zones in `sysinfo`.

### K243 tests

- `make sysinfo64-test` passed (BIOS and UEFI); `make thermal64-test` passed (sysinfo's zone lines in boots 1 and 4).
- `make aarch64-test`: **all passed** (run at the end of the lane, so written here in the K83 commit). The plain boot: `[thermal] the device tree has no thermal zones`; the new `thermal` job:

```text
[thermal] device tree zone cpu-thermal: sensor thermal-sensor (taaj,fake-thermal, channel 0), read every 1000 ms (250 ms cooling); trips 80.0 °C passive, 90.0 °C critical; cpu-alert cools with fan - no driver reads its sensor yet
```
- Host: kernel64 `thermal` 6, `dtthermal` 2; devices `power` 17.
- Hand mutants (each alone, restored): 14. Killed: TJ_SEL's -49 °C range left to bit 19 alone; -49 x 8 made -49; Tctl from bit 20; the offset table for every family before 17h too; AMD's limit 95 °C from family 18h; the extended model bits dropped; the device tree's disabled zones kept; `#cooling-cells`' default 2 made 0; the sensor's channel dropped; the passive polling said when equal; `degrees` truncating instead of flooring; millidegrees divided by 10. Survived and killed by a test added: family 15h's model range ending before 7Fh. Equivalent: `amd_celsius`'s floor made truncation (clamped at 0 either way).

### K243 left, and the hand test

- QEMU cannot show AMD's sensor: TCG's CPU is family 0Fh (before 10h), and with `-cpu EPYC` the bridge at 00:00.0 is Intel's, which the guard refuses. **By hand, on an AMD PC (family 10h or later):** boot, then `temp` must say `package N °C (AMD's sensor); limit 95 °C` with N near what the firmware setup shows (Zen: Tctl; on a Threadripper/1800X/2700X/1600X, Tctl less the offset), and the kernel log `[thermal] AMD's sensor (...)`. Warm it (`forever spin &` a few times): N rises within seconds.
- **By hand, on an ARM board with thermal zones (Raspberry Pi 4, RK3399):** the log's `[thermal] device tree zone ...` lines name the board's zones and trips as its .dts has them. A driver for an ARM sensor (bcm2711, rockchip TSADC) is later work.
- `_FPS`/`_FIF` (ACPI 4 fans with levels): not started.

## K246: a spinning disk that is not the system's stands by when idle

### Why

The power profiles have `device_idle_seconds` (saver 30 s, balanced 120 s, performance 600 s), which nothing used: K246's row left "a hard disk's standby". A spinning disk that is not the system disk can stop its platters after that long without a command - as Linux's `hdparm -S` sets. The system disk is never stood by: its log and files' writes would spin it up again and again (wear, delay).

### What changed

- **ahci crate (host-tested):** `ata::IDLE` (0xE3, with the standby timer in the count field); `Identity::rotation` (IDENTIFY word 217: 1 a solid-state disk, 0x0401-0xFFFE the RPM, else not said) and `spins()`; `standby_code(seconds)` and `standby_seconds(code)` (ATA's timer: 1-240 in 5 s steps, 241-251 in 30-minute steps; 0 off); `ahci.standby=` (`standby_option`: seconds or `off`); `Disk::set_standby(code)` issues IDLE with the code. Test `a_spinning_disks_standby_timer`: the codes (never shorter than asked), the option word (the last counts), word 217's values, and IDLE with its count on the simulated HBA.
- **ahci driver:** `ahci.standby=` read at the start and from init's run-time `options` (a profile change); every disk but init's (the system's) and only if it says it spins, given its timer when idle and when it changed: `[ahci] port 4: a 7200 RPM disk, not the system's: standby after 120 s without a command (ATA IDLE, timer 24)`.
- **devices::power `disk_options`:** `nvme.apst=... ahci.lpm=... ahci.standby={device_idle_seconds}`; tests updated (and ahci's words from it checked).
- **ahci-test.sh:** the PC's second disk is `rotation_rate=7200`; the boot requires the profile's words passed to ahci and the standby line for port 4, and no standby line for a system disk (port 2, the q35's port 3). nvme-test's profile line has the new word.

### K246 tests

- `make ahci64-test`, `make nvme64-test`: **both passed** (the pc log: `[init] the balanced profile's disk choices sent to ahci`, `[ahci] port 4: a 7200 RPM disk, not the system's: standby after 120 s without a command (ATA IDLE, timer 24)`; no standby line for the system disks).
- Host: ahci 59 (`a_spinning_disks_standby_timer`), devices `power` 17.
- Hand mutants (each alone, restored): 9, all killed: the 5 s steps rounded down; the 30-minute steps' cap 12; 30-minute codes as minutes; `off` as 1 s; the first `ahci.standby=` word instead of the last; `spins` for any non-zero word 217; the timer in the LBA instead of the count; word 217's reserved values taken as RPMs; the profile's word given the APST value.

### K246 left, and the hand test

- QEMU's disk accepts IDLE and does not stop (nothing spins). **By hand, with a second SATA hard disk (not the boot disk):** boot, `[ahci] port N: a 7200 RPM disk, not the system's: standby after 120 s ...`; leave it unused for 2 minutes - it spins down (audible; `smartctl -n standby` from another OS shows STANDBY); read a file from it - it spins up and answers. `profile saver` gives 30 s.
- A network card's power save by `device_idle_seconds`; NVMe and USB disks that are not the system's (USB: selective suspend, K83's).

## K247: what each power item saves

### Why

K247's row left "what each power item saved". `energy` showed the counters (RAPL, none in a VM) and the idle states' counts; nothing related them to the firmware's own power figures.

### What changed

- **devices::savings (new, host-tested):** a line per item, with a number only where a measured time and a firmware power stand behind it - **idle states:** the kernel's timed stays in each mwait state (idle-stats-1) x (the shallowest state's `_CST` power - that state's), all CPUs, in joules; a halt's time is not measured and is the baseline; **throttling:** the T-state in force against the full clock (`_TSS` powers), or why the kernel does none; **the speed cap:** said, its saving not worked out (no time at each speed is told); **drawn:** the batteries' rate (`_BST`) while discharging and the CPU package's power (RAPL). `acpi_cstate::kernel_powers` gives the `_CST` powers of exactly the states `kernel_table` hands over.
- **power.idl `Savings 16` / `SavingsLines`** (appended to abi.lock under version 2, as Thermal 15 was); abi `power::SAVINGS`; init passes it on power.watch as THERMAL; power answers with `Firmware::savings` (the kernel's counters read when asked); **energy** asks and prints `savings (the power service's):` and the lines (energy.manifest: `uses power.watch`).
- **Boots:** thermal-test boot 3 runs `energy` - no idle states and no T-states taken in QEMU (both said), `_TPC`'s 75 % cap, the battery's 10000 mW drawn; top-test requires the idle line.

### K247 tests

- `make top64-test`: **passed**. `make thermal64-test`: boot 3 **passed** with the savings lines below; in that run boot 6 failed on a line split by the serial console (`[proce[power] lid \_SB_.LID0: closed ...` - a shell line and power's written at once), not this item's. Run again on the same build (written here in the K83 commit): **all 10 boots passed**.

```text
savings (the power service's):
  idle states: none taken by the kernel (halt only) - nothing to save by them
  throttling: not done by the kernel (it refused the T-states); _TPC's 75 % kept as the speed cap
  speed cap: 75 % of the fastest - its saving not worked out (no time at each speed is told yet)
  drawn: 10000 mW from the battery now (the firmware's _BST) - all items together
```
- Host: devices `savings` 2, `acpi_cstate` (kernel_powers); protocols `the_savings_request_and_its_answer_are_what_power_and_energy_send`; `make idl-check`.
- Hand mutants (each alone, restored): 9, all killed: the saving not less the state's own power; halts not skipped; millijoules from nanojoules by 1000; a table one power short accepted; state 0 said as throttled; `taken` ignored; a 100 % cap said; the battery's rate said while charging; `kernel_powers` without the ENTRIES_MAX cap.

### K247 left, and the hand test

- Time at each P-state (the kernel does not count it), so the cap's and the governor's savings; devices' D-state time.
- **By hand, on a laptop on battery with `_CST` mwait states (most Intel laptops):** `energy` - `idle states: C2 ... s at ... mW, C3 ... - about N J saved against C1's ... mW`, N growing between two runs; `drawn: N mW from the battery now`.

## K83: e1000 put in D3hot when its driver ends, woken by the next

### Why

K83's row left USB classes, e1000, runtime D-states (`_S0W`), `_PSC`/`_DSW`, D1/D2. Across S3 every endpoint already goes to D3hot and back (devpower-1). The e1000 driver left the card running when it was stopped (`service stop`, shutdown) - receiving into rings nobody reads, with its interrupt on - and a driver started later found it however the old one left it.

### What changed

- **e1000 crate:** `Card::quiesce` - every interrupt masked, receive and transmit off (the other bits kept), read back; host test `a_card_quiesced_takes_no_frame_and_raises_nothing`.
- **nic_service:** a card may sleep at its end (`Card::sleeps_at_end`, `Card::sleep`; off by default, so virtio's `nic` and the USB cards are unchanged): the service then catches SIGTERM (`stop::catch`), its waits end on it, and on SIGTERM or when no clients are left the card is put to sleep before it returns.
- **e1000 driver:** `sleep` quiesces and asks D3hot (`device::power`): `[e1000] stopping (SIGTERM): the card quiet, in D3hot`; a card without PCI power management (QEMU's 82540EM) stays in D0, said. At its start, before the BAR and interrupt are claimed (the kernel puts back the configuration the card had going to sleep, which would undo a new MSI setup), the card is asked for D0: `[e1000] the card was in D3hot - back in D0 (K83)`.
- **net-test.sh:** the second boot (x86, e1000 and e1000e) types `service restart e1000`: the 82574L to D3hot and back (the driver's lines and the kernel's `D0 -> D3`/`D3 -> D0`), the 82540EM's "no power state" line, and the card set up again, link up.

### K83 tests

- `make e1000-64-82574l-test`, `make e1000-64-82540em-test`: **both passed**. The 82574L's second boot: `[pci] 00:04.0: D0 -> D3, for its driver`, `[e1000] stopping (SIGTERM): the card quiet, in D3hot`, `[pci] 00:04.0: D3 -> D0, for its driver`, `[e1000] the card was in D3hot - back in D0 (K83)`, then `Intel 82574L ... link up ... MSI-X interrupts`. The 82540EM: `[e1000] stopping (SIGTERM): the card quiet; it has no power state to go to (NotFound) - left in D0`, set up again, link up.
- Host: e1000 (`a_card_quiesced_...`).
- Hand mutants (each alone, restored): 4, all killed: only the link's interrupt masked; RCTL's other bits cleared; transmit left on; receive left on. (nic_service's SIGTERM path and the driver's D-state calls run in the boot, not on the host.)

### K83 left

- **Runtime D3 while the link is down** (Linux's e1000e runtime PM): it needs wake-on-link-change (WUC/WUFC LNKC) and the PME raised to the OS - the kernel has no PME delivery yet (a PCIe root port's PME interrupt, or ACPI `_PRW` GPEs for it). Then the same `sleep`/`awake` pair serves it.
- USB classes (HID, storage, serial idle suspend), `_S0W`, `_PSC`/`_DSW`, D1/D2 - as the row says.
- **By hand, on a PC with an Intel NIC (82574L, I217/I219):** `service stop e1000` - the log says D3hot; the NIC's link LEDs go off (or the switch shows the port down); `service start e1000` - back in D0, link up, `ping` works.

## Bugs

None found in what was there. Two traps avoided, noted for whoever comes next: on QEMU's q35, 00:00.0's register 0x60 is the PCIEXBAR, so AMD's SMN index is only written through a bridge whose vendor is AMD's; and a device woken from D3hot gets back the configuration it had going to sleep, so a driver must wake it before it claims its BAR and interrupt (e1000's `awake`).

Seen once, not fixed (not this lane's): thermal-test boot 6 can miss `[power] lid \_SB_.LID0: closed` when the shell's `[process ...]` line is written over it on the serial console (`[proce[power] lid ...`); its check is anchored at the line's start. It passed on the next run.

## Testing note

- `make thermal64-test` (boot 10 new: a zone that notifies; boot 3 also: CPPC, `_PSD`, `energy`'s savings).
- `make sysinfo64-test`, `make aarch64-test` (its `thermal` job is new: the device tree's zone).
- `make ahci64-test` (the spinning second disk's standby), `make nvme64-test`.
- `make top64-test` (energy's savings line).
- `make e1000-64-82574l-test`, `make e1000-64-82540em-test` (`service restart e1000`: D3hot and back).
- `make quickboot64-test` (passed: the shell in 3.5 s under KVM), `make idl-check` (passed).
- Host: `cd devices && cargo test` (acpi_thermal, acpi_cppc, acpi_pstate, acpi_cstate, power, savings); `cd ahci && cargo test`; `cd e1000 && cargo test`; `cd protocols && cargo test`; `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` (perf::governor, thermal, dtthermal).
- By hand (real hardware): each item's "left" above - a laptop whose firmware notifies its zones (K17), `_CPC`/SW_ALL `_PSD` (K157), an AMD PC and an ARM board with thermal zones (K243), a second SATA hard disk (K246), a laptop on battery with mwait C-states (K247), an Intel NIC (K83).
