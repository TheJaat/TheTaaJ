# Whose handles: `ps` shows them, and the boot tests print both tables

*Journal entry #NNN · a step, MaK-WSL/sched's K?-ps-channels, its first half. Written on MaK-WSL/devices. `aarch64-keys-test` checks that its first `ps` and its last say the same number of processes, threads and channels - a program run in between that left something behind would change them. Since K75 it has failed about once in ten runs with two channels more at the end (K75's entry, bug 6), and nothing in the log could say whose they were. Now `ps` shows what each process holds, and when the counts differ, the test prints both tables.*

## Why

A failure seen once in ten runs cannot be chased by running it again; the log of the one that failed has to say enough. `ps` said only totals. The kernel already counts each process's handles (K141, for `top`), so it took no kernel change.

## How it works

- `ps` (`user/src/bin/shell.rs`): a HANDLES column - what each process holds, from `ProcessEntry::handles`.
- `check-boot.sh` (`boot64-test`, `boot64-uefi-test`, `aarch64-keys-test`): when the totals differ, the first `ps` table and the last, one after the other, in the test's `.out` file before the FAIL line.

```
  PID  NAME        STATE           CPU  HANDLES
   35  init        running         0.015 s       79
   36  registry    running         0.007 s       20
```

A channel's two ends are each a handle, and one in flight - in a message, not yet received - is in nobody's table: so the tables show who gained handles, and a channel the totals count that no table shows was in flight.

## Bugs

**1. Not this step's, and not reproduced: an Enter lost while typing.** The first `make test64`: `boot64-uefi-test` - no `[blk] asked to stall`. The shell had been given `disk stall 6write during x` as one line: the Enter typed after `disk stall 6` never arrived (QEMU's `sendkey`, under test64's load), so the stall was never asked for. The same test alone then passed twice. Never seen in the journal before. It came back in the next `make test64`, the same test: `rm notescat notes`, the Enter after `rm notes` lost - and that time I was building another tree (TheTaaJ-desktop, its first build) outside the test lock, which adds to exactly the load that loses keys; my mistake, and now a rule I keep (big builds under the lock too). Left as K?-lost-key in `sched`, to see whether it comes without my help - where the key is lost (QEMU's keyboard queue, or kbd) is not known yet.

## How I checked it

- `boot64-test`, `boot64-uefi-test`, `aarch64-keys-test`: passed, `ps` with its new column. The tables' printing, on a log made to differ: both tables, in order.
- `make test64`: no clean run in three - `boot64-uefi-test` (the lost Enter, bug 1); `aarch64-tcp-test`, `e1000-64-ip-test`, `nvme64-test`; `boot64-test`; none of them in what this step changes. Main itself, checked the same evening (entry 172, in a spare tree, nothing else running): `boot64-test` alone 8 of 8 at entries 165 and 172; `make test64` 2 of 3, the third failing `aarch64-keys-test` with two channels more at the last `ps` than the first (31, then 33) - K75's bug 6, on main. So these failures come with `make test64`'s load and are main's, not this branch's. The next time it fails here, the two tables say whose the channels are.

## What is still missing

- The other half: the next time `aarch64-keys-test` fails that way, read whose handles grew. K?-ps-channels stays open until then.

## Testing note

```
make aarch64-keys-test
```

| Look for | You should see |
|---|---|
| `build/aarch64/keys.log`, after `ps` | a HANDLES column, a count for each process |
| `build/aarch64/keys.log.out`, if the totals differ | `the first ps:` and `the last ps:`, each table whole |

Automated: `make test64`
