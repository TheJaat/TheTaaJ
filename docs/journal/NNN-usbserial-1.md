# usbserial-1: USB serial adapters, a class driver of their own (K78's classes)

Branch `usbserial-1`, on `main`. MaK-WSL/devices (Track E), 2026-12-10. Built in small pushed parts; this entry grows with them.

## Why

A laptop has no COM1. On the real-PC days (K3) the kernel's log and a console go out of a USB serial adapter, as they do on Linux with `console=ttyUSB0`. K78 made USB a bus with class drivers (`usbhid`, `usbstorage`); this is a third class driver, `usbserial`. Searched first: no earlier work on any branch (`usbserial`, CDC-ACM, FTDI).

The coordinator's rules (2026-12-10):

1. **Untrusted input.** Anyone can plug an adapter in, so its input is treated like any other untrusted keyboard. It gets the same console and login rules as COM1, never a shell without them. By default an adapter shows the log only, until a setting turns input on.
2. **Bounded.** The adapter's buffers have a fixed size.
3. **Unplug mid-write** is host-tested.

## Part 1: what an adapter is, how it is set up, and the bounded output - host-tested

`usb/src/serial.rs` (new; pure, no controller):

- `adapter(vendor, product, configuration)` finds the two common kinds.
  - **FTDI** (vendor 0x0403; FT232R, FT2232, FT4232, FT232H, FT230X). QEMU's `usb-serial` is an FT232R. It has one vendor-specific interface with a bulk endpoint each way. A vendor-specific interface means nothing by itself, so FTDI is known by its IDs.
  - **CDC-ACM** (most other adapters and boards): a control interface (class 2, subclass 2) and a data interface (class 0x0A) with the bulk endpoints.
- `setup(found)` gives the control requests that set an adapter to 115200 baud, 8N1, no flow control, as COM1 is.
  - FTDI: reset, no flow control, the baud rate, the data format. `ftdi_divisor` gives the rate as a divisor of the 3 MHz clock, in eighths, coded as FTDI's AN232B-05 says. The port index is 0 on single-port chips and 1 on the first port of a dual or quad chip, where the rate's index bit moves up a byte (as Linux's `ftdi_sio` does).
  - CDC: SET_LINE_CODING (`line_coding()`, 7 bytes) and SET_CONTROL_LINE_STATE with DTR and RTS raised (many boards send nothing until they are).
- `received(flavour, bytes, packet)`: FTDI begins each packet it sends in with two status bytes, which are taken out in place. A packet size of 0 cannot make it loop.
- `Gate::from_command_line`: input is read only if the boot's command line has the word `usbserial=input`. Otherwise it is drained and dropped. The command line is the boot menu's (K133): whoever can change it already has the machine. With input on, the adapter is a terminal under COM1's rules (part 3).
- `Outbox`: what waits to go out, at most `OUTBOX` (8 KiB). When a write does not fit, the oldest bytes give way and are counted. `lost_note` says the count in the stream (`[lost N bytes]`) once there is room.
- `Writer`: one piece in flight at a time. A part sent leaves the rest to be sent again. A failed transfer drops its piece (counted) so one bad transfer cannot stop the stream. `gone()`, the adapter pulled out, drops what was in flight and what waited, and from then on every write is refused at once (`Written::Gone`): nothing waits for the adapter and nothing grows.

## Part 2: the bus sets adapters up, host-tested in the simulator

- `usb/src/device.rs`: `set_up` asks `serial::adapter` first. An adapter is configured, its bulk endpoints are set up, and it is given `serial::setup`'s requests (CDC's line coding as the data stage) by the bus, so the class driver never names a control request (as with sticks). `Attached::serial` carries its pipes, its kind and its bulk IN packet size. An adapter that refuses its settings is not driven, and `storage_problem` says why.
- `usb/src/class.rs`: `What::Serial { pipes, flavour, packet }`, kinds 4 (FTDI) and 5 (CDC-ACM) in `Attached`'s encoding. The round-trip test covers both, and covers them cut short.
- The simulator: `make::ftdi()` (QEMU's usb-serial: FT232R, 64-byte bulk endpoints, full speed) and `make::acm()` (a control and a data interface, high speed). Both accept the set-up requests only after SET_CONFIGURATION, and either can be told to refuse one.
- New tests: `the_bus_sets_adapters_up_as_it_attaches_them` (each kind: pipes, kind, packet size, and exactly its set-up requests in order); `an_adapter_that_refuses_its_settings_is_not_driven`.

The `usb` program does not hand adapters on yet: that is part 3, with `usbserial` itself.

## Bugs

1. **Part 2 was pushed with `usbhid` not building.** `usbhid` matches `What` exhaustively, and part 2 added `What::Serial` without the arm.
   - Evidence: `cargo check --bin usbhid` gave E0004, ``What::Serial { .. }` not covered``. That check ran in the same command as the commit and push, and its result was read only after the push.
   - Cause: I checked only `usb`, `usbhid` and `usbstorage` together, and pushed in the same step instead of after reading the check.
   - Fix: `usbhid` ignores adapters as it ignores sticks.
   - Proof: `cargo check --release --bins` for x86_64 and AArch64 is clean.
   - From now on, every user program is checked, and the result read, before a commit.


`cargo test` in `usb`: 46 passed - part 1's 7 and part 2's 2 in `tests/serial.rs`, and `Attached`'s round trip with both adapters. `cargo check --release --bins` (every user program) for x86_64 and AArch64: clean.
- Finding adapters: FTDI by its IDs and not otherwise; CDC-ACM with and without its parts; a stick is not an adapter.
- The divisors (115200, 9600, 38400, a 3/8 fraction) and both kinds' requests.
- FTDI's status bytes.
- The gate: off by default; the whole word only.
- The outbox: bounded, a write bigger than all of it, the loss note.
- A writer's pieces, partial sends and failures.
- The coordinator's case: `an_adapter_pulled_out_mid_write_refuses_everything_after`.

## Testing note

Host tests, done: `cargo test` in `usb`, 46 passed. No boots: no program hands adapters on yet (and no night test on 2026-12-10).
