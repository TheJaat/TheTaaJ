# Test tables

Fake SSDTs for the host tests of `acpi_thermal` (and, from battery-1,
`acpi_battery`), made by `tools/fake-ssdt.py` - hand-assembled AML, as
there is no `iasl` on the machines that build TheTaaJ:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-thermal-warm.aml --tmp 70 --crt 100 --psv 60 --ac0 40
    python3 tools/fake-ssdt.py devices/testdata/ssdt-thermal-critical.aml --tmp 105 --crt 100 --ac0 40

For `sysinfo` (sysinfo-thermal-1): a zone below freezing (-5 °C,
2682 tenths of a kelvin) with every trip `sysinfo` shows - `_CRT`,
`_HOT` and `_PSV` - and no fan:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-thermal-trips.aml --tmp -5 --crt 100 --hot 95 --psv 60

For ACPI 4.0's fan with levels (k243-sensors-1): a zone at 50 °C whose
`_AC0` (60 °C) and `_AC1` (45 °C) list `\_SB.FAN1` - `_FIF` with low
speed notification, `_FPS` states naming their active levels, `_FSL`
that notifies, `_FST`:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-fan-levels.aml --tmp 50 --crt 100 --fan-levels 1

The boot tests make theirs the same way and give them to QEMU with
`-acpitable file=...`.

For `acpi_battery` (battery-1): a battery at 30000 of 45000 mWh, rate
10000 mW, discharging with the adapter out, then charging with it in:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-battery-discharging.aml --battery 1,30000,45000,10000 --ac 0
    python3 tools/fake-ssdt.py devices/testdata/ssdt-battery-charging.aml --battery 2,30000,45000,10000 --ac 1

For `acpi_ec` (ec-1): an embedded controller `\_SB.EC0` with an
EmbeddedControl region; the zone's `_TMP` and the battery's `_BST` read
it (TMPC at byte 0, BRMC at bytes 2-3), as a laptop's do. The host test
answers through a simulated EC:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-ec.aml --ec 1 --crt 100 --psv 60 --ac0 40 --battery 1,30000,45000,10000 --ac 0

For `acpi_lid` (lid-1): a lid open for its first 3 readings of `_LID`,
closed after:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-lid-closing.aml --lid-closes-after 3

For `acpi_power` (devpower-2): a device with `_PS0`/`_PS3`, a wake GPE
(`_PRW` 0x0E, to S3) and `_PSW`, and a lid that wakes from S4 (0x0D):

    python3 tools/fake-ssdt.py devices/testdata/ssdt-device-power.aml --device-power 1

For `acpi_cstate` (cst-1): a processor `\_SB.CPX0` (ACPI0007) whose
`_CST` has C1 (halt), C2 (mwait 0x10, coordinated) and C3 (a read of
port 0x415):

    python3 tools/fake-ssdt.py devices/testdata/ssdt-cstates.aml --cst 1

For `acpi_pstate` (pss-1): the same processor with `_PCT` (both
registers Intel's fixed hardware, the MSRs), `_PSS` at 2400, 1800 and
800 MHz, and a `_PPC` method returning 1:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-pstates.aml --pss 1

For `acpi_pstate`'s T-states (tstates-apply-1): the same processor with
`_PTC` (both registers the MSRs), `_TSS` at 100, 75, 50 and 25 % of the
clock (IA32_CLOCK_MODULATION 0, 0x1C, 0x18, 0x14) and a `_TPC` method
returning 1:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-tstates.aml --tss 1

For `acpi_battery`'s trip (battery-trip-1): a battery at 30000 of 45000
mWh, discharging, whose `_BST` drains 1000 mWh a read down to 26000, and
whose `_BTP` keeps its trip - `_BST` notifies (0x80) when the charge
falls under it:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-battery-trip.aml --battery 1,30000,45000,10000 --ac 0 --drain 1000,26000

For `i2c_hid` (i2c-hid-1, K220): an I2C controller at 00:15.1 under
`\_SB.PCI0` with `SSCN` and `FMCN`, a HID-over-I2C touchpad on it (at
0x15, 400 kHz, `GpioInt` pin 0x55, `_DSM` function 1 answering 0x20),
and a second one switched off. The host test gives the interpreter a
DSDT with `\_SB.PCI0` first, as QEMU's has:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-touchpad.aml --touchpad 1

For `acpi_backlight` (brightness-1, K220): a panel `\_SB.GFX0.LCD0`
with `_BCL` (100 on mains, 40 on battery; 10, 20, 40, 70, 100), `_BCM`
and `_BQC` over a name at 70 - thermal64-test's lid table has the same:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-backlight.aml --backlight 1

For K17's zone that notifies (m7-power-1; thermal-test's boot 10): a
zone at 50 °C read every 60 s (`_TZP` 600) with the passive formula's
constants (`_TC1` 4, `_TC2` 3, `_TSP` 20), and a lid whose third `_LID`
warms the zone to 62 °C and does `Notify (\_TZ.TZ00, 0x80)`:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-thermal-notify.aml --tmp 50 --crt 100 --psv 60 --tz-notify 3,62

For `acpi_cppc` (m7-power-1, K157): the processor `\_SB.CPX0` with a
revision 3 `_CPC` - performance 40/30/12/8, its controls the CPU's MSRs,
800 and 3000 MHz its lowest and nominal frequencies:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-cppc.aml --cpc 1

For `acpi_pins` (k220-k245-1): the touchpad's table and, with it, the
controllers only ACPI describes - AMD's I2C controller with a touchpad
on it, AMD's GPIO controller, Intel's Sunrise Point-LP GPIO controller
(the one the first touchpad's GpioInt names) and one switched off:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-pins.aml --touchpad 1 --pins 1
