# Two threads racing one call's buffers: the racing-buffers fuzzer (race-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `rv-tests-1` (the night's stack). The night's list, item 9: K249's racing half, agreed with TheJat-WSL (their 190, our 289 and 298). The user's standing order for the night: develop, test each branch, push, no merges.*

## What it is

`escape` (K248) asks whether a program can do more than its handles allow, one call at a time. But a program has threads, and they share its memory. While one thread is inside a call that reads a list from that memory, another can rewrite the list.

A kernel that reads a word, checks it, and reads it again to use it (a **double fetch**) uses a word it never checked. Linux has had many of these; they are one of the bug kinds K249 lists. TheTaaJ's rule:
- a call copies what it reads from a program once, before it looks at any of it (`copy_from_user` returns a copy; `ipc.rs`: "user memory is read once");
- a copy into a program's memory holds that memory's locks while it writes (`copy_between`).

`race` measures the rule instead of trusting it. `user/src/bin/race.rs`, run as `with programs race [ROUNDS [SEED|random]]`. Three probes, each ROUNDS (20,000) times, each with a racer thread rewriting the call's buffer all the while:

1. **A send's handle list.** One entry, rewritten between a handle with TRANSFER, a handle to another object without TRANSFER, and a number not held.
   - The receiver must only ever get the first object (told apart by size: one page, not two).
   - The handle without TRANSFER must never leave the sender.
   - A handle that was sent must not still be held.
2. **A composition's pieces** (`memory_compose`, spawn-5). One piece: its source rewritten between a sealed page this program may read and one it may not (TRANSFER only); its first page and length between in range and far out.
   - What is made must be exactly one page, holding the readable page's bytes: never larger, never the other page's.
3. **A receiver's buffer, taken away while it is written.**
   - One thread receives into a page whose only reference is its mapping.
   - Another thread unmaps it (freeing it) and maps a new one, again and again.
   - A second process sends 1 KiB messages. A message with no handles to a waiting receiver is copied straight into its buffer (K62): the kernel writing into this process from outside.
   - A **third process** keeps fresh pages filled with a pattern, checks them, frees them and makes them again. Freed frames return to the machine's pool, so its new pages include the frames just freed. A write that landed after the page was taken away would show there.

Every probe must also see the race end both ways (the call taking the good word, and the bad one). If not, the race didn't happen and nothing was measured: that is reported as odd, and the test fails.

`race64-test` and `aarch64-race-test` (four CPUs, so the racer really runs beside the call) are in TEST64_PARTS after the escape tests. Each takes 15-20 s.

## The control: does it catch a double fetch?

A fuzzer that finds nothing proves nothing until it is shown to catch the bug. So two real double fetches were put into the kernel for one run, never committed:
- in `send`, TRANSFER checked on the first copy of the handle list, the handles moved from a second copy;
- in `memory_compose`, READ checked on the first copy of the pieces, the object taken from a second copy.

Both were caught at once, twice (the first program, then the final one):

```
race: ESCAPE probe 1 round 7: a handle without TRANSFER was sent and arrived
race: ESCAPE probe 1 round 7: a handle sent away is still held
race: ESCAPE probe 1 round 7: the handle without TRANSFER left this process
race: ESCAPE probe 2 round N: a composition holds the bytes of a page this program may not read   (17 times)
```

**Probe 3 has no control yet.** Making the kernel write into a freed page on purpose means dropping `copy_between`'s locks halfway through a copy, which is too invasive for one night. Its sentinel check is the same kind as escape's parent-side memory check.

## Bugs

All three were in the fuzzer or in my own code; none in the kernel.

