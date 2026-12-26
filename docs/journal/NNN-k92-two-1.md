# k92-two-1 (K92): the shared zero page with two processes, in a boot

*Journal entry · MaK-WSL, 2026-12-25 (M6). On main (831046758, night-r5-1, which holds k92-objects-1 and k92-discard-1). TheTaaJ: `user/src/bin/heapswap.rs` (`heapswap two`, `heapswap two-b`). TheKernel: `kernel64/scripts/heapswap-test.sh` (the step and its line), on TheKernel's main (e5ffca9). A test only: no kernel code changed. Claimed by MaK-WSL in mail 548.*

## Why

K92's row said what was left: "a two-process boot test". k92-objects-1's boot step (`heapswap zero`) is one process with two mappings and two threads. The design (`1292-k92-objects-design-1.md`, test 1) asked for two processes. Its own words: the first write's step 2 "relies on the ZERO object's `mapped` list being complete", and "no test today has two processes reading and writing one ZERO object at the same time". `take_out_paged` works per (process, start), so a second process goes through the same code. But no boot had shown it, and none had shown how a shared object's frames are counted between two processes:

- who pays when the other process writes;
- who is given back when the other discards;
- what a private copy costs.

## The test

`with programs heapswap two` (A) makes one ZERO object of 64 pages. A is its pager, as in `zero`. A maps the object writable and starts a second `heapswap` (B, `heapswap two-b`) with `taaj::start::start`: B's standard input carries A's requests, and its standard output carries B's answers. `with programs` is what lets A start a program. A sends B the object's handle (READ, WRITE, TRANSFER), and B maps it twice: shared and writable, and private (K201). Then come eleven steps. A runs each one's own part, asks B for B's part, and looks again after B answers.

Each of B's answers carries B's `memory_used` and the number of words B found wrong. A reads its own `memory_used` at the same point. Each step is therefore counted in both processes, from one answer to the next:

