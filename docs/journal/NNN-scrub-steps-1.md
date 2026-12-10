# The scrub's walk in steps (scrub-steps-1)

*Journal entry #NNN · scrub-steps-1, written on TheJat-WSL, 2026-12-10. copies-2's Not done, in the `taajfs` lane; on volid-1.*

## Why

copies-2's online scrub promised short steps, about 8 ms each between other requests. But it built its list of every metadata block by walking the whole tree when it started, and again after every commit. That walk was one pause.

On a volume of 50,000 files, measured inside TheTaaJ (KVM, one CPU, 512 MiB, 262,144 blocks, the scrub run in the background while the shell wrote three files):

| | Before | After |
|---|---|---|
| The start | **4.2 s** and 4.6 s | **2-3 µs** |
| The longest step | **4.4 s** (the list made again after a commit) | **8.1 ms** and 8.7 ms |
| The whole scrub | 19.1 s, 1616 steps | 8.9 s and 9.2 s, 1616 steps |
| Pairs read | 51,684 | 51,681 and 51,684 |

Worse than the pause: init's watchdog stops a service that has not answered for 4 s. The first scrub's 4.2-second start crossed it, init stopped the file service, and the scrub program was told "the file service stopped before answering".

## What it is

- **A walk that can stop and go on** (`taajfs/src/volume.rs`: `Scrub`, `Visit`, `scrub_visit`), over the committed tree, its snapshots, and then the free map's own blocks.
  - `Visit` is a directory's first block, a block of its chain, an inode, an index block, an attribute block, or `Finish`.
  - Each visit reads its block with its copy (`scrub_pair`), mends the bad one of the pair, and pushes what is under it. Its children are pushed only when the block is read, so the stack holds at most a block's worth for each level: a hashed directory's 256 buckets, a block's 63 entries, an inode's 334 pointers or an index block's 341.
  - A block that cannot be believed (both copies bad) is counted lost, and nothing under it is visited.
- **No list:** two bits a block, `done` (read with its copy) and `finished` (its whole subtree done), as the free map keeps one. The list it replaces held every pair: 51,684 of them here, 8 bytes each.
- **A step:** a budget of pairs, the step's own work, as before (32 in the file service). Also at most SCRUB_READS_PER_PAIR (8) times that in reads all told, to go on below blocks already done after a commit. So a step reads at most 8 × 32 + 2 = 258 blocks.
- **A commit between steps:**
  - The commit puts aside what it frees and what it writes. It works these out anyway, for the free map it writes before the superblock (`write_free_map`: the tree's comparison, `tree_changes`, and the old map's own blocks). Once its superblock is on the disk, it hands them to the scrub (`ScrubLog`).
  - The next step clears the freed blocks' marks, and marks the written ones done: they were written with their copies, so only a read to go on below them is needed.
  - Then the walk starts again at the committed root, passing over finished subtrees.
  - A commit that cannot say what it freed (the snapshots changed, so the map is made from a walk), or a resize, which moves every copy, clears all the marks: the walk starts over.
- **Unchanged:** the counts, the mends, the refusals (NoCopies, one at a time, ReadOnly on a channel for reading), and the file service's stepping between requests. The file service now also says how long a scrub's start took.

## Why the rule is sound

**The rule:** after a commit, the walk starts again at the new root. A block marked done is not read with its copy again, and a block marked finished is passed over with everything under it. The marks of every block the commit freed are cleared first.

- **A set mark always means the same block, unchanged.** Copy-on-write never writes a block that is in use. A mend writes a block's own bytes back, the same bytes. And a block number is given to something else only after a commit frees it, which clears its marks before any step can see the number again. So done means that block's bytes were read with their copy and are still those bytes, and finished means everything under it is too, for the same reason.
- **A mend never writes stale bytes to a block given out again.** Every pointer the walk follows, with its check, was read in the tree of the current generation: a commit drops the stack. A mend writes the bytes that check names, to that block or its copy (`copy_of` with the current size). In this generation that block is the one the tree names with that check. A freed block's number, given to a file's data since, is never on the stack.
- **Nothing outside the current tree is written.** Every block written is one the walk reached from the current root in this generation, or its copy.
- **Pinning the old root** until the scrub finished was the other way. It would have kept every freed block from being given out again for the length of a scrub: on a busy volume, space the volume could not use, and a free map that is not the tree's.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What the scrub keeps | A stack of what is left, and two bits a block | The list of every pair (copies-2): made by one walk, the pause this removes |
| A commit between steps | Start again at the new root; done and finished marks kept, the freed blocks' cleared | Pin the old root until the end: freed blocks held for the whole scrub; walk again from nothing: a busy volume never finishes |
| What a commit wrote | Marked done: written with its copy | Scrubbed: with a commit between every step, the budget went on what the commits wrote and the scrub never finished (Bugs) |
| Where the freed blocks come from | The comparison the commit makes for its free map anyway | A walk of the old tree: its blocks may already be given out again |
| A step's bound | Its pairs (the budget), and 8 times that in reads | Pairs only: after a commit, reads to go on below done blocks would have no bound |

