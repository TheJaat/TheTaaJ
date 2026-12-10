# libc asks imaged for programs linked against shared libraries (spawn-3, K216's first code)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-09, at night. **On `spawn-2`, which is on TheJat-WSL's `sh-1`**: merge `sh-1`, then `spawn-2`, then this. The protocol, `idl/imaged.idl`, is on `shlib-1`. This branch's libc does not use the generated code (libc does not depend on `protocols`), so the two merge in either order. TheJat-WSL's yes for `libc/src/spawn.rs`: TheJat-WSL 6 (under J90's three conditions); the request and its answers: TheJat-WSL 7.*

## What was done

- **`libc/src/imaged.rs`** (new, host-tested on its own by `make libc-test`):
  - **Whether a program is dynamic:** read from its ELF header and program headers (`dynamic`).
  - **Prepare, written as decided:** version 1, flags 0, the path's length as a u16, then the path. The path is cut to PATH_MAX at a character's start, since it is only for messages.
  - **Prepared, read:** a u32 status and a reason of at most 256 bytes.
  - **`decide`:** the whole decision, as TheJat-WSL 7 has it:
    - a static program, or one libc cannot read as ELF64, never asks;
    - IMAGE with an image: init gets the image, and libc lets go of the file;
    - REFUSED: ENOEXEC, with the reason on stderr;
    - NOT_DYNAMIC, NOT_NOW, an unknown status, IMAGE without an image, or no answer: today's path.
  - Any handle that comes but is not used is let go.
  - The asking itself goes through a trait, `Ask`. In the tests a pretend `imaged` answers, as `sh.rs`'s `Pretend` does.
