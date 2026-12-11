# The GPU's pin routed after it starts (gpu-pin-2, K14)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `gpu-pin-1` (TheTaaJ a8a7478f4). TheKernel: branch `gpu-pin-2` (a418c5d, the test only, on blk-pin-1's 4a5f37f). Approved by the coordinator: a route-only `Held` entry in init (init is ours); the GPU's driver asks again for its pin from its flush loop, bounded, and logs once when it moves to it; a host test for the retry; a prt-test night check.*

None of TheJat-WSL's files. The services' order is unchanged: the GPU is still started before power, and nothing else moves.

## Why

gpu-pin-1 made the GPU's driver able to run on its pin, but on a machine it stayed polled. init starts the driver early and synchronously, because the display needs its screen. K14's routing waits for power, which starts last. So when the driver asked for `WIRED`, the kernel had no route for its pin and said NotFound.

## What changed

- **init:**
  - `HeldDriver::RouteOnly(name)`: a driver already running, whose route is only told.
  - When the GPU's driver made the screen and its device has only a pin (`wired_only_pin`), init records it. It joins the held services as `RouteOnly("gpu")`, asked about with them once power runs.
  - On power's answer, `tell_route` tells the kernel and logs as for the others (`[init] gpu: ... has no MSI: INTA# arrives at GSI N ...`). Then nothing is started.
  - Skipped when init is started again (`recovering`), like the other held drivers.
- **`devices::pin_retry::PinRetry`:** the retry's schedule, kept apart so it can be host-tested. It has `new(now, every, within)`, `none`, `due`, `waiting`, `failed` (returns `Again` or `GaveUp`), `done` and `wake`.
- **gpu:**
  - Without MSI-X, `start` finds its ISR (`isr_place`) even while polled.
  - Its flush loop's first wait now ends at the next ask (`object_wait_until`). It asks for its pin every second, for a minute after the screen is up.
  - `take_pin` asks for `WIRED`, reads the ISR down (while polled, the device set it on every answer), and from then on `command` waits on the line.
  - It logs once: `[gpu] on its pin now: its interrupts wired (polled until init routed it)`, or `[gpu] its pin was not routed within 60 s: polled`. Then the first flush that works on the pin logs `[gpu] a flush on its pin shown`.
  - The pin is taken only between flushes, so `command`'s wait never sees a switch partway through.
- **`prt-test.sh`, second boot:** adds `-vga none` and a `virtio-gpu-pci,vectors=0` in slot 4 behind the bridge. INTA# leaves the bridge as INTA# (+4, a whole turn). OVMF's GOP on it is blit-only, so the loader finds no framebuffer and init starts the GPU's driver. The test checks:
  - the driver starts polled;
  - init routes the GPU's pin through the bridge;
  - the driver says it is on its pin;
  - a line is typed (`echo pin`), the shell runs it, and a flush is shown on the pin.

## How I checked it

- **devices' host tests:** 25 pass, including two new ones:
  - `the_pin_is_asked_for_every_second_until_it_is_routed_or_the_time_is_up`: asks at 1100 to 1500, then given up; a late wake; `done`.
  - `no_asks_when_there_is_no_time_and_none_near_the_end_of_time`: no time at all; a zero gap taken as one tick; one ask at the last tick.
- **Builds:** gpu and init build for x86_64 and AArch64 with no warnings.
- **Boot tests:** for the night (`prt64-test`).

## Bugs

1. **`PinRetry::failed` would ask for ever at the end of time.**
   - **Evidence:** the second host test, started at `u64::MAX - 5`, got `Again` from `failed(u64::MAX)` where it expected `GaveUp`.
   - **Cause:** `now + every` saturates to `u64::MAX`, which equals `until`, so it passed `next > until` and the same tick was due again and again.
   - **Fix:** `failed` gives up when `now >= until` too.
   - **Proof:** the test passes, including the ask at the last tick being the only one.

## What is still missing

- **nic's modern pin:** TheJat-WSL's (mailbox 168).
- **A GPU restarted by init:** none today. init starts the GPU's driver once, and an init started again takes back its screen. If the driver were ever restarted, it would find its pin routed already and take it at the start.

## Testing note

- `make prt64-test`. The second boot's log is `build/prt64.log.modern`.
- Look for, in order:
  - `[gpu] virtio GPU at XX:04.0: ..., polled`;
  - `[init] gpu: XX:04.0 has no MSI: INTA# arrives at GSI N, through 1 bridge as INTA# of 00:08`;
  - `[gpu] on its pin now`;
  - `[gpu] a flush on its pin shown`;
  - `[shell] ran "echo pin"`.
- **If init's line is missing,** check that the GPU started before power and that `wired_only_pin` saw no MSI or MSI-X.
- **If the driver says "not routed within 60 s",** power answered late or not at all: look for init's `has no MSI, and ...` line.
- **If it is on its pin but no flush is shown,** the ISR is not being read down. Check `take_pin` and the read in `command`.
