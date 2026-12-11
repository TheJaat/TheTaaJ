# power's route answers read before its kinds (k14-route-first, K14)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `devices-ops-renumber` (TheTaaJ 93c31196c). TheKernel is unchanged (187919e). Approved by the coordinator after the merge plan found the bug (`docs/merge-plans/devices.md`, D).*

None of TheJat-WSL's files: init's K14 routing (`Routes`) is the devices lane's. The service order is untouched.

## Why

init reads two kinds of message from power on one channel:
- **power's own messages**, each starting with a kind byte: the button (K15); and on the power stack, `BATTERIES` (7), `WOKE`, `HIBERNATE`, and the text answers to `lid` and `suspend`;
- **the answers to `Route`** (K14), which have no kind byte: the route, eight bytes little-endian, or nothing.

A route's first byte is the low byte of its GSI. Once the K14 stack is merged with the power stack, a route to GSI 7 starts with 7, which is `BATTERIES`. init would hand it to the shell as a battery answer and never release the held driver: that driver would start only at the 10 s deadline, without its pin. Each stack passes its own tests; the merge plan's trial found it by reading the merged code.

## What changed

- **`devices::route_answer::is_route(length, owed)`**: a message of 0 or 8 bytes is a route while any route is owed. None of power's other messages is 0 or 8 bytes long: `BATTERIES` is 13, the rest one byte or text. It is host-tested in `a_route_to_gsi_7_is_a_route_and_not_a_battery_answer`: a real GSI-7 route (first byte 7), an empty answer, 13, 1 and 31 bytes, and nothing taken as a route when none is owed.
- **`Routes::owed()`**: routes asked and not yet answered, plus late answers still to come.
- **init:** right after receiving from power, a route is taken first, while one is owed. Only then are power's kinds looked at. On this stack that is only the button. When the power stack is merged, its checks come after this one, as devices.md D says.


## power's messages to init, and their sizes

The coordinator asked whether any other message of power's to init is exactly 0 or 8 bytes long: one would be taken as a route while routes are owed. I read every `send(requests, ...)` in `user/src/bin/power.rs` at the power stack's tops (`power-usb-1`, `hibernate-key-1`; the merged whole). Power sends init only these:

| Message | Sent by | Size |
|---|---|---|
| `BUTTON` (3) | the power button, a lid's close set to `off` | 1 byte |
| `HIBERNATE` (4) | a lid's close set to `hibernate` | 1 byte |
| `WOKE` (5) | back from S3 | 1 byte |
| `Batteries` (7, protocols::power) | the answer to `BATTERY` | 13 bytes: the kind, 4 x u8, 2 x u32 |
| `lid` and `usage: lid` | the answer to the shell's `lid` | text, at least 16 bytes ("lid: nothing is done") |
| `suspend: ...` | the answer to `suspend` | text, at least 14 bytes ("suspend: slept") |
| `act`'s refusal | an unknown request, or a refused switch-off or reset | text, at least 18 bytes ("an unknown request") |
| the route (K14) | the answer to `Route` | 8 bytes, or 0 |

Power's events (`Event`) and `Hold`/`Ready` go on the watchers' own channels, not this one, and power sends init no empty message and no acknowledgement. So no message collides with a route by its length, and routes are told apart by length, not tagged.

This holds only while it stays true. A new message to init of exactly 0 or 8 bytes would be taken as a route while one is owed. If one is ever needed, give `Routed` a kind byte instead: a change to `power.idl`, TheJat-WSL's. `devices::route_answer`'s comment says so too.

## How I checked it

- devices' host tests: 26 pass.
- init builds.
- Boot tests: for the night (`prt64-test`, `thermal64-test` after the merge).

## Bugs

1. **A route to GSI 7 would be read as BATTERIES once the two stacks are merged.**
   - **Evidence:** reading the trial merge's `init.rs` (devices.md, D): the power stack checks `said.first() == Some(&BATTERIES) && n > 1` before K14 looks at `n == 8`.
   - **Cause:** route answers carry no kind byte. That was fine while the only other message was the 1-byte button.
   - **Fix:** routes first, while owed (`devices::route_answer`).
   - **Proof:** the host test, with a real `abi::device::route(7, ...)`. A boot cannot show it: QEMU's q35 routes PCI pins to GSIs 16 to 23.

## Testing note

- `prt64-test` must pass as before: its routes are GSIs 16 to 23.
- If a held driver on real hardware is started "without INTx#" at the 10 s deadline while power did answer, check `routes.owed()` and the message's length.
