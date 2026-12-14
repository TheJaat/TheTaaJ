# Five more tests that a busy host could fail (j95-flaky-2)

*Journal entry #NNN · MaK-WSL, 2026-12-14. J95, on `k50-pressure-1`. Tests only: nothing of the system changes.*

## Why

Round 6 of the 48 risky parts (the first after a restart of the host, with a search of its whole disk running for two of its minutes) failed four parts at once, after five rounds with one failure. In all four logs TheTaaJ had done its work; the test had judged the host.

## Bugs

1. **`audio64-test`, the mixed beeps.**
   - Evidence: nine tones, all as wanted; `440 Hz in 59 of 60 windows`. The driver had said one underrun for that sound.
   - Cause: `mixed-tones.py` wants the longer beep in every window of 50 ms, and the underrun's silence took one. `k50-pressure-1` taught the rest of the test about underruns, not this.
   - Fix: it is told how many the driver said; each may cost three windows, and does not end the tone.
   - Proof: the two saved recordings pass; with the underrun taken out of round 6's log it is refused as before.
2. **`aarch64-keys-test`: `no output matching "^got chld\s*$"`.**
   - Evidence: the log has `tgot chld`: the `t` is the serial port's echo of the `wait` being typed meanwhile. The trap's answer comes when the background `wc` ends, at no moment the test chooses.
   - Fix: looked for anywhere in a line, as the other answers of background programs are. The typed line itself ends otherwise, so it does not match.
3. **`aarch64-test`'s `modern` boot: no `[blk] virtio disk at ... the modern interface`.**
   - Evidence: the log ends at the kernel's idle line; init had not started the driver yet.
   - Cause: aarch64-boot.sh stops the machine 0.3 s after that line, and this boot alone looks for what a service says after it.
   - Fix: `UNTIL`, a pattern the boot waits for, 30 s at most.
4. **`intremap64-test`: "the PIT measured the TSC +1275 ppm".**
   - Evidence: the rate used was KVM's own and right; `PIT windows kept 5+1 of 8+8`. Another boot of that round, with 3+1, was +1803 ppm in a test that does not check it. No boot of the round that kept three or more of each length was out by 1000.
   - Cause: night-c2 widened the bound where no window was clean. With one or two, nothing confirms them either.
   - Fix: 5000 ppm then. Proof: the saved log passes the clock's check; the same with +6275 written in is refused.
5. **`hibernate64-test`: "the image did not check on the boot that wrote it"** (the full run on this branch, 2026-12-14).
   - Evidence: the log of boot 1 ends while `hibernate check` runs; QEMU was ended by the script 13 s after the typing began. `LOG.lines`, what each typed line should say, is empty for the line after each long wait.
   - Cause: the script's long waits were written `~~~~~~`. A wait is `~` or `~~`; six were taken for a key without a name, and nothing was waited for. The check's answer was there in time only on a quick host. So since the test was written (power-3).
   - Fix: `~~`, up to 90 s and over as soon as the line has run. qemu-boot.sh now refuses a longer run of `~`. No other test has one (all of `Makefile`, `scripts/` and `tools/` searched).

And `tools/repeat.py` keeps what make said of a failed round (`build/repeat/ROUND/make.log`). Until now the FAIL lines were printed only after the last round, so a round looked at meanwhile had to have its checks run again by hand to learn which had failed.

## Testing note

- `make audio64-test aarch64-keys-test aarch64-test intremap64-test boot64-test hibernate64-test`.
- Then J95's rounds go on with these in.
