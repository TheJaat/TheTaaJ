# A panic's last words, kept by the firmware (crash-words-1)

*Journal entry #391 · crash-words-1, written on TheJat-WSL, 2026-12-10. K224's kernel half, the `ci` lane's log. Stacked on MaK-WSL's `crash-rec-1`, which made the record, the loader's side and `efi::set_variable` (its journal entry).*

## Why

A kernel that stops says why on the serial line and the screen, and, since K188 (entry 230's crash record), in memory a reset does not clear. The next boot finds it there and logs it. A power cut clears that memory, as do a machine switched off by its button or one whose firmware zeroes memory at boot. A laptop that hangs and is switched off then has nothing to say about why.

K224 keeps the last words in the firmware's own store, a UEFI variable, which survives all of those. MaK-WSL's `crash-rec-1` made:
- the record (`crashvar`);
- the loader's side: it hands a good record to the kernel and deletes it;
- the kernel's `efi::set_variable`.

What was left was the kernel writing the record when it stops, and the next boot putting it in the system log.

## What it is

- **`logtap::to_firmware()`** (x86_64), called by the panic handler once its last words are out: the message, then the backtrace.
  - It reads this stop's memory record (K188), which holds everything said since the kernel began to stop.
  - It shortens it to the variable's 1024 bytes (`crashrecord::for_firmware`).
  - It writes it with `efi::set_variable`, and says on the serial line whether it did.
  - It runs once: a flag set before the call makes a second stop, or a fault in the firmware's call, find it done.
  - The other CPUs are stopped already (the panic handler's first step). The call never waits: if another one is running, it is not made.
- **`crashrecord::for_firmware`:** the end of the text alone is not enough. After a long backtrace, 1024 bytes of the end would not hold what stopped the kernel. So a text too long keeps its beginning (at most a quarter, cut at a line's end: the panic's "panicked at" line and its message), then `[...]`, then as much of its end as fits, from a line's start.
- **The generation** is the time the kernel began to stop, as the memory's record has it. No number survives from one boot to the next to count boots with, and the time lets the next boot tell that two records are of one stop.
- **At boot, `logtap`'s `last_boot`** takes both places:
  - the memory's record (K188), as before;
  - the firmware's (`lastboot::record()`).

  A warm reset keeps both, of the same stop: the memory's, which is longer, is logged, and one line says the firmware's was the same. After a power cut only the firmware's is there. It goes into the ring as the "crash" lines (`log -s crash`) with the stop's time, and the serial line says "kept by the firmware".

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The text | The memory record's, shortened: beginning, `[...]`, end | Its last 1024 bytes (`crashvar::make` alone): a long backtrace pushes out the panic's message |
| When | Once, after the last words, from the panic handler | At every line while stopping: every line a write to the firmware's flash, and its store has little room to reclaim |
| The generation | The time the stop began | A boot counter: nothing survives a boot to count with; a number of no use to the next boot |
| Two records of one stop | Logged once, the memory's | Both: the same panic twice in `log -s crash` |
| Same stop? | The same time, or the firmware's text ending as the memory's | The time alone: before the clock starts both are 0 |
| Other stops (a fatal exception, init ending) | Not yet: they halt in MaK-WSL's code (Not done) | A call added there: their files are not this lane's |
| Where the call is | One line in the panic handler (`main.rs`, shared), after the backtrace: everything else is in `logtap.rs` and `crashrecord.rs` | In `console.rs`'s `break_lock`, or `lastwords`: they run before the message is printed, and nothing of the log's runs after the last words; in `arch::halt_forever` (MaK-WSL's): asked for in Not done |

## Bugs

1. **The panic's message would have been cut off.** Found by reading the test kernel's panic before the first run. Rust prints a panic as "panicked at FILE:LINE:COL:" on one line and the message on the next. The first `for_firmware` kept only the first line of a long text, so a record shortened after a long backtrace would have lost the message. It now keeps the beginning up to a quarter of the room, ended at a line's end. `a_long_text_keeps_its_first_line_and_its_end` checks both lines are there; the boot test checks the message line arrives.
2. **Nothing said when there was nothing to write.** Found in self-review. With no crash area (memory for it not found at boot), `to_firmware` returned silently, so a missing record could not be told from one never tried. It now says so in one line.
3. **My own test procedure.** I started MaK-WSL's `crashrec64-test` as a baseline in the tree I was editing, so it would have built my changes. Caught while it waited for the lock: stopped, the changes put aside, run again on `crash-rec-1` as it is (passed), the changes back.

**A finding, not a bug of this branch:** under OVMF, the memory record (K188) does not survive a warm reset. In the warm run the firmware's record was the one handed over and logged, and the memory's was not found. So on a UEFI PC the firmware's variable is the only way a panic's last words reach the next boot, a reset included. `crash64-test`, which checks K188, boots by BIOS, where memory does survive.

## How I checked it

- **Baseline:** MaK-WSL's `crashrec64-test` on `crash-rec-1` before any change: passed.
- **Host tests** (`cargo test --lib` in `kernel64`): `crashrecord`'s 11 pass, 6 new:
  - a short text whole;
  - a long one's beginning and end;
  - a first line too long cut to a quarter;
  - a tiny room;
  - the same stop told by its time or its end;
  - generations that are not times.
- **`crashwords64-test`** (new, in TEST64_PARTS), x86_64 under OVMF with its variables in a file:
  - **cold:** the kernel panics, and the serial line says "these last words (388 bytes) are in the firmware's variable TaajCrash". QEMU ends at the reset. A new QEMU's loader hands the record over and deletes it. The kernel shows it: generation 1796866014176828934, the stop's time; the "panicked at" line, the message, the backtrace. It is logged "kept by the firmware", and the test kernel goes on as usual.
  - **warm:** the same, with the reset in one QEMU. Logged once.
  - **after:** a boot finds nothing.
- **Boot tests:** `boot64-test`, `crash64-test` (K188's memory record, whose reading `last_boot` now shares), `crashrec64-test` and `aarch64-test`, one at a time under the lock.

## Not done

- **Fatal exceptions and init's end** do not write the variable yet. They stop in `arch/x86_64/idt.rs` and `process.rs` (MaK-WSL's). The request: call `logtap::to_firmware()` before `halt_forever` there, or once in `arch::halt_forever` itself when the console is stopping, which would cover every stop.
- **AArch64**: the kernel does not write records there yet (`crash-rec-1`'s Not done: its runtime services need tables of their own). The boot side, logging a record handed over in `/chosen`, is the same code and works there.
- **`log -s crash` on the next boot**, typed at the shell, is not checked by `crashwords64-test`. The kernel's line says what went into the ring, and `crash64-test` already checks the ring's way to the log service.

## Testing note

`make crashwords64-test`. Its last line says what it checked: "the panic's last words through the firmware: written by the panic handler, handed over and logged after a power cut; ...".
