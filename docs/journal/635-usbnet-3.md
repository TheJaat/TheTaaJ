# usbnet-3: RNDIS, the last choice, on an allow-list

Branch `usbnet-3`, MaK-WSL/devices (Track E), 2026-12-10, in TheTaaJ only (the kernel is `usbnet-1`'s). It is stacked on `usbnet-2`. Merge order: `usb-suspend-1`, `hub-suspend-1`, `usb-hid-report-1`, `usbnet-1`, `usbnet-2`, then this.

## Why, and why it is safe enough here

Older Android phones tether over USB with RNDIS (Microsoft's Remote NDIS) only, and some adapters speak nothing else. RNDIS is not a framing but a remote procedure call protocol for Windows' network driver interface. Its full form has dozens of object identifiers, out-of-band data and per-packet information, each one more parser of what a device says, with offsets and lengths everywhere.

Linux has had to fix memory-safety bugs in its RNDIS drivers repeatedly: integer overflows in a query's answer, in the wireless variant, and in packet headers, on the host and the gadget side. Its developers have proposed disabling host RNDIS altogether as unsafe by design.

What makes it acceptable here:
- **An allow-list.** This driver speaks the least a network card needs (listed below) and refuses or ignores everything else. Nothing a device says is read past what the list names.
- **Limits checked.** Every field it does read is bounds-checked against what came, in `usb::rndis`, host-tested and fuzzed.
- **Buffers sized by this driver.** No buffer is sized from the device's numbers.
- **Isolation.** It runs in two programs of their own, usb and usbnet, not in the kernel.
- **Last choice.** RNDIS is the last choice (`device::network_rank`): NCM, then ECM, then RNDIS. A device offering ECM or NCM is never spoken to in RNDIS. QEMU's usb-net, which offers RNDIS first, is still driven as ECM.

## What is accepted and refused

| | Accepted | Refused or ignored |
|---|---|---|
| Control interface | CDC 2/2/0xFF (QEMU, Android; Linux's cdc-acm leaves it alone as RNDIS), wireless controller 0xE0/1/3, miscellaneous 0xEF/4/1; a Union naming its data interface; that interface's one setting with bulk IN and OUT | CDC-ACM modems (2/2/1-6); no Union: refused, the log says why |
| Sent by the host | INITIALIZE (once), QUERY of OID_802_3_PERMANENT_ADDRESS (once), SET of OID_GEN_CURRENT_PACKET_FILTER (directed, all multicast, broadcast; once), KEEPALIVE's completion, PACKET messages | nothing else, ever |
| INITIALIZE's completion | at least 52 bytes and inside what came; the request ID; success; major version 1; medium 802.3 | anything else: not driven. Its address family list is never read |
| …its limits (untrusted) | MaxTransferSize 1558 (a full frame's message) to 1 MiB; MaxPacketsPerTransfer 1 to 1024; PacketAlignmentFactor 0 to 7 (RNDIS's most). Each then clamped to what this driver does: one packet a transfer, at most 1559 bytes | under or over those: refused as unable or absurd |
| QUERY's completion | success; exactly 6 bytes; their offset (from byte 8, overflow-checked) past the 24-byte header and inside the message; an address that is not multicast or all zeros | anything else: not driven. An address is never made up |
| SET's completion | success | refusal: not driven, because without its filter an RNDIS device passes nothing |
| While waiting for a completion | "none yet" (a zero byte), indications and others' completions: skipped, asked again 20 ms apart for up to a second | HALT, RESET or RESET's completion: not driven |
| After set-up (usb fetches each message when the interrupt endpoint says one waits; at most 4 a time) | INDICATE_STATUS media connected or disconnected (passed to usbnet as ECM's link notification); KEEPALIVE of exactly 12 bytes (answered) | HALT, RESET or RESET's completion from the device: **dropped cleanly** (below). Anything else: ignored, never read past its type and length |
| PACKET messages in (`rndis::packets`) | each header whole, type PACKET, MessageLength from 44 up to what is left; DataOffset (from byte 8, overflow-checked) past the header, the frame inside its message, 14 to 1514 bytes; up to 64 a transfer; a few (under 8) zero bytes after the last, some devices' padding instead of a zero-length packet | out-of-band data or per-packet information (any non-zero offset, length or count); anything else wrong: the **whole transfer** dropped, the first logged with why, the rest counted |
| PACKET messages out (`rndis::packet_out`) | one frame each, no out-of-band data or per-packet information; a message that would fill its last bulk packet gets one byte more inside it, so it always ends short (no zero-length packet, which some RNDIS devices take badly; Linux pads too) | - |

**Dropped cleanly.** On a HALT or RESET from the device after set-up:
1. usb logs `[usb] port P: the RNDIS adapter: it halted itself - dropped (not driven until plugged in again)`.
2. It tells usbnet `NetDropped` (a new class message, 13), then lets the device go: its slot is disabled and usbnet gets `Detached`.
3. usbnet logs `[usbnet] port P: the adapter was dropped by usb - starting again` and exits. init starts it again, with nothing of the old state, and the link is down until an adapter comes.

**Framing in the class protocol.** `What::Network`'s `ntb: Option<NtbLayout>` (usbnet-2) became `framing: net::Framing`, one of ECM, NCM(layout) or RNDIS: 0, 1 with the layout, or 2 on the wire. Anything else is refused.

## Bugs

1. **The fuzz script's seed for RNDIS broke the script.**
   - Evidence: `tools/fuzz.sh run 120 usb_net` said `104: Syntax error: "(" unexpected`.
   - Cause: a comment inside the single-quoted Python of `seed()` had an apostrophe ("QEMU's"), which ended the shell's quoted string.
   - Fix: the comment reworded.
   - Proof: `sh -n tools/fuzz.sh` passes, and the 120 s run completed (below).

## How I checked it

- `cargo test` in `usb`: 92 passed, 11 new in `tests/rndis.rs`:
  - found in its three classes, not in a modem, refused without a Union;
  - the INITIALIZE answer table above, case by case, with the clamping;
  - the address answer: offsets in the header, past the end, wrapping round; multicast; zeros;
  - what it says later;
  - packets: every field wrong, one at a time; a good packet then a bad one; trailing bytes; too many; past 8 KiB;
  - every frame length sent, in packets of 64, 512 and 1024, never filling its last packet and read back;
  - QEMU's usb-net still ECM, never spoken to in RNDIS;
  - a phone with RNDIS only set up past "none yet" and an indication, exactly INITIALIZE, QUERY, SET sent;
  - five phones refused;
  - keepalives answered, links passed, halts and resets dropped, at most 4 messages a time;
  - packets both ways;
  - a fuzz test of 50,000 rounds.
- The class protocol tests cover RNDIS framing and `NetDropped`.
- `fuzz/usb_net` has RNDIS cases (choosers 5 and 6, seeded): 120 s, coverage 347, no crashes.
- `cargo check --release --bins` for x86_64 and AArch64: clean. Clippy: nothing new.

## Boot tests

QEMU's usb-net offers ECM besides RNDIS, and ECM is preferred, so a boot reaches RNDIS only with a knob to prefer it. None was added: a setting that makes the driver choose the riskier protocol is not one to ship for a test. So RNDIS is tested in the simulator, which answers as QEMU's hw/usb/dev-network.c does, including its "none yet" zero byte.

`make usb64-test` must still log `CDC-ECM adapter` for usb-net, with no RNDIS message sent.

## Left

- A real phone with RNDIS only, on real hardware.
- Once `desktop-3`'s 16 startup handles are on `main`: the usbnet link as a plain startup handle (see usbnet-1's journal).

## Testing note

Host tests, done: `usb` 92 (11 new RNDIS tests, fuzzing included), the class protocol's, `fuzz/usb_net` for 120 s with RNDIS cases, `cargo check --bins` for both CPUs. Boot test, for the next night: `make usb64-test` (usb-net still ECM; RNDIS is never spoken to while ECM is offered).