## Bugs

1. **With a commit after every step, the scrub never finished.** Evidence: copies-2's across-commits test (a commit after every step of 4) ran without end. Cause: each restart scrubbed the new root and the file just written, which used up the step's budget. Fix: what a commit wrote is marked done, the budget counts pairs, and reads have their own bound.
2. **The test-only free-map check told the scrub to start over.** Evidence: the same test still ran without end; a scratch test showed the scrub's log saying "rewalk" after every commit. Cause: `check_against_walk`, run after every commit in tests, rebuilds the free map, and the rebuild set the scrub's rewalk flag. Fix: the check puts the flag back as it found it.
3. **On TheTaaJ the first scrub read 4,678 pairs of 51,688.** Evidence: the first "after" boot. A diagnostic boot (not kept) showed the walk passing over the root itself as finished. Cause: on a volume with a free map, which is every one from version 7, a commit works out what it frees in `write_free_map` and never calls `update_free_map`, where the log was. So the scrub was never told what was freed, and the new root, written on a block that had been an inode of a finished directory, kept the finished mark. The host tests missed it: their commits never happened to reuse a finished block. Fix: `write_free_map` puts aside what the commit frees and writes, and the commit hands it to the scrub when its superblock lands. Proof: `finished_blocks_freed_and_given_out_again_are_walked_again` fails without the fix (the scrub ends at the step after the reuse) and passes with it; on TheTaaJ, both scrubs read 51,681 and 51,684 pairs.
4. **My first test of "nothing outside the tree is written" could not fail**, as a stale stack showed: a block freed and given to a file's data is in the tree too. A test where it is (`a_block_freed_and_given_out_again_is_never_mended_with_what_it_held`) fails when the stack is kept across a commit.

## How I checked it

- `taajfs`: 285 tests, 5 new.
  - **Same mends:** with a commit between every step, the same blocks are mended as by one pass on the same damage. Every block each step changed is one the tree reaches, and each step reads at most 2 × 8 + 2 blocks at a budget of 2.
  - **50,000 files:** a stack of fewer than 600 frames, at most 32 × 8 + 2 reads a step, every pair read.
  - **Reuse:** a block freed and given to new files' data is never mended with what it held.
  - **Finished blocks reused:** finished blocks freed and given out again are walked again.
  - **copies-2's tests:** its scrub tests pass as they were, but the across-commits one: it reached into the old list, and now damages a block the walk has not reached.
- `fileserver`: 105 tests.
- **Measured inside TheTaaJ** (the table above) with a scratch image of 50,000 empty files in 50 directories, with copies. It was made by a scratch tfstool example in the worktree's build/, and deleted after.
- Boot tests, one at a time under the lock: boot64 and aarch64 (all `touched-parts` names) and scrub64 (two blocks damaged on the host, mended by the scrub on TheTaaJ, fsck clean): each passed.

## Not done

- **The walk after a commit reads its way down again** to what is not finished: a few blocks a level. A busy volume costs each step those reads, within the step's bound.
- **A snapshot taken or deleted during a scrub starts it over:** that commit cannot say what it freed without a walk.
- **The free map's own blocks** are scrubbed at the end, as named by the map then; a map rewritten during the scrub is read as it is at the end.

## What I learned

- A test that a rule holds needs the case that breaks the rule. Twice here the first test passed against the broken code: a freed block's number has to be given out again, and to the right thing, before the mistake shows.
- A hook belongs where the work is done, not where it looks done: the free map has two ways to learn what a commit freed, and only one of them ran on real volumes.

## Testing note

- `cd taajfs && cargo test`: "285 passed". `cd fileserver && cargo test`: "105 passed".
- boot64, aarch64, scrub64: each "passed".
