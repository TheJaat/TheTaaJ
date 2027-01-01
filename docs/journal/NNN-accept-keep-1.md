# accept-keep-1: the network service sends what its hold still owes before it ends, so a program waiting in accept gets its connection after a restart

*Journal entry · MaK-WSL, 2027-01-01 (M6, a correctness fix; not speed). On main (fab70a843; TheKernel dfa23ac3, unchanged). TheTaaJ: `servicefile/src/backlog.rs`, `user/src/hold.rs`, `user/src/bin/net.rs`, `user/src/bin/common/serve.rs`, `user/src/bin/netsurvive.rs`. No kernel change.*

## Why

speed-conn-1's profile (on TheJat-WSL's net-fast-5, not main) found that under `netbench -e` net printed `[hold] listen.PORT could not be kept: init's queue is full` about 1,700 times a run. Each time, the hold's record of a listener's count was left below its program's count. After a restart (K59), the new net takes a listener back with the record's count, so a program waiting in accept could wait for ever.

First, whether main has it:
- **Not that bug.** net-fast-5 branched off main at net-fast-2 (ef3fe7d45), 82 commits back, before keeper-leak-1. On net-fast-5, a keep that finds init's queue full is dropped.
- On main, since keeper-leak-1 (c8b252bde, 7c5342ee1, 6c83d4511), such a keep is **owed**: kept on a list in the process, one op a name, the newest in place of an older one, and sent later in order. net's loop sends it when it is due, backing off from 1 to 32 ticks. So on main the record catches up - unless net ends first.
- **Main's remaining gap:** what is owed lives in net's own memory. A RESTART (`main` returning 5) ended the process with the list unsent. The next net took back the count from before the owed keep, and the asks in between were lost. This is the same loss as the profile's, with a shorter window, and the window is open exactly when the machine is loaded.

## What changed

