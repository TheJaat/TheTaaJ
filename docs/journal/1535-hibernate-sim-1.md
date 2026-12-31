# hibernate-sim-1: the restore's copy plan host-tested on random layouts, and its aside copies made only once nothing else runs

*Journal entry · TheJat-WSL, 2026-12-26. On `fs-cache-2` (191ce1f63, TheKernel 3344311e). TheKernel: `kernel64/src/hibernate.rs` (`restore_pairs`, `list_page_words`, their model tests), `kernel64/src/ipc.rs` (`hibernate::build` and `restore`).*

## Why

The review of fs-cache-2 asked for two things about the hibernate restore's new copy plan (fs-cache-2's bug 2: only the image's pages that lie in frames the image goes to are copied aside; the trampoline reads the rest where they are):

- **A model test.** The plan is right only if no pair's source is a frame some page goes to, whatever the layout. That covers chains (page k in the frame page k + 1 goes to), cycles, and pages already in their own frames. The trampoline copies in list order with no checks. fs-cache-2 tested `destinations` and `is_destination` alone, and `build`'s use of them only by booting.
- **The jump-time read.** Pages read in place are read at the jump, not when `build` runs. Anything that writes the image's object in between (another CPU, a device still writing) changes what is restored. Before fs-cache-2 every page was copied at `build`. The review asked whether the CPUs' park and the devices' stop could move before `build`.

Before starting: no branch carries this. `git branch -r` shows no hibernate-sim branch. The hibernate journals (680 hibernate-key-1, 681 keyd-hibernate-1, 856 hib-fix-1) are about the key and the user side. fs-cache-2, which made the plan, is not merged yet, so this branch is built on it. The K245 row (docs/items/era-27.md) lists no step for this.

## Bugs

### 1. The restore's copy plan had no test of its own

- **Evidence**: `ipc::hibernate::build` worked out the (destination, source) pairs and wrote the list pages inline, in the kernel's x86-64 only code, with no host test. fs-cache-2's proof was two boots: 97 and 0 pages copied aside, and 221 on the merged tree. In none of them did the object form a chain or a cycle among destination frames.
- **Fix** (no change in what is built): the pair logic moved into `kernel64::hibernate`, which is host-tested:
  - `restore_pairs(numbers, source, taken, page, take)` returns a `Pair { to, from, aside }` for each page. A source in a destination frame gets a frame from `take` (`from`) and is copied there from `aside`. Any other source is read where it is.
  - `list_page_words(pairs, p, next, page)` gives a list page's words as the trampoline reads them: count, next page, pairs.
  
  `build` calls both. It takes safe frames in the same order as before (one per aside page, in index order, then the list pages, the trampoline and the tables), and writes the same words.
- **Proof**: two tests in `hibernate::tests` run a model of the restore on a machine of 64-byte pages, so lists span many pages. The image's pages are filled with marked words and every other frame with random ones. The allocator hands out free frames from 1 MiB up, skipping the object's and the destinations, in a shuffled order. The model builds the list with `restore_pairs` and `list_page_words` into those frames, makes the aside copies, and then runs the trampoline as its assembly does: count, next, pairs, page by page, each pair a page copy. Every destination must end with its own image page, and the list must be read to its end.
  - `the_restore_puts_every_page_in_its_frame_whatever_the_layout`: 3000 seeded layouts (xorshift64*, a fixed seed). Machines have 16-255 frames above 1 MiB. Each layout has up to a third of them as image pages, and the object lies wholly outside the destinations, partly in them, or wholly in them (random permutations of the destinations, so chains and cycles of every length).
  - `chains_and_cycles_are_restored`: the cases a plain in-order copy gets wrong, written out. These are a forward chain, a backward chain, a 40-page cycle, every page already in its own frame, and pairs swapped. With no frame to copy into, the plan is None. With no page in a destination, nothing is copied aside. A list page past the pairs is empty (`[0, 0]`), as the trampoline expects of the one page an empty image has.
  - The model found one thing to settle, in the model rather than in the kernel. Its first version let the allocator hand out frame 0. A list page at physical 0 would end the list early, because next = 0 is its end. The kernel's allocator never has frames below 1 MiB (main.rs: "clear of what is in use: below 1 MiB"), so the model's allocator starts there too. The test's comment says why.

