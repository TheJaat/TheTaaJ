# swapd-keep-1 (E5, K208): swapd never forgets a page it could not write, nor gives zeros for one it could not read back

*Journal entry · TheJat-WSL, 2026-12-22. On swapd-hostile-1. TheTaaJ: swapd. TheKernel `swapd-keep-1`: swap-test.sh. Found while testing evict-race-1; needed before K208's default (swap-default-1), under which every program's heap goes through swapd.*

## Why

When memory is short, the kernel sends a swap page's bytes to swapd (STORE) and frees its frame. From then on, swapd's copy is the only one.

swapd gathered STOREs and wrote them to /var/swap through the file service. If a write failed, it said "[swapd] N pages not kept" and forgot them. If a read failed, it said "a page could not be read back: zeros" and gave the program zeros. Either way, a program's memory was lost without the program knowing: it ran on with zeros where its data had been.

A write or read fails whenever the file service is restarted, or slow to answer while memory is short. A file service restarted by init (a crash, or "has not answered for 4 s") lost every page swapd was given meanwhile. With K208's default every program's heap is swap, so one fs restart under memory pressure would have corrupted every program that had pages out.

## How it was found

evict-race-1's first working mutant (a 20 ms wait in reclaim after its look at the mappings, on main's kernel) made reclaim slow enough that fs did not answer for 4 s.

- init restarted fs six times, then gave up on it.
- swapd said "pages not kept" 1420 times and "could not be read back: zeros" 352 times.
- swapcheck read 32750 of its 40960 pages wrong.

The mutant did not cause the loss: it only made fs slow. The loss is swapd's, on main as it is.

## What changed

