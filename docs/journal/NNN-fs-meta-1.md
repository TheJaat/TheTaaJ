# fs-meta-1: a writer's stat with no message

## Why

The small-file rows are where TheTaaJ is furthest from Linux: stat 0.53 us there against 21 us here, read 1.3 us against 69 us, create about 22 times faster and unlink about 80 times faster. J115's changes table (j115-rest-1) already lets a program answer a STAT from an answer it kept. Yet small_stat still sent a request for every file. This branch is step 1 of the lane: find out why, and fix it without changing what J115 promises (a kept answer that is valid is always what the service would answer).

## Why small_stat still asked

- **Nothing was kept for these files.** small_stat looks at each of 500 just-written files once. The only answers kept for a file were from its OPEN and from earlier STATs, and the file's own WRITE marked it after its OPEN. So the open's answer was never valid again, and the first STAT of each file was always a request.
- **The table was too small.** It held 256 answers, one per hash slot, and every file needs two (STAT and STAT_FOLLOW). Even answers that were kept pushed each other out across 500 files.

## Design

- **A WRITE is answered with the file's STAT after it.** The service (`fileserver::answer_request`, the WRITE arm, `put_stat`) answers the whole STAT payload, made after the write and before the next request. Its first word is still the new size, so a client that reads only the size is unchanged. The service sends the STAT only when its size is the written size.
- **The writer keeps it** (`files::Opened::write`, used by `File::write_at` and `append` for a write that fits one message). It keeps the answer as the answer to a STAT of the path, under both numbers, tagged with the table's count after the write, if all of these hold:
  - the path was unmarked since this file's last kept answer (`written`, at first the OPEN's tag), checked after `before` is read. So a rename or remove of the path, or another file made there, is seen.
  - the count moved by exactly one, the write's own mark (`changes::write_tag`, the same rule as `open_tag`).
  - the answer carries the metadata (`STAT_SIZE_META`). A service from before answers the size alone, and nothing is kept.
- **`Answers`** holds 4096 answers, each boxed (an empty slot is one word: 32 KiB per process once anything is kept). It is 4-way set-associative: a new answer replaces the path's own older answer in place, with no allocation (a writer keeps one at every write), else takes an empty way, else the way with the least tag. A directory's worth of files fits.

## Measured

`bench/run.py --what files`, base fs-pages-2 against this step, 3 rounds of 3 runs each, alternating, under the perf lock, host load about 2. Medians, with min-max:

| row | fs-pages-2 | fs-meta-1 step 1 | Linux |
|---|---|---|---|
| small_stat, us | 21.3 (20.8-21.9) | 2.37 (2.29-2.62) | 0.53 |
| small_read, us | 68.8 | 69.9 | 1.3 |
| small_create_nosync, us | 166.7 (163.6-169.3) | 170.2 (167.3-178) | |
| small_create, us | 440 | 433 | |
| small_unlink, us | 232 | 211 | |
| append_4k, us | 41.9 (40.0-70.0) | 43.4 (42.1-69.7) | |
| append_12k, us | 45.5 | 47.4 | |

