# irq-share-1: every holder of a shared wired line hears each firing

MaK-WSL, 2026-12-18. K14 (PCI interrupts by their pins) and K249 (Linux's past bugs, checked): a bug the handle and object lifetime audit (k249-lifetime-1) found on the way. On `main` 63ee58680.

## Why

A wired PCI line (INTx, level-triggered) may be shared: two devices' pins routed to one I/O APIC input, each device with its own driver (K14 hands both the same `InterruptLine`: `interrupts::wired_line`). Only a driver can tell whether its device asked, by reading the device's status. So every driver on the line must hear every firing, and the line - switched off by the handler when it fired - may be let through again only when every driver has looked.

## Bugs

**One count for the whole line: the second driver did not hear.**
- **Evidence:** `InterruptLine` kept one `pending: AtomicU64`, and `wait` swapped it to 0 (`interrupts.rs`, `wait`; k249-lifetime-1's journal, "Shared INTx lines"). Two drivers A and B wait on a shared line; B's device raises the pin; the line fires; both wake; A swaps the count to 1 -> 0 and returns; B finds 0 ("another holder took it; wait again") and sleeps without reading its device. A finds nothing on its device and waits again, which lets the line through; the pin is still up, so it fires again - and A and B race for that count once more. B hears late, at the cost of an extra interrupt each time, and can go on missing it while A keeps winning the race. On an edge line, or a device that pulses its pin, B's firing is simply lost.
- **Cause:** a line's count stood for "the line fired", taken by whoever came first, where on a shared line it must stand for "you have not looked since it fired", one per driver.
- **Fix:** a count per holder (`kernel64::irqshare::Sharers`, in the library so it is host-tested):
  - each handle given for a line is a holder of its own, a `LineHold` with a slot (`InterruptLine::hold`); duplicates of the handle share it;
  - `fire` (from the handler) adds one to every held slot;
  - a holder's `wait` and `object_wait` take and look at only its own count;
  - the line is let through (`rearm`) only when no held slot has a count (`all_taken`): a driver still to hear of a firing keeps it off, as Linux's IRQF_SHARED with IRQF_ONESHOT does;
  - when a holder's last handle goes (closed, or its driver ended) its slot and count are given up, and the line let through if that holder was the last not to hear - else a driver dying with a firing unheard would leave the line off for good;
  - a firing with no holder at all is kept for the first holder to come, as the one count was, so an interrupt before its driver asks is not lost;
  - at most `SHARERS` (8) holders per line: one more is refused (OutOfMemory from the device's INTERRUPT op).
- **Proof:** host tests (below); removing the per-slot loop's reach (only the first holder counted, as before) fails three of them, and a `leave` that does not give up the slot fails two.

**Found in my own review, fixed before committing:** `join` first stored the inherited count into the new slot after setting its bit; a firing between the two would have been overwritten. It now adds, so the worst case is one wake for nothing (a firing counted for a holder as it left), never a lost one.

## What changed

TheKernel:
- `kernel64/src/irqshare.rs` (new, library): `Sharers` - `join`, `leave`, `fire`, `take`, `pending`, `all_taken`, `holders`; atomics only (the handler calls `fire`).
- `kernel64/src/interrupts.rs`: `InterruptLine` holds `Sharers` in place of its one count; `hold` makes a `LineHold`; `rearm_if_heard`; `LineHold` has `is_pending`, `waiters`, `wait`, and gives up its slot on drop.
- `kernel64/src/ipc.rs`: `Object::Interrupt` and `Waitable::Interrupt` hold an `Arc<LineHold>`.
- `kernel64/src/device.rs`, `main.rs`, `power.rs`: each handle made for a line is a new holder (the device's INTERRUPT op, the keyboard's and the platform line given to init, the SCI given to power).

No ABI change: programs hold and wait as before. MSI and MSI-X lines (one device each, edge) and the keyboard's have one holder, and count exactly as the one count did.

## Tests

- `kernel64::irqshare` host tests, 6: every holder of a shared line hears each firing and the line stays off until both took theirs; a holder that goes no longer keeps the line off (and its slot is given again, empty); a holder that never takes keeps a shared line off (the trade-off, pinned); firings before any holder go to the first; one holder counts as the single count did; slots run out at `SHARERS`.
- Two mutations, each failing tests (above).
- All 667 kernel host tests pass; `cargo check` is clean for x86_64-unknown-none, aarch64-unknown-none and loongarch64-unknown-none-softfloat (RISC-V stops only at the missing `build/c-riscv64/ctls`, as in every fresh tree).
- Every driver asks for an interrupt once (`taaj::device::claim_pci`, `claim_mmio`; gpu's `take_pin` only while it has none), so no holder sits on a line it never waits on.

## What is still missing

- A holder that never comes back to wait keeps a shared line off for every other holder - as in Linux. A log line when one has not taken a firing for, say, a second would name the driver; not done.
- Seeing two drivers really share a pin needs a machine whose devices do: QEMU's q35 routes most to their own PIRQ; prt-1's seven-device boot, or a real PC (K3).

## The goals

Reliability: a driver no longer depends on winning a race to hear its device. Microkernel: the kernel still knows nothing of the devices - it only counts per holder.

## Testing note

No boot was run. The boots that give drivers wired lines, some of them shared: manydev64, usb64, prt64 (its fourth boot puts a card under seven devices), boot64, and aarch64 (the GIC's wired lines go through `allocate_device_line_for`). Each should pass unchanged; a driver that now hears an interrupt it used to miss changes no expected line.
