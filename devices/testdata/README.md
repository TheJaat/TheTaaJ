# Test tables

Fake SSDTs for the host tests of `acpi_thermal` (and, from battery-1,
`acpi_battery`), made by `tools/fake-ssdt.py` - hand-assembled AML, as
there is no `iasl` on the machines that build TheTaaJ:

    python3 tools/fake-ssdt.py devices/testdata/ssdt-thermal-warm.aml --tmp 70 --crt 100 --psv 60 --ac0 40
    python3 tools/fake-ssdt.py devices/testdata/ssdt-thermal-critical.aml --tmp 105 --crt 100 --ac0 40

The boot tests make theirs the same way and give them to QEMU with
`-acpitable file=...`.
