# An idle CPU takes equal work from the nearest node (slit-balance-1)

*Journal entry #1056 · MaK-WSL/sched, 2026-12-18. On `slit-1` (b76126f73, TheKernel c934683). TheKernel 39ce7c8.*

## Why

slit-1 gave the scheduler each node's other nodes nearest first (ACPI's SLIT), and a woken thread now tries those nodes' idle CPUs before the rest. Its "What is still missing" named the other half: a CPU that takes work from other CPUs' queues - `Scheduler::choose`, the only place one CPU takes a queued thread from another's queue, run by `pick_next` on every switch and when going idle - took the lowest key and, among equal keys, the lowest-numbered CPU's queue. On a machine of four sockets that can take a thread from across the machine while equal work waits next door.

## What changed

TheKernel, `sched.rs`:
- `Scheduler::closer(cpu, a, b)`: whether CPU `a`'s node is nearer CPU `cpu`'s than CPU `b`'s is - `cpu`'s own node first (rank 0), then the nodes of its `nearer` list in turn (rank 1, 2, ...), then every other node, all as far. False when `ladders` is false (no SLIT, or one or two nodes) and for a node past the table (`MAX_NODES`).
- `choose`: the search for the best other queue keeps a queue of equal key only if it is `closer`; the check after looking into one (`beaten`) counts an equal key on a nearer node as beating it, so that both parts agree - otherwise the farther queue, picked again each round, would be beaten each time until the round limit. Only a tie asks `closer`: the common path (different keys) has one comparison more and no load more; without `ladders` a tie costs one atomic load and goes by CPU order exactly as before.
- Which keys can tie: a fair thread's key is its virtual deadline, which threads share often (new threads start at the same reference virtual time); the real-time and background levels number their threads from one counter (`joined`), so their keys never tie and their order is untouched. A lower key always wins, whatever the distance: distance only breaks ties.
- Locks unchanged: the same `lock_second` order and tries; `closer` reads atomics only.
- `queue_at` (host tests only): a fair thread of a given virtual run time straight into a chosen CPU's queue.

## Bugs

None found.

## Tests

`cargo test --lib` (host): 695 passed, 3 ignored (694 before; one new):
- `sched::an_idle_cpu_takes_equal_work_from_the_nearest_node`: slit-1's ring of four nodes; CPU 0 (node 0) idle, CPU 1 on node 2 (across), CPU 2 on node 1 (next door); fair threads of equal keys queued on CPUs 1 and 2. With the SLIT's lists CPU 0 takes CPU 2's (next door); without them CPU 1's, today's CPU order; with the far thread's key one lower it wins with or without the SLIT. Then the own node first: CPU 3 on node 0 too, equal work on CPUs 2 (node 1, the list's first) and 3 - CPU 3's is taken. `check_consistent` after each.
- Proved by mutation: `closer` forced to false - the test fails ("with a SLIT: the equal work on the nearer node", 1 not 2). Also the tie-break dropped from the search alone (kept in `beaten`): fails too (nothing taken - the round limit), which is why both parts use it.

`cargo check --release` for x86_64 and `aarch64-unknown-none-softfloat`: no errors, no warnings. No boot (no QEMU in this step).

## What is still missing

- A boot with a SLIT of four nodes (QEMU's `-numa dist`), as slit-1 notes; the placement checks would cover both wake-ups and taking.
- Ties only: a queue on a near node whose key is a little later still loses to an earlier one far away. Weighing distance against waiting time (as Linux's NUMA balancing does with its imbalance thresholds) is a policy change, not made here.
- AArch64 reads no SRAT or SLIT yet, so `ladders` stays false there.

## The goals

On a machine of several sockets, a CPU looking for work takes, of equally due threads, the one whose memory is nearest - with nothing changed for one- and two-node machines, no lock added and nothing more done on the common path.

## Testing note

Host tests only: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched::an_idle_cpu_takes_equal` runs the new test. Nothing new is logged; behaviour changes only with a SLIT of three nodes or more (slit-1's `[smp] NUMA: SLIT of NxN distances used` line).
