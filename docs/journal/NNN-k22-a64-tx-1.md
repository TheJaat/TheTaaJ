# AArch64's log by the PL011's transmit interrupt (k22-a64-tx-1, K22)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. From main (c0a3b1f37). TheKernel: branch `k22-a64-tx-1`, from its main (f077e10).*

## Why

K22 has two finished parts:
- entry 263: the tick writes the log while the port's queue is empty;
- entry 317: the PC's COM1 writes programs' output by its transmit interrupt, so the idle loop and the tick no longer wait on the line.

AArch64 was the part left. The PL011 has one interrupt line for everything, and that line was the `serial` driver's, for receiving. So AArch64 programs' output went out only from the tick and the idle loop.

The coordinator's conditions:
- panic, early-boot and gdb-stub output keep polling the queue and never wait on the interrupt;
- only the kernel writes IMSC, under one lock, read-modify-write;
- a serial driver that ends while it has been told about bytes leaves receiving off, and its successor's first wait switches it on again, host-tested;
- the serial-heavy AArch64 boots are on the night list.

## What changed

- **`kernel64::pl011` (new, host-tested):**
  - IMSC's bits.
  - `Mask`: the mask's two halves. `transmit(on)` and `receive(on)` each change their own bits and return the whole value to write.
  - `cause(MIS)`: sorts an interrupt into transmit, receive and other.
  - IFLS `LEVELS`: the transmit trigger at an eighth, so at most 4 bytes are queued when it fires and `TRANSMIT_ROOM` = 28 bytes may be written without looking. The receive trigger stays at a half, where the port starts.
- **`arch/aarch64/pl011.rs`:**
  - **`MASK`:** an `IrqLock<Mask>`. `change_mask` is the one place IMSC is written after `init`.
  - **`take_line`** and **`line`.**
  - **`transmit_interrupt`** and **`receive_interrupt`.**
  - **`transmit_room`:** the raw transmit status.
  - **`fill`:** up to 28 bytes, each `\n` as `\r\n`. It still checks for room before each byte, because a polled writer on another CPU may be filling the queue too.
  - **`interrupt(told)`:** reads MIS and clears any other cause. On receive, it switches receiving off and then tells the driver's line. On transmit, it calls `console::transmit_ready`.
  - **`init`** writes IFLS.
  - **`write_bytes`**, the polled path every kernel message takes, is unchanged.
- **`arch/aarch64/mod.rs`:**
  - **`take_console_line(machine.serial)`,** called after the GIC is set up: it takes the line from the device tree, enables it at the GIC for good, and calls `console::transmit_by_interrupt`. It logs `[serial] the port's interrupt 33 is the kernel's: ...`. Without an interrupt in the tree, or with one the GIC lacks, it says so and the tick keeps writing as before.
  - **`console_room`, `console_transmit_interrupt`, `console_fill`:** now real on AArch64.
  - **The IRQ handler:** for the port's line it calls `pl011::interrupt` and doesn't disable the line at the GIC.
- **`controller.rs`:**
  - `wired()` for the port's line allocates the driver's line and leaves the GIC alone.
  - `rearm()` for it switches the receive half on, in place of `gic::enable`. That runs on every wait with nothing pending, so a restarted driver's first wait switches receiving on.
- **`console.rs`:** `transmit_ready` asks `arch::console_room()` rather than `console_empty()`.
  - On the PC, `console_room` is `console_empty`, so nothing changes there.
  - On the PL011, the transmit interrupt comes with up to 4 bytes still queued. Asking for an empty queue would turn the interrupt off and on in place of writing, and on a level line, with the raw status still set, it would come again at once, over and over until the queue emptied.
- **`selftest::serial`:** it now runs its check on AArch64 too, and its wording says "the port's", not "COM1's".
- **`user/src/bin/serial.rs`:** no longer writes IMSC (one write would undo the kernel's transmit half). It still clears the receive timeout (ICR, write-one-to-clear: no read-modify-write, no clash).
- **`aarch64-test.sh`:** every boot with a GIC needs the line-taken message and `[selftest] serial: N bytes by M transmit interrupts`, with M at least 1.

## How I checked it

- **Host tests:** 3 new in `kernel64::pl011`, all passing:
  - `one_half_of_the_mask_never_undoes_the_other`;
  - `a_driver_that_ends_leaves_receiving_off_until_the_next_one_waits`, the coordinator's case: bytes arrive and receiving goes off; the driver ends; the log's half switches off and on meanwhile and receiving stays off; the next driver's wait switches it on again;
  - `an_interrupt_is_sorted_by_its_masked_status`.

  All kernel host tests pass.
- The kernel builds for AArch64 and x86_64, and the `serial` driver for AArch64, with no warnings. Clippy's unsafe-block lints pass on both.
- `sh -n` passes on `aarch64-test.sh`.
- **Boot tests:** for the night. These are in TEST64_PARTS and type over the serial line, so they exercise both halves at once:
  - `aarch64-test` (the new checks; its typing boots);
  - `aarch64-keys-test`, `aarch64-edit-test`, `aarch64-stall-test`, `aarch64-menu-test`;
  - `aarch64-uefi-test`, `aarch64-log-test`, `aarch64-trace-test`.

  On the PC, `boot64-test`'s serial self-test should be unchanged.

## Bugs

None found in this step.

## Testing note

- In an AArch64 boot log, `[serial] the port's interrupt 33 is the kernel's: its transmit half writes programs' output (K22)` means the line was taken. After it, `[selftest] serial: N bytes by M transmit interrupts in T ticks; A lost ones asked again`.
- **If AArch64 typing stops responding:** check that IMSC's receive bits come back on. Every wait on the serial driver's line goes through `controller.rearm` → `pl011::receive_interrupt(true)`.
- **If output stalls:** the tick's `ask_again` toggles the transmit half when the queue is empty and no interrupt came; the "lost ones asked again" count shows it.
- To see whether this change is the cause: the polled path is untouched, so a kernel built without the `take_console_line` call behaves as before.
