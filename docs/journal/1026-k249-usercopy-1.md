# k249-usercopy-1: system calls' handling of user memory, checked against Linux's bug classes (K249)

*MaK-WSL/sched, 2026-12-18. K249's first class. On `main` (63ee58680). It changes TheKernel's `kernel64/src/process.rs` and `kernel64/src/memory/mod.rs`.*

## Why

K249 asks for TheTaaJ to be checked against the kinds of bug behind Linux's serious CVEs. This entry takes one class: how system calls handle the program's memory. Four kinds of bug in it have each produced many Linux CVEs:

- **Double fetch (TOCTOU):** a header or length read from user memory, checked, then read again. Another thread changes it between the two reads, so the second read sees what the check never saw (the CVE-2016-6480 kind).
- **Size arithmetic overflow:** `count * size` or `offset + length` wrapping before a copy or a mapping, so a small check passes and a large copy follows.
- **Unbounded user counts:** a count from a call sizing a kernel allocation, so any program can exhaust the kernel's heap. In TheTaaJ a failed allocation in the kernel is a panic.
- **Partial-copy leaks:** a kernel buffer copied out with bytes never written: padding, a short fill, or old frame contents (the CVE-2017-1000410 kind).

The method: every `copy_from_user`, `copy_to_user`, `copy_between` and `copy_from_user_to` call site in `kernel64/src` (56 outside `process.rs`), every allocation sized by a variable, and every walk of a structure in user memory were read and judged against all four kinds. The table below is the result, so the next audit can start from it.

## What was checked

Safe means: the length or count is capped before anything is copied or reserved, arithmetic is checked or bounded by that cap, user memory is read once, and every byte copied out was written.

