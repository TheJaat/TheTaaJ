# The escape fuzzer on the newest calls (escape-newest-1: K248)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-17 to 18 (the night list's item 17). On `full-1218` (939df9ff0, TheKernel c7a82d2). Told to TheJat-WSL first (mailbox 364), as K248's row asks. No kernel change.*

## Why

`escape` (escape-1, entry 387) starts sandboxed children with three handles of reduced rights and tries every way past them. Two gaps had opened since:

1. **Its random rounds never drew a call past 79.** They draw call numbers below `NUMBERS`, which was 80 from escape-1 on, while calls went on being added: IDLE_STATES (80) to CHANNEL_CALL_REPLY (97) were never made at random. This is the gap `fuzz` had until call-reply-1 (mail 250).
2. **No targeted probe for the newest calls that grant authority.** Hibernation (76, 77), suspend (78), the kernel's dump (73), a CPU taken offline (90), the idle and speed tables (80, 81), the memory manager and its list and stop (92-94), the late image marked and mapped (83, 84, shlib-8), a program prepared or execed (85, 86, j57-5), groups (87) and affinity (88) were reached only by random arguments, if at all.

## What changed (`user/src/bin/escape.rs`)

- **`NUMBERS` is 104**, with the check `fuzz` has: it must stay past `abi::call::LAST` + 4, so a call added later is drawn at once, and numbers past the last are drawn too (the kernel must refuse them).
- **`NOT_RANDOM_NEWEST`**: six of the calls past 80 are not drawn at random, each for a reason given in the code.
  - Three make a handle with arguments a draw often gives: PROCESS_IMAGE with a small index (its own image), SCHED_GROUP_CREATE with 0 (a group beside its own), PROCESS_PREPARE with three 0s (a ticket for itself). The sweep after each round would call them escapes.
  - Two may wait for ever: PROCESS_WAIT_EVENTS and CHANNEL_CALL_REPLY, as `fuzz` lists them.
  - PROCESS_EXEC would end the child if it ever worked.
  - Each of the six is tried on purpose instead.
- **`newest()`, each round**, with no handle, its own handed handles, its channel and a made-up handle. Each must be refused:
  - a hibernation snapshot, and a restore from its memory;
  - suspend;
  - the kernel's dump;
  - a CPU's state read, and a CPU taken offline;
  - the idle and speed tables set;
  - a memory manager made, its list read, a program stopped;
  - its memory marked as a linked image, and mapped as a late one;
  - a program prepared in its name, with a whole exec request;
  - an exec of what is not a Prepared.

  Also refused:
  - a group made inside what is not a group;
  - memory composed of, or read from, a process or a channel;
  - its read-only memory written through MEMORY_WRITE;
  - a held-to-wait process's CPUs set (needs KILL);
  - other programs' threads' CPUs set.

  And its own image (PROCESS_IMAGE, READ and TRANSFER only), and an object composed from it, are asked for WRITE every way: copied with more rights, mapped writable, written. Each must be refused. The composed one is made before the image is closed.
- The doc comment lists the new kind of probe.

