# Robust mutexes between programs: the kernel walks a dying thread's list (sched-23, K211)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `sched-7` (K211's shared futexes, not yet merged), brought up to `main` first by a merge. Call 89 claimed in the mailbox (164). The coordinator's conditions are below. The exec half is a hook for J57 (Track B's `j57-5`), not yet on `main`.*

## Why

K211's rest, after `sched-7`'s futexes in shared memory. Within one program, libc marks a robust mutex "owner died" as its holder calls `pthread_exit` (J59, entry 314). A program that is killed, faults, or is replaced by an exec runs none of its own code again. So a robust mutex it held in memory shared with other programs stayed locked for them for ever: exactly the case robust mutexes are for.

Earlier work, from searching every branch (`robust`, `K211`, `set_robust_list`, `OWNER_DIED`):
- J59's robust mutexes in libc (entry 314);
- `sched-7`'s FUTEX_WAIT_SHARED/WAKE_SHARED;
- J57's exec (`j57-4`, `j57-5`), for where an exec would release the old program's locks.

Nothing had a kernel list.

## What was done

The coordinator's conditions, each kept:

| Condition | How |
|---|---|
| The list is untrusted: bound the walk (Linux's 2048) and stop at a loop or the first failed copy | `kernel64::robust::release`: at most `abi::robust::LIMIT` (2048) entries; an entry met twice (a set of those seen) ends it; so does any read of the head, an entry or a word that fails, or a pointer not aligned. What came before stays done |
| Mark a word only if its owner field equals the dying thread's id | `(word & OWNER) == owner_of(thread)`, checked inside the compare-and-swap (`process::update_user_word`), so a word another thread takes meanwhile is never changed. A free word (owner 0) is nobody's |
| The pending slot, as Linux's `list_op_pending` | After the list (as Linux): marked if the thread owns it; if it is free (let go, its waiter not yet woken), one waiter is woken. An entry whose word is the pending one is left to that step, so it is done once. libc sets the slot around every robust lock, trylock and unlock (`PthreadMutex::robustly`) |
| While the address space is still there, before teardown | `futex::release_robust` is called first thing in `process::exit_thread` and `end_current`, which every user thread ends through (exit, kill at the next return to user mode, fault), on the thread itself and in its own address space. The address space goes only when the process's last thread is reaped |
| Exec too (the old program's locks released at the swap, POSIX) | `release_robust` is public and takes the list, so it runs once. On `j57-5` it goes in two places, as soon as both branches are on `main` (asked of Track B in the mailbox): `process::exec`, after step 2 (the other threads joined) and before `close_all_handles`, for the caller; and `stop_if_killed`'s exec-leaving path, before `threads::exit`, for the others |
| Host-test loops, over-long lists, bad pointers, a word owned by someone else | Seven tests in `robust.rs` on a model memory, below |

The changes, by file:
- **The call, `abi::call::ROBUST_LIST_SET` (89):** `(head, length)`. `length` must be `abi::robust::HEAD_BYTES` and `head` 8-byte aligned in user memory; 0 is none. It is stored in the thread's record (`threads::set_robust_list`) and taken once at the end (`take_robust_list`).
- **`abi::robust`:** the layout, `LIMIT`, `OWNER`, `WAITING`, `OWNER_DIED` (libc's own bits, so a mutex's state is one format), and `owner_of`.
- **The layout is Linux's but for one thing: an entry names its mutex's word** (two u64s: the next entry, the word's address) rather than lying inside the mutex.
  - `pthread_mutex_t` is 8 bytes, and opaque in Rust's `libc` crate (`ports/rust/libc-taaj.manifest`). A list inside it would have grown every program's mutex, and the crate's.
  - libc's entries are its own small records. Each is linked by one store at the front and unlinked by one store, so the kernel finds the list well formed whenever the thread is stopped.
- **`kernel64::robust`** (the library, host-tested): the walk, over a `Memory` trait.
- **`futex.rs`:**
  - `robust_list_set`;
  - `ProgramMemory`, the trait over the user copies: `copy_from_user` for each u64, and `update_user_word` (new in `process.rs`) for one atomic compare-and-swap through the direct map;
  - `release_robust`, which logs a list that ended early: `[futex] PID: thread N's robust list ended Loop (1 marked)`.

  The wake is `wake_shared(word, 1)`: met by object and offset where the word is shared, else by the process's own address, as the C library's mutex waits.
- **libc:**
  - **A mutex's owner is now the kernel's thread number** (`record_kernel_id` sets `id = owner_of(kernel number)`), not a number counting from 1 in each program. So the kernel can tell whose a word is, and as a bonus an error-checking or recursive process-shared mutex now works between programs, where two programs' thread 1 used to look the same.
  - The robust list (`RobustHead`, `RobustEntry`) replaces the `Vec`. It is set up, and the kernel told, the first time the thread takes a robust mutex, so a program with none makes no call.
  - `pthread_exit` marks and empties it as before, so the kernel then finds it empty.
- **`taaj::robust_list_set`.**
- **`threadcheck`'s `robust_lists`** (a boot check): its threads end by THREAD_EXIT, with no C library, so the kernel alone does the marking.

## Bugs

None found. The libc part was a design choice, not a bug: Linux's in-mutex entry was set aside for the reason above.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Nothing at all for a program with no robust mutex. With one: a malloc'd entry per lock (the `Vec` push was one too), two stores to the pending slot, one call the first time. The walk runs only as a thread ends, and only over its own list |
| Safe | Nothing in the list trusted: bounded, loop- and bad-pointer-proof, owner-checked under the CAS. The kernel reads and writes only through the user copies, never a user address |
| Microkernel | The kernel keeps one word per thread and does at its end only what the program could not; the list's form and the mutex's state stay the library's |
| Portable | The same on x86-64 and AArch64: no CPU-specific code; the CAS is the direct map's atomic |

## Not done

- **The exec hook on `j57-5`.** Two lines, named above and asked of Track B, since J57 is not on `main`. Until both are merged, an exec cannot have happened anyway.
- **Named semaphores** (`sem_open`): still need `shm_open`, or another place every program finds a name.
- **Owners past 2^28 threads since the start:** `owner_of` keeps the low 28 bits (never 0), as a thread number is reused on Linux. Two live threads 2^28 numbers apart would look alike to an error-checking mutex. That needs 268 million threads made while one lives.
- **A list on a page the pager wrote out (K88):** the user copies ask the pager for the page, as for any call. A killed process's waits are cut short, though, so a walk in a killed process may find such a page unreachable and stop there, with a log line. A list is touched at every lock, so it is in memory unless the pager took it since. Not tested: it needs a paged object under a robust list.

## Testing note

Host, in the day:
- `cargo test --lib` (kernel64), the seven `robust::tests`:
  - `the_mutexes_a_dying_thread_owns_are_marked_and_a_waiter_woken`;
  - `a_word_owned_by_someone_else_is_never_touched`: another's, another's waited on, an owner-died one, another's inconsistent; `owner_of`'s low bits; a free word is nobody's;
  - `a_loop_in_the_list_ends_the_walk`: two entries pointing at each other, one at itself, two naming one word;
  - `an_over_long_list_is_walked_to_the_limit_only`: 2058 entries, 2048 marked, the rest untouched, reads bounded; exactly 2048 is whole;
  - `a_bad_pointer_stops_the_walk_after_what_came_before`: an entry not mapped, not aligned, a word not mapped or not aligned, the entry's second half, the head or its second half;
  - `the_pending_slot_is_marked_if_owned_and_woken_if_let_go`: being taken, being let go, taken by another, pending and on the list, after a bad list, a pending word not mapped;
  - `an_empty_list_changes_nothing`.
- `make kernel64-test`: passed, 1576 tests (the kernel library 340).
- `cargo build --release` of kernel64 (x86-64) and `cargo check` (AArch64); `make libc64` and `cprogs-aarch64` (its C library and C programs); `threadcheck` for both CPUs; clippy: nothing new in the files touched.

**Boot tests for the night:**
- `thread64-test` and `aarch64-thread-test`:
  - `threadcheck: robust lists walked as their threads ended - owned words marked, a waiter woken, another's word kept, a loop and a bad pointer survived (K211)`, through two mappings of one object;
  - the kernel's `robust list ended Loop (1 marked)` and `ended BadPointer (1 marked)`;
  - `threads`' robust and process-shared checks, with the new owners and the pending slot.
- `libc64-test` (`clib`), and every program with mutexes: a mutex's owner is now the kernel's thread number.
- Once J57 is merged with this: a program holding a shared robust mutex that execs, and one killed holding one, each with a second program waiting that gets EOWNERDEAD. This needs a two-program test, written with the exec hook.
