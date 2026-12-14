# Memory low said at once, and a sound test that knows an underrun (k50-pressure-1)

*Journal entry #816 · MaK-WSL, 2026-12-14. K50 and J95, two of Milestone 0's flaky tests. On main b108dfaa20.*

## Why

- **K50:** entry 775 ran `bigmem64-test` 30 times. Once, `bigmem exhaust` was ended for want of memory without ever having seen the pressure signal. It named the likely cause and left the change to the kernel's side.
- **J95:** the 48 risky parts are being run 50 times. In the first five rounds 47 parts passed every time; `audio64-test` failed in round 5.

## Bugs

1. **A program can run out of memory without being told it is low (K50).**
   - Evidence: entry 775, run 3, round 7: `bigmem exhaust never saw the pressure signal`; the other program, `hold`, got it.
   - Cause (from reading the code; the late tick itself was not caught in a log): `pressure::LOW` changed only at CPU 0's timer tick. A host that gives CPU 0 no time for a while lets a program on another CPU take every frame from the level (twice the reserve) to the reserve between two looks.
   - Fix: `mm::with_frames`, through which every program's frame is taken, calls `pressure::note` before it lets go of the allocator's lock: under the level, the signal turns on there and then. A program that looks while it allocates (`__taaj_memory_low(0)`) sees it however late the tick is.
   - Those *waiting* on the handle are still woken by the tick: `note` runs where a process's tables may be locked, and waking takes the scheduler's lock. What the tick last told them is kept apart (`TOLD`), so that `note` turning the signal first does not make the tick think they were woken.
   - `LOW` is now written with the allocator's lock held, by both. Otherwise a tick that had counted the frames before the last one was taken could write "not low" over `note`'s "low".
   - Proof: the self-test pretends the memory gone with no look, takes the allocator once, and the signal must be there.
2. **`audio64-test` counted one sound as two.**
   - Evidence: round 5: every byte played, all eleven sounds; eleven tones in the recording where nine are wanted. The 3 s beeps were in two pieces 25 ms apart, the FLAC file in two 16 ms apart. The driver's own lines said underruns for exactly these (2 and 1).
   - Cause: the host kept the machine from feeding the card for longer than its lead (20 ms, then 30). `hda::Player::feed` then does as designed (K239): the card plays silence, the rest goes after it, the underrun is counted and the lead grows. `wav-tones.py` ended a tone at 10 ms of silence. The test64 run has this part alone at its end for that reason; `make repeat` runs it beside eleven others.
   - The short silences also spoilt the numbers: 940 Hz for the 1000 Hz beep (994 without them), 320 ms for its 300.
   - Fix: `wav-tones.py ... breaks` lets silences of up to 100 ms be inside a tone, says how many there are and how long, and measures the pitch of the rest. `audio-test.sh` takes a break only in a sound the driver said an underrun for, and no more breaks than underruns; such a sound's length may be out by its silences.
   - Proof, on round 5's saved recording and log: passes. Refused: the same with the driver's underruns made 0; with the FLAC file's alone made 0; with a 15 ms hole cut into a sound that had none; with a 150 ms hole.

## Limits

- `note` costs one load and a compare each time the allocator is used: once for 16 of a program's page faults (K69). Entry 268 had rejected a look at every allocation as the hottest path; this is inside a lock already taken.
- A waiter is still told a tick late at most, and later if CPU 0's tick is late.
- `aarch64-sound-test` and `usbaudio-test` measure their recordings as before. Neither has failed so.
- K50's first failure, "did not finish its steps" (entry 105), has not been seen again in entry 775's 30 runs.

## Testing note

- `make boot64-test aarch64-test` (the self-test), `bigmem64-test aarch64-bigmem-test swap64-test`, `audio64-test`.
- `make repeat PARTS="bigmem64-test audio64-test" TIMES=20`.
