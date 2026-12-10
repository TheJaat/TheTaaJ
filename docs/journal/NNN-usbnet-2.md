# usbnet-2: phone tethering over USB - CDC-NCM, its blocks checked whole

Branch `usbnet-2`, MaK-WSL/devices (Track E), 2026-12-10, in TheTaaJ only (the kernel is `usbnet-1`'s). It is stacked on `usbnet-1`. Merge order: `usb-suspend-1`, `hub-suspend-1`, `usb-hid-report-1`, `usbnet-1`, then this.

Searched first (`git log --all`, every branch's files, `docs/items`): no earlier NCM, RNDIS or tethering work.

## Why

`usbnet-1` drives CDC-ECM adapters. Phones tethering over USB, and most adapters newer than ECM, speak CDC-NCM (USB CDC NCM 1.0): ECM's interfaces and descriptors, but frames packed several to a transfer in "NTBs". RNDIS, the other one phones speak, comes after, on its own branch, if it can be read as strictly (see "Left").

## What

**Finding one** (`usb::net::ecm`, in TheTaaJ's `usb` crate):
- A control interface of NCM's subclass (0x0D) is taken as ECM's is.
- It must also have its NCM functional descriptor (0x1A), whose capabilities byte says which form SET_NTB_INPUT_SIZE takes. Without it the adapter is not driven ("it says it is NCM but has no NCM descriptor").
- Where a device offers ECM and NCM in different configurations, NCM is taken (`device::network_rank`).

**Setting it up** (`device::set_up_ntb`, run by usb before the data interface is turned on, as NCM10 6.2 says):
1. `GET_NTB_PARAMETERS`, checked by `net::ntb_parameters`. Every field is the device's:

   | Field | Taken | Refused |
   |---|---|---|
   | the answer | exactly 28 bytes, and wLength says 28 | cut short, or another wLength |
   | bmNtbFormatsSupported | 16-bit offered | no 16-bit |
   | dwNtbInMaxSize | ≥ 2048 (NCM's least); used up to this driver's 8 KiB | under 2048 |
   | dwNtbOutMaxSize | holds one full frame as laid out (≥ 1542 with the usual alignments); used up to 2 KiB | anything smaller |
   | wNdpOutDivisor, wNdpOutAlignment | powers of two from 4 to 256; anything else becomes 4, as Linux does (they only say how the host lays out what it sends, and 4 is what NCM says every device takes) | - |
   | wNdpOutPayloadRemainder | under the divisor; else 0 | - |

2. `SET_NTB_FORMAT(16-bit)`, if the device offers 32-bit blocks too.
3. `SET_NTB_INPUT_SIZE` (the 4- or 8-byte form, as the NCM descriptor says), if its largest IN block is over this driver's.

A device that refuses either request is not driven: it could send blocks bigger than the buffer. Then the data interface is turned on, the packet filter set and the endpoints started, as for ECM.

**Blocks in** (`usbnet`, with `net::Gatherer` and `net::ntb16`):
- Pieces are gathered up to the largest block agreed. A block ends with a short packet, or by reaching that size, which a device sends with no short packet (NCM10 3.8.2).
- `ntb16` checks the whole block before any frame of it is used, and drops it whole at the first thing wrong:
  - the header: "NCMH", 12 bytes, wBlockLength from 12 to what came;
  - each datagram pointer table:
    - 4-aligned, past the header, inside the block;
    - "NCM0" (NCM1 has CRCs, never asked for);
    - wLength at least 16, a multiple of 4, inside the block;
    - ended by (0, 0);
    - at most 8 tables, none repeated (a loop), none overlapping another;
  - each frame:
    - offset and length both non-zero or both zero;
    - 14 to 1514 bytes;
    - past the header and inside the block;
    - not starting or running into any table;
    - at most 64 in a block.
- Bytes after wBlockLength are not looked at.
- The first malformed block is logged with its reason, `[usbnet] port P: a malformed block dropped whole (...) - more are only counted`; the rest are counted.
- A gap in the blocks' sequence numbers is counted as missed blocks, not a reason to drop anything.

**Blocks out:** each frame goes in a block of its own (`net::ntb16_out`). The table is put at the agreed alignment, and the frame at the agreed divisor plus remainder. A zero-length packet follows when the block fills its last packet, unless the block is the device's largest. usb refuses a send longer than the adapter takes (`Network::out_max`), and the class protocol refuses an NTB layout usb would not have agreed (`NtbLayout::checked`), so a broken usbnet cannot make usb send what the device was not promised.

**The class protocol:**
- `What::Network` carries the layout (None for ECM).
- `NetOut` carries up to 2048 bytes (`NTB_OUT_MAX`), so `class::MESSAGE_MAX` is now 2056.

**Logs:**
- `[usbnet] port P: CDC-NCM adapter (vvvv:pppp), address ... - served as nic.usb`;
- on pull-out: the malformed, too-long and broken block counts, and missed blocks.

## Bugs

None found in the code. Two of my own new tests were wrong when first run:
1. **An empty table written 12 bytes long.**
   - Evidence: `a_good_block_gives_its_frames_in_order` failed with `TableLength`.
   - Cause: the test's block builder made a table with no frames 8 + 4 bytes long. NCM10 3.3.1 says a table is at least 16 bytes, two (0, 0)s when empty, and `ntb16` is right to refuse it.
   - Fix: the builder makes tables at least 16 bytes.
   - Proof: the test passes, and the 9-table chain test reaches `Tables` as meant.
2. **The fuzz test reached the frames too rarely.**
   - Evidence: 13 blocks taken in 50,000 rounds.
   - Cause: every mutated block was also cut short, so nearly all failed as `Short`.
   - Fix: a quarter are cut.
   - Proof: the test's own floor (one round in a hundred) passes.

## How I checked it

- `cargo test` in `usb`: 81 passed, 11 of them new in `tests/ncm.rs`:
  - found, and refused without its descriptor;
  - the NTB parameter table above, case by case;
  - a good two-table block;
  - every wrong offset and length, one at a time;
  - blocks sent and read back for six layouts and five frame lengths;
  - gathering: by size, short packet, too long, lost, past 8 KiB;
  - a simulated phone offering ECM and NCM: NCM taken, 16-bit asked for, the 8-byte input size sent while the data interface is off;
  - five phones refused, their data interface never turned on;
  - blocks in, a malformed one dropped and the next unharmed;
  - blocks out with the zero-length rule;
  - a fuzz test of 50,000 rounds over blocks and parameters.
- The class protocol tests cover the layout round trip and its refusals.
- `fuzz/src/bin/usb_net.rs` is a new libFuzzer target (`tools/fuzz.sh run 120 usb_net`: 120 s, 294 inputs in the corpus, no crashes), with a seed block and a phone's parameters.
- `cargo check --release --bins` for x86_64 and AArch64: clean. Clippy: nothing new.

## Boot tests

QEMU 10.2's `usb-net` has RNDIS and ECM only (no NCM), so NCM is tested in the simulator only. `make usb64-test` (q35, usb-net at port 2.3) must still log `CDC-ECM adapter`: QEMU's device has no NCM configuration, so ECM is still the one chosen, and the test's lines are unchanged.

## Left

- **RNDIS** (older Android phones' only USB tethering), on its own branch (`usbnet-3`), only with parsing as strict as this. QEMU's usb-net has it, so it can be boot-tested.
- A real phone, on real hardware.

## Testing note

Host tests, done: `usb` 81 (11 new NCM tests, fuzzing included), the class protocol's, `fuzz/usb_net` for 120 s, `cargo check --bins` for both CPUs. Boot test, for the next night: `make usb64-test` (usb-net still taken as ECM; no QEMU NCM device).
