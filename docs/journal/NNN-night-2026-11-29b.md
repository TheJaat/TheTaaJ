# The night of 2026-11-29, continued: the kernel after merge-main

*Journal entry #NNN · the night test (the `ci` lane, TheJat-WSL), after entry 182.*

## The second place the kernel was left behind

With entry 182's fix, night-7 was tested with the TheKernel commit its tree points at, and passed again (8 min 58 s). merge-item refused it again: `has changes not committed: M kernel`.

This time main had moved during the test: other sessions merged while it ran. Before merging, the runner merges main in again (`tools/merge-main.py`, `merge_now`), which moves TheTaaJ's kernel pointer to main's. merge-main checks TheKernel out only for a branch that has a TheKernel branch of its own. night-7 has none, so the checkout stayed at the tested commit, and merge-item found `kernel` changed.

`merge_now` now runs `git submodule update kernel` after merge-main, for a branch with no TheKernel branch: the checkout is the commit's. (A change to kernel/abi among main's new commits still means a test again first, as rule 15 says.)

## Two tests, one log

`aarch64-test` failed on its first try twice in a row, on night-7 and on k60-ipc-benchmark, in its 'modern' boot: no virtio lines, no "boot done". Both passed when run again. The log it read was a network session's: `virtio-modern64-test`'s AArch64 half writes `build/aarch64/modern.log` (`MODERN_A64_LOG`), and so does `aarch64-test`'s 'modern' boot (`$OUT/modern.log`). Both came with K81. `make test64` runs the two at once, and whichever wrote last was read by both. Now the network test's is `build/aarch64/virtio-modern.log`.

## The rest of the night

What the queue did after this is in the report (`~/.cache/taaj-night/reports/`), and the next entry.

## Testing note

| Do | You should see |
|---|---|
| A night in which main moves while a branch with no TheKernel branch is tested | the branch merged, not "has changes not committed: M kernel" |

Automated: the night test itself (`tools/night-test.py`).
