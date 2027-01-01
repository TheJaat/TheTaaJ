# k249-lifetime-1: object and handle lifetimes, checked against Linux's bug classes (K249)

*MaK-WSL/sched, 2026-12-18. K249's second class, after `k249-usercopy-1`. On `main` (63ee58680). It changes TheKernel's `kernel64/src/cap.rs`, `kernel64/src/memory/mod.rs`, `kernel64/src/memory_object.rs` and `kernel64/src/process.rs`.*

## Why

K249 asks for TheTaaJ to be checked against the kinds of bug behind Linux's serious CVEs. `k249-usercopy-1` took how system calls handle user memory. This entry takes the next class its journal named: the lifetimes of objects and handles. In Linux these have produced many use-after-free, double-free and refcount bugs:

- **Use after close:** a call holding an object across a blocking wait while another thread closes its handle, or the process ends.
- **Handle reuse:** a handle number freed and given to a new object, while a stale copy of the number is still used (the fd-reuse kind).
- **Objects moved while closed:** a handle sent in a message at the moment another thread closes it.
- **Keys outliving memory:** futex waiters keyed on memory that is unmapped and reused (the CVE-2014-3153 neighbourhood).
- **Mappings outliving their object:** a memory object mapped (or DMA-mapped), then its handle closed.
- **Counter overflow and underflow:** counts changed by program actions without a cap or a floor (the CVE-2016-0728 kind).

TheTaaJ's kernel is Rust: an object behind a handle is an `Arc`, so a freed object can't be touched while anyone holds it. That removes most of Linux's memory-safety bugs of this class, but not the *logical* ones: a number naming the wrong object, a count driven past its range, a counter shared with flag bits. Those were looked for here.

## What was checked

| Where | What | Verdict |
|---|---|---|
| `cap.rs` `CapTable` | a handle is `generation << 32 \| slot + 1`, checked on every use; the index masked against Spectre v1 | safe, but the **generation wrapped** (below) |
| `cap.rs` `remove_all` | handles sent in a message: all checked first (rights, `allowed`, no repeats), then all removed, under the table's lock | safe: a send and a close of one handle can't both win |
| `ipc.rs` `close` | the entry removed under the lock, the object dropped after it (`drop(object)` outside: closing may wake) | safe |
| `ipc.rs` receive | the table's room checked before the message is taken; handles installed with the message | safe: a full table loses nothing |
| `ipc.rs` blocking calls (receive, wait, object_wait, port waits) | each takes `Arc` clones out of the table and lets its lock go before it sleeps | safe: a close meanwhile ends the handle, not the object; the wait ends as it would (Linux's read in flight) |
| `ipc.rs` `interrupt_wait` | `&'static InterruptLine`, device lines never reused (`DEVICES_USED` only grows) | safe: a wait begun before a close finishes on the line it held |
| `process.rs` pids | `NEXT_PID` a `u64`, only grows; an exec keeps the pid | safe: never reused, so private futex keys (pid, address) can't meet another process's |
| `futex.rs` shared keys | the key's space is the object's address, and every waiter holds the `Arc<MemoryObject>` | safe: the object can't go, nor its address be taken by another, while anyone waits |
| `futex.rs` timed-out / killed waiter | leaves its bucket under the lock, unless a wake chose it | safe |
| `robust.rs` | walk in user memory by checked reads; stops at `abi::robust::LIMIT` (2048) and on a loop | safe: an unmapped list ends the walk |
| `process.rs` `ObjectMapping` | a mapping holds `Arc<MemoryObject>`; a writable one counted in `writers` while it lives | safe, but one **refusal after the count** (below) |
| `device.rs` `DmaMapping` | holds `Arc<MemoryObject>`; IOMMU unmapped and the writer given back in `Drop`; a failed map gives it back at once | safe |
| `ipc.rs` `memory_write` | counted as a writer for the copy, given back on every path | safe |
| `memory_object.rs` `writers` | count and SEALED / LINKED in one word; `writable_unmapped` was a plain `fetch_sub` | **hardened** (below) |
| `Arc` counts | `usize`; handles per process capped (`HANDLES_MAX`), messages' handles capped, objects bounded by memory | safe: no way to drive one near overflow |
| `process.rs` `ExecTicket`, `Process` handles | `Arc<Process>`; a ticket keeps the record, not the process running | safe |

## Bugs

None exploitable today. Three latent ones, each hardened.

1. **A handle could come back from the dead after 2^32 closes of one slot.** Severity: low.
   - *Evidence:* `cap.rs` `remove` and `take_all_with_rights` did `generation.wrapping_add(1)`. A handle kept from a slot's first use (generation 0) names the slot again once its generation has wrapped back to 0. Then the stale number gives whatever object the slot holds that day.
   - *The sequence:* a server keeps client A's handle number; A's handle is closed; the server's slot is reused and closed 2^32 times (about an hour at ~1 µs per pair); the stale number now names client B's object. Only the process's own objects can be reached this way, but inside one process that's the wrong-object bug the generation exists to stop.
   - *Fix:* a slot whose next generation would be `RETIRED` (`u32::MAX`) is retired. It's never put on the free list again, by `remove` or by `take_all`, and `RETIRED` is never in a handle. One slot lost per four billion closes of it.
   - *Proof:* `a_slot_is_retired_before_its_generation_wraps`. With `freed` always true (the old behaviour), it fails.
2. **One writable unmap too many would have marked a written object sealed and linked.** Severity: low.
   - *Evidence:* `memory_object.rs` `writable_unmapped` was `writers.fetch_sub(1)`, and `writers` holds the count with SEALED (bit 63) and LINKED (bit 62). From a count of 0, a subtraction borrows: the word becomes all ones, both flags set. PROCESS_MAP_IMAGE trusts LINKED as "sealed and checked by imaged, never changing again". An object still written would then be mapped as a program's code.
   - *Cause:* nothing miscounts today. Every `writable_mapped` is paired: `ObjectMapping`'s `Drop`, `DmaMapping`'s `Drop` and failure path, and `memory_write`. But the counter had no floor.
   - *Fix:* `kernel64::memory::fewer_writers` (pure, host-tested) refuses at none. `writable_unmapped` uses it through `try_update`, and on a refusal says `[memory] a writable mapping given back that was never counted: a bug`. The object then stays unsealable, never falsely sealed.
   - *Proof:* `one_writer_less_never_borrows_from_the_flags`. With `wrapping_sub` (the old behaviour), it fails.
3. **`map_memory` could take a writer's count and return without the mapping that gives it back.** Severity: low.
   - *Evidence:* `process.rs` `map_memory` counted the writer (`writable_mapped`), then refused a private map of device or DMA memory with InvalidArgument. The `ObjectMapping` whose `Drop` gives the count back didn't exist yet, so the count leaked, and the object could never be sealed again (J58's seal is refused while a writer is counted).
   - *Cause:* MEMORY_MAP never asks for writable and private together, so it isn't reachable today. Any later mode that does would leak.
   - *Fix:* the private check comes first. Nothing returns between the count and the mapping that holds it, and a comment there says so.
   - *Proof:* by reading. map_memory needs a running process, so there's no host test; the order is all.

