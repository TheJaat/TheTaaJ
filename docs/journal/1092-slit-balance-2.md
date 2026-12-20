# A node's rank in another's list is one load (slit-balance-2)

*Journal entry #1092 · MaK-WSL/sched, 2026-12-19. On `slit-balance-1` (08fbc3d3e, TheKernel 39ce7c8). TheKernel ed28863.*

## Why

An independent review of slit-balance-1: "Each tie with a SLIT costs about 2x16 atomic loads, because `rank` rescans the `nearer` row every call, and it is called once per tied queue in both the search and `beaten`. On a large machine with many ties that is a few thousand loads per switch. The fix would be a node-by-node rank table built in `set_nearer`."

`closer` ranked a CPU's node by walking its own node's `nearer` list until it found it - up to `MAX_NODES` (16) loads for each of the two CPUs compared, and `choose` asks it for every tied queue twice (the search, then `beaten` against every other worth-looking queue). The lists only change at boot, so the answer can be worked out once.

## What changed

TheKernel, `sched.rs`:
- `ranks: [[AtomicU8; MAX_NODES]; MAX_NODES]`, beside `nearer`: `ranks[from][node]` is 1 + `node`'s place in `from`'s list (1 the nearest), `UNRANKED` (= `MAX_NODES`, 16) for a node not in it - the same numbers the scan gave. All `UNRANKED` at start.
- `set_nearer` fills it with the list: the ranks are worked out first in a local array (a node listed twice keeps its first place, as the scan found it), then stored in the list's order, then `UNRANKED` for the unlisted nodes (only a second call for the same node has any to undo). A steal during boot therefore sees the ranks of a prefix of the list and the rest unranked - what scanning a shorter list gave; the same publication as `nearer`'s rows (SeqCst stores, `ladders` set last). Bounds unchanged: nothing for a node from `MAX_NODES` up or a list shorter than two; nodes from `MAX_NODES` up left out of a list; at most `MAX_NODES - 1` kept.
- `Scheduler::rank(from, node)`: 0 for `from` itself, else one load of `ranks[from][node]`, `MAX_NODES` for a node past the table (`get` - no index panic for `usize::MAX`). `closer` uses it; its `ladders` and `from >= MAX_NODES` checks are unchanged. A `closer` with a SLIT now costs at most 6 loads (`ladders`, the CPU's node, and for each of the two CPUs compared its node and its rank) instead of up to 36.
- Memory 256 bytes more (16x16 bytes).

The review's second point, harmless: a SRAT proximity domain with memory but no CPUs counted toward slit-1's "three nodes or more" and took a place in the lists. A woken thread searching such a node found no CPU there and went on, so the order of CPUs was right - but two CPU nodes and one memory node turned the lists on for nothing. Fixed, as it is a one-line change at the call: `smp::distances` now uses `Srat::cpu_domain_list()` (new in `topology.rs`: the domains of the processor entries only, sorted, each once) instead of `domain_list()`. The NUMA log line still counts every domain (`srat.domains()`), which is what the firmware describes.

## Bugs

None found. (The first version of the new test expected node 1's rank of node 2 as if read from node 0's row - the test's own arithmetic, corrected before the commit; the code was right.)

## Tests

`cargo test --lib --target x86_64-unknown-linux-gnu` (host): 696 passed, 3 ignored (695 before; one new, one extended):
- `sched::the_rank_table_ranks_as_the_scan_of_the_list_did`: slit-balance-1's scan kept in the test (`scanned`) and compared with `rank` for every `from` below 16 and every node 0..18 plus `usize::MAX`, on lists made as `Slit::nearest_first` makes them (by distance, ties in node order, 255 left out) from: no SLIT; two nodes (no list kept, `ladders` false); slit-1's ring of four; an asymmetric 5x5 matrix (node 0 ranks node 1 first, node 1 ranks node 0 last - checked explicitly); ties; an unreachable node; twenty nodes from a fixed pseudo-random sequence (lists longer than the table, nodes past it); a list that keeps one node (`[MAX_NODES + 3, 2]`); a node listed twice; a node told twice, the second list shorter.
- Proved by mutation, each failing the test: duplicates ranked by their last place ("a node twice"); the unlisted nodes not reset ("a node told twice"); every rank one too high ("a ring").
- `topology::a_srat_gives_each_cpu_and_range_its_node`: `cpu_domain_list` gives 0, 1, 2; with a memory range on domain 7 added, `domain_list` has 7 and `cpu_domain_list` does not.
- slit-1's and slit-balance-1's scheduler tests pass unchanged (`a_woken_thread_tries_the_nearest_node_next`, `an_idle_cpu_takes_equal_work_from_the_nearest_node`).

`cargo check --release` for x86_64-unknown-none and `aarch64-unknown-none-softfloat`: no errors, no warnings. No boot (no QEMU in this step).

## What is still missing

- slit-balance-1's list stands: a boot with a SLIT of four nodes (QEMU's `-numa dist`); distance weighed against waiting time, not only ties; AArch64 reads no SRAT or SLIT yet.
- `nearer` is still scanned by the wake path (`wake`'s ladder of nodes), but in order and once per wake-up, which is what a list is for; no table is needed there.

## The goals

The NUMA tie-break costs a handful of loads whatever the machine's size, so a big machine's idle CPUs pay nothing noticeable for taking work from the nearest node - the same choices as before, no lock, nothing on the common path.

## Testing note

Host tests only: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu the_rank_table` runs the new test. Nothing new is logged. A machine with two CPU nodes and a memory-only node no longer logs slit-1's `[smp] NUMA: SLIT of NxN distances used` line (no lists to keep).
