# A file's whole contents in one request (write-whole-1)

*Journal entry #NNN · write-whole-1, written on TheJat-WSL, 2026-12-11. In the `taajfs` lane; on scrub-steps-1.*

## Why

The question was whether a commit flushes more often than it must. It does not. A commit writes the free map and the tree, flushes, writes the superblock and flushes again. That is two flushes, the least a copy-on-write commit can do without a FUA write, which the block protocol does not have.

What cost twice that was the client. `Files::write(name, data)`, "make this file hold this", sent two requests: a TRUNCATE to 0, then a WRITE at 0. The file service commits after every request, so that was two commits and four flushes, for the most common way a program stores a small file.

Counted on the host, on a `CachingDisk` that counts what it is asked (`a_commit_flushes_twice_and_every_change_is_one_commit`, kept as a test):

| Change | Flushes | Commits |
|---|---|---|
| `put`, small or 3 blocks | 2 | 1 |
| `write_at`, `truncate`, `delete`, `make_directory`, `rename` | 2 | 1 |
| Ten `put`s held, one group | 2 | 1 |
| `allow_copies` (a raise, once in a volume's life) | 4 | 2 |
| A whole file replaced, before: `truncate` to 0, then `write_at` | **4** | **2** |
| A whole file replaced, now: `put` (WRITE_WHOLE) | **2** | **1** |

## What it is

- **WRITE_WHOLE, request 107** (`LONG + 43`) of the file protocol, version 2. Requests 105 and 106 are locks-1's.
  - Its layout is WRITE's: the name, a number (unused, 0) and the data. Its answer is WRITE's: the file's new size.
  - The file is made if it is not there; otherwise its contents become `data`, and its owner, mode and attributes are kept.
  - Written the house way: `idl/files.idl`, `make idl` (protocols/src/files.rs, protocols/include/taaj/files.h, docs/protocols/files.md), `idl/abi.lock` appended, `make idl-check`.
- **The file service** (`fileserver`):
  - `DiskStore::write_whole` is one `Volume::put`: one commit.
  - Other stores (RAM, packages) get the `Store` trait's default, a truncate and a write.
  - It is refused as WRITE is: read-only, a directory, a quota, a name too long, a missing directory, a file too big.
  - **Watches:** for a new file, watchers keep the same sequence as before, Made and then Changed, as TRUNCATE and WRITE told it. A watcher that reads a file again only on Changed (the shell's watch of /bin, fileman's of a directory) still sees a new file's contents. A rewrite of a file that is there now gives one Changed instead of two. Events are only notifications: the commit is one either way.
- **The client** (`user/src/files.rs`): `Files::write` sends WRITE_WHOLE when the data fits one message (`protocol::write_max` of the name). Bigger data still takes a TRUNCATE, then WRITE_FROM or WRITEs.
  - A service from before answers an unknown request BadRequest. The client then does what it did before, TRUNCATE and WRITE.
- **`cp`** made an empty file, then appended the pieces a megabyte at a time: two commits for every small copy. Now its first write makes the copy whole (`Files::write`), and only a file past a megabyte is appended to. A copy that fits a message is one request and one commit.
- **Already one commit now**, through `Files::write`, with no change of their own: `write`, the shell's history, `record`, `swapd`'s swap file and the checks' writes.

## Measured

`fsbench small SIZE 1000` inside TheTaaJ, using smallfiles-2's harness (`tools/smallfiles/smallfiles-test.sh`, QUICK=1: a PC under KVM, one CPU, 512 MiB, a 256 MiB disk). It ran on a temporary local merge of write-whole-1 with smallfiles-2, never pushed and deleted after. "Before" is the same merge with write-whole-1's first commit reverted. The runs alternated, before then after, three times each.

"made by name" is the one step that goes through `Files::write`. Its µs per file:

| Size | Before (three runs) | After (three runs) | Median, before → after |
|---|---|---|---|
| 0 B | 6473, 5059, 6145 | 3006, 3943, 3975 | **6145 → 3943** |
| 100 B | 6937, 7281, 7159 | 3380, 5347, 3497 | **7159 → 3497** |
| 4096 B | 8835, 9967, 11488 | 3741, 3766, 3474 | **9967 → 3741** |

"made", by `open(CREATE | TRUNCATE)` and a write on the open file, is not changed by this. Its runs overlap: 3914-4831 µs before and 4055-4771 µs after at 0 bytes.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the saving is | One request for a whole-file write | Fewer flushes a commit: two is the least without FUA, and the block protocol has none |
| The new request | A request of its own | A flag on WRITE's number: its number is the offset, and every value of it means one (APPEND is one) |
| Which stores do it in one commit | DiskStore, by `Volume::put` | Every store: the others do not commit, so the trait's default (truncate, write) is the same to them |
| An old service | The client falls back on BadRequest | Asking the version first: one more request for every write |
| Big data | TRUNCATE and WRITE_FROM, as before | WRITE_WHOLE through a memory object: a request of its own for a case where one commit in many is little |

## Bugs

1. **My first fileserver test failed after a remount** (Evidence: "left: Quota, right: Ok" on the RAM and remount half). Cause: the test's quota of one block was still set when it went on to write. My test's mistake, not the code's. Fix: the quota is lifted after its refusal is checked.
2. **watch64 failed: "watchcheck: FAILED - heard nothing, not Changed("a")".** Cause: watchcheck spelled out the two requests, a Made and then a Changed for a file made by `Files::write`, two Changeds for one rewritten, and 400 events for 200 writes. My first fix changed watchcheck to one event for a new file too. The coordinator ruled that a new file must keep Made then Changed, since a watcher may wait for Changed to read it. Fix: the file service tells a file made whole Made, then Changed, and a rewrite one Changed. watchcheck expects that, and nothing after; a host test (`a_file_made_whole_is_made_then_changed_and_a_rewrite_changed_once`) checks it and fails without the fix.
3. **My first `cp` change would have said "is incomplete, and could not be removed"** when the source could not be read before anything was written. Evidence: the failure path removes the copy, and with nothing written the remove answers NotFound. Cause: the empty file that used to be made first is no longer made. Fix: NotFound counts as nothing to remove. Found by reading the change, before it was built.

## How I checked it

- `taajfs`: 286 tests, 1 new. It counts the flushes and commits of every change in the table above.
- `fileserver`: 107 tests, 2 new.
  - A whole write is two flushes, one commit, for a file there and one not there. The old contents are gone past the new end, an empty write makes an empty file, and the mode is kept.
  - Every refusal: read-only, a directory, a name of 256 bytes, a missing directory, a quota.
  - An unknown request is answered BadRequest, which is what the client falls back on. A RAM store answers WRITE_WHOLE too.
  - `idl_tests` checks the request's layout against `idl/files.idl`.
  - Watches: a file made whole is Made then Changed; a rewrite one Changed; a refusal nothing.
- `make idl-check`.
- The measurement above.
- Boot tests, one at a time under the lock: boot64 and aarch64 (all `touched-parts` names), fsbench64, tools64 (`cp -r` on both machines), watch64 (after the fix in Bugs).

## Not done

- **C programs still take two commits.** libc's `open(O_TRUNC)` then `write`, which is `fopen(..., "w")` and `fwrite`/`fclose` too, are two requests: the open's truncate, then the write. Joining them means holding the truncate until the first write or the close, which is smallfiles-3/4's domain.
- **The shell's `>`** makes an empty file (`Files::write` with nothing, now one WRITE_WHOLE) and then appends what the command prints: still at least two commits. `shell.rs` is MaK's.
- **`cp` of a file past a megabyte** is one commit a megabyte, as before.
- **A flush with FUA** would make a commit one flush plus a FUA write. The block protocol has neither FUA nor a write-through flag.

## What I learned

- Count before building. The plan was fewer flushes a commit, and the counts showed that every commit already flushes the least it can. The saving was one level up, in how many requests a common call makes.

## Testing note

- `cd taajfs && cargo test`: "286 passed". `cd fileserver && cargo test`: "107 passed".
- `make idl-check`: "every protocol is what idl/ says".
- boot64, aarch64, fsbench64, tools64, watch64: each "passed". boot64's first run failed on the known stale screen ("4901 sampled pixels of text, more than the 700 a cleared screen should have", the line after `cat`'s 300 not run), as MaK-WSL has seen; the rerun passed.