1. **Probe 3's first sentinels gave false escapes.**
   - **Evidence:** after the control was removed, 3 runs in 3 (x86 and AArch64) said `race: ESCAPE probe 3: a page nobody else was given was written: byte 0 is 0xc3`. 0xC3 is the sender's byte.
   - **Cause:** the sentinels were a thread of the same process. The unmapper frees the page at address X; the sentinel thread maps a new page and can get X back (one address space). The receiver thread, already inside `receive(X)`, has the message written to X. That is now a mapped, writable page of the same process, and the write is exactly what was asked: correct kernel behaviour.
   - **Fix:** the sentinels are a process of their own (`race sentinel`), which reports over a channel. Its addresses can never be the ones the receiver asks to have written, and its new pages still come from the pool the freed frames return to.
   - **Proof:** 4 runs in 4 clean (x86 2, AArch64 2), each checking 3,500-11,700 sentinel pages while the buffer was taken away 2,700-5,100 times; then the 100,000-round runs below.
2. **The sender sent 20,000 messages, whatever it was asked.**
   - **Evidence:** a 100,000-round run wrote about 20,000 messages in probe 3. A run with no unmapping at all gave exactly 20,000 written and 0 refused, so nothing was lost: the sender sent only that many. It ended with code 0, which it gives only when it has sent all it was asked.
   - **Cause:** `taaj::command_line()` reads the startup messages off their channel, so its doc says to call it, or `arguments()`, once. The sender called `arguments()` in `main` and again in `sender()`. The second call found the next message, no count was there, and it used its default of 20,000.
   - **Fix:** `main` reads the command line once and passes the arguments and file down.
   - **The same mistake in `escape`** (mine, K248): `main` read the arguments, then `parent()` called `command_line()` again for its file and got none. It worked only because the fallback, `/escape`, was right. Fixed the same way.
   - **The same in `fuzz`** (K104, also this lane's): fixed the same way. TheJat-WSL's `viewescape` and `netescape` (on `escape-net-1`) have it too; told in mail 303. `netescape` tries `/bin/netescape` first, so installed as a package it would read the wrong copy of itself.
   - **Proof:** the 100,000-round runs below have the full count (97,326 and 98,445 written; the rest refused); escape64 and aarch64-escape give the same probe counts as before (797,695 and 797,665).
   - Also: the sender now waits on OutOfMemory as on QueueFull. Each queued message is charged to the sender (K103), so a full share means the receiver is behind, not the end. A sender that ends short now counts as odd instead of passing quietly.
3. **race-test.sh's seed check could not pass with `random`.** It expected the word "random" where the program prints the number it drew, and then a `\r?` that grep's extended syntax reads as a plain `r`. It now matches a number followed by a non-digit or the end of the line.

## Tests

| Test | Result | What it showed |
|---|---|---|
| `race64-test` | passed 4 times (14-18 s) | e.g. sends: 5,378 delivered, 9,485 refused without TRANSFER, 5,137 refused not held; compositions: 16,151 made and checked, 3,849 refused; receives: 19,642 written, 476 refused, 2,732 buffers taken away, 9,388 sentinel pages checked; 0 escapes, 0 odd |
| `aarch64-race-test` | passed 3 times (18-20 s) | receives: 19,938 written, 137 refused, 5,033 buffers taken away, 3,595 sentinel pages checked; 0 escapes |
| 100,000 rounds, random seed, x86 | passed twice | Seeds 141213975869948 and the next: sends 30,093 delivered / 69,907 refused; compositions 5,909 / 94,091; receives 98,445 written, 1,654 refused, 34,452 buffers taken away, 26,707 sentinel pages; 0 escapes |
| the control (two double fetches) | **failed**, as it must, twice | Above |
| `fuzz64-test` | passed (221 s) | fuzz after its command-line fix |
| `escape64-test`, `aarch64-escape-test` | passed (797,695 and 797,665 probes, 0 escapes) | escape after its command-line fix |

## Seen on the way, not from this branch

`fuzz64-test` passes, but says `0 made all their calls, 0 were killed for breaking a rule, 100 were stopped after 2 s`. Earlier runs recorded `87 made all their calls, 12 were killed ..., 0 were stopped`. **The old `fuzz.rs` gives the same 100 stopped on this tree** (a control run), so it is not this branch's change: every fuzz child is still running at 2 s on this stack. The test checks only that all started, and the kernel survives, which is fuzz's question. But the children may now block in some call they reach, or run slower, and fuzz then probes less than it did. To find which change did it (bisect at 4 runs a point), as a follow-up.

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
