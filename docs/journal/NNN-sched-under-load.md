# Tests that pass under load: typing, fscheck, kills, the disk's interrupts, blk

*Journal entry #NNN · a step, MaK-WSL/sched's five under-load items: K?-repeat-under-load, K?-fscheck-under-load, K?-slow-kill, K?-disk-interrupts, K?-blk-stall, and the AArch64 timer self-test that failed in K194's run. Written on MaK-WSL/sched, overnight (the user's order of 2026-11-30: build the lane, nothing merged).*

## Why

Every `make test64` today failed a part or two that then passed alone: K101's four, K194's `usb64-test`, `aarch64-ground-test` and `gdb64-test`. Each costs a rerun, an investigation and a note in a journal entry. Five of these were already open items in the `sched` lane. Their common cause is a time limit that a busy host stretches: the machine's clock runs on while the host keeps a virtual CPU, or QEMU's own thread, from running.

## What changed

**1. Typing: a key's down and up go to QEMU together** (K?-repeat-under-load).
- **Cause:** QEMU's monitor command `sendkey` sends the key's down at once and queues its up behind a 100 ms delay, run by a timer on QEMU's main thread. Under `make test64`'s load that thread ran more than 500 ms late, and the display, seeing the key held past the repeat delay, repeated it - as it should for a key really held. Entry 176: `withh` in `llvm64-test`.
- **Fix:** `qemu-boot.sh` (the PC's boots) and `qmp-type.py` (AArch64's screen boots) type each key through QMP's `input-send-event`, its downs and ups in one batch, which QEMU puts in the keyboard's queue together: no timer between them. A name QMP does not know falls back to `sendkey`. A key held on purpose stays `!sendkey,KEY,MS`.
- **Bug found on the way (mine):** `input-send-event` does not wait behind `sendkey`'s queued up. In `usb64-test`, the Enter after a held `a` came during the hold ("echo a"), and the `a` of "display", pressed while the held one was still down, was lost ("disply accel 0"). Fix: after a `!sendkey` with a hold, both typers wait the hold out. Proof: `usb64-test` then passed with 14 `a`s and "display".

**2. fscheck's patience** (K?-fscheck-under-load).
- **Cause:** "a silent service: gave up after over a second" and "silent while stalled" (entries 213, 220, 227). The first allowed a client 100 ticks to give up after a patience of 10; the second stalled fs for 20 ticks and expected a client with a patience of 5 to time out - so a client kept off its CPU for 15 ticks between the two requests found the stall over.
- **Fix:** give up within 1000 ticks (10 s, every client's own patience, `ANSWER_WAIT`): still "not never". The stall is 100 ticks (1 s) against the patience of 5 - well inside init's watchdog for fs (4 s).

**3. The kill self-test: ten tries, not three** (K?-slow-kill).
- **Cause:** "forever spin took 5 ticks to end, three times over" (entry 153's bug 10) and 12 ticks in K82's run. A kill is measured up to three times since entry 105, because one slow measurement can be the host's; one busy stretch of the host outlasted all three.
- **Fix:** up to ten tries. A kill that really is slow is slow every time, and the tries cost nothing when the first is prompt.

**4. The disk's interrupts: 5 a run, not 20** (K?-disk-interrupts).
- **Cause:** "the disk interrupted 9 and 101 times", "34 and 10": on a busy host the driver runs late, and requests that finish before it unmasks the line share one interrupt.
- **Fix:** what the check is for is that the driver waits for interrupts at all; a driver that never unmasked the line would get one at most. 5 a run.

**5. The AArch64 timer self-test counts spins, not milliseconds.**
- **Cause:** "no timer interrupt came within 5 ms of unmasking", in K194's second `make test64`. The interrupt is pending when interrupts are unmasked, so it comes within a few instructions; 5 ms of the clock is what a busy host can take from an emulated CPU.
- **Fix:** a million spins of the loop.

**6. The watched services run before programs** (K?-blk-stall).
- **Cause:** init's watchdog found blk silent for 2 s while `aarch64-bigmem-test` started 60 threads with 480 MiB of stacks (entries 171, 172, 174, 202), and replaced it. blk ran at the default priority, behind all 60.
- **Fix:** init gives the services its watchdog asks - fs, the disk drivers (blk, nvme, ahci), the card drivers (nic, e1000) and net - priority -3: before programs, a step below the interactive services (-5, K20).
- **Not reproduced.** `aarch64-bigmem-test` under load (14 busy loops on the host, inside the test lock), main's init and this one alternated three times each: all six passed, none with a silent blk. The change stands on the cause above - a service the watchdog times waits behind every busy program - not on a failure seen and then fixed.

**7. gdb's patience** (not an item; the same family).
- **Cause:** `gdb64-test` failed in entries 220, 228, 241, 242 and K194's runs (249), and in this branch's first `make test64`: "could not connect: Connection timed out" while the kernel waited for gdb. gdb gives a remote stub 2 s to answer a packet (`remotetimeout`); the kernel polls COM2, and on a busy host answers later.
- **Fix:** `set remotetimeout 30` in `gdb-test.sh`, and the whole session 90 s instead of 60.
- **Proof:** `gdb64-test` twice, then three times with 16 busy loops on the host: all passed.

## Bugs

**1. A typed key came out twice under load** - above, 1.
**2. My first QMP typer pressed Enter during a held key, and lost the next `a`** - above, 1.
**3. A wrong pattern:** the wait after a held key matched `!sendkey,` followed by three commas; the token has two. `usb64-test` failed the same way again; fixed, it passed.
**4-9.** The limits above (2-7): evidence, cause and fix as given.

## How I checked it

- `usb64-test`, `boot64-test`, `gui64-test`, `aarch64-gui-test`, `aarch64-screen-test`, `aarch64-keys-test`: all passed with the new typing (the typers of both machines).
- `aarch64-bigmem-test` under load: above, 6.
- **`make test64`:** all passed but `gdb64-test` (above, 7). With 7's fix: RESULTS

## What is still missing

- **The typing fix was not reproduced on demand.** Stopping QEMU as a whole stops the guest's CPUs too, which is not what a busy host does to QEMU's main thread alone. The mechanism is QEMU's (`qmp_send_key` queues the up behind `qemu_input_event_send_key_delay`), and the change removes it.
- `selftest.rs`'s "sleep(5) took N ticks, three times over" has the same three tries as the kill check had; it has not failed, and is left.

## Testing note

```
make usb64-test
```

| Look for | You should see |
|---|---|
| `build/usb-64.pc`, the shell's lines | `echo aaaaaaaaaaaaaa` (the held key, repeated) and `display accel 0` whole |

Automated: `make test64`.
