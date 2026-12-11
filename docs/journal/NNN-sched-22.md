# CPUs past 64 named by programs: SCHED_AFFINITY with a buffer (sched-22, K258)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `main`. Call 88 claimed in the mailbox (163). The ipc.rs, abi and `libc/src/sched.rs` parts are small and left for their owners' review.*

## Why

The scheduler has kept a thread's CPUs as a `CpuSet` of 256 bits since K102. The calls that let programs set them have not changed:
- SCHED_SET and SCHED_GET (entry 124) pass the affinity as one `u64`;
- a process's affinity, which its new threads take, was an `AtomicU64`;
- libc's `cpu_set_t` held 64 CPUs.

On a machine of 96 CPUs, a program could keep a thread to "every CPU" or to some of CPUs 0-63, but never to CPU 64 or above. K258 (scale past 64 CPUs, `sched`'s lane) needs that before its measurements at 128.

Earlier work, from searching every branch (`affinity`, `CpuSet`, `cpu_set_t`, `K258`):
- K102's `CpuSet` (`smp.rs`), with `from_mask`/`to_mask` for the old calls;
- entry 124's libc functions.

Nothing had a wider call.

## What was done

The coordinator's conditions, each kept:

| Condition | How |
|---|---|
| The buffer's length checked and capped, any size up to the kernel's set | `used = length.min(AFFINITY_BYTES)` (32 bytes, 256 CPUs; a compile-time assertion keeps it equal to `smp::SET_BYTES`); the call returns `used` |
| Bits for CPUs that don't exist: ignored on set, zero on get | `CpuSet::from_bytes(..).among_first(cpus)` on set; on get, `smp::affinity_to_program` writes the CPUs there over a zeroed buffer |
| A get never cut short (the coordinator, after the first push) | `affinity_to_program` refuses (InvalidArgument, nothing written) a buffer too short for a CPU of the set; one covering every set CPU is enough, however short. libc gives EINVAL, as Linux does |
| A set with no online CPU refused (EINVAL) | `smp::affinity_from_program` returns InvalidArgument when the set is empty after that, before any thread is touched |
| The buffer copied in once, through the user-copy path | one `process::copy_from_user(buffer, used)`; the result is a kernel `Vec` read from then on; the get writes back with one `copy_to_user` |
| The old 64-bit call keeps working, CPUs 0-63 the same | SCHED_SET/GET unchanged; `Process::sched_affinity()` and `set_sched_affinity()` go through `CpuSet::from_mask`/`to_mask` as the scheduler already did |

The changes, by file:
- **The call, `abi::call::SCHED_AFFINITY` (88):** `(target, id, op, buffer, length)`, with `abi::sched::AFFINITY_GET`/`AFFINITY_SET` and `AFFINITY_BYTES`. `target` and `id` are SCHED_SET's: thread or process, and the same rights.
- **`smp.rs`:**
  - `CpuSet::from_bytes`, `to_bytes`, `among_first` and `SET_BYTES`;
  - `affinity_from_program`, the set rules in one host-tested function.
- **`sched.rs`:**
  - `add_on`, which adds a thread with a `CpuSet`;
  - `affinity_set` and `set_affinity_set`.

  The `u64` forms now call these.
- **`process.rs`:** a process's affinity is an `IrqLock<CpuSet>` (32 bytes: too wide for one atomic). Its new threads take the whole set (`threads::try_spawn_in` calls `add_on`).
- **`ipc.rs`:** `sched_affinity_call`. **`syscall.rs`:** its dispatch arm.
- **`user`:** `taaj::sched_affinity_set(target, id, &[u8])` and `sched_affinity_get(.., &mut [u8])`.
- **libc:**
  - `cpu_set_t` is glibc's 1024 CPUs (128 bytes);
  - `CPU_SET`/`CLR`/`ISSET`/`COUNT`/`ZERO` cover every word;
  - `sched_setaffinity`, `sched_getaffinity` and `pthread_*affinity_np` pass the caller's whole buffer, whatever its size: an 8-byte one, from a program built for 64 CPUs, means what it did.

## Bugs

**1. A short get cut the set (found in review, before any merge).**
- *Evidence:* the first push wrote as many CPUs as fit. A thread kept to CPUs 1 and 70 read through an 8-byte buffer came back as CPU 1 alone.
- *Cause:* the get followed the set's rule (take what fits), which is right for a set (glibc) but not for a get: a program would take the thread for kept to fewer CPUs than it is.
- *Fix:* `smp::affinity_to_program` refuses with InvalidArgument, and writes nothing, when a CPU of the set lies past the buffer; libc maps it to EINVAL.
- *Proof:* `smp::tests::a_get_that_cannot_hold_every_cpu_is_refused`, on the host; `clib`'s "too short for CPU 8" check, for the night.

One behaviour changed on purpose: libc used to refuse a set smaller than its `cpu_set_t` with EINVAL. That would now refuse every 8-byte set, so any size above 0 is taken, as glibc does.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | One copy of at most 32 bytes per call. Nothing on the scheduler's paths changes: it already used `CpuSet` |
| Safe | The length is capped before the copy; a set that would strand a thread is refused; the kernel reads the bytes once, so a program changing them during the call changes nothing |
| Microkernel | One small call beside SCHED_SET, with the same rights; no policy added |
| Portable | Byte order fixed by the interface (bit n of byte i), not by the CPU: x86-64 and AArch64 alike. `CpuSet` is used the same way on both |

## Not done

- **SCHED_GET of a process's affinity** still says all ones only when the set is every CPU; a set naming CPUs past 63 and some below reads as those below. Programs wanting the rest use call 88.
- **The K258 row** (era-17, on branches not yet merged: `boot-8` and others) gets "affinity past 64: sched-22" when both are on `main`.

## Testing note

Host, in the day:
- `cargo test --lib` (kernel64), the new tests:
  - `smp::tests::a_cpu_set_goes_to_bytes_and_back`: the byte order; a long buffer's bits past 256 ignored; a short one; zeros past the set on get;
  - `smp::tests::a_get_that_cannot_hold_every_cpu_is_refused`: 8 bytes for CPUs 1 and 70 refused, nothing written; 9 enough; on 64 CPUs, CPU 70 is not there and 8 are enough; "every CPU" on 96 needs 12; an empty buffer refused;
  - `smp::tests::a_programs_affinity_names_a_cpu_there_or_is_refused`: CPUs not there ignored; none there refused; an empty buffer refused; the old mask's CPUs 0-63 the same set;
  - `sched::tests::a_thread_kept_to_a_cpu_past_64_runs_only_there`: 70 CPUs, a thread kept to CPU 65 runs only there, the old mask reads 0, moved to CPUs 3 and 66 it leaves 65.
- `make kernel64-test`: passed, 1572 tests (the kernel library 336, run again after the last edit); with the short-get fix the kernel library's 337.
- `make libc64`, and `clib.c` and `schedbench.c` compiled with `-Wall -Wextra -Werror` for x86-64 and AArch64 against the new `sched.h`.
- `cargo check --release` of kernel64 for x86-64 and AArch64; clippy: no new warning (41 before and after).
- `python3 tools/lanes-check.py`: passes.

**Boot tests for the night:**
- `libc64-test` (`clib`): the new checks:
  - CPU 100 alone gets EINVAL;
  - CPUs 0, 100 and 1023 give CPU 0, read back;
  - an 8-byte set means CPU 0;
  - a get of 0 bytes gets EINVAL;
  - kept to CPU 8 (on 9 CPUs or more), a 1-byte get gets EINVAL.
- `aarch64-test` and `libc-aarch64-test`: the same on AArch64.
- `schedbench64-test`: `pthread_setaffinity_np` with the wider `cpu_set_t`.
- **A 96-CPU AArch64 boot** (QEMU `virt`, `-smp 96`, emulated): a thread kept to CPU 80 through `sched_setaffinity` runs there (its `sched_getcpu`), and reads back as CPU 80 alone. This needs a small test program, written with K258's measurements; listed here so that it is not forgotten.
