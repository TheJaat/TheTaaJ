# The escape fuzzer through the settings: one message from any program stopped settingsd, and now cannot (settingsescape-1, K248, K150)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-16 to 17. On `keyescape-1`. Milestone 3. K248's step after the keyring: the settings service, which nearly every program with a window reads.*

## Why

"settings" is the channel a program reading the machine's settings is given: the display, the terminal, power, sound and more hold it, and watch it. settingsd (K150) must not let one of them change a setting (that is settings.change's), hand anything back, or stop serving the others. keyescape-1 found keyd could be stopped by any program; settingsd is built the same way, so it was read for the same two holes before any test.

## What it does

**`settingsescape` (user/src/bin/settingsescape.rs), and `settingsescape64-test` / `aarch64-settingsescape-test` (scripts/settingsescape-test.sh).**

- **The parent** sets its marker `test.settingsescape.marker` on settings.change, and while each of 6 children runs, at least every 20 ticks and once while the child holds its watches:
  - reads the marker back on "settings": it must be what the parent last set;
  - asks for a watch on settings.change: it must be kept;
  - sets the marker anew, and the watch must be told.
- **Each child** has only a channel to "settings" (looked up for it alone) and one to report on. A child with settings.change refuses to run. For 20 rounds it:
  - sets names of every kind on "settings" (each must be REFUSED);
  - gets, lists and watches names and prefixes of every length;
  - sends bytes of any length up to the largest message there is, with any handles;
  - drains its watches' change events (bytes only);
  - in one round watches as many prefixes as settingsd keeps, held until it ends, and says "holding" so the parent checks then (keyescape-1's lesson).
- **The test fails** on an ESCAPE line, an odd one, or init's "settingsd ended with code".

## Bugs found

1. **One message stopped settingsd.** Its receive buffer was the longest request, 322 bytes. A message is up to 16 KiB, and one longer than the buffer cannot be received (`BufferTooSmall`): the message stays at the head of the queue. settingsd took any receive error as its end, so one message of 323 bytes on "settings", from any program that reads settings, ended it. init started it again (three times in the first run), and the display and power lost their watches meanwhile ("settingsd went - looking again in 2 s").
   - **Fixed:** settingsd receives into buffers of the largest message and the most handles there may be, so a request too long is received and refused. Only `PeerClosed` ends it; any other receive error is said once and tried again a tick later. The same in the loop that serves while the settings file is read.
2. **Watches had no limit.** Each is a handle, and a process holds at most 1024: one program watching without end would fill settingsd's handles, and then no request with a handle could be received.
   - **Fixed:** at most 256 watches (WATCHERS_MAX), of which at most 192 asked on "settings" (LOOK_WATCHERS_MAX), so settings.change's holders always have room. A watch first lets go of those whose program has gone. A compile-time check keeps watches, the requests kept while the file is read (64, with 8 handles each) and 64 of its own within HANDLES_MAX.

Not a bug, checked: a change sent to a watcher whose queue is full fails at once (the kernel's send never waits), and that watcher is let go: a watcher that never reads cannot hang settingsd.

## Not done

- **A share per program** of the 192 watches on "settings". settingsd cannot tell its clients apart there (one channel); one program can still leave the others on "settings" no watch. settings.change's 64 stay.
- Settings hold nothing secret (anyone with "settings" reads all of them; "private" ones are only left out of the log), so the fuzzer has no secret to guard here, only changes and service.

## Testing note

- `make settingsescape64-test` and `make aarch64-settingsescape-test` (SETTINGSESCAPE_ARGS, default `6 20 1`): the last line must be `settingsescape: done - 6 programs with settings, ... the marker set N times, 0 escapes, 0 odd`, with no ESCAPE line and no "settingsd ended with code".
- The final runs. Each child was checked while it held its watches (1 to 3 checks while it ran), with 0 escapes and 0 odd:
  - x86-64: 15813 probes (4687 answered Ok, 8876 refused, 0 unanswered), at most 191 watches kept for one child, the marker set 18 times;
  - AArch64: 15819 probes, at most 192, set 25 times. One fewer on x86-64: another program's watch on "settings" held one of the 192, the share per program noted above.
- **The old settingsd**, with the fuzzer: "settingsd ended with code 0 - restarting it", three times.
- **One mutation:** the share kept for settings.change taken away (LOOK_WATCHERS_MAX as WATCHERS_MAX). Caught in all six children: "a watch on settings.change was not kept while the child ran: ... as many watching as settingsd keeps".
- **The tests that use settingsd pass with the fix:** boot64-test (it counts settingsd's channels), screenoff64-test, thermal64-test and edit64-test.
- Automated: both tests are in the test64 list.