| Step | What happens | A | B |
|---|---|---|---|
| 1 | A reads every page: zeros | +0-8 (its page tables) | 0 |
| 2 | B reads every page of both mappings: zeros | 0 | +0-8 (its page tables) |
| 3 | A writes page W; both see it in every mapping, B's private one too | +1 | 0 |
| 4 | B writes page V through its shared mapping; A sees it | +1 (the maker pays) | 0 |
| 5 | B writes P and W through its private mapping; A and B's shared mapping see neither | 0 | +2 (its own copies) |
| 6 | A writes P; B's shared mapping sees it, and B's private copy of P stays B's | +1 | 0 |
| 7 | The kernel writes page R: B receives a page-long message from A into its shared mapping (`user_pages`' write, not a fault); both see it | +1 | 0 |
| 8 | A discards every page (MEMORY_DISCARD); both see zeros, and B's private copies stay | -4 | 0 |
| 9 | B writes V again | +1 | 0 |
| 10 | B discards V through its own mapping | -1 (given back to the maker) | 0 |
| 11 | B unmaps both mappings and ends | 0 | -2 (its copies) |

Every page was read first by both processes before anything wrote it. So each first write (steps 3, 4, 6, 7, 9) had to take the zero page out of all three of the object's mappings, in both processes. Otherwise a mapping that still held it would read zeros, and the wrong-word count would say so. Each check reads both ends of every page in every mapping against a model of what that mapping should hold.

The test line, all on one line in the log (`heapswap-test.sh` matches it whole):

`heapswap: two: 64 pages of a ZERO object shared with a second process; read first by A: A +n, B +0; by B: A +0, B +n; A wrote one: A +1, B +0; B wrote one: A +1, B +0; B wrote two privately: A +0, B +2; A wrote one B holds privately: A +1, B +0; the kernel wrote one, a message B received: A +1, B +0; A discarded all: A -4, B +0; B wrote one again: A +1, B +0; B discarded it: A -1, B +0; B unmapped and ended: A +0, B -2; 0 asked of the pager; every word as each mapping should see it`

with n 0-8.

**The counts are exact, apart from the page tables of the first reads** (0-8, the same margin as `zero`'s). That needs nothing to be given back or taken in a step except what the step says. k92-discard-1's "129 of 128" came from a thread's stack unmapped by a `join` inside the counted window. This test keeps the following out of every window:

- **No thread ends** inside a window. The pager thread is joined after the last count.
- **The pager thread has started before the first count** (`TWO_UP`, set after its first wait). Otherwise its stack and its buffers could be touched for the first time inside step 1.
- **Nothing is allocated between the counts**, in either process. A's heap is made of swap pieces charged to A, so a new piece inside a window would add to A's count. The page for step 7 is made before the first count. B allocates nothing after it has mapped the object: every buffer is on its stack.
- **The same code runs in every window.** A's `ask` and B's loop do the same calls every time, so a first deeper call cannot touch a new page of a stack in one step only. A's first exchange with B (MAP) comes before the first count.

**Who pays** follows k92-objects-1: an object's frames are charged to its maker's account (`fill_zero(n, object.account())`), whichever process writes or discards. A private copy is charged to the process that made it (`copy_on_write` → `own_copy`).

**Fork.** The item asked for a copy-on-write child if a fork-like spawn exists. TheTaaJ has none (`fork` is ENOSYS, `taaj::start`'s comment), so B's private mapping stands for it. It uses the same copy-on-write path a forked child's would: reads the zero page without a frame, and a write makes a private copy charged to the writer.

## Bugs

None found.

## Tests

On this branch (TheKernel k92-two-1, c4021bb), on MaK-WSL under KVM, each boot under the machine's test lock, one at a time. Every build was capped (`systemd-run --user --scope -p CPUQuota=400% -p IOWeight=50 -p MemoryMax=6G nice -n 15`).

- `cargo build --release --bin heapswap` and `cargo clippy --release --bin heapswap` (x86-64, `RUSTC_BOOTSTRAP=1`): no warnings in `heapswap.rs`. `make kernel-aarch64 user-aarch64 cprogs-aarch64`: built, no warnings in it.
- `sh -n heapswap-test.sh`: OK.
- **`make heapswap64-test`, twice: passed both times.**
- **`make aarch64-heapswap-test`, twice: passed both times.**
- In all four boots the test line was the same, byte for byte:
  `heapswap: two: 64 pages of a ZERO object shared with a second process; read first by A: A +0, B +0; by B: A +0, B +0; A wrote one: A +1, B +0; B wrote one: A +1, B +0; B wrote two privately: A +0, B +2; A wrote one B holds privately: A +1, B +0; the kernel wrote one, a message B received: A +1, B +0; A discarded all: A -4, B +0; B wrote one again: A +1, B +0; B discarded it: A -1, B +0; B unmapped and ended: A +0, B -2; 0 asked of the pager; every word as each mapping should see it`
- So the first reads cost each process exactly nothing (n = 0), on both CPUs. The 0-8 margin is kept as `zero`'s. In the same boots, `zero`'s own count when read first was 0, 3, 0 and 0, so that margin is not idle in its step. This step's windows are built to keep such pages out (The test).
- The other steps of both boot tests passed as before. Among them is `zero`'s line with `128 of 128 discarded given back` (k92-discard-1's fix, now booted four times).
- Not run: `make test64`, and no mutant of the kernel's glue (Not done). The logs are `build/heapswap64.log` and `build/aarch64/heapswap.log` in this tree.

## Not done

- **1, 2 and 4 CPUs.** The design's test 1 asked for each. heapswap64-test boots with the Makefile's usual CPU count; this boot does not vary it.
- **Every page written by the other process.** The design had B write every page and A read every page back. Here each process writes single pages, but every first write is checked in every mapping of both processes, and every page is read in all three mappings at every step.
- **Isolation in a boot** (the design's test 2: a third process reading reserved memory never written, after many rounds), and **the kernel glue's mutants** (`zero_page_out` left out). Both are still as k92-objects-1 left them.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | A test only. It shows that B's private copies stay B's and are not changed by the object's writes or discards |
| Fast | Shown in a boot: a page read first costs neither process a frame; the first write costs one, once |
| Reliable | Coherence across two processes, and the counts of both, checked exactly at every step |
| Small kernel | No kernel change |

## Testing note

1. `make heapswap64-test` and `make aarch64-heapswap-test`: pass, with the test line above and the zero step's line as before. n was 0 in every boot here; the check allows 0-8.

Start: `make run64`.

| Type | You should see |
|---|---|
| `with programs heapswap two` | the line above, ending `every word as each mapping should see it` |

Automated: `make heapswap64-test`; `make aarch64-heapswap-test`.
