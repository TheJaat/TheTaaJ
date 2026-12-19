# The free-core check at a slice's end made linear (smt-spread-2)

*Journal entry #1023 · MaK-WSL/sched, 2026-12-18 (K256, smt-spread-1's open point). On `smt-spread-1` (TheTaaJ da0c5786c, TheKernel 187d4ed).*

## Why

smt-spread-1 lets a thread whose hyper-thread sibling is busy move to a whole free core. Its check, `spread_wanted`, runs at the end of a slice when nobody is waiting and the machine has hyper-threads. It looked at each free CPU's core across every CPU: up to (free CPUs) x (CPUs) atomic loads, about 16,000 at 128 CPUs, at every such slice's end on every busy CPU. smt-spread-1's journal left it open: "if scale-2's 128-CPU runs show it, a per-core count would make it linear". It is cheap to fix now, before any machine pays for it.

## What changed (TheKernel, `kernel64/src/sched.rs`)

- **A leader per CPU:** each CPU keeps its core's lowest-numbered CPU (`Cpu::leader`, `usize::MAX` for itself until told). Core numbers are anything the firmware gives, and unset ones are a CPU's own mirror, so they can't index an array; a leader is a CPU number, so a `CpuSet` can stand for a set of cores.
- **Kept by `set_core`:** the core the CPU left and the core it joined are each given their leader again (`lead`), over every CPU there may be (MAX_CPUS): a CPU can be told its core before it is added, and a CPU never told one shares its core with nobody. This runs once per CPU at its start, not on any hot path.
- **`spread_wanted`, two passes:** first every CPU that isn't free (idling and unclaimed) marks its core's leader busy, noting whether this CPU's own core has a busy sibling; then the first CPU that is allowed, online and free, on an unmarked core other than this one's, answers yes. 2 x CPUs loads instead of (free CPUs) x CPUs.
- **The same answers:** smt-spread-1's check stays as `spread_wanted_by_cores`, for the tests only, and the new test holds the two equal.

## Bugs

None found. The second reading checked:
- a CPU moved from one core to another (set_core twice) leaves no stale leader on either core: both are led again, and the test moves some;
- a CPU never told its core is its own leader and appears in no other core's set, as its mirror core matches no other;
- `count` is capped at MAX_CPUS before indexing, as the CpuSet holds MAX_CPUS bits;
- the passes read the same atomics as before, at slightly different moments - no worse than the old check, which also read them one by one; the move is checked again under the CPU's lock (`pick_next_as`), as smt-spread-1 made it.

## Tests

- New host test `the_linear_free_core_check_answers_as_the_quadratic_one`: 64 CPUs in 32 cores with numbers that aren't CPU numbers, cores told in a random order, some CPUs never told, some moved; every CPU's leader checked against the lowest CPU of its core; then 4000 random states (idling, claimed, offline, affinity, saving, the asking CPU) with both checks giving the same answer, and each answer met often (between 200 and 3800 yeses).
- Mutations: busy cores never marked - the comparison fails; `set_core` not leading again the core a CPU left - the leader check fails ("CPU 11's leader").
- smt-spread-1's two tests pass unchanged. 664 kernel host tests pass; `cargo check` is clean for x86_64, AArch64 and LoongArch (softfloat).

## What is still missing

- A measurement of the check's cost at 128 CPUs with hyper-threads (`-smp 128,threads=2`, scale-2's run) - before and after - to put a number to it.
- The leaders could also serve `core_idles` and `offer`'s first pass, which still compare core numbers across the CPUs (one CPU's core at a time, so linear already per candidate).

## The goals

- **Speed:** the slice's-end check no longer grows with the square of the CPUs.
- **The microkernel:** no new call, nothing new for programs; one more word per CPU.
- **Robustness:** the old check kept as the reference the new one is held to, on thousands of random states.

## Testing note

The boots: smp64-test and schedbench64-test (and kernel64-test, boot64-test with the rest of the scheduler group). QEMU's default topology has one thread per core, so no number should change; scale-2's `SCHEDBENCH_CPUS="16 64 128"` run with threads=2 would show the cost. Merge after smt-spread-1, with the scheduler group: it changes only `set_core`, `spread_wanted`, the `Cpu` struct and adds `lead`/`leader_of`.
