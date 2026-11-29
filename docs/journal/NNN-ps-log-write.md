# Channels counted while the log is being written

*Journal entry #NNN · a step, MaK-WSL/sched's K?-ps-channels. The boot tests type `ps` before running any program and again after the last, and fail if the processes, threads or channels differ - something a program forgot. Once in ten `aarch64-keys-test`s or so they did differ, by two channels (K75's entry, bug 6). Entry 173 made the test print both `ps` tables when that happens; tonight it happened three times, and the tables said what it is.*

## Why

A check that fails on its own now and then gets ignored, and then a real leak goes with it.

## What the tables said

Three runs of `make test64` on 2026-11-28 (K115's, and lost-key's twice), `aarch64-keys-test` each time:

| Run | Where the extra was | logd | fs | blk | channels |
|---|---|---|---|---|---|
| K115 | the first `ps` | 3 / 2 | 7 / 5 | 9 / 7 | 34 / 32 |
| lost-key | the last `ps` | 2 / 3 | 5 / 7 | 7 / 9 | 33 / 35 |

(first / last; nothing else changed.) logd keeps the system log on the disk (K136): every fifth of a second, if something new was logged, it writes it - a request to fs, which writes to the disk's driver. While that is under way logd holds one handle more, fs and the driver two each, and two channels are open that are not otherwise. Typing `ps` is itself something new for the log (`[shell] line: "ps"`), so a write is often just starting when `ps` counts; on a slow machine (AArch64, emulated, under `make test64`'s load) it is still under way now and then.

## How it works

`check-boot.sh`, when the two counts differ, compares the tables name by name. If the difference is exactly a log write in flight - the same processes and threads, two channels apart, logd one handle apart, fs two, the disk's driver (blk, ahci, nvme or usb) two, all the same way, and no other name's handles changed - it says so and passes:

```
check-boot: the channels differ by a log write on its way at the first ps, through logd, fs and blk - not a leak
```

Any other difference fails as before, with both tables.

## Bugs

None.

## How I checked it

- The check, by itself, on the logs of tonight's three failures: each explained ("the first ps" for K115's, "the last ps" for lost-key's); on a log made from one of them with the shell holding one handle more at the last `ps`, and on one with one channel more: not explained - they fail.
- `make test64`: passed whole, every part. And again, whole, with main merged in for the night test (entries 175 to 178: K115 changed `check-boot.sh` too).

## What is still missing

- A `ps` that never meets a write: logd could be asked to be quiet for a moment. This lets the one harmless difference through instead; any other is still caught.
- Another difference, seen in K81's run with main merged (the night test): 34 channels, then 33 - the handles those of a log write at the first `ps` (logd 3 then 2, fs 7 then 5, blk 9 then 7), but one channel too few to be it alone: at the last `ps` one more channel was open that no process held - most likely an end on its way in a message. Not let through (it is not the shape above); not known yet whose. The same cure would end both: a `ps` taken when the system is still.

## Testing note

```
make aarch64-keys-test
```

| Look for | You should see |
|---|---|
| its output | nothing about channels - or, now and then, `check-boot: the channels differ by a log write on its way at ...` |

Automated: `make boot64-test`, `make aarch64-keys-test`, `make test64`