- **small_stat is 9 times faster.** What is left is libc's stat, the table's check and the copy.
- **A plain write costs about 1.5 us more** (append_4k 41.9 to 43.4). That is the service's second walk of the path for the STAT (`stat_all` after the write: about 8 us on the host's test store). The first measurement, which allocated two answers per write, cost 2.5 us; updating in place took off 1.
- small_read is unchanged (step 2's work). ipc-direct-1, pushed separately, cuts a request's two cross-CPU wakes, and its gain stacks on these.

## Step 2: a small file's bytes with its OPEN

- **Open flag 2048 (`open::FIRST`).** On a read-only OPEN with this flag, the service (`Nodes::opened`) appends the file's bytes after the STAT, if the file is a plain file of 1 to 4096 bytes (`FIRST_MAX`) that is not a view. The bytes come from one `store.read` of the whole file; a short read sends none.
- **The client** (`files::PrivateRoot`, `with_made_channel_tagged`) asks with FIRST only on its private root, with the changes table present, and only for a read-only open (no WRITE, CREATE, TRUNCATE or DIRECTORY). It keeps the bytes on `Opened` only if their length is the STAT's size. `File::read_shared` copies a read from them after the same checks as the shared-object path: the table says nothing changed the path (`still`), and the file's channel is quiet. So open + read + close is one request, with no message for the read.
- **An old service** answers BadRequest for the unknown flag. The client opens again without it and stops asking (`no_first`), unless the second answer is BadRequest or Unreachable too.
- **libc's test** (`clib.c`, `meta_answers`): the writer's stat after writes, a rename while open, another writer, and files of 4095, 4096 and 4097 bytes read whole, then read again after a change through another descriptor.

### Measured

Same harness, step 1 against step 2, 3 rounds of 3 runs. The host was loaded by another lane's work (load average 11 to 13), so every row is slower than step 1's table above. Only the A/B difference is meaningful. Medians, with min-max:

| row | step 1 | step 2 |
|---|---|---|
| small_read, us | 95.5 (82.4-113) | 90.6 (70.9-112) |
| small_stat, us | 3.94 | 3.99 |
| append_4k, us | 100.6 | 108.1 |
| small_create_nosync, us | 297 | 314 |

- **small_read gains about 5 %, not the half a removed request would suggest.** The cost is elsewhere. A loop of opens and closes showed init's hold queue full: 335,484 keeps and forgets waited, and 329,606 open nodes could not be kept. Every group that commits nothing still ran `keep_all_young`, so each OPEN sent init a keep and each close a forget. That is what fs-pages-1's Young was meant to stop. It is fixed in step 3.
- The other rows did not change beyond the noise.

## Bugs

1. **The first measurement measured nothing.** `make iso64` does not rebuild `libc.a`, so taajbench (linked with it) ran the old client. Then the bench disk, which carries taajbench as a package, was the earlier one. Builds now run `cprogs64` before `iso64`, and every image is measured with its own disk.
2. **J115's model test could not tell the write rule apart from no rule.** In a single-threaded model every write moves the count by exactly one. A change by another client is now injected sometimes between the answer and the reading of the count. Accepting any count then fails at once ("kept answer for d/e is stale").
3. **Found by the independent review** (no correctness bug, as traced through renames, removes, links, held writes, pins, restarts, other services and threads), fixed:
   - The keep's check compared the STAT's size with itself (the same 8 bytes). It now checks for the metadata explicitly.
   - Nothing tested the writer's path rule. Added `a_renamed_files_writes_are_not_kept_for_its_old_path`.
   - Two leftovers in a test.
4. **Mutants found an untested update in place.** If `keep` updated an answer in place without clearing its old payload, status or tag, no test noticed. Added `an_answer_kept_again_is_the_new_one_whole`, which also pins the hash rule below.

## Known, not done

- **The count is global.** If any change anywhere lands between a write's `before` and `after`, that write is not kept. Its own mark is then past `written`, so no later write on that descriptor is kept either. Under steady load from other programs, a long writer loses the shortcut and asks, as before. That is safe, only slower. A way back (a STAT kept later, at a tag past the path's mark) is not done.
- **Every service that uses `answer_request`** (TaajFS, the RAM store, exFAT, FAT, NTFS, ext4) now pays the extra `stat_all` on every WRITE, old clients included. Making it cheaper means taking the metadata from the write's own walk in TaajFS (`Volume::write_at`), which this step does not do.
- **Memory:** at most 4096 kept answers a process (a box, a path and a 65-byte payload each: roughly 0.6-1 MiB when full), against 256 before.
- **Step 2 costs memory and a read.** Each descriptor opened this way keeps up to 4 KiB until it is closed. Every qualifying read-only open makes the service read the file, even if the program never reads it.
- **Steps 3-4 of the lane follow in later commits.**

## Testing note

- `cd fileserver && cargo test --release`: 400 lib tests and the integration tests pass. New or changed:
  - `write_tags_fs_meta_1`;
  - `a_full_set_lets_go_of_its_oldest_answer`: 500 files, both numbers each, nearly all kept; a full set lets go of its oldest; an answer kept again replaces itself;
  - `a_renamed_files_writes_are_not_kept_for_its_old_path`;
  - `a_kept_answer_that_is_valid_is_always_the_answer`: writes' answers kept by the write rule, with another client's change injected;
  - `ram::tests::write_read_append_and_stat`: the WRITE answer is the STAT after it.
  - `an_answer_kept_again_is_the_new_one_whole`: an answer kept again replaces the whole answer (tag, status and payload), and a path's two numbers never share a set.
- Hand mutants (cargo-mutants is not installed here), 14 on the new code: 12 killed (three of them only after the new test). The 2 survivors are equivalent:
  - comparing the number in `find`: a path's two numbers hash into different sets, since FNV keeps the low bit's difference;
  - the size guard in `keep`: with a real store, a STAT payload always has its metadata.
  - (`write_tag` taking any count is killed by the model test.)
- `make coverage` for fileserver: 89.8 % of lines (floor 88).
- Every fs boot on this step's build passes (22): boot64-test, faults64, faults64-kinds, imaged64-test, imaged-restart64-test, kill64-test, diskfail64-test, crypt-restart64-test, hibernate64-test, suspend64-test, fs-suspend64-test, power64-test, swap64-test, pagerrestart64-test, quickboot64-test, install64-test, update64-test, keyring64-test, keyringtpm64-test, crashrec64-test, fsbench64-test, profile64-test.
- Step 2: `first_carries_a_small_file_whole` (nodes.rs): a 100, 4096 and 4097-byte file, an empty one, a directory, an open to write, and an open that does not ask. Hand mutants, 8: the 3 survivors are equivalent (the kind check, since a directory has size 0; `size > 0`, since an empty file appends nothing; the short-read guard, since the client checks the length). The independent review is clean. Boots on step 2's build pass: boot64-test (with clib's `meta_answers`), imaged-restart64-test, kill64-test, fsbench64-test, pagerrestart64-test, faults64. `make idl-check` passes (Open's flag 2048).
- `make idl-check` passes (Write's description in idl/files.idl, with the generated files; abi.lock unchanged).
- The files bench ran 9 times on the final build (and 9 on the build before the in-place update) with every row passing its checks.
