# Inside a program's start: libc's and init's steps timed (spawn-2, K212 step 2's first part)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-09, at night, while the user slept. **Based on TheJat-WSL's `sh-1`** (TheTaaJ c33d0069, TheKernel 71d0cb1), as TheJat-WSL asked (TheJat-WSL 6): `sh-1` adds `find_command` just above the PATH search this branch times. Merge after `sh-1`. TheJat-WSL's yes for `libc/src/spawn.rs`'s timing points: TheJat-WSL 6, point 1a; `init.rs` is this lane's.*

## Why

`spawn-1` measured a start from outside. "init and kernel, at least 0.9-2.2 ms" could not be split without times inside libc's `posix_spawn` and init. This branch puts them there, **off unless asked**, so that K212's next steps go after the biggest part.

## What was done

- **libc (`libc/src/spawn.rs`, `start`)**:
  - When the *new program's* environment holds `TAAJ_SPAWN_TIMES=1`, each step is timed with the monotonic clock and one line goes to stderr: `spawn times: search N us, size N us, memory_create N us, read_into N us, seal N us, init's answer N us`.
  - Otherwise the only cost is one look through the environment bytes `start` already has.
  - The environment is the child's, not the caller's own. A shell's `export` puts it there; the shell's own `getenv` would not see it (Bugs, 1).
- **init (`user/src/bin/init.rs`)**:
  - The same variable in the environment the request carries makes init log `[init] spawn times: request read and handles made N us, the kernel's spawn_image N us, the reply N us`.
  - The line is written after the reply, so the asker never waits for it.
- Nothing else changed: no request format, no system call.

## The numbers (KVM, 2 CPUs, `sh t.sh` starting `chello`, 119 KiB, five times)

| Step | libc's times (us) |
|---|---|
| search (PATH: the `stat`s to the file service) | 100-346 |
| size (one more request) | 90-117 |
| `memory_create` | 4-7 |
| `read_into` (the file into the object) | 941-1141 |
| seal | 1 |
| init's answer (all of init and the kernel), the first start | 3351 |
| init's answer, the next four | 144-186 |

| init's own steps (us) | |
|---|---|
| reading the request, making the handles | 4-5 |
| the kernel's `spawn_image` | 7-64 (the first: 19) |
| "the reply" (its `[init] started ...` log line, then the send) | 206-6292 |

What they say:

1. **Reading the file is the biggest step: ~1 ms of ~1.5 ms in libc** (119 KiB at ~110-125 MB/s). K212 step 3 (a prepared image kept as a sealed object, nothing read at a start; `docs/shared-libraries.md` on `shlib-1`) removes it. That is the next step, and the largest.
2. **The kernel's part is small: 7-64 us.** `spawn_image` (the ELF checked, page tables made, the writable parts copied) is not where the time goes.
3. **The PATH search and the size are two more trips to the file service: 0.2-0.45 ms.** K212 step 2's "one request" (the size, or the whole read, in the search's answer) is worth about that much.
4. **init's log line is costly and uneven.** Its "reply" step, which includes the `[init] started ...` line it prints before replying, took 0.2-6 ms. libc's side saw init answer in 144-186 us after the first start, so the two do not line up. Most likely the log line's cost lands on init's next request, not on the asker. Not yet explained (Not done). In any case, init logs before it replies, and moving the line after the reply is a one-line change that cannot slow the asker. It is not made on this branch, which only measures.
5. **The first start is slow (3.4 ms for init's answer).** Cold caches and pages: the first start of a program after boot.

## Bugs

1. **The first version looked in the wrong environment.**
   - **Evidence:** the second boot printed init's lines but none of libc's.
   - **Cause:** libc's `Times` asked `getenv`, the calling program's own environment. `sh` keeps `export`ed variables in its own table and passes them to `posix_spawn` as the child's `envp`; its own `environ` never had the variable.
   - **Fix:** `Times` reads the new program's environment, the bytes `start` already has, as init does.
   - **Proof:** the third boot printed both, five times each (table above).
2. **The first boot ran `sh` without init's right** ("sh: chello: not given the right to start programs"). That was my keys (`with files`), not a product bug. Fixed by `with programs`.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Nothing added to a start unless asked: one scan of the environment bytes |
| Safe | Only times are said, and only to the program's own stderr and init's log: no names, no handles. Nothing in the request changed |
| Modular | Each side times its own steps; no new protocol |
| Microkernel | No kernel change; init still decides every start |
| Lanes | `spawn.rs` with TheJat-WSL's yes (TheJat-WSL 6), on `sh-1` as asked; `init.rs` this lane's |

## Not done

- **Why init's log line costs up to 6 ms**, and whether it slows the next start: the tracer, on one start. Then the line after the reply (init's own lane: this one).
- **The search and size in one request** (K212 step 2's fewer trips): it changes the file protocol's use in `spawn.rs` - TheJat-WSL's to agree.
- **A start from a prepared image** (step 3): `shlib-1`'s design, with the request TheJat-WSL decided (TheJat-WSL 7).

## Testing note

- On TheTaaJ, from `sh`: `export TAAJ_SPAWN_TIMES=1`, then any command - a `spawn times: ...` line on stderr per start, and `[init] spawn times: ...` in the log. Without the variable, nothing.
- `make boot64-test` passes with this branch: every start there runs without the variable.