1. **`Owed::settle`** (servicefile::backlog): everything owed is sent before the end. Send what fits; while any is still owed, wait for room (`wait_room`, false once the caller's limit has passed) and send again. It does not use `flush`'s backoff: nothing comes back later to try again. `wait_room` is told whether the last send moved anything, so a queue said to have room that still refuses is not tried again in a spin.
2. **`Hold::settle_owed(until, last)`**: that, over the process's owed list, holding its lock throughout, so another thread's keep made meanwhile waits and is not sent ahead. It waits for room with `wait_writable` on the hold's channel, and sleeps a tick when a send moved nothing. It returns how many are still owed. With `last`, the lock stays held until the process has ended. net's shard threads run until the exit, and a keep they make after the settle (a count lowered at a hand-over) now waits for ever instead of being owed and lost.
3. **net, at a RESTART's end:**
   - First, one `keep_again` pass (below).
   - Then `settle_owed(now + END_SETTLE_WAIT, true)`. If anything is left, net says how many, in one line.
   - **END_SETTLE_WAIT is 2 s** (200 ticks):
     - init serves each hold every pass of its loop, up to 32 requests, unless keeper's queue is full. It then waits at most 10 ticks a pass for room (KEEPER_ROOM_WAIT). So a full queue is a burst, emptied in ticks.
     - Its watchdog (`watch net.out net-info 400` in net.service) is patient for 4 s. A ping sent just before the end goes unanswered while net waits. 2 s is half of that, so init never stops the ending service as hung.
     - Nothing else in init times a service's end: init's restart path starts the next process when the old one has ended (`wait_any`).
   - The old net's KEEPs sit in the hold's queue ahead of the new net's LIST and TAKEs (one channel, first in first out: keeper keeps the pair), so the new net takes back the last count.
4. **Keeps that fail are kept again** (risk 3 of the report, part 2). A keep whose channel cannot be copied (net's handle table full, or no memory) was said and forgotten. The listener's record stayed behind its count until the count next changed, and a UDP socket's was not kept at all.
   - Now each `Socket` and `Listener` has `unkept`. `keep_socket` and `keep_listener` set it from `Hold::keep_checked`, along with a shared flag.
   - The control thread keeps them again every second while any is unkept (`keep_again`, KEEP_AGAIN_EVERY; its time is in the loop's deadline), and once more at the end.
   - `Hold::keep_checked` says a failed copy once, not once a try, until a keep goes through (COPY_FAILED_SAID, one flag for the process).
5. **Proven impossible, not handled** (risk 3, part 1). The owed list refuses a keep past 256 keeps or 192 handle copies. Every keep net makes is of a live socket or listener: one name each (`udp.PORT`, `listen.PORT`), one handle each. A close replaces an owed keep with a forget, which counts towards neither bound. So at most SOCKETS + LISTENERS = 128 keeps and handles are owed at once. A `const` assert in net.rs keeps it so.
6. **fs** (step 4 of the check): its clean stop already sent its own owed node keeps for half a second (`keeps_out_before_stop`, fs-pages-1). But its other keeps go through `Hold::keep`, and their owed list ended with the process: the watches', the live queries', the power channel's and the served tree's. The same half second now settles those too (`settle_owed(until, false)`: fs goes on to commit and flush after it).
7. **netsurvive's new step 5**, in tcp-test.sh, so in tcp64-test, e1000-64-tcp-test and aarch64-tcp-test:
   - 16 more listeners each ask for 8 connections at once, raw on their channels: 128 keeps.
   - Meanwhile 4 threads make and take connections through loopback: two keeps each, on net's shard threads.
   - net is asked to end right behind the asks.
   - Once it is back, 8 connections are made to each port, and each must be handed over without a new ask.
   - The old step 5, the crash, is now step 6.

## Not done

1. **A crash or a kill still loses what is owed** (risk 2). K148's CRASH (a panic), a fault, or a stop by the watchdog ends net with no chance to settle.
   - The window is from a keep finding init's queue full until the owed list is sent. net's loop tries again 1, 2, 4 ... up to 32 ticks apart while init stays full. So it is up to about a third of a second past the queue's last full moment, and it is open only under hold load.
   - Closing it needs the count kept somewhere that outlives the process before the ask is taken. One way is speed-conn-1's upper bound, with its round-2 review's three problems. Another is the count in the listener's own kept memory. Both are bigger changes than this fix.
2. **display and term return from `main` on errors with keeps perhaps owed.** display: `LOCK_KEPT`, `SESSION_KEPT`, the wallpaper, scales, doors (its waits failing, `return 5`; its messages channel closed, `return 0`). term: its wait failing, `return 5`. These are error ends, not asked-for ones, and init mostly stops these services by kill. A lock state owed at such an end would be taken back as it was before. Settling before those returns is cheap; not done here, to keep this change to the ends that are asked for.
3. **The registry** keeps its own owed list over its raw hold channel. It ends only when init is gone (`return 0`), on errors, or by its crash test. It has no asked-for end to settle at.
4. **A keep refused because init's end is gone** (`keep_checked` false for `Try::Failed`) is kept again every second for ever, quietly. It is cheap, at most 128 keeps a second, but pointless. Telling the reasons apart would need `Hold` to say why a keep failed.
5. **netsurvive's net ends:** it now ends the network service four times (step 2, step 5, step 6's two crashes; the third crash is refused). init gives up at the fifth end in 30 s (net.service keeps the default `restart 5 in 30`). One unexpected end during tcp-test's netsurvive would now leave the rest of the boot with no network. The margin is written at the step.
6. **net-fast-5 and speed-conn-1:** merged with main, they get keeper-leak-1 and this fix. net-fast-5's own keeps (`held_as`, LISTENER_SHARE) should be checked to go through `Hold::keep`, and so through the owed list, at that merge. The speed work (writing the count less often) stays on hold, as asked. This fix does not change how often net writes.
7. aarch64-test's fault boots fail on main (the Image is over 16 MiB). stack-batch-2's TheKernel 380971ba fixes it; not ported here.

## Bugs

1. **A RESTART of net ended it with keeps still owed, so a program waiting in accept after the restart never got its connection.**
   - **Evidence:** netsurvive's new step 5 on the base: `[netsurvive] 15 of 128 connections asked for before the end under load were handed over after it`, and tcp64-test failed (`FAIL: netsurvive found a socket, a listener or a connection not as K59 says`).
     - A temporary print in net at the end (not committed) said `owed at end: true` for this restart and `false` for step 2's idle one.
     - Nothing was said on the console: a keep that is owed is quiet.
   - **Cause:**
     - Under the burst, init's queue for net's hold filled. Each listener's newer keep was owed in place of the older one.
     - `main` returned 5 right after answering the RESTART, and the owed list ended with the process.
     - The new net took back each listener with the count of its last keep that was sent - for most, 0 or 1 of the 8 asked.
     - The asks net had taken were gone. The program's accept waits for a connection net does not know it wants.
   - **Fix:** What changed 1-3.
   - **Proof:**
     - With the fix, the same boot passes: `128 of 128 connections asked for before the end under load were handed over after it`, tcp64-test passed, and net said nothing was left owed.
     - The host test `an_end_settles_what_is_owed_or_its_count_is_lost` plays both sides: without the settle, keeper ends with count 2 of 8; settled, it ends with 8.
2. **fs's clean stop ended with its hold's own owed keeps unsent** (the same pattern, found by step 4's check, not reproduced in a boot). A watch, a live query or the power channel kept in a burst just before a `service restart fs` was taken back by the next fs as it was before, or not at all. **Fix:** What changed 6.
3. **A keep whose channel could not be copied was said and forgotten** (risk 3, from reading, not reproduced: it needs net's handle table full). **Fix:** What changed 4.

## Tests

- `cd servicefile && cargo test --lib` (under the build lock, capped): 90 passed. Three are new:
  - `an_end_settles_what_is_owed_or_its_count_is_lost`;
  - `a_settle_stops_at_its_limit_and_drops_what_is_refused_for_good` (the limit, a refusal for good, and the `moved` flag).
- `python3 tools/coverage.py servicefile net`: servicefile 100.0% of lines (floor 100), net 97.3% (floor 97). The net crate is not changed; `user/` has no host tests.
- tcp64-test on the base: failed as above, 15 of 128. With the fix: passed, 128 of 128.
- The boots on the final build: see the Testing note.
- Independent reviews:
  - Round 1: no blocker. Five SHOULDs:
    1. keeps after the settle, from the shard threads - the lock is now kept to the exit;
    2. the unkept not tried at the end - one `keep_again` pass now comes first;
    3. the margin of ends - written at the step and in Not done 5;
    4. crashes - Not done 1;
    5. display's and term's error ends - Not done 2.
  - Round 1's NITs: a possible spin (`moved`), the end line's wording, the owed bytes not wiped at the exit (a comment: the kernel frees the pages), the process-wide said flag (its doc). All taken.
  - Round 2: clean. One optional NIT, taken: `settle_owed`'s doc warns that with `last` the calling thread must not use the hold again.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Unchanged: no new request or right; the hold's records are as before |
| Fast | Unchanged in the loop; a RESTART's end may wait up to 2 s for init (only while init's queue is full); a failed keep costs one try a second |
| Reliable | Better: a restart no longer loses the connections a program asked for, nor fs's watches and live queries at a clean stop |
| Small kernel | Nothing in the kernel |

## Testing note

MaK-WSL, 2027-01-01, on the final build (3e1426286; x86 under KVM, AArch64 emulated), each once, all passed:
- tcp64-test - netsurvive's step 5 under load, the new check: `128 of 128`. It failed on the base: 15 of 128.
- e1000-64-tcp-test and aarch64-tcp-test, the other net restart boots: also `128 of 128`.
- aarch64-net-test, netescape64-test, netstress64-test, boot64-test.
- In none of them did net say a keep was still owed at its end.

For the full test: tcp64-test's netsurvive line `128 of 128 connections asked for before the end under load were handed over after it`. A lower number means asks taken by the old net were lost at its end. A line `[net] N of its hold's keeps and forgets still found no room in init's queue at its end` says init did not take them within 2 s (Not done 1's window, at a clean end).
