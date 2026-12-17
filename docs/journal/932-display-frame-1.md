# The display draws a window's damage at most once a tick (display-frame-1)

*Journal entry #932 · MaK-WSL/desktop, 2026-12-17. On `fb-wc-1`. K212's printed-line cost, after display-present-1 and term-scroll-1. While a program prints a long output, the terminal sends damage every few lines, and on one CPU the display woke and composed the screen for each, far more often than a screen shows. Now damage that comes in a tick the screen was already drawn in waits for the next tick. 300 differing lines: the display's CPU 29-37 to 8-9 ms, the command 0.07-0.09 to 0.05-0.06 s.*

## Why

term-scroll-1 left about 1.15 ms per printed line on one CPU, of which the display was about 0.55 ms. Each piece of damage the terminal sent (`Window::damage`: a message, never answered) woke the display, which took everything waiting and composed it. On one CPU the terminal and the display take turns, so each turn was a composition: dozens of compositions of a few lines each per `cat`, every one paid from the CPU the printing program needed.

A screen shows a frame per refresh. The display's own clock is the tick (100 a second). Drawing more often than that while output streams only costs CPU.

## The change (user/src/bin/display.rs)

- `Server.drawn_tick`: the tick the screen was last drawn in.
- After a batch, its damage is **held** if all of these are true:
  - the screen was already drawn in this tick;
  - nothing in the batch is something the user moves or watches move: no pointer move, no animation frame, not the magnifier;
  - it is not a test that stops the display afterwards (`display crash`, `stall`, `deaf`) or the bench;
  - the screen is not off.
- Held damage stays in `Server.damage`. The loop's wait wakes at the next tick when damage is waiting, and draws it then, together with whatever came in between.
- Key-to-screen timing marks a key's echo as shown only when it is drawn, not when it is held.
- **What is never delayed:** the first damage after a quiet tick. A typed key's echo, the first line of output, and a window opening are drawn at once, as before. Nobody waits for the display, because damage is sent and not answered, so holding it holds no program up.
- `display bench` now also says how many batches drew the screen and how many had damage held (`Server.frames`, `Server.held`), so the effect can be seen without a log line per frame. A log line costs about 14 µs a byte on the serial line under KVM.

## Measured (KVM, one CPU, `TAAJ_CPU=host`)

Three interleaved boots of the change against the same tree without it. The first boot of the old build stalled; see Bugs. Per-process CPU between `ps` snapshots around each command (`ps` and the bench's own work are outside the windows):

| | before (2 boots) | after (3 boots) |
|---|---|---|
| `time cat v300` (300 differing lines): display | 29-37 ms | 8-9 ms |
| the same: term | 20-25 ms | 28-29 ms |
| the same: the command took | 0.07-0.09 s | 0.05-0.06 s |
| `time cat s300` (300 identical lines): display | 7-12 ms | 6-9 ms |
| the same: the command took | 0.02-0.04 s | 0.02-0.03 s |

- **During `cat v300` and the two `ps`:** 41 batches drew the screen and 67 had damage held for the next tick (between two `display bench` counts; the same in all three boots).
- **The terminal's CPU rose by 5-8 ms. Not proven why.** The likely cause is that the display no longer runs between the terminal's turns, so the terminal wakes sooner and finds less output each time: more syncs, each with its fixed cost. Terminal and display together still fell from 49-62 ms to 36-38 ms, and the command took less time.
- **Key to screen (`deskbench-test.sh`, three interleaved pairs, under KVM):**

  | | 1 CPU: median / worst (µs) | 4 CPUs |
  |---|---|---|
  | before | 258/655, 366/588, 300/1770 | 313/617, 278/349, 314/1066 |
  | after | 349/492, 341/611, 373/762 | 326/800, 321/540, 301/635 |

  No echo was held: a held echo waits up to a tick (10 ms), and the worst of every run is under 1 ms. The 1-CPU medians are within the spread of the runs before.
- **The screen is the same:** screenshots after `cat v300`, `cat s300`, `cat v300`, the old build against the new: 76 pixels differ, all in a 10x12 box at the top right, the panel's clock (one digit, a later minute). The terminal's window is identical: what was held was drawn at the next tick.

## Bugs

### 1. A boot of the old build stood still in the thread self-test (not this change, not reproduced)

- **Seen:** the first of the six measuring boots, of the build *without* this change (the same tree as `fb-wc-1`), never reached the shell. The log shows the following:
  - the timer self-test measured 10 interrupts in 172 ms, against 92-95 ms in every other boot that day;
  - while the thread self-test's churn ran (100 threads yielding), `[clock] CPU 0 had no tick` for 680, 300, 260, 460, 270, 570 and 2250 ms;
  - then `CPU EXCEPTION 2: non-maskable interrupt` in `schedule_as`, in thread "churn".
- **What the NMI was:** not a fault. With one CPU the kernel sends no NMIs. `qemu-boot.sh`, finding the boot stalled, sends one through QEMU's monitor to get a dump (K?-cat-stall). Its snapshot file was removed by the next boot's run, so it is lost.
- **Cause, as far as the evidence goes:** the host did not run the virtual CPU. The timer check ran slow before the churn began, at a point where nothing in the kernel keeps interrupts off for long. The gaps are the "had no tick" kind the kernel prints for a host that stops the machine (K?-watchdog-under-load). The host was quiet when looked at minutes later (load 0.25, 10 GiB free), but another job could have run at 10:34.
- **Not reproduced:** 16 more boots of the same image to the shell, one after another: all reached it, timer 92-95 ms, no "had no tick" at all.
- **Not fixed:** nothing to fix in the kernel was found. Recorded so that a second occurrence can be put next to it. If it comes again, keep `$LOG.stall` before the next boot.

## Goals kept

| goal | how |
|---|---|
| responsive | the first damage after a quiet tick is drawn at once; pointer, animations and the magnifier never wait; key to screen unchanged (above) |
| nothing lost | held damage is kept and drawn at the next tick, which the wait wakes for; the screenshot is identical |
| fast | the display's part of 300 printed lines 29-37 to 8-9 ms on one CPU |
| measurable | `display bench` says how many batches drew and how many held |

## Not done

- The terminal's own extra syncs (above): coalescing its output for a tick the same way would make each sync bigger. That changes when text appears for a program printing slowly, so it needs its own measure.
- A real screen's refresh (vblank) instead of the tick: the firmware's framebuffer has none to wait on; a virtio GPU or a real GPU driver (K217) could give one.

## Testing note

- gui64-test, screen64-test, deskbench64-test, edit64-test, languages64-test, boot64-test, aarch64-gui-test, aarch64-screen-test: all passed.
- `cat v300` / `cat s300` measured, key to screen and screenshots compared, as above.
- By hand: run `cat` on a long file in the terminal, and the text scrolls as before; type, and each key appears at once.
