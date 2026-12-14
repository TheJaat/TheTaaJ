# Six more tests that a busy host could fail (j95-flaky-2)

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
6. **`thermal64-test`: "the machine was not switched off"** (the next full run, the same night).
   - Evidence: boot 5's log ends in the middle of init stopping the services after the power button: 17 had ended, one after the other, the shell taking 600 ms of it.
   - Cause: the press is the last step, and no typed line follows it. qemu-boot.sh's last wait is for the last *line*, which had run before the press; so the machine had 0.6 s to switch itself off.
   - Fix: when the power button is the last step, qemu-boot.sh waits for the machine to end, 60 s at most. `power64-test`'s button boot gains by it too: it had 10 s.

And `tools/repeat.py` keeps what make said of a failed round (`build/repeat/ROUND/make.log`). Until now the FAIL lines were printed only after the last round, so a round looked at meanwhile had to have its checks run again by hand to learn which had failed.

## Failures left as they are: the host was starved

The full run of 05:42Z had four more failures, and none is called a fault here. From 04:26Z another program on the laptop's Windows side held up to 9.7 GB of its 24: 0.7 GB free, every CPU at 100%, 18750 pages a second in and out. J95's rounds 1 to 5 ended before it started; round 6 and both full runs were beside it.

- `logspace64-test`: the watchdog (K223) reset the machine, CPU 0 without a tick for 12.3 s. CPU 0 was in `Scheduler::resume_current`, taking an entry out of its own sleepers' map - no lock waited for - and went on by itself while the watchdog was still writing. CPU 1 takes neither of the locks there. So the likely cause is the host not running that vCPU; not proved, as nothing on the host recorded it.
- `intremap64-test`: the PIT 24% off the stated rate with no clean window (the bound is 20%).
- `aarch64-snapshot-test`: `mnt has not answered for 5 s`, stopped by init four times, then a flush failed.
- `aarch64-smmu-test`: the boot self-test's `echoc` failed one check (exit code 94) on a machine whose CPU had missed 370 ms of ticks.

Each is to be looked at again if it comes back on a host with room. `vcpu-stalls.py` (not in the repository) now records each second whether the host ran QEMU's vCPU threads.

## Testing note

- `make audio64-test aarch64-keys-test aarch64-test intremap64-test boot64-test hibernate64-test`.
- Then J95's rounds go on with these in.
