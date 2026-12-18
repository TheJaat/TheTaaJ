# usb-tt-1: a high-speed hub's think time and its translator per port, told to the controller (K2)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-18. On `usb-hub-deep-1` (d908f5062). TheTaaJ: usb/src/descriptor.rs, usb/src/device.rs, usb/src/xhci.rs, usb/src/tests/mod.rs, usb/src/tests/sim.rs. No kernel, ABI or test-script change; no `[usb]` log line changed.*

## Why

usb-hub-deep-1's "What is still missing" left two parts of a high-speed hub's transaction translator (TT) unsaid to the controller: its think time, and multi-TT. Both are in the slot context (xHCI 6.2.2) and both only matter on a real PC - QEMU's `usb-hub` is full speed, so no boot has a translator.

- **TT Think Time (TTT).** A TT needs some full-speed bit times between two transactions it sends downstream: 8, 16, 24 or 32, as the hub's descriptor says (wHubCharacteristics bits 6:5, USB 2.0 11.23.2.1). The controller schedules split transactions with the slot context's TTT, which has the same encoding. It was always 0, the shortest: a hub that needs more would get transactions closer together than it can take.
- **Multi-TT.** A hub whose device protocol is 2 has a TT per port, but starts in its single-TT setting; its interface's alternate setting 1 (protocol 2) turns them on (USB 2.0 11.23.1). With one TT, every full- and low-speed device on the hub shares 12 Mbit/s and one periodic schedule; with one per port, each port has its own. Linux's hub_configure chooses it (`usb_set_interface(hdev, 0, 1)`, `hub->tt.multi`) and its xHCI driver sets MTT on the hub and on each device behind it.

## What changed

- `descriptor::hub` returns (ports, power-on time, think time); the think time only from a USB 2 hub descriptor (USB 3's bits 6:5 are reserved: 0).
- `descriptor::Device` has `protocol` (bDeviceProtocol); `descriptor::multi_tt_interface` finds the interface whose alternate setting 1 is class hub, protocol 2 (`configuration` skips alternate settings, so it reads them itself), and `HUB_MULTI_TT` (2).
- `device::set_up`: for a high-speed device of protocol 2 that has that setting, the interface is passed to `set_up_hub`, which sends SET_INTERFACE(interface, 1) after the hub descriptor and before the controller is told it is a hub, as Linux does. A hub that refuses the setting stays single-TT (Linux: "Using single TT").
- `Controller::make_hub(slot, ports, think_time, multi_tt)`: both kept only for a high-speed hub (xHCI 6.2.2: TTT and MTT for a hub are valid only for a high-speed one), then Configure Endpoint as before.
- `Slot` has `think_time` and `multi_tt`. A device addressed through a translator inherits MTT from that translator's hub (xHCI 6.2.2: MTT is also set "if this is a Low-/Full-speed device or Full-speed hub and connected to the xHC through a parent High-speed hub that supports Multiple TTs and the Multiple TT Interface of the parent hub has been enabled"). Since usb-hub-deep-1, a device behind a full-speed hub has the high-speed hub as its translator, so the inheritance is right at any depth.
- `input_slot_and_ep0` writes MTT (dword 0 bit 25) and dword 2 whole: TT Hub Slot ID 7:0, TT Port Number 15:8, TTT 17:16 (checked against the existing layout: route 19:0, speed 23:20, Hub 26, context entries 31:27 in dword 0; root port 23:16 and ports 31:24 in dword 1).
- TT Hub Slot ID and TT Port Number, as usb-hub-deep-1 writes them, are what a multi-TT hub needs too: the port of the high-speed hub the device's branch hangs from, which with a TT per port names the TT.
- The simulator: hub descriptors carry `hub_characteristics`; every Address Device and hub Configure Endpoint's slot context (dwords 0-2) is kept per device; it now checks a high-speed hub's TTT against its descriptor and its MTT against SET_INTERFACE, a slow device's MTT against its translator hub's setting, and a slow device's translator against the **nearest high-speed hub** on its route - before it looked only at the last hub, and would have refused usb-hub-deep-1's right translator behind a full-speed hub.

## Bugs

**The simulator would have rejected the right translator for a device behind a full-speed hub behind a high-speed one.**
- *Evidence:* sim.rs Address Device took only the last hub on the route: for a full-speed hub there, it asserted dword 2's low 16 bits were 0 ("a translator where none is needed") - the old driver behaviour usb-hub-deep-1 fixed. No simulated test had that shape, so it never fired; this branch's multi-TT test (a mouse behind a full-speed hub on a high-speed hub) is the first.
- *Cause:* the simulator's check was written with the driver's old rule.
- *Fix:* it takes the nearest high-speed hub on the route and its port.
- *Proof:* `a_multi_tt_hub_is_used_with_a_translator_per_port` passes through it with (hub slot, port 3) for the mouse.

No driver bug found beyond the two missing features above (which were known, not bugs: 0 and single-TT are safe defaults on most hubs).

## Tests

- usb's host tests: 129 pass (three new):
  - `hubs_say_their_think_time_and_multi_tt_setting`: think time 0-3 from wHubCharacteristics with other bits set around it; USB 3's reserved bits give 0; `multi_tt_interface` for a multi-TT, single-TT, wrong-protocol, cut-short and broken configuration.
  - `a_high_speed_hubs_think_time_reaches_its_slot_context`: TTT 0..3 in the hub's Configure Endpoint slot context; no SET_INTERFACE, no MTT for a single-TT hub.
  - `a_multi_tt_hub_is_used_with_a_translator_per_port`: SET_INTERFACE(0, 1) sent once; the hub's MTT and TTT 2; a full-speed keyboard on port 2 (MTT, TT (hub, 2)); a full-speed hub on port 3 and a low-speed mouse behind it (MTT, TT (hub, 3) for both, the full-speed hub's own Configure Endpoint keeping MTT, no TTT); a hub claiming protocol 2 with no alternate setting: no SET_INTERFACE, no MTT, none below it.
  - The existing hub tests (`a_keyboard_behind_a_hub_is_enumerated_through_it`, `behind_a_high_speed_hub_slow_devices_use_its_translator`, the USB 3 hub tests) pass under the simulator's new checks.
- Mutations, each caught: `make_hub` dropping the think time (two tests fail); a translator's MTT not inherited (the multi-TT test fails in the simulator's check); the device protocol never matching (no SET_INTERFACE: the multi-TT test fails).
- `usb`'s clippy release build: no warnings. The tests' two warnings (an unused `mut`, `Memory::pages`) are older.
- journal-check, lanes-check.

## What is still missing

- A hub that refuses SET_INTERFACE(alt 1) is not in the simulator (it would need a refusing mode); the fallback is two lines, `is_ok()` deciding MTT.
- K2's real-hardware part, now for this too: a real PC with a multi-TT high-speed hub (most 4- and 7-port USB 2 hubs are) and several full-speed devices on it.

## The goals

Hubs on a real PC driven as their makers meant: a multi-TT hub's ports each with their own 12 Mbit/s for keyboards, mice, audio, and no hub given split transactions faster than its translator can take them.

## Testing note

No boot covers the changed path: QEMU's `usb-hub` is full speed (no translator, TTT and MTT stay 0), so `usb64-test` and `usb-two64-test` should pass unchanged and their `[usb]` lines are untouched. On a real PC: a full-speed keyboard and mouse on a multi-TT USB 2 hub both work; a log of the hub's slot context would show MTT 1.