- **`write_pending`:** a run whose write fails stays waiting, with its bytes, and the error is returned. Nothing is marked unstored.
- **`Keeper::write`:** tries again each tick until every page is written. It says the first failure once ("N pages not written yet: ... - kept, and tried again each tick") and the recovery ("the file service answers again: every page kept"). Meanwhile swapd reads nothing more from its pager channels. The kernel, finding them full, keeps its pages (a STORE that cannot be sent leaves the page where it is: reclaim.rs). So at most a batch and a turn's pages wait in swapd.
- **`fill`:** a read that fails is tried again each tick, said once. A page the file does not have at all (a short read) is still zeros, and said: no read again would find it.
- **TheKernel swap-test.sh** (a restart check, not the bug's proof: see Bugs):
  - a second `swapcheck 160 &`; once the kernel says pages went to their pagers again, `service kill fs`;
  - both swapchecks must read every page back;
  - fs must have been restarted;
  - neither "pages not kept" nor "could not be read back: zeros" may be in the log;
  - the boot's time limit 240 s to 360 s.
- **TheKernel serial-type.py** (AArch64's typist) knows `next~~:WORD`, as qemu-boot.sh does (Bugs, 2).
- **`Space`** (swapd's stretches of the file) (Bugs, 3):
  - no stretch past the volume's size (`Files::space`), nor FILE_MAX;
  - a stretch given back is joined to the free ones it touches, and to the file's end if it reaches it.
- **The swap tests' disks** (Makefile, `SWAP_TEST_DISK_BLOCKS`): 512 MiB, not 192 (Bugs, 3).
- **`Pending`** loses the two fields nothing read once a failed write stopped forgetting pages; `Keeper::write` loses its unused argument. user/ has no warning on either CPU.

## Bugs

1. **swapd lost pages on any failed write or read** (above).
   - Fix: kept and tried again.
   - Proof: by injected failures, two builds never pushed. Each makes swapd's writes 50 to 69 and reads 50 to 59 fail as a stopped file service makes them fail (PeerClosed). On the old swapd (kpbi) swap64-test must fail; on this branch's (kpi) it must pass, every page read back. Both ran swap64-test on 2026-12-22, with 30 failures injected in each:
     - **kpbi, the old swapd (7290e4f99): failed, as it must.** It logged `[swapd] 1 pages not kept: the file service stopped before answering ...` 20 times and `[swapd] a page could not be read back: zeros` 10 times, and swapcheck said `30 pages WRONG`.
     - **kpi, this branch's swapd (df9c67cce): passed.** It logged `[swapd] 20 pages not written yet: ... - kept, and tried again each tick` and `[swapd] a page could not be read back yet: ... - tried again each tick`, then `[swapd] the file service answers again: every page kept`. Both swapchecks said `every page as written`.
   - **The fs kill in swap-test does not prove it.** The old swapd with the new test (kpb, 22:49-22:52) passed: fs was killed and restarted during the second swapcheck, and no write or read failed. The kill landed between swapd's writes, and a write after the restart goes to the new fs. The step stays, as a check that a restart of fs loses nothing, but the proof is the injection.
2. **AArch64's swap-test typed nothing** (found in this branch's own aarch64-swap-test, kp1b).
   - Evidence: the shell said it was ready, and nothing more was typed; the test said `the steps did not all run`.
   - Cause: the new step's `next~~:` wait is qemu-boot.sh's (x86), unknown to serial-type.py. Taken for a key, it had no bytes, and serial-type stops before typing anything when a key has none.
   - Fix: serial-type.py knows `next~~:WORD`: as `next:`, for ninety seconds.
   - Proof: on the host, with swap-test's own keys, the old serial-type.py exits at once (`no bytes known for the key 'next~~:sent,to,their,pagers'`) having typed nothing, and the new one types `pagecheck` and waits on. On the machine: kp2 (6eef46683) passed aarch64-swap-test, with fs killed and restarted during the second swapcheck.
3. **swapd gave stretches of the file past the volume's end, and a page written there was refused for ever** (found in swap-default-1's swap64-test, sd3).
   - Evidence: `[swapd] 32 pages not written yet: too big for a file - kept, and tried again each tick`, during swap-test's second swapcheck. With every service's heap in swap (swap-default-1), it never ended, and the test failed: `swap memory was not read back as written across the file service's restart`.
   - Cause: taajfs refuses a file bigger than its volume (`max_file_size`: 49152 blocks, 192 MiB, on the test's disk). swapd hands out stretches up to its own FILE_MAX, 1 GiB. Its free stretches were also never joined: a program's pieces and its object came back as several, and the next big object went to the file's end. Before this branch, those pages were lost (zeros); with the retry, swapping hung.
   - Fix: the volume's size is swapd's limit; stretches are joined. Past the limit a request is FULL, which a heap takes as "reserved memory instead" (K208), and swapcheck as no swap.
   - Proof: `Space` copied into a host program (swapd is a no_std program, with no host tests of its own), with three checks:
     - the limit: nothing given past it;
     - sd3's case: a piece and an object given back apart are one stretch, and the next object fits where the last one was;
     - 2000 random runs of 200 takes and gives against a model: no overlap, every byte below the end free or held, none of the free touching, and all given back leaves nothing.
     It passes. Two mutants fail it: the old `give_back` (pushing only), and the old limit (FILE_MAX). On the machine: kp2 (6eef46683) passed swap64, aarch64-swap and heapswap64, saying `[swapd] ready: memory swapped to /var/swap, up to 192 MiB`. swap-default-1 on it (sd4) passed swap64, the test sd3 failed: both swapchecks `every page as written`, with fs restarted between.
   - **The test disks then had to grow.** With swap-default-1 on top, sd4's heapswap64 failed: `heapswap pressure 160` was ended for want of memory. A heap of 160 MiB grows in pieces that double, about 191 MiB of the file, and the services' heaps hold more. On a 192 MiB volume the last pieces were FULL, so that memory was reserved, and the machine ran out. That is what the limit should do on such a disk, so the four swap tests' disks are now 512 MiB (sparse files on the host). kp3 then passed heapswap64 and aarch64-heapswap (160 MiB `every page as written`), and swap-default-1 on it (sd5) passed all five swap and boot tests.
   - **Not changed:** a lasting refusal (a full disk, NoSpace) is still tried again each tick: swapping programs wait until there is room, and lose nothing. Giving their pages back to their memory instead would end the wait, but it is not safe yet. MEMORY_SUPPLY does nothing to a page the kernel is still evicting: reclaim sends a STORE before it marks the page missing, and the kernel can be preempted between the two. So a page given back in that moment would be lost. Not done, below.

## Tests

Boots by TheJat-WSL, 2026-12-22 and 23 (x86-64 under KVM, AArch64 under TCG):

| Run | Tree | Target | Result |
|---|---|---|---|
| kp1 | 1e000a179 | swap64 | passed |
| kp1 | 1e000a179 | aarch64-swap | failed: the shell had not come when the test began to type (the CPU busy in user mode, in SHA-512); not taken apart further. kp1b, its rerun, failed on Bugs 2, and kp2 passed |
| kpb | the old swapd with the new swap-test | swap64 | passed - the fs kill proves nothing (Bugs, 1) |
| kpbi | 7290e4f99, the old swapd with failures injected | swap64 | **failed, as it must**: `30 pages WRONG` |
| kpi | df9c67cce, this swapd with failures injected | swap64 | passed, every page as written |
| kp1b | 1e000a179 | aarch64-swap | failed: nothing typed (Bugs, 2) |
| kp2 | 6eef46683 | swap64, aarch64-swap, heapswap64 | passed; `up to 192 MiB`; fs restarted during the second swapcheck on AArch64 |
| kp3 | c422f8d35 (the 512 MiB disks) | heapswap64, aarch64-heapswap, boot64 | passed; `up to 512 MiB`; heapswap pressure 160: `every page as written` |
| sd4, sd5 | swap-default-1 on 6eef46683, c422f8d35 | swap64 | passed (sd3 had hung on `too big for a file`) |

swap64 on c422f8d35 itself was not run: c422f8d35 changed only the disks' size, and swap-default-1 on it (sd5) passed swap64 and aarch64-swap.

Host, on c422f8d35 (2026-12-23): servicefile's `cargo test --release`, `make idl-check`, `make libc-test` and lanes-check passed; `cargo check --release` of user/ on x86-64 and AArch64, and of the kernel on x86-64, with no warning; the kernel for AArch64 compiled with no warning in kp2's and kp3's boots. `Space` in a host program, as in Bugs 3. journal-check and ready-check passed with this entry in the branch.

## Not done

- **If the file service never comes back** (init gave up on it), swapd waits for ever. Every program that touches a page out in swap then waits too, rather than running on with zeros. That is the safer of the two; nothing can give the pages back without the disk.
- **init's "has not answered for 4 s"** kills fs under heavy memory pressure, when fs is slow because memory is short. Restarting it frees nothing; under swap it delays the writes that would. A watch that waits longer while memory is short (memd says so) is a separate change, to init: K287 (rows-m5-1).
- swapd still serves on one thread: while it waits for the file service, every session waits.
- **A full disk** holds every swapping program until there is room (Bugs, 3). Giving the pages back to their memory needs MEMORY_SUPPLY to wait out an eviction in progress, rather than do nothing (a kernel change). Then swapd could give back, and ask nothing more until space frees. Row K288 (rows-m5-1).

## The goals

- **Reliable:** no program's memory is ever lost without a word; a failure waits or is said, never turned into zeros.

## Testing note

Start: `make run64` (192 MiB, with the disk).

| Type | You should see |
|---|---|
| `swapcheck 160 &`, then while it runs `service kill fs` | `[init] fs ended with code -1001 - restarting it`, maybe `[swapd] N pages not written yet: ... - kept, and tried again each tick` and `[swapd] the file service answers again: every page kept`, then `swapcheck: 160 MiB of swap memory: 40960 pages written and read back in N ticks; every page as written` |

Automated: `make swap64-test`, `make aarch64-swap-test` (both in `make test64`).
