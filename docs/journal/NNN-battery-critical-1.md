# What a flat battery does: `power.critical`, warned, then the action, then off (battery-critical-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `k45-ttin-1` (the night's stack). The night's list, item 11: K17's and K246's "battery-critical action" (mail 4618's list of what K246 still lacks: "the battery-critical action (the same as K17's)"). Develop, test, push, no merges.*

## Before

power reads the batteries (battery-1) and tells watchers the charge (K159). When it falls to 5% on battery, the event's line says "battery: 5% - critical: save your work". Nothing more happened: a laptop left running went on until the battery died. The disks were cut mid-write, and TaajFS had to recover on the next boot (and anything not yet written was lost).

## The design

**A setting, as the lid's.** `power.critical` in settingsd takes the lid's and the button's four words: `nothing`, `suspend`, `hibernate`, `off`. power watches `power.*` already. It now reads `power.critical` too on any machine with a battery, and says it at start: `[power] battery: power.critical - at 5% on battery: hibernate - ...`. A word that is no action is said and ignored, as for the lid: a typo must not switch the machine off.

**Hibernate by default.** Nothing is lost, and the machine comes back as it was once plugged in. That is what UPower's `CriticalPowerAction` prefers, and it fits TheTaaJ's hibernation: init seals the image with the keyring's key (hibernate-key-1), since nobody is there to type a passphrase.

**The course** (`devices::acpi_battery::Critical`, host-tested, kept apart from power so its order is tested):
1. On battery, the charge known and at or under `abi::power::BATTERY_CRITICAL` (5%): a warning. `[power] battery critical: 3% on battery - hibernate in 30 s unless plugged in`. The watchers were already told by the charge's own event, so they are not told twice.
2. `CRITICAL_GRACE` (30 s) later, still critical: the action. Suspend sets `wants_suspend` (or switches off on a machine without S3). Hibernate asks init (`power::HIBERNATE`). Off asks init as the button does (`power::BUTTON`). Nothing does nothing, and the warning has said so.
3. **Still critical 30 s after a suspend or a hibernation:** switched off through init. A hibernation can fail: the keyring locked (nobody logged in), or no swap for the image. Init then stays on, as it must for a lid (an open laptop on a desk). On a flat battery, staying on means the battery dies under a write, so power switches off cleanly. A suspend that woke on a still-flat battery is the same.
4. Plugged in, or charged over the level, before the end: called off and said. Armed again for the next time.

**Why 30 s:** time to plug in or to save, and well within what 5% of a laptop's battery lasts (minutes).

**Why through init:** init stops services and has the disks finish their writes (K8). power has no right to do it alone, and that is the microkernel's split: power decides, init owns the shutdown.

## What changed

- `devices/src/acpi_battery.rs`: `CRITICAL_SETTING`, `CRITICAL_DEFAULT`, `critical_from_setting`, `Critical`, `CriticalStep`; 5 host tests.
- `devices/src/acpi_lid.rs`: `read_setting` made public, shared by the three action settings.
- `user/src/bin/power.rs`: `Firmware::critical_action`, `critical`, `critical_setting()`, `act_on_charge()`, `CRITICAL_GRACE`; the setting read, watched and said on machines with batteries.
- `user/src/bin/init.rs`: its hibernate lines say `power asks to hibernate`, not `the lid asks`: a flat battery asks too.
- `kernel/kernel64/scripts/thermal-test.sh` (TheKernel): boot 8, a battery at 3% (1350 of 45000 mWh) discharging, no mains, the setting at its default.

## Bugs

1. **The test's first boot ended before the battery's course had run** (a test bug).
   - **Evidence:** the first `thermal64-test`: `FAIL: power did not ask init to hibernate`. Log 8 had the warning, `[power] battery critical: 3% on battery - hibernate in 30 s unless plugged in`, then the shell ready, then `terminating on signal 15`.
   - **Cause:** `qemu-boot.sh` ends a boot soon after its last step. With no steps, that is soon after the shell is ready, well within the 30 s grace.
   - **Fix:** the boot's steps wait (`see~~:`) for the hibernate request, the switch-off and ACPI S5.
   - **Proof:** the second run passed, below.

## Left as it is

- After a flat battery's switch-off, init's log says `[init] the power button was pressed: switching off`. power asks init with the button's message, and init cannot tell the two apart without a new kind in the power protocol. power's own line just before says why: `[power] battery critical: 3% - switching off, through init (...)`. A kind of its own is for when the protocol next changes, if a log reader needs it.
- Plugging in during the grace is host-tested only: the fake SSDT's values are fixed for a boot.

## Tests

| Test | Result | What it showed |
|---|---|---|
| `cargo test --lib acpi_battery` (devices) | 10 passed (5 new) | warn, act, off in order; called off by mains and armed again; off and nothing have no second step; no action without the battery as source or a known charge; the setting's words |
| `thermal64-test`, first run | **failed** | The test bug above |
| `thermal64-test`, after the fix | passed (344 s, 8 boots) | Boot 8: the setting said; `battery critical: 3% on battery - hibernate in 30 s unless plugged in`; 30 s on, `asking init to hibernate`; init: `power asks to hibernate: hibernate ended with code 3 - no image, staying on` (nobody logged in: the keyring locked); 30 s on, `switching off, through init (still on battery 30 s after: hibernate)`; ACPI S5. Boots 1-7 unchanged (boot 3, a battery at 66%, now also says the setting, and nothing else is done) |

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
