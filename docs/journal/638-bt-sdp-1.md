# bt-sdp-1: SDP read strictly - a classic HID device's record, and a fuzz target

Branch `bt-sdp-1`, MaK-WSL/devices (Track E), 2026-12-11, TheTaaJ only (the kernel is unchanged: TheKernel at `be5663f`, bt-3's). K219, a step before bt-6. Stacked on `bt-4`. Merge order: `bt-4`'s order, then `bt-4`, then this.

## Why

A classic Bluetooth keyboard or mouse (HID over L2CAP, bt-6) says what it is through SDP, the Service Discovery Protocol:
- its L2CAP channels;
- whether it is a boot device;
- its report descriptor.

SDP is a tree of typed, self-sized "data elements", sent by the remote device and possibly cut into pieces with a continuation state between them. Every part of that is the device's say. Other stacks have had remote bugs exactly there: BlueBorne's information leak (CVE-2017-1000250) was BlueZ's SDP server trusting a continuation state.

This needs no crypto, so it can be built while bt-5 waits on TheJat-WSL's answer (mailbox post 160). The coordinator's conditions (2026-12-11):
- nesting depth, element count and the joined answer's size capped;
- the continuation state opaque, at most 16 bytes, only echoed, with its rounds capped;
- the HID descriptor list untrusted - size-capped, given to the existing HID report parser, never used for a buffer's size;
- both the element parser and the reassembly fuzzed.

## What changed

**`bluetooth::sdp`** (new; SDP is big-endian), client side only: this host asks a device what it is.
- **Data elements** (Core, volume 3, part B, 3):
  - `read` takes one element from the front of the bytes: nil, unsigned and signed integers (1 to 8 bytes; 16 as `Wide`), UUIDs (16, 32 or 128 bits, the short ones put on the base UUID), text, booleans, sequences, alternatives and URLs.
  - Every type is held to the sizes it may have. A nil with a size, a two-byte boolean, an eight-byte UUID, text of a fixed size, a sequence of a fixed size, an integer with a length byte, or an unknown type is `Malformed`. A length past the end is `Short`.
  - Sequences are not copied: `Sequence` walks them as they are read.
  - Nesting is at most `DEPTH_MAX` (8). A HID record's deepest is four.
  - One walk reads at most `ELEMENTS_MAX` (1024) elements, counted by a `Budget` shared by the whole walk. Past it: `TooMany`.
- **PDUs** (4):
  - `search_attributes` writes a Service Search Attribute request: one UUID, the attribute range, the continuation state.
  - `piece` reads its answer:
    - the header's length must be exactly what follows;
    - the transaction must be the one asked;
    - the byte count must lie within the parameters;
    - the continuation state is at most `CONTINUATION_MAX` (16) bytes, with nothing after it;
    - an Error Response becomes `Error::Server(code)`;
    - any other PDU is `Unexpected`.
- **`Collector`** joins an answer's pieces into a fixed buffer of `COLLECTED_MAX` (8192) bytes, in at most `ROUNDS_MAX` (16) rounds; past either, the search fails (`TooLong`, `TooManyRounds`). The state is copied as bytes and sent back unchanged in the next request: never read, never used for a size or a place. An answer to a request not sent is `Unexpected`.
- **`HidRecord::find`** reads a joined answer: one sequence of records, each a sequence of attribute id and value pairs.
  - The first record whose service classes include HID (0x1124) is the device's. From it come:
    - its control PSM (the protocol descriptor list's L2CAP parameter);
    - its interrupt PSM (the first additional protocol descriptor list's);
    - its name;
    - its subclass;
    - the boot device, reconnect initiate, normally connectable and virtual cable flags;
    - its report descriptor: the HID descriptor list's first descriptor of type 0x22.
  - An attribute of the wrong shape is an error, not skipped. Attributes not read are walked and checked all the same, so a malformed record is refused whole.
  - The report descriptor is at most `hid::report::DESCRIPTOR_MAX` (4096) bytes, else `TooLong`. It is kept as a slice of the answer, and is only read by `hid::report::Descriptor::parse` (`HidRecord::report`), which has its own bounds.
- **`HidRecord::offers_keyboard`**, for bt-5 and bt-6's pairing policy (a Just Works bond is never a keyboard's - bt-3's design). It is true if:
  - the descriptor has a keyboard application collection;
  - or the subclass says keyboard (bit 6);
  - or the descriptor cannot be read: unknown counts as a keyboard.
- `bluetooth` now depends on `hid` (no_std, no allocation).

**The fuzz target `bt_sdp`:**
- **Chooser 0:** elements walked whole.
- **Chooser 1:** a joined answer searched for a HID record, its descriptor given to the HID parser, `offers_keyboard` asked.
- **Chooser 2:** an answer in pieces through a `Collector`.
  - Each piece is either a whole fuzzed PDU, or made into a well-formed response from fuzzed lists - repeated up to 32 times, so that the size cap is reached - and a fuzzed state.
  - Checked: the rounds stay within their cap, the joined answer within its size, and every request holds the last state exactly; a whole answer is searched as in 1.
- `tools/fuzz.sh` seeds it with a HID mouse's record: as elements, as an answer, and as an answer in two pieces with a state between them.

## Bugs

None found in the code that was already there. The fuzz run found nothing in the new code.

## How I checked it

- **Host tests,** `bluetooth`: 42 (34 before), 8 of them new for SDP:
  - **Elements:** every type read, including 16- and 32-bit lengths. Seven malformed and five short elements refused.
  - **Bounds:** nesting of 8 read and of 9 refused; 2000 elements refused, and exactly 1024 read.
  - **Request:** a Service Search Attribute request byte for byte as the specification lays it out, and with a continuation state.
  - **PDUs** read strictly: another transaction's answer, a short PDU, a longer one, a byte count past the parameters, a state of 17 bytes, another PDU id, the server's error.
  - **Collector:** a keyboard's record in three pieces with states between them - each request echoes the last state byte for byte, the pieces are joined, and the record is read whole. An answer that never ends is cut at 16 rounds; one of more than 8192 bytes is refused.
  - **HID records:**
    - a mouse's (no keyboard);
    - a "mouse" whose subclass says keyboard, and one whose descriptor can't be read - both counted as keyboards;
    - a descriptor of 4097 bytes refused;
    - a record that isn't HID's skipped for the next;
    - eight wrong shapes refused;
    - an empty answer, an answer that isn't a sequence, and bytes after the answer.
- **Fuzzing:** `FUZZ_JOBS=1 nice -n 19 tools/fuzz.sh run 120 bt_sdp`: 120 s, coverage 490, 509 inputs kept, no crash.
- **Builds:** `user` with `cargo check --release --bins` for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`, no warnings.
- Nothing runs this yet: btd uses it from bt-6. No boot was run (development only today).

## Left

- **bt-6:** btd asks a classic device's SDP over an L2CAP channel to PSM 1 - Policy has SDP at no security, so it can be asked before pairing - and opens the HID channels the record names, after pairing.
- **An SDP server,** saying what this host offers: when a profile needs one.

## Testing note

- Host-only: `cd bluetooth && cargo test` and `tools/fuzz.sh run 60 bt_sdp`. No boot test changes. Nothing on the system uses `bluetooth::sdp` yet.