| Where | What | Verdict |
|---|---|---|
| `process.rs` `user_pages` | the one range check for every copy: `checked_add`, then `end <= USER_END` | safe |
| `process.rs` `copy_between` | message copy between processes: `length <= MESSAGE_MAX`, both ends `checked_add` and `<= USER_END`, pieces in fixed arrays | safe |
| `process.rs` `copy_from_user` | room reserved *before* the range was checked (`with_capacity(length)`) | **hardened** (below) |
| `process.rs` `copy_to_user`, `copy_from_user_to` | sizes from the kernel's own slice, or the caller's checked length | safe |
| `process.rs` `with_user_word` | futex word: 4-byte aligned, so in one page; atomic | safe |
| `process.rs:3055` crash report | stack bytes: `min(512)`, only inside the stack | safe |
| `process.rs` `program_headers` | `min(length)`, rounded down to whole headers | safe |
| `ipc.rs` `words_from_user::<N>` | constant N | safe |
| `ipc.rs` `handles_from_user` | every caller caps the count first: send (`MESSAGE_HANDLES_MAX`), spawn and exec (fixed request words, `SPAWN_HANDLES_MAX`), wait (`WAIT_HANDLES_MAX`, `count * 2`) | safe |
| `ipc.rs` channel send | `length <= MESSAGE_MAX`, handles capped; data and handles read once, before the table is looked at | safe |
| `ipc.rs` spawn | `name_length <= PROGRAM_NAME_MAX`, `count <= SPAWN_HANDLES_MAX`, each read once | safe |
| `ipc.rs` `sched_affinity_call` | `length.min(AFFINITY_BYTES)`; the reply a zeroed buffer of that size | safe |
| `ipc.rs` pager supply | one page, fixed size; offset page-aligned | safe |
| `ipc.rs` `memory_compose` | `count <= PIECES_MAX` before `count * 24`; `try_reserve_exact` | safe |
| `ipc.rs` `memory_read`, `memory_write` | `offset.checked_add(length)`, `length <= MEMORY_COPY_MAX`, `end <= size`; the user's range checked whole first; object frames zeroed when allocated, so nothing old is read out | safe |
| `ipc.rs` `system_info` | ask word read once; the CPUs reported `min(there, asked)` | safe |
| `ipc.rs` `energy_info` | ask word read once; `room.min(MAX_CPUS)`, `stats_words` writes `min(cpus, room)`; every word written | safe |
| `ipc.rs` `thermal_info` | `capacity <= CPUS_MAX`; a zeroed vector, so unfilled CPUs read 0 | safe |
| `ipc.rs` `idle_states`, `perf_states` | `count <= ENTRIES_MAX` before `count * ENTRY_BYTES` | safe |
| `ipc.rs` job wait | reply a zeroed fixed array | safe |
| `syscall.rs` `debug_write` | `length <= DEBUG_WRITE_MAX` | safe |
| `debug.rs` READ, WRITE | `c <= BYTES_MAX`; READ's buffer zeroed first | safe |
| `debug.rs` IMAGES, THREADS | `take(c)`: out no longer than the kernel's list | safe |
| `debug.rs`, `signals.rs` contexts | fixed `CONTEXT_SIZE`, read once, parsed by `Context::from_bytes` | safe |
| `device.rs` DMA_PIECES | room fixed (`1 + 2 * PIECES_MAX` words), checked writable first | safe |
| `device.rs` other ops | fixed 8-byte reads and writes | safe |
| `futex.rs` + `robust.rs` robust list | every pointer through the user copies; the walk stops at `LIMIT` (Linux's 2048), and on a loop; host-tested | safe |
| `random.rs` RANDOM | `length <= RANDOM_MAX`; `buffer + done` cannot wrap, as each chunk's copy checked its own end `<= USER_END` before `done` grew; every byte written by ChaCha | safe |
| `power.rs` suspend | a fixed 8-byte answer | safe |
| `elf.rs` relocations | `size <= DYNAMIC_MAX`, `count <= RELOCATIONS_MAX`, `checked_add` on file ranges (a file the kernel reads, not a call's memory: checked because it is the same kind of bug) | safe |
| raw views of kernel structs copied out | none: every reply is built from explicit `to_le_bytes` words; no `MaybeUninit` or `transmute` reaches a user copy | safe |

## Bugs

No exploitable bug was found: every call that copies in caps its length before the copy.

**One latent bug, hardened.**
- **Evidence:** `kernel64/src/process.rs` `copy_from_user` began with `Vec::with_capacity(length as usize)`, and only then called `with_user_pages`, which checks that `pointer..pointer+length` is user memory.
- **What would break it:** a future call that passes a length straight from a program without capping it, say `length = 2^63`. The kernel's heap would be asked for 2^63 bytes. The allocation fails, and a failed allocation in the kernel is a panic: any program could stop the machine (Linux's unchecked-`kmalloc(user_len)` kind).
- **Today:** not reachable. Every one of the callers in the table caps the length first.
- **Fix:** the range is checked first, by a new `kernel64::memory::user_copy_length` (no wrap, end at or below `USER_END`, fits a usize). The room is then reserved with `try_reserve_exact`, so a length the heap cannot meet fails the call with OutOfMemory instead of panicking the kernel. A bad range still fails with BadAddress, as `with_user_pages` already answered.
- **Proof:** the host test `a_copys_length_is_checked_before_room_is_taken` covers wrapping lengths, one byte past user memory, the kernel's half, exactly to the end, and zero. A mutation that drops the end check fails it.

## What changed

- `kernel64/src/memory/mod.rs`: `user_copy_length(pointer, length, user_end) -> Option<usize>`, with its test.
- `kernel64/src/process.rs` `copy_from_user`: the range is checked before room is reserved, and the room is reserved with `try_reserve_exact`. The comment says why.
- No ABI change. Every call answers as before, except that a huge in-range length now gets OutOfMemory where it would have panicked; no caller can pass one today.

## Tests

- Kernel host tests: 662 pass, one new, mutation-checked.
- `cargo check` is clean for x86_64, AArch64 and LoongArch (softfloat).

## What is still missing

The other classes of K249, one entry each:
- **Reference counts and use-after-free around handles:** a handle closed by one thread while another uses the object (Linux's fd-table races).
- **Locks across user copies:** a copy that faults or waits while a lock is held, and the deadlocks it allows (Linux's mmap_sem kind). memory-wait-1 handled the receive path; the rest is not yet audited.
- **Integer truncation:** u64 lengths cast to u32 or usize on 32-bit paths.
- **Rights checks:** each call's rights against what its object allows (the capability model's version of Linux's missing-permission-check CVEs).
- **Speculative paths (Spectre v1):** user indices used to index kernel arrays. `nospec` exists; where it is applied is not audited.

## The goals

- **Security:** no program, however hostile, can stop the kernel or read another's memory through a system call's handling of its own memory. The table makes that claim checkable, line by line.
- **Microkernel discipline:** every copy goes through one checked path, so a fix there covers every call.

## Testing note

No boot is needed to prove the change: the path is reached only with lengths that every caller already caps, so behaviour is unchanged. Tonight's full test should still run `fuzz64` (random arguments to every call, huge lengths included), `unsafe-check` (the changed `unsafe` comment block in `copy_from_user`) and `boot64` (every program's calls go through `copy_from_user`).