## What changed

- `cap.rs`: `RETIRED`, `Slot::freed`; `remove` and `take_all_with_rights` free only slots that aren't retired; a host test.
- `memory/mod.rs`: `fewer_writers` and its host test.
- `memory_object.rs`: `writable_unmapped` through `fewer_writers`, with a log line on a miscount.
- `process.rs`: `map_memory`'s two checks in the safe order.

No ABI change. No behaviour change for any program that runs today.

## Tests

- 663 kernel host tests pass, 2 of them new.
- Two mutations each fail a test: `freed` always true, and the writer floor removed (`wrapping_sub`).
- `cargo check` is clean for x86_64-unknown-none, aarch64-unknown-none and loongarch64-unknown-none-softfloat. A deliberate type error in `memory_object.rs` failed the x86_64 check, so that file, which is in the kernel binary only, really is compiled.

## What is still missing

- **Shared INTx lines (found on the way, not this class):** two drivers whose devices share a wired line (K14) hold the same `InterruptLine`, and `wait` swaps its pending count to 0. When it fires, the first driver to wake takes the count, and the other goes back to sleep without looking at its device. Its interrupt can be missed until the line fires again. Worth its own item: each holder's count, or a shared line woken to every holder.
- K249's next classes: integer and sign confusion in system-call arguments (u64 to usize/i64 casts); races on process end (a call in flight while its process is torn down); IPC message accounting under a peer that never reads (memory held by a slow reader); the IOMMU's mappings across a device's reset.

## The goals

Security first: the handle table's promise that "a closed handle stays invalid even after its slot is reused" now holds without a limit, and a memory object's "sealed" can no longer come about by a miscount. Each guard costs nothing on the paths that run.

## Testing note

No boot was run. Tonight's batch should run fuzz64 (random system calls, which drive handles through close and reuse), unsafe-check and boot64. No change in behaviour is expected: the generation wrap needs 2^32 closes of one slot, and no caller miscounts writers. The log line `[memory] a writable mapping given back that was never counted` must never appear.
