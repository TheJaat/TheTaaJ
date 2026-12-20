# Named semaphores: unlink forgets the name, no lock across the wait (semopen-2)

*Journal entry #1086 · MaK-WSL/sched, 2026-12-18 (J59, on `semopen-1`; the review's two findings). On semopen-1's 41ca58d85.*

## Why

A review of `semopen-1` found two faults in `libc/src/semaphores.rs`:
1. "The name-keyed table survives sem_unlink." After `sem_unlink("/s")`, this process's table still held `/s` with its old address. Say another program then made `/s` again and this one called `sem_open("/s", O_CREAT, ...)`: the table answered with the old, unlinked object, not the new one. And O_CREAT|O_EXCL of the name failed with EEXIST without asking `/shm` at all. POSIX says unlink removes the name, and open descriptors keep working until sem_close.
2. "NAMES_LOCK held up to 1 s in await_ready." `sem_open` held the process's one table lock while it called `/shm` and while it waited for another program's creator to say "ready" (up to `READY_PATIENCE_NS`, 1 s). Every other `sem_open`, `sem_close` and `sem_unlink` in the process stood still meanwhile, even for other names.

## What changed

- **`libc/src/named.rs`, the table** (the table lives here, not in semaphores.rs, so the first fix needed two methods in it):
  - `Table::forget(name)`: the name taken off its entry. The entry stays open under its address, its opens kept, so `sem_close` still finds it - it always looked by address, never by name. An entry with `length` 0 is "unnamed": `open_again` and `has` never match it (no real name is empty: `check_name`), and `insert` now refuses an empty name.
  - `Table::insert_unnamed(address)`: a new open kept under no name (see below).
- **`libc/src/semaphores.rs`:**
  - `sem_unlink`, after `/shm` says the name is gone (or ENOENT: someone else unlinked it first, so an entry here is just as stale), forgets the name in the table and counts the unlink in `UNLINKS`, both under NAMES_LOCK.
  - `sem_open` takes the lock twice, briefly, and never across a call to `/shm` or a wait:
    1. the table alone: EEXIST for O_EXCL of a name open here, the name's address again if open here, EMFILE if full - and `UNLINKS` read;
    2. unlocked: `shm_object`, then `publish` or `await_ready`;
    3. the table again, where what changed meanwhile decides:
       - an unlink of ours meanwhile (`UNLINKS` moved, for any name): the object may be the unlinked one, even one made here just before it, so it is kept unnamed (`insert_unnamed`). A later `sem_open` maps again rather than find it, and `sem_close` closes it by address;
       - otherwise, if another thread of ours opened the name meanwhile, both mapped the one object the name has (even when this thread made it: the other opened what this one had just made). The name keeps one address, the first's, with one more open, and this mapping is unmapped. So the table never gets two entries for one name;
       - otherwise the new entry goes in under the name. A full table here (another thread took the last slot meanwhile) unmaps and says EMFILE, as before.
  - Not seen: an unlink by *another program* between step 2 and step 3. That is a race between programs, theirs to order, and it was not seen with the lock held either, since `/shm` was never under it.
- The public C API is unchanged.

## Bugs

- **The table kept an unlinked name** (the review's first finding). Evidence: `sem_unlink` called only `shm_unlink`, and `open_again` matched any open entry by name. Cause: the table had no way to drop a name without closing its entry. Fix: `Table::forget`, called by `sem_unlink`. Proof: `an_unlinked_name_is_forgotten_but_its_semaphore_stays_open`. After `forget`, `has` is false (so O_EXCL asks `/shm`) and `open_again` is None (so sem_open maps again). A new insert under the name is found instead of the old one. The old entry still closes by address, twice for its two opens, and its last close unmaps it.
- **The lock held across a wait of up to 1 s** (the second finding). Evidence: `await_ready` ran inside `with_names`'s closure. Cause: one lock guarded both "look up and insert" and "map and wait". Fix: three steps, the lock dropped for the middle one, with the race that opens (two threads mapping one name) handled in step 3 as above. Proof: by reading - nothing in a `with_names` closure calls `shm_object`, `shm_unlink`, `publish` or `await_ready` now. No test can make the wait happen until `/shm` exists (see the Testing note).

My second reading of the diff checked:
- every path out of step 3 that does not return `memory` unmaps it: a sibling's address, or an error;
- `sem_close` of an unnamed entry works (`an_unnamed_open_is_found_by_its_address_only`);
- step 1 still checks `has_room` before mapping, so nothing is mapped needlessly;
- `UNLINKS` is changed and read only under the lock, so Relaxed is enough.

## Tests

- `named.rs` alone, as `make libc-test` runs it (`rustc --edition 2021 --test`): 10 tests pass, the 8 of semopen-1 and 2 new ones:
  - `an_unlinked_name_is_forgotten_but_its_semaphore_stays_open`;
  - `an_unnamed_open_is_found_by_its_address_only` (also: a full table refuses `insert_unnamed`, and an empty name is never kept).
- unsafe-check's lints (`undocumented_unsafe_blocks`, `missing_safety_doc`), run as `tools/unsafe-check.sh` runs them on libc, for x86_64, `aarch64-unknown-none` and `riscv64gc-unknown-none-elf`: clean. Default clippy shows nothing new in the two files. The one error, `pthread_spin_init`'s `not_unsafe_ptr_arg_deref`, predates semopen-1 (see its journal).
- `make cprogs64` and `make cprogs-aarch64` (LLVM 18.1.3, under the test lock): both build with no warnings.
- No clib check was added: until `/shm`, `shm_object` says ENOSYS, so "open, unlink, open again with O_CREAT gives a new semaphore with the new value, and the first handle still works" cannot run yet. That check waits for `/shm` with the others (below).
- `tools/journal-check.py`, `tools/lanes-check.py` and `tools/ready-check.py` pass.

## What is still missing

- **The checks that need `/shm`**, added to clib's `named_semaphores` when TheJat-WSL's `/shm` lands, as semopen-1 lists. Add to them:
  - open `/s` with O_CREAT and value 1, unlink it, open `/s` again with O_CREAT and value 5. The second handle is a different `sem_t *` and `sem_getvalue` says 5; the first still posts and waits, and closes;
  - O_CREAT|O_EXCL of a name unlinked here succeeds;
  - two threads opening one new name at once get the same address.

## The goals

POSIX's named semaphores as programs expect them: unlinking frees the name at once, open handles keep working, and no thread of a program waits on another's open of an unrelated name. No lock is held across a call to another program or a wait - the same rule as the rest of libc.

## Testing note

No boot was run: the branch was built and host-tested only. Tonight's boots for it: kernel64-test (its `libc-test` part compiles and runs named.rs's 10 tests), and clib64-test and aarch64-clib-test (clib's semopen-1 checks, run by boot64-test and aarch64-test, unchanged in what they expect: the paths before `/shm` behave as before).
