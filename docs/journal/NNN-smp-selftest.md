# The smp self-test says which CPU was missing, and whether it was stuck or late (smp-selftest)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04.*

## Bugs

### 1. "threads did not run on every CPU", twice in a day, with nothing to tell why

#### Evidence

The kernel's smp self-test spawns one spinner for each CPU, none of which ever yields. It then checks that every CPU has run one within 200 ticks (2 s). It panicked twice on 2026-12-04, both times in AArch64 boots under TCG during a full `make test64`:

```
assertion `left == right` failed: threads did not run on every CPU
  left: {0, 1, 2}
 right: {0, 1, 2, 3}
```

The first was `aarch64-uefi-test`, 4 CPUs, in `sched-yield`'s test64 at 07:01. The second was `aarch64-test`'s `smp8` boot, 8 CPUs, CPU 4 missing, in a local merge of all the queued branches at 09:39. In neither was the host quiet: the 15-minute load was 7.7 and 8.2, and other parts of the same runs show the host stalling (`CPU 0 had no tick for 3880 ms`, a second boot not finished in its time). The night logs of 2026-12-03 and earlier hold no such panic.

#### What was measured

The same 8-CPU AArch64 boot (`QEMU_ARGS="-smp 8"`, the image of the merge that failed), in a loop under the test lock:

| Boots | At once | Beside them | Every CPU ran a spinner |
|---|---|---|---|
| 32 | 4 | nothing | 32 |
| 32 | 8 | nothing | 32 |
| 32 | 8 | 16 busy loops at nice 19 | 32 |

96 of 96. A busy CPU alone does not bring it about. What both failures had was a host that stalled. Whether CPU 4 was stuck, a scheduler fault, or its QEMU thread was not run by the host for 2 s, the panic did not say. It printed only the set of CPUs seen.

#### Fix (`kernel/kernel64/src/selftest/system.rs`, `threads::describe_cpu`)

When a CPU is missing after 2 s, the test says what each missing CPU is doing: the thread it runs (by name, and whether that is its idle thread), its timer interrupts, how often it has stopped its ticks to idle (K72), and whether it has been asked to choose again. Then it waits on, up to 10 s:

- every CPU comes: "every CPU ran a spinner after N ticks: late, not stuck", and it passes;
- one never comes: each is described again, and it panics ("in 10 s"). A scheduler that strands a CPU still fails. The next one will say what that CPU was doing, and whether it was ticking.

The test still waits no longer than it did when every CPU comes in 2 s, which is every boot measured.

#### Proof

- The new path, forced (the 2 s wait set to 0 ticks, in a build made for this and not committed), on an 8-CPU AArch64 boot: each missing CPU described, at once and at the end, "every CPU ran a spinner after 1 ticks: late, not stuck", then the usual `threads ran on all 8 CPUs at once`.
- `make test64` on the branch: see the testing note.

## Testing note

- `smp64-test` and `aarch64-test` (smp4, smp8): the smp self-test's line must say `threads ran on all N CPUs at once`. A line `[selftest] smp: ... late, not stuck` before it means a CPU came after 2 s: look at the host's load at that time.
