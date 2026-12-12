# Spectre v1 gadgets in the system-call paths: surveyed, masked, and checked for (sched-21, K278)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `main`. The `cap.rs` part with TheJat-WSL's yes (mailbox 157 → their 26), in a commit of its own.*

## Why

K278 (TheJat-WSL 9, agreed 2026-12-09) asks for three things:
- every place a system call's argument indexes a table or bounds a copy found;
- each given a masked index, as Linux's `array_index_nospec`;
- a tool, so that new ones are caught.

A bounds check is a branch the CPU can guess wrong. Past it, a program's number reads `table[n]` from anywhere, and a second load whose address depends on what was read leaves a trace in the cache that the program can time.

Earlier work, from searching every branch (`K278`, `nospec`, `speculation`): K110's `arch/*/spec.rs` (entry 274, memory-6: IBRS, IBPB, MDS - Spectre v2 and its kin, not v1). Nothing on v1.

## The survey

Every handler `syscall::dispatch` calls (60 of them), and what each does with its arguments:

| Where | The program's number | Table | Followed after? | Done |
|---|---|---|---|---|
| `syscall::dispatch` | the call number | the `match`'s jump table (x86-64: `jmpq *table(,%rcx,8)`; AArch64: `br`) | yes: an indirect jump through the entry | **masked** below CALLS_LIMIT (128) |
| `cap::CapTable::slot` (every handle: send, receive, wait, close, ...) | a handle's slot | the process's handle table | yes: the slot's object, an `Arc` the call goes on to use | **masked** (its own commit) |
| `process.rs` page fault in a paged object's mapping | the faulting address, so its page number | the object's pages | yes: a frame mapped | **masked** (`nospec::get`) |
| `devices::bar` (DEVICE op::BAR) | a BAR's number, 0-5 | the device's BARs | the BAR's address, made into an object | **masked** (`nospec::get`) |
| `memory_object.rs` (pager's MEMORY_SUPPLY offset, fault, eviction) | a page number, checked against the object's size | pages | an enum compared or replaced | **listed**: the memory lane's (TheJat-WSL); left for them, below |
| `copy_from_user`/`copy_to_user` | a pointer, checked against USER_END | none: the kernel walks the process's own tables (`translate`) and reads through the direct map, never a user address | the bytes are copied, never used as an address | no gadget: nothing is loaded through the value read |
| futexes | an address | a hash table | the hash is masked by its size: there is no bound to guess past | no gadget |
| signals | a signal number, checked < 64 | none: `1 << n`, a shift, not a load | | no gadget |
| SCHED_GET/SET, THREAD_INTERRUPT, PROCESS_* | thread and process numbers | B-trees and lists, searched by comparing | | no gadget: no index |
| I/O ports (IOPORTS_ENABLE) | a port, 16 bits | an 8 KiB bitmap: every u16 is in range | | no gadget |
| DEBUG READ/WRITE | an address and a length | the target's tables walked, as above; the length checked against BYTES_MAX | | no gadget |

## What was done

- **`kernel64::nospec`**, a new module in the library, so it is host-tested:
  - `mask(i, len)`: all ones if `i < len`, else zero, with no branch.
    - x86-64: `cmp` then `sbb`, from the carry flag.
    - AArch64: `cmp`, `ngc` and `csdb`, so that no speculation uses the mask before the comparison resolves.
  - `index(i, len)`, `index_u64`, and `get`/`get_mut`, which behave as a slice's `get`.
  - **Checked in the built kernels:** the x86-64 dispatcher has `cmp $0x80; sbb; and` before its `bt` and `jmpq *` (address `ffffffff80156ea4`); the AArch64 one has `cmp; ngc; csdb; and` before its `lsr`/jump (in `exception`, `ffffffff800c1170`).
- **The dispatcher:** `number` is masked below `CALLS_LIMIT`. A number above it becomes CALLS_LIMIT itself, a constant no program chooses, and gets UnknownCall as before.
- **`CapTable::slot`** (`cap.rs`, the ipc lane's, with its owner's yes): the slot index is masked after the check.
- **The fault path** (`process.rs`) and **`devices::bar`** use `nospec::get`.
- **`tools/nospec-check.py`, the tool:**
  - It fails if a kernel call's number is at or above CALLS_LIMIT.
  - It fails if a new index site in the system-call files (`[x as usize]`, `.get(x as usize)`, the slot lookup) is neither masked nor listed, with a reason, in `tools/nospec-sites.txt` (10 listed today).
  - `--list` shows every site.
  - It reads the source only, so it runs in a second.

## Bugs

None found. The survey found no place where a program's number was followed through a table without a guessable bound, other than the four now masked.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Three instructions per masked lookup (four with CSDB); `ipcbench64-test` before and after at night, since a handle lookup is in every IPC call |
| Safe | No program's number reads past a table, even speculatively, at the four sites that follow what they read; new sites caught by the tool |
| Microkernel | Nothing changes in the interface |
| Portable | Both CPUs, each with its own instructions; others (host tools) get the same values without the guarantee |

## Not done

- **`memory_object.rs`** is the memory lane's (TheJat-WSL), with 8 sites listed. They are not gadgets as written: the entry is compared or replaced, not followed before the bound resolves. Masking them with `nospec::get_mut` is left to TheJat-WSL.
- **Running the tool from the Makefile** (with `kernel64-test`, say) is the `ci` lane's, and is proposed in the mailbox. Until then it is run by hand, like `lanes-check`.
- **Spectre v1.1 (speculative stores past a bound)** is not covered. Linux does not cover it either, except through SMAP. TheTaaJ's kernel never writes through a user address; it uses its own direct map.

## Testing note

Host, in the day:
- `cargo test --lib` (kernel64): 336 passed, including the new `nospec::tests` (2) and `cap::tests::a_handle_past_the_table_is_no_handle_even_masked`.
- `cargo check --release` of kernel64 for x86_64 and AArch64: clean. The two dispatchers were disassembled as above.
- `python3 tools/nospec-check.py`: every call below CALLS_LIMIT; 10 reviewed sites, no new one.

**Boot tests for the night:**
- `ipcbench64-test`: the round trip before (main) and after, for this journal. Every handle lookup now has the mask.
- `basics64-test`, `handles64-test` and `boot64-test`: every call goes through the masked dispatcher.
- `aarch64-test`: the AArch64 dispatcher and its CSDB.
