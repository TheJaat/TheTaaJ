# files-heap-1 (K295): the file client's requests and replies off the stack - 16 KiB buffers on the heap, from kept spares

*Journal entry · MaK-WSL, 2026-12-24. On night-r3-1 (674735885, TheKernel 3fa50fd). TheTaaJ: user (message_buffer.rs new; files.rs, services.rs, settings.rs, lib.rs; comments in bonds_kept.rs and init.rs), fileserver/tests/message_buffer.rs (new), docs/items/era-16.md and docs/lanes.md (K295). No kernel change. Not booted.*

## Why

The file client (`taaj::files`) kept every request and reply on the stack, `[0u8; MESSAGE_MAX]`, 16 KiB each: 89 of them in files.rs, and one call nests two or three (a write's data, its request in place, its reply). Measured below, the client's own frames were up to 33 KiB, one inside another. A thread with a small stack that touched a file ran into its guard page:

- btd's keeper thread, 64 KiB: killed at the first sealed store, every bond lost (bt-keyring-1, bug 6).
- init's reader of /etc/init/enabled, 64 KiB: killed at every boot (m5-boot-1, bug 13).

Each was given a bigger stack (256 KiB), which treats the symptom. This branch cures the cause: the buffers are on the heap, and a file call's frames are a few hundred bytes.

## What changed

**`taaj::message_buffer::MessageBuffer`** (user/src/message_buffer.rs, new): MESSAGE_MAX bytes on the heap. It derefs to `[u8; MESSAGE_MAX]`, so `&mut buffer` goes wherever `&mut [u8; MESSAGE_MAX]` did, and the functions' signatures are unchanged.

- **No allocation per call.** A buffer dropped is kept, up to `SPARES` (16) of them, and the next take has it. The heap's blocks over 8 KiB are its first-fit list's, O(n) in its free blocks (allocator.rs): an allocation and a free per request would have cost the busy programs more than the stack did. Nothing is made ahead, so a program keeps at most what it once had out at once. A stack's touched pages stay the program's too, so this keeps no more than the stack did.
- **Threads and re-entry.** The spares are the process's, behind the user crate's `Mutex`, only ever tried (`try_lock`). A thread that finds it held never waits: it makes a fresh buffer, or frees the one it gives back. That covers another thread in the same few instructions, and a signal handler interrupting this thread there. Two threads never share a buffer, a nested call takes another, and nothing can wait on itself. The lock is never held while the heap is used: the buffer is taken out or put in, and the lock let go before anything is allocated, zeroed or freed.
- **Zeroed, as the stack's were** (`MessageBuffer::zeroed`, every reply and data buffer). A reused buffer holds the last call's bytes, and a few places read a reply past what came: `Files::linked` parses a Link refusal's payload from the whole rest of the buffer, since the error does not carry its length. A malformed short Link answer read zeros before and would have read stale bytes. So behaviour is identical. The memset is the one `[0u8; MESSAGE_MAX]` already did.
- **Uncleared where that is proven safe** (`MessageBuffer::uncleared`): a request being encoded (`Request::encode` writes every byte it sends: exchange_here, send_request, exchange_waiting), and a message received and read no further than its length (`Watch::next`, `LiveQuery::next`, empty_lost, wait_here's probe answer). Each says so in a comment. This saves the 16 KiB memset on each request, the one per-request cost the change could have added.
- **Never from inside the allocator.** Taking a buffer may allocate. The heap's own lookup of swapd (K208) uses `Services::lookup_short` and `taaj::services()`, which keep their few bytes on the stack, and are left so. The module's top says this.

**Moved to it:**

- files.rs: all 89 buffers, and wait_here's `vec!` (now a kept buffer, not an allocation per slow wait).
- services.rs: `call_once`'s request, `give`'s request, `list`'s reply. `Services::lookup` was 16.5 KiB in btd, cp and shell.
- settings.rs: `Settings::event`'s message.
- lib.rs: `write_to_stream_counted` (println! to a stream comes here, from any thread) and `Input::read`/`Input::ready`.

**Left as they were** (the same pattern, for later items; numbers are stack arrays of MESSAGE_MAX):

- Library, kept on purpose: lib.rs's `command_line`, `services`, `file_service`, `start_directory` (4). These run once at a program's start, on the main thread, and `taaj::services()` is called from inside the allocator, so it must not allocate.
- Library, clients that could move the same way: audio.rs 2, net.rs 4 (UDP `send_to`, `arrival_until`, the TCP stream's `receive_one` and `send`), nic.rs 2, start.rs 2 (`ask_init`).
- Library, the service side: block_service.rs 4, nic_service.rs 3. A service's loop runs on its main thread or on pool threads sized for it.
- Programs (user/src/bin), about 170 sites in 70 files, the most in common/serve.rs (15, fs's own loop), init.rs 9, display.rs 8, keyescape.rs 8, viewescape.rs 7, net.rs 6, settingsescape.rs 6 and usbstorage.rs 5. Each is a program's own frame on its own thread. The largest frames measured: btd::main 94 KiB and btd::drive 46 KiB, shell's `run_program` 50 KiB, init::main 33 KiB.
- The thread stacks raised for the symptom (btd's `KEEPER_STACK`, init's reader thread, both 256 KiB) stay. Their comments now say why: until a full test has shown less is enough.

## Stack frames, before and after

Measured with `-Z emit-stack-sizes` on the release build (LTO, opt-level s, the hard-float x86-64 target, symbols kept: `CARGO_PROFILE_RELEASE_STRIP=none cargo rustc --release --bin NAME -- -Z emit-stack-sizes`, read with `llvm-readobj --stack-sizes` and demangled). Bytes.

| Program | Largest file-client frame, before | After | Frames of 16 KiB or more, before | After |
|---|---|---|---|---|
| btd | 33128 (`bonds_kept::Disk::write`, the keeper's store) | 408 (the same) | 14 | 2 |
| init | 33016 (`Files::follow_if`) | 248 (`wait_here`) | 18 | 6 |
| shell | 16696 (`Files::write_from`) | 360 (the same) | 54 | 12 |
| cp | 33000 (`Files::follow_if`) | 360 (`Files::write_from`) | 17 | 1 |
| settingsd | 33016 (`Files::follow_if`) | 248 (`wait_here`) | 12 | 0 |
| keyd | 33112 (`Files::write`) | 408 (the same) | 14 | 2 |

Other file-client frames before: `exchange_for` 16600, `read_into_at` 16568, `read_through_window` 16568-16600, `Files::privately` 16536, `send_request` 16472, `Files::make_directory`/`remove` 16440-16456, `Services::lookup` 16536, `taaj::write` (println!) 16456. After: each 200-410. `MessageBuffer`'s own functions are 8-40. The frames of 16 KiB or more left are the programs' own (btd::main, init's request loop, the shell's job control, keyd's signer) and are in the list above.

## Tests

| What | Result |
|---|---|
| `make user64` (x86-64, every program), capped (CPUQuota 300%, 4 GiB, nice 15, 3 jobs) | built, no warnings (5 min 25 s; again after the last edit, 5 min 10 s) |
| `make user-aarch64`, capped | built, no warnings (7 min 17 s; again after the last edit, 4 min 29 s) |
| clippy, user's library (`cargo +1.100.0 clippy --release --lib`), default lints | 20 warnings, as on night-r3-1 without the change (20): none in message_buffer.rs or the changed lines (a `needless_return` in the first draft fixed) |
| clippy, the unsafe lints (`-D clippy::undocumented_unsafe_blocks -D clippy::missing_safety_doc`, as unsafe-check.sh), user x86-64, library and every program | clean (the change adds no `unsafe`); AArch64's not run |
| libc, `cargo check --release` (x86-64 and AArch64): its file calls go through taaj::files | both clean, no warnings |
| clippy, fileserver's new test | nothing in tests/message_buffer.rs or message_buffer.rs |
| fileserver, `cargo test --release --test message_buffer` (new): message_buffer.rs taken in as a module, with std's `Mutex` for the user crate's | 6 passed: a buffer given back is taken again (same memory, zeroed or uncleared); zeroed is zeros after a dirty one was given back, and a fresh one is zeros; nested takes get their own; at most SPARES kept, the rest freed; with the spares' lock held by this thread (a signal handler's case) a take makes its own and a give-back frees it, neither waiting; 8 threads x 2000 rounds never see another's bytes |
| Stack frames, 6 programs (above) | measured before and after |

Mutants (each built and the new tests run; the file restored and compared after):

| Mutant | Caught |
|---|---|
| `zeroed` does not clear a kept buffer | yes (2 tests) |
| a buffer given back is never kept | yes (3 tests) |
| a give-back overwrites a kept one | yes |
| `uncleared` never reuses | yes (2 tests) |

4 / 4.

Not run: any boot. `make test64` and every QEMU test are for the full test.

## Doubts

- **A signal handler that does file I/O, in a C program with threads.** It could interrupt malloc while the spares are empty. That needs another thread holding every buffer the program ever kept, at that moment. The handler's take would then allocate, and wait on the heap's lock that the interrupted code holds. libc runs its own file calls with handlers held off (`descriptors::with`, `signals_wait`), so a handler never interrupts one, and a single-threaded program always finds a spare: the descriptor table made at `__taaj_signal_setup` already made them. Before, the path calls already allocated (`String::from` in `call_reaching`); only fd reads and writes were allocation-free.
- **A file call when the heap is exhausted** now needs a kept buffer, or fails at its allocation where the stack's would not.

## Merged with k268-paths-1 (MaK-WSL, round 4)

k268-paths-1 (K268, on m8-1) had already put five of these buffers on the heap: each request's message and `stat`'s answer, a fresh `Box` each time (MaK's bug 13 there). Merged together in round 4 (night-r5-1), those five use `MessageBuffer` too, and k268's `message_buffer()` helper is gone, unused. A kept spare instead of an allocation per request, with the same contents (`zeroed` for answers, `uncleared` where `encode` writes all it sends).

## Bugs

Found in MaK-WSL's review of the diff, and at its merge in round 4.

1. **The panic line was lost out of memory.**
   - **Evidence:** reading `write_to_stream_counted`. `println!` and `eprintln!` (the panic handler's) come there, and it took a buffer with `uncleared()`, whose fresh allocation panics if the heap has no room.
   - **Cause:** a program out of memory before it ever gave a buffer back, so with no spare, would panic again in its panic handler, and its "panic:" line, the one clue, would be lost. Before, the buffer was on the stack.
   - **Fix:**
     - `MessageBuffer::try_uncleared`: a spare, else a fresh buffer by `try_reserve_exact`, else None, never a panic.
     - `write_to_stream_counted` uses it, and on None sends through a 256-byte buffer on the stack, in smaller messages. A stream keeps no message bounds, so the reader sees the same bytes.
   - **Proof:**
     - A new host test, `try_uncleared_takes_a_spare_or_makes_one` (7 tests of 7 pass).
     - `make user64` and `make user-aarch64`, capped at one CPU: built, no warnings.
     - The heap running out (the None path) is not made on the host: it is checked by reading, and by the full test's boots.

2. **An unused import after the merge with k268-paths-1** (round 4).
   - **Evidence:** `make user64` on night-r5-1: "warning: unused import: `alloc::boxed::Box`" at user/src/files.rs:56.
   - **Cause:** `Box` was used only by k268-paths-1's `message_buffer()`, which the merge replaced with `MessageBuffer`.
   - **Fix:** the import removed (night-r5-1, "files.rs no longer imports Box").
   - **Proof:** `make user64` on the round's tree: built, no warnings.

## Testing note

Not booted. In the full test, everything that reads or writes files exercises this: every program and service. Watch for:

- btd and bt-sim64-test: the keeper's store (bt-keyring-1, bug 6).
- init's start: the enabled list (m5-boot-1, bug 13).
- fs-heavy tests, for speed: cp-big, the builds, fsbench.
- Any `page fault` or `out of memory` in a program's log that was not there before.

Host: `cd fileserver && cargo test --release --test message_buffer`. Frames: as in "Stack frames", per program.