### 2. The pages read in place were read at the jump, the aside copies at `build`

- **Evidence**: since fs-cache-2, `build` copied the aside pages before the CPUs were parked and the devices' bus mastering turned off. The trampoline reads every other page at the jump, after both. Something that wrote the object between the two would leave a restored image mixing the two moments. That could be another thread of `hibernate` on another CPU, or a device writing late. Before fs-cache-2 everything was copied at `build`, so the image was at least one moment's.
- **Moving the park and the devices' stop before `build` is not clean**: `arch::suspend::stop_for_restore` parks the other CPUs and then sends them INIT. After it returns Ok, no other CPU runs again in this boot ("after Ok no other CPU runs again", its Safety). The devices' bus mastering, turned off for every endpoint, is not put back either. `build` can fail: out of safe frames, or colliding mappings (`map` returns None). It also allocates (the pairs, the list pages' words), which the restore keeps out of the part after the park (its comment: "from the park on below nothing should need more than an IrqLock"). A failed `build` after the park could not refuse the restore and let this boot go on, as it does now (`Error::OutOfMemory`, frames given back).
- **Fix instead**: the only part of `build` that reads the image's contents, the aside copies, moved after the park and the devices' stop. `build` still does everything that can fail. It chooses the safe frames, writes the list (whose words do not depend on the pages' contents), the trampoline and the tables, and returns the pairs. `restore` makes the aside copies just after turning bus mastering off, with no allocation (a loop over the pairs). From there to the jump only this CPU runs, and nothing it runs writes the object: the console's drain, the paravirtual EOI word, the NMI counter. So every page of the image is read with nothing able to write it in between. The comment at the copy says why the park itself stays after `build`.
- **Proof**: hibernate64-test and hibernate64-uefi-test pass, each resuming its one-CPU and two-CPU image, with pages copied aside after the park: 110 and 0 (BIOS), 11 and 70 (UEFI), from the "[hibernate] N of the image's pages were in frames it goes to" lines.

## Tests

On TheJat-WSL, 2026-12-26, cargo under `systemd-run --user --scope -p MemoryMax=3G`:

- **`cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: 1188 passed, 3 ignored**: the 1186 before, plus the two new tests. The 3000 layouts take about 0.2 s.
- **Hand mutations of the pair logic**, each applied alone, then restored. All 11 were caught by both new tests:
  - the destination test negated, always true, always false, or on the address instead of the frame number;
  - an aside page read in place (`from` the object's frame);
  - an aside page with no `aside` (never copied);
  - the destination one frame off;
  - a list page's chunk one pair longer;
  - the next page's address always 0;
  - a pair's words swapped;
  - one pair fewer per list page.
- **`make hibernate64-test`**: passed (an image of 23486 pages written, checked after the power was off, resumed; one of 23493 pages with two CPUs).
- **`make hibernate64-uefi-test`**: passed (25153 pages; 25681 with two CPUs).
- **`make quickboot64-test`**: passed (the shell in 1.694 s).

Reviewed: both diffs read as a reviewer would. Checked:
- `build` takes the safe frames in the same order and count as before (`aside` of them, then the list), and `needed` still counts them so.
- The list's words are the same.
- The aside copy's frames are still two distinct ones: `from` is a safe frame, never a destination, and `aside` is the object's, a destination.
- The loop after the park allocates nothing, and its Vec was made before the park.
- If the park fails, nothing has been copied and the frames are given back as before.
- The image's entry-code check, before `build`, reads the object as it did before this change.
- No debug output was left.

Found nothing to fix but the model's frame 0 (bug 1).

## The goals

- Reliable: the restore's copy plan is checked on thousands of layouts, including chains and cycles, against a model of the trampoline itself. All of the image is read only once nothing else can write it.

## Testing note

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu hibernate
make hibernate64-test
make hibernate64-uefi-test
make quickboot64-test
```

The tests end with 6 passed, among them `the_restore_puts_every_page_in_its_frame_whatever_the_layout` and `chains_and_cycles_are_restored`. Both hibernate tests end with "passed" and print "[hibernate] N of the image's pages were in frames it goes to, and were copied aside" before each resume. quickboot64-test passes.
