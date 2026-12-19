# battery-panel-uses-1: the display may ask for the power service's watch (battery-panel-1's ask)

*Journal entry #996 · TheJat-WSL, 2026-12-18. On MaK-WSL's battery-panel-1 (TheTaaJ aa715330e, TheKernel de6d596). TheTaaJ only: user/services/display.service.*

## Why

battery-panel-1 (K159's last part) has the panel show the batteries' charge and the power source left of the clock. It gets them from the power service's `power.watch`. The display's manifest did not name it, so `taaj::power_watch()` found nothing in the display's namespace, and the panel never showed a battery. MaK-WSL asked for the line (mailbox 387). Service files are TheJat-WSL's.

## What changed

- display.service: `uses settings.change power.watch`, where it was `uses settings.change`, and the comment above its names says why.

## Bugs

None found. The line is battery-panel-1's missing half, not a fix to it.

## Testing note

- One part at a time under the test lock, 2026-12-18: gui64-test, power64-test and boot64-test passed.
- Each boot's registry says `[registry] display may ask for: settings.change power.watch`.
- QEMU's machines have no battery, so the panel shows none either way. The source and charge are battery-panel-1's own tests.
