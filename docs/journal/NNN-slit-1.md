# The distances between NUMA nodes: ACPI's SLIT (slit-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18. On `mak-1221` (5b54d12ce, TheKernel bad8b4c). TheKernel c934683.*

## Why

K256 asks for "memory and threads near each other on machines with several sockets (ACPI's SRAT and SLIT)". sched-10 read the SRAT: each CPU's node is told to the scheduler, and a woken thread prefers an idle CPU on the node where it last ran (`Scheduler::offer`'s `near`). When none of that node's CPUs idles, the search went on in plain CPU order - on a machine of four or more sockets, a thread could go to the socket farthest from its memory while one next door idled. The SLIT (ACPI 6.5 section 5.2.17) says how far each node is from each other one; it was never read.

## What changed

TheKernel:
- `topology::Slit` (host-tested, no hardware touched): `parse` takes the table's bytes, header included, and refuses - returns None, so the table is not used - a short table, another signature, a length field past the buffer, a bad checksum, a count of 0 or above 1024 (N squared bytes: a corrupt count must not ask for gigabytes), a length other than 44 + N * N, a diagonal other than 10, and any other distance of 10 or less (0-9 are reserved; Linux's `slit_valid` refuses the same). A half-right table would send threads far from their memory, so none is better. `distance(from, to)`, `localities()`, and `nearest_first(from, nodes)`: the other nodes of the SRAT's list, nearest first, ties in the list's order, leaving out `from`, the unreachable ones (255) and any the SLIT does not name.
- Mapping of nodes: a SLIT row is a proximity domain (the specification: "System Locality" i is SRAT's proximity domain i), and `smp::numa` already gives the scheduler the domain number itself as the node. So the node's row is its number; written at `Slit`.
- `Srat::domain_list` (the domains, each once, sorted); `domains()` now counts it.
- `arch/x86_64/smp.rs`: `numa` ends with `distances`, which finds the SLIT the way the SRAT is found (`Acpi::find`), only with three nodes or more, and gives the scheduler each node's list (`threads::set_nearer`). One line when it is used: `[smp] NUMA: SLIT of NxN distances used; a woken thread tries the nearest other nodes first`; one when it is refused.
- `sched.rs`: `nearer`, a 16 x 16 table of `AtomicU8` (each node's nearer nodes, `NO_NODE` after the last), and `ladders`, whether any list is set. `set_nearer(node, list)` keeps a list only of two nodes or more (with one other node, "the rest" already reaches it in the same order), drops nodes from 16 up, and writes rank by rank over a row that is all `NO_NODE`, so that a wake-up meanwhile sees a shorter list, never a wrong one. In `offer`, `rest()` - the CPUs of the thread's node, then all - became: the CPUs of the thread's node, then those of each node of its list in turn, then all. No lock and no allocation on the wake path: atomic loads of the table, one per rank.

Cost: without a SLIT (or with two nodes, or one) `ladder` is None, the list of nodes is `near` alone, and the search is the same CPUs in the same order as before - one extra empty `map_while` step per pass. With a SLIT, one scan of the CPUs per node of the list, only when no CPU of the thread's own node idles and only on a machine with three nodes or more.

## Bugs

None found.

## Tests

`cargo test --lib` (host): 694 passed, 3 ignored (690 before; four new):
- `topology::a_good_slit_gives_its_distances`: the 4-node ring (10/20/30/20), its distances, a node past the table; N = 1 (`[10]`), whose nearest-first list is empty; a table in a longer buffer read to its own length.
- `topology::a_bad_slit_is_refused`: bad checksum; 15 or 17 distance bytes for N = 4; a length field past the buffer; N = 2^32; N = 0; diagonals 11 and 20; an off-diagonal 9 and 10; short; another signature.
- `topology::on_a_ring_the_nearest_nodes_come_first`: from node 0 `[1, 3, 2]`, from 1 `[0, 2, 3]`, from 2 `[1, 3, 0]`; a node the SLIT does not name left out; an unreachable node left out.
- `sched::a_woken_thread_tries_the_nearest_node_next`: four CPUs on nodes 0, 2, 0, 1; the woken thread's node (0) all busy, CPUs 1 (node 2, across) and 3 (node 1, next door) idle. With the ring's lists CPU 3 is poked; without them CPU 1, today's order. Two nodes: `set_nearer` keeps nothing (`ladders` stays false); a node of 16 or more, nodes of 16 or more in a list, and a list longer than 15 are cut.
- Proved by mutation: with `ladder` forced to None in `offer`, the sched test fails (CPU 1 poked, not CPU 3).

`cargo check --release` for x86_64 and `aarch64-unknown-none-softfloat`: no errors, no warnings. No boot (no QEMU in this step).

## What is still missing

- A boot with a SLIT: QEMU writes one with `-numa dist,src=..,dst=..,val=..`; a test with four nodes in a ring (`-numa node` four times and the distances) would show the line and could check a placement. Not added in this step (no QEMU runs here).
- AArch64 does not read the SRAT yet (only x86_64's `smp::numa`), so not the SLIT either; the parser and the scheduler's part are shared and ready.
- Memory placement: the frame allocator does not yet give a thread frames from its node; the distances would serve it too (the nearest node's memory when the own node's is used up).
- Load balancing between nodes (a busy node's queued threads moved to the nearest idle node) does not look at distances; only wake-ups do.

## The goals

On a machine of several sockets, a woken thread that cannot run on its own node runs on the nearest one, where reaching its memory costs least - with nothing changed for the one- and two-node machines that most people have, and no lock or allocation added to the wake-up.

## Testing note

Host tests only: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` runs the four new tests. On a boot with a SLIT of three nodes or more, the log shows `[smp] NUMA: SLIT of NxN distances used`; with none (QEMU's default, and every machine of one or two nodes) nothing new is logged and the scheduler behaves as before.
