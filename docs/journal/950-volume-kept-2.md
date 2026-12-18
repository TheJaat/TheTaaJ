# volumed puts the volume back after the mixer returns (volume-kept-2)

*Journal entry #950 · MaK-WSL/sched, the night of 2026-12-16/17. On `volume-keys-1`. K237. TheJat-WSL's review of volume-kept-1's parts in the services lane (mailbox 230): "fine as shaped; one gap, one nit". This entry is the gap and the nit.*

## What was found (by review, not by a failure)

1. **The gap.** Once volumed had put a value on the mixer, it forgot it (`wanted` back to None). If the mixer then went and came back, the new one would start at 100%, and nothing would put the kept volume back until the setting next changed.
   - Today nothing restarts the mixer: init starts it once and does not supervise it. A USB speaker leaving does not reset the volume either: the mixer owns it, not the card's driver. So the gap could not happen yet.
   - It would happen the day the mixer is restarted (supervised by init, or a crash restart). The fix is cheap, so it is made now rather than left as a trap.
2. **The nit.** The module comment said a bad value was "said once", but volumed printed it on every change event that carried it.

## What changed

- volumed keeps `applied`, the last value the mixer took.
- It waits on its mixer stream beside the setting's channels. Answers come on channels of their own and nothing else is sent on the stream, so it is ready only when its peer closed, i.e. when the mixer went. No polling.
- When the mixer goes, volumed says `[volumed] the audio service went: the volume is put back when it is here again`. It lets the stream go and makes `applied` the wanted value again, unless a newer value is already waiting. It then looks for the mixer at once, and every 2 s after that, quietly (a failed look prints nothing).
- `Audio::channel()` gives the stream's channel to wait on.
- A value that is not a volume is said once for each such value. The same bad value repeated is not said again; a good value clears it.

## Bugs

None found by testing: the gap and the nit came from review (mailbox 230).

## Not done

- **The return path is not boot-tested.** Nothing restarts the mixer today, and the shell's `kill` reaches only its own jobs. When init supervises the mixer (the services lane), that test should stop the mixer and check volumed's `put back` line and the volume afterwards. This was told to TheJat-WSL (mailbox 318).

## Testing note

- Automated: `volumekept64-test` (three boots; its refused value `loud` is said once); `usbaudio64-test` (the speaker's mixer).
- By reading: `volumed.rs`'s loop. The stream is pushed after the settings' waits, so an index at or past `settings_waits` is the mixer. `wanted` is only refilled from `applied` when empty.
