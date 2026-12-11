# The next stall leaves evidence (cat-stall-1, K?-cat-stall)

*Journal entry #NNN · MaK-WSL/boot (Track D of the MaK-WSL/sched session), 2026-12-10. On `main` (c0a3b1f3; TheKernel f077e10). Boot tests: for the night (the day rule: develop only).*

## What was asked

K?-cat-stall (`docs/lanes.md`, `sched`): in the PC's `boot64-test`, after `cat long`, the shell never came back and the serial line said nothing more. That happened twice in about twenty boots (entry 317, `devices-irq-dma`, bug 3), before and after that entry's fix to COM1's transmit interrupt.

The coordinator asked for the same method as K?-cpu2-idle (`sched-13`): show the race from the code and fix it, or write the hypothesis and a night experiment without changing behaviour. No stalled boot had left a register dump, so the coordinator also asked that **tonight's boots capture one**: every CPU's registers, and the scheduler's and serial queue's state, before QEMU is killed.

All branches were searched first (entry `boot-8`'s lesson): nobody had begun it.

## What was read, and what it rules out

1. **Programs' output lost on the serial line alone** (entry 317's bug 3: an edge of IRQ 4 lost, with no tick to ask again). It is not the whole story. In the second stall the *screen* showed no new prompt either, and the screen is the terminal's, fed by the shell through the display, not by the serial line. So the shell did not run again, or ran and blocked before writing.
   - `console.rs` on `console-fast-1` was read for a remaining gap: `transmit_ready`, `ask_again`, `write_queued`, `write_on_tick`. Every path that leaves bytes queued with the transmitter empty asks the port again. None was found.
2. **An idle CPU halted while claimed** (`sched-13`'s race). On the PC this cannot stall a boot for good:
   - CPU 0 never stops its ticks (K72 leaves it out), and its `tick_slice` while idle looks at every queue's published head;
   - a thread left in a claimed CPU's queue is taken by CPU 0 within a tick (10 ms);
   - if CPU 0 is the claimed one, its own tick finds the thread in its own queue.
   
   So at most a 10 ms delay, not a stall. `sched-13` fixes it anyway.
3. **Left, and not to be told apart by reading:**
   - **(a) the shell's wake-up when `cat` exits lost.** The shell waits for its child; the exit is seen by the kernel ("[process] N "cat" exited with code 0" is the last line), then told to the process service (`fileserver/src/proc.rs`, TheJat-WSL's), which answers the shell's wait;
   - **(b) a lock held for good**, the console's (`QUEUE`, an `IrqLock`) or another. Every CPU that then prints spins, and the kernel's own lines stop too, as they did;
   - **(c) the shell blocked on its output**: a full pipe or channel to the terminal, with the terminal itself waiting on the display.
   
   Each looks the same from the outside: nothing more on the line, nothing new on the screen.

## What was done

`kernel/kernel64/scripts/qemu-boot.sh`, in the one place a stall is noticed (`the last line typed did not run`), after the two RIP/RSP samples it already took (`$LOG.cpus`). All of it goes into **`$LOG.stall`**:
- **`info registers -a`, in full**: RFLAGS says whether each CPU takes interrupts (b: spinning with IF clear), and CR3 whose memory it is in (a or c: halted in the idle thread, or in a program);
- **`info pic`, `info irq`, and each CPU's `info lapic`**: a request waiting or masked (COM1's IRQ 4; the reschedule vector), and how many of each came;
- **then Ctrl+Alt+SysRq**, the kernel's state dump (K222, branch `debug-1`, not merged): every CPU's backtrace and every thread's state, shell, cat and proc included, to the serial log. It needs the keyboard's driver to run;
- **if no `[dump] done` came within 2 s, an NMI** (QEMU's `nmi`), which `debug-1`'s kernel answers with the same dump from every CPU, even one stuck with interrupts off.

The test has failed by then; none of this changes its result. `$LOG.stall` is removed with the log at the next boot, like `$LOG.cpus`.

**Its size, and the night runner:** text from QEMU's monitor only, no memory: a few KiB for four CPUs. `tools/night-test.py` keeps it with the other logs: `keep_first_logs` copies every file under `build/` with `.log` in its name, up to 16 MiB, except disk images and pictures. So `serial64.log.stall` and `.cpus` are kept, but not the `.ppm`.

The SysRq and NMI parts need `debug-1`. Without it, the key is a key nobody asked for, and the NMI does whatever the kernel on `main` does with one. Tonight's repeated boots should therefore run on a tree with `debug-1` merged in (below).

## Merges

`git merge-tree` of TheKernel's change with every unmerged branch that changes `qemu-boot.sh`: clean with all 14 of them. They are battery-2, debug-1, devpower-1, devpower-2, focus-check-1, stop-1, stop-2, suspend-1, suspend-2, term-6, term-8, term-9, term-10 and term-11.

## Bugs

None fixed: no race was shown (above). The hypothesis and the experiment are below.

## The night's experiment

On a tree of `main` with `debug-1` and this branch merged (and `sched-13`, if merged by then), under the lock:
- **`make boot64-test` 20 times** (about 1 stall in 10 was seen), and `make boot64-uefi-test` 10 times;
- for each stall, keep `serial64.log`, `.cpus`, `.stall` and `.ppm`, and read them:
  - **the dump's threads.** The shell waiting for its child, with `cat` gone, means (a): look at proc's thread. The shell waiting on a write means (c).
  - **the CPUs.** One spinning, with RFLAGS.IF clear, at the same RIP in both samples, means (b): the backtrace names the lock.
  - **COM1.** IRQ 4 pending in the PIC with the queue full is bug 3 again.
- the count of stalls in the 30 boots goes here, with the verdict, and the next branch fixes what it shows.

## Not done

- The fix itself: it waits for the evidence above.
- AArch64 has had no such stall (`aarch64-keys-test` types `cat long` too); its boots (`aarch64-boot.sh`) do not get this capture yet.

## How it was checked

With no boots (the day rule):
- `sh -n kernel/kernel64/scripts/qemu-boot.sh`;
- `git merge-tree` against the 14 branches, as above;
- `python3 tools/ready-check.py --full`.

The capture runs only when a boot has already failed; tonight's boots are its test.

## Testing note

- `make boot64-test`: passes as before. A boot whose last typed line does not run now also leaves `build/serial64.log.stall` ("== info registers -a", "== info pic", "== info irq", "== info lapic (CPU N)"), and qemu-boot says "more on the stall in ...".