None of the refusals logs before it checks its handle (read in `ipc.rs` and `power.rs` for each), so the probes do not fill the log the test reads. The calls newly drawn at random that can write to a pointer argument (SCHED_AFFINITY's get, MEMORY_READ) do what RANDOM (39) and PROGRAM_HEADERS (40) already did: a write into the child's own memory, never past it.

## Merged with main (TheJat-WSL, 2027-01-01)

The branch waited about 2233 commits. Its change was not on main in another form: main's `escape` still drew call numbers below 80 and had no `newest()`. `git merge origin/main`:
- **TheKernel:** the branch's c7a82d2 is an ancestor of main's dfa23ac, so the kernel is main's; no kernel change.
- **Conflicts:** docs/who-does-what.md (both sides' rows kept) and K248's row in docs/items/era-18.md (main's row, as rows-fix-3 leaves it, with this branch's note). escape.rs merged by itself with main's K280 console probes.
- **The calls main added meanwhile (98 to 117).** `call::LAST` is TIME_PAGE (117), so the assert refused NUMBERS 104: it is 124 now, as `fuzz`'s. `NOT_RANDOM_SINCE` leaves nine of them out of the random rounds: the six that may wait for ever (OBJECT_WAIT_UNLESS, CHANNEL_REPLY_RECEIVE, SIGNAL_TAKE, PORT_REPLY_RECEIVE, CHANNEL_CALL_REGS, CHANNEL_REPLY_RECEIVE_REGS: the 98-117 entries of `fuzz`'s WAITING); SIGNAL_QUEUE, which may signal the child itself (signal::SELF); JOB_TERMINAL, whose CHECK on SELF may stop it with SIGTTOU; TIME_PAGE, which makes a handle the sweep would call an escape. The rest are drawn.
- **New probes in `newest()`**, each where the kernel must refuse: THROTTLE_STATES and CPU_POWER (read and the idle limit) with every candidate handle; MEMORY_ATTACH; SCHED_GROUP_WEIGHT set and JOB_TERMINAL's SET and SIGNAL (count only) on the candidates and on its own startup group, and JOB_TERMINAL's APART on that group; SIGNAL_QUEUE to the process it holds to wait for, with three codes; the time page never writable (`never_writable`). None of these calls logs before its handle is checked (the handlers in ipc.rs, timepage.rs).
- **Reviewed** by an independent reviewer on the merge: nothing blocking. It found stale numbers in K248's note (fixed) and one thing outside this branch: TheKernel's `memory_attach` takes plain memory held with WRITE through `pager_side` and does not ask for `rights::PAGER` as `pager_of` does, so a program holding a file's shared object with WRITE could attach itself as pager after the file service's pager died, and the restarted service would be refused. Told to the coordinator, for a kernel item; not changed here (kernel code, no kernel change on this branch).

## Bugs

Found in review, before any test:

1. **The composed object was made from a closed handle.** The first version passed its image to `never_writable`, which closes it, and composed from it afterwards: the compose always failed, and was never tested. *Fix:* composed first. *Proof:* the order in the code, and a composed object's probes in the boot.
2. **PROCESS_PREPARE's request was six words where the kernel reads `EXEC_REQUEST_WORDS`.** It happened to equal six, but by name it was an accident. *Fix:* the array is `[0; abi::EXEC_REQUEST_WORDS]`, its ticket word at `SPAWN_REQUEST_WORDS`.

## Testing note

`escape64-test` and `aarch64-escape-test` must still say `escape: done - 20 sandboxed programs, N probes, 0 escapes, 0 odd`, now with more probes per round. An escape on one of the new probes is said as `escape: ESCAPE seed S: <what> - call N(...) gave V`: the name says which call. A child stopped at 10 s after this change would mean a call past 80 drawn at random that waits. Add it to `NOT_RANDOM_NEWEST`, with its reason.

Boots, on this machine under the test lock, at 559b7230 on TheKernel c7a82d2:
- `escape64-test` passed in 86 s and `aarch64-escape-test` in 98 s. Both said `escape: done - 20 sandboxed programs, 847693 probes, 0 escapes, 0 odd`. The same count on both: the seed fixes every draw.
- `fuzz64-test` passed in 17 s, as a control: fuzz.rs is not changed.

After the merge with main (2027-01-01, TheKernel dfa23ac, one QEMU at a time):
- `escape64-test` passed: `escape: done - 20 sandboxed programs, 882468 probes, 0 escapes, 0 odd`.
- `aarch64-escape-test` passed: `escape: done - 20 sandboxed programs, 882484 probes, 0 escapes, 0 odd`.
- `fuzz64-test` passed (98 made all their calls, 2 killed for breaking a rule, 0 stopped), as a control.
- `boot64-test` passed.
