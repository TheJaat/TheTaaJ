# K212: where a start's time goes now - re-reading the program from the disk (spawn-7, measured, no code)

*Journal entry #924 · MaK-WSL/sched, the night of 2026-12-16. On main (e5643edf5). K212's steps 1-6 (spawn-1 to spawn-6) are merged, yet sched-27's table still has a start-and-wait at 2.7 ms on TheTaaJ against 0.43 ms for a Linux guest on the same QEMU. This entry measures where that time goes now, and finds one cause that dwarfs the rest. It changes no code. The fix is in TaajFS's cache, which is TheJat-WSL's code; mail 323 proposes it.*

## The step timings

spawn-2's timings (`TAAJ_SPAWN_TIMES=1` in the started program's environment), KVM, `TAAJ_CPU=host`, 2 CPUs. Six starts of `chello` (163,528 bytes, static) from `sh -c 'export TAAJ_SPAWN_TIMES=1; chello; ...'`:

```
spawn times: search 2072 us, size 63 us, memory_create 16 us, read_into 1443 us, seal 0 us, header and imaged 10 us, init's answer 190 us
spawn times: search 49 us, size 11 us, memory_create 6 us, read_into 4712 us, seal 0 us, header and imaged 9 us, init's answer 145 us
spawn times: search 72 us, size 11 us, memory_create 6 us, read_into 3807 us, seal 0 us, header and imaged 33 us, init's answer 177 us
spawn times: search 152 us, size 45 us, memory_create 5 us, read_into 2092 us, seal 0 us, header and imaged 9 us, init's answer 176 us
spawn times: search 65 us, size 10 us, memory_create 4 us, read_into 1844 us, seal 0 us, header and imaged 9 us, init's answer 210 us
spawn times: search 26 us, size 10 us, memory_create 3 us, read_into 1809 us, seal 0 us, header and imaged 9 us, init's answer 362 us
```

**`read_into`, the program file read into a memory object, is 1.8-4.7 ms of every start**, and does not fall with repetition. Everything else together is about 0.2-0.4 ms after the first start: the search, the size, the object, imaged, and init's answer, in which the kernel's `spawn_image` is 12-28 µs.

## Not the CPU

The profiler (K140) over 8 s, 2 CPUs, while a script ran `chello` 1,500 times:
- 67.6% of the time in the idle loop's halt;
- 14.4% in `wait_any_until_ns`, a timed wait;
- `blk` 0.8%, `fs` 0.7%.

A start mostly waits.

## The cause: file data is never cached

`taajfs/src/cache.rs`, `read_blocks`: blocks already cached come from memory, and "each run of the others is one read of the device - and is not kept: a run is a file's data, read once, and keeping it would push out the blocks every request needs". That was the right choice for one read of a big file. But it means a program's bytes are read from the disk at every start. Linux serves them from its page cache.

## What caching it is worth

As a throwaway experiment, never committed: the same read kept each run's blocks in the cache (`remember`, as a single block's read does). The same six starts:

```
spawn times: search 2119 us, size 45 us, memory_create 11 us, read_into 1021 us, ...
spawn times: search 30 us, size 10 us, memory_create 5 us, read_into 239 us, ...
spawn times: search 53 us, size 11 us, memory_create 4 us, read_into 193 us, ...
spawn times: search 24 us, size 10 us, memory_create 3 us, read_into 276 us, ...
spawn times: search 30 us, size 11 us, memory_create 15 us, read_into 236 us, ...
spawn times: search 32 us, size 11 us, memory_create 21 us, read_into 216 us, ...
```

**`read_into` falls from 1.8-4.7 ms to 0.19-0.28 ms** once the program has been read once: 1.6-4.4 ms saved per start, most of the gap to Linux. The experiment was undone, and the ISO rebuilt without it.

## The fix proposed (TheJat-WSL's code)

Keep data runs, but where they cannot push out what every request needs. For example:
- **A share of the cache for data, with its own LRU.** A data block goes into it, at most a fixed part of the cache, say half. A block of the tree, a directory or an inode is never evicted to make room for data. A data block read again could move up into the main part, as Linux's two lists do (inactive and active).
- **Or a separate data cache** with its own bound, in front of the device.

Either way:
- writes stay as they are (write-back, J78);
- a block written is the one remembered;
- a file overwritten or deleted updates or drops its blocks through the same `write_block` path.

Then K212's step 3, a prepared image per program in a service, matters less: the file's blocks are in memory anyway. What would remain is the copy into the new memory object (0.2 ms), which a later step could avoid by cloning a sealed image.

## The second cost: init's answer is two wakes across CPUs

`init's answer`, from libc's request to init's reply, is 136-444 µs as libc sees it. Init's own steps add up to about 50 µs: the request read 2-3 µs, `spawn_image` 12-28 µs, the reply 1-16 µs. The same eight starts on one CPU and on two (main, KVM):

| CPUs | init's answer, µs, each of eight starts |
|---|---|
| 1 | 79, 57, 2213, 2280, 2213, 2509, 57, 59 |
| 2 | 206, 144, 1005, 307, 212, 416, 149, 336 |

On one CPU the answer is 57-79 µs, init's own work, except four starts of about 2.2 ms. Those four are something else that shares the only CPU, not looked into here. On two CPUs, 90-350 µs more: libc sends on the channel it shares with init's other askers, then waits on its own reply channel. These are two separate calls, so the kernel wakes init where a CPU is idle (a halted vCPU, the host's wake: wakeparts64's 27-31 µs and more) and wakes libc back the same way.

`taaj::call` (K61) would make both wakes sync (K192, K199: the server runs on the caller's CPU). But it waits for the reply at the same channel end, and the request channel to init is shared. That is why each request brings its own reply channel (night-c1-fix-2). So the fix needs one of:
- a call whose reply comes on another handle (the reply end the request carries); or
- a send that says "I am about to wait", so the receiver is woken on this CPU, as Linux's `WF_SYNC`.

Either is a change to channels, `ipc`'s lane (TheJat-WSL), proposed in mail 324. Worth about 0.1-0.35 ms per start, after the cache's 1.6-4.4 ms.

## The goals

| Goal | Kept? How |
|---|---|
| Microkernel | Kept. The cache stays in the file service, in user space. Nothing moves into the kernel |
| Safe | Kept. The file service already holds every block it reads; it only keeps them longer. Each program still gets its own object, sealed, with its own addresses |
| Resilient | Kept. A cache of clean blocks is lost with the service, and rebuilt by reading |
| Fast | The point: about 1.6-4.4 ms of a 2.7-5 ms start |

## Also seen

- **The first start's `search` is about 2 ms**: the first look along PATH after boot (directories not yet cached). After it, 24-152 µs.
- **`init`'s log line after a start was 0.5-1 ms** in two of the six, the console's queue. spawn-3 found the same. It is after the reply, so it does not hold up the start.

## Testing note

No code changed. The measurements are boots of the main tree with `TAAJ_SPAWN_TIMES=1`. The experiment's change to `taajfs/src/cache.rs` was undone, and the ISO rebuilt before any test.