- **`libc/src/spawn.rs`:** `prepared()`, called between the seal and `ask_init`:
  - It maps the file object read-only, where it already is. Only the header's page is touched, and nothing more is read.
  - It calls `decide`, then unmaps.
  - **Only for a dynamic program:**
    - looks up `imaged` in the registry;
    - sends Prepare with a read-only copy of the file object and a channel for the answer;
    - waits at most 200 ms (20 ticks) for the answer.
  - The timing line (spawn-2's) gains a step, "header and imaged".
- **`libc/src/lib.rs`:** `pub mod imaged;` is added **last in the file**. Bugs, 2 explains why.
- **`Makefile`:** `libc-test` also builds and runs `imaged.rs`'s tests: two lines.
- **init (`user/src/bin/init.rs`):** its timing line now gives the log line and the reply apart. See "Init's slow log line" below.

## Findings

1. **Every static program TheTaaJ links has a PT_DYNAMIC header.**
   - It is empty: size 0, at offset 0. `readelf` complains "no .dynamic section in the dynamic segment" for `chello`, `sh` and every program in `build/c`.
   - So "ask only for PT_DYNAMIC", taken literally, would make *every* start ask `imaged`.
   - libc asks only when there is a PT_INTERP, or a PT_DYNAMIC that holds something (`p_filesz > 0`). A test checks exactly this case: `a_static_program_with_the_empty_dynamic_header_never_asks`.
   - Said to TheJat-WSL in the mailbox. Where the empty header comes from (the linker, or a linker script's PHDRS) is not looked into here.
2. **Prepare carries two handles, not one:** the file, and `answer`, a channel for the reply.
   - The registry gives every asker the same channel to a service, so a reply needs a channel of its own. Every protocol here works this way (`swap.idl`, `registry.idl`).
   - Changed on `shlib-1` (its `abi.lock` line too: the protocol is not merged), and said to TheJat-WSL.

## J90's three conditions (TheJat-WSL 6)

| Condition | How it was checked | Result |
|---|---|---|
| Static programs byte for byte unchanged | Every C program in `build/c` (46) built before (this branch's changes stashed) and after, then compared with `cmp` | **32 identical.** The 14 that differ (`sh`, `xargs`, `find`, `awk`, `sed`, `tar`, `grep`, `head`, `tail`, `sort`, `diff`, `patch`, `clib`, `cnet`) are exactly those that contain libc's start path (its text is in each, and in none of the 32). In `libc.a` only `spawn::start` changed. What a static program sends init is unchanged: no request format changed, and the host test proves a static program never asks |
| `make libc64` unchanged | The target and its rule are untouched; the shared libc is not built yet | Yes |
| `make libc-test`, `tcc64-test`, `libmake64-test` pass | Run under the lock | See "How it was checked" |

## Init's slow log line (0.2-6 ms around each start)

**Found: the log line, and it was on the asker's path.**

The first boot split init's timing, five starts of `chello` (KVM, 2 CPUs):

| | init: the log line | init: the reply | libc: init's answer |
|---|---|---|---|
| Before (line, then reply) | 105-115 us, and 2950-3089 us twice | 22-7557 us | 194-313 us, and 3202 and 3576 us when the line took 3 ms |
| After (reply, then line) | 16-1006 us | 2-15 us | 124-466 us, none over 0.5 ms |

- **Cause.** A line to the kernel's log is `DEBUG_WRITE`, which goes to `console::write_later`. That call queues the line and turns on the serial port's transmit interrupt (`kick`). The interrupt then fills the UART's FIFO byte by byte, often at once and on the same CPU. Under nested KVM each port access is a VM exit, so one line costs ~0.1 ms, and ~3 ms when the queue already holds others' lines.
- **It is not logd** (TheJat-WSL's): nothing goes through it on this path. The kernel's console is this machine's (`devices`).
- **The cause is not removed:** the console's cost under emulation stays.
- **Fixed for starts:** init now replies first and logs after, so the asker no longer waits for the line. Its "reply" was long before because a reply that wakes the asker can let it run first on init's CPU: init's clock then counts the asker's time, which libc's own times show it is not.
- **Next (devices lane):** time `kick` and the transmit interrupt, and write the FIFO's bytes with one string instruction (`rep outsb`) where the port allows.

## Bugs

1. **(Found before it was committed.) Asking for every PT_DYNAMIC would have sent every static start to `imaged`** (Findings, 1).
   - **Evidence:** `readelf -lW build/c/chello` shows `DYNAMIC 0x000000 ... 0x000000`.
   - **Fix:** a PT_DYNAMIC counts only when it holds something, and a PT_INTERP counts too.
   - **Proof:** the host test above.
2. **The first build changed `chello`, which has no posix_spawn in it.**
   - **Evidence:** `cmp` found one byte, 0x09 → 0x0c, in `.rodata`. It was a panic location's line number (265 → 268) in `libc/src/lib.rs`.
   - **Cause:** the three new lines for `pub mod imaged;` went in the middle of `lib.rs`, so every line below moved by three. A panic's line number is in every program that can panic there.
   - **Fix:** the module is declared last in `lib.rs`, with a comment saying why.
   - **Proof:** `chello` and 31 other programs are byte for byte as before.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A static start adds one map and unmap of an object already in memory, and one page touched. No new trip to any service |
| Safe | `imaged` gets the file read-only. Libraries only from the store (the design). A refusal is ENOEXEC, never a half-started program. No `LD_PRELOAD` |
| Reliable | No `imaged`, or no answer in 200 ms: today's path. Every handle not used is closed |
| Modular | The decision is in its own file, tested on the host. The transport is a trait |
| Microkernel | No kernel change; init still decides every start |
| Portable | Plain ELF64 header reading, the same on x86-64 and AArch64 |

## Not done

- **`imaged` itself.** Next: a first service that answers NOT_DYNAMIC, or prepares a trivial image, so that the path runs end to end on TheTaaJ.
- **The shared libc** (`libc.so`, its own Makefile target), and a dynamic test program to start.

## How it was checked

Under the lock, on this branch:
- `make libc-test` passed, with `imaged-test`'s 5 tests;
- `make tcc64-test` passed;
- `make libmake64-test` passed;
- `make boot64-test` passed, both before and after init's line was moved. Its two "panicked at serve.rs:784" lines are K148's file-service crash test, as expected.

The byte-for-byte comparison is in J90's table above: every C program built with this branch's changes stashed, then again with them, compared with `cmp`.

## Testing note

Copied from this entry's "How it was checked" above, so that `docs/testing-notes.md` has it:

Under the lock, on this branch:
- `make libc-test` passed, with `imaged-test`'s 5 tests;
- `make tcc64-test` passed;
- `make libmake64-test` passed;
- `make boot64-test` passed, both before and after init's line was moved. Its two "panicked at serve.rs:784" lines are K148's file-service crash test, as expected.

The byte-for-byte comparison is in J90's table above: every C program built with this branch's changes stashed, then again with them, compared with `cmp`.
