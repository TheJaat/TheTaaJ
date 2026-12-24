# k251-port-1 (K251): reply-and-receive for a server that waits on a port

*Journal entry · TheJat-WSL, 2026-12-24 (M6). On main 0b4431645, TheKernel k251-port-1 on main's 8fb4aad. TheKernel: `abi/src/lib.rs` (`call::PORT_REPLY_RECEIVE` = 107, `PORT_REPLY_RECEIVE_REQUEST_WORDS`, `port_request`), `kernel64/src/ipc.rs` (`Binding.handle`, `Port::rearm`, `Port::arm_bound`, `Port::bound_ready`, `port_reply_receive`), `kernel64/src/portreply.rs` (new: its decisions, host-tested), `kernel64/src/syscall.rs`, `kernel64/scripts/ipcbench-test.sh`. TheTaaJ: `user/src/lib.rs` (`port_reply_receive`, `PortReceived`), `user/src/pool.rs` (`serve_answering`, `Next`), `user/src/bin/ipcbench.rs` (the pool both ways), `user/src/bin/fuzz.rs`. Begun by another TheJat-WSL developer on k212-images-2's stack; rebuilt here on main, which now holds k251-switch-1, and the call renumbered.*

## Why

`channel_reply_receive` (k251-1) answers and waits in one call, but waits on one channel. The real servers wait on a port over many channels (`taaj::pool`, `common/serve.rs`, registry, net, keyd, swapd): for each request a pool thread makes four calls - its answer (channel_send), the key armed again (port_bind), the wait (port_wait) and the request (channel_receive). k251-parts-1's "Not done" asked for a port form of reply-and-receive, a design of its own.

## Design

- **One call, four steps, each the call it stands for, by the same code:** the answer sent on `reply_end` (0: none) as channel_send; the key in KEY armed again if FLAGS has REARM, as port_bind of that key to the same end would; the wait on the port for one key, as port_wait with room for one; then that key's message taken, as a channel_receive with no wait would take it. Rights as each call would ask: SEND on the answer end, RECEIVE on the port (and SEND when re-arming, as port_bind), RECEIVE on the channel for the take. Every handle is looked up before anything moves, as in reply_receive.
- **The take only through the handle the key was bound with.** A port binding now records the handle number it was made through (`Binding.handle`, a number only, holding nothing). The take looks that number up in the caller's table at that moment and goes on only if it names the very end the binding names (pointer equality, the end kept alive meanwhile) with RECEIVE; otherwise the call returns the key alone (`port_request::KEY_ONLY`, the call returns 0) and the program receives itself, as after port_wait. A binding is not a capability: it lasts while the end is open anywhere, and a port can be handed to another process.
- **The arming is held to the same rule** (`Port::rearm`): the bound handle must still name that end in the caller's table with the right port_bind wanted (RECEIVE for READY, SEND for WRITABLE). Otherwise a process the port was handed to (with SEND), or one that has closed its handle while the end lives on elsewhere, could keep re-arming a key it could not bind, and so keep hearing of that end's messages. A key re-bound in between (another end, or another `what`) is not armed by the stale request (`arm_bound` checks the binding is still the same).
- **Nothing a wait hands out is lost to a bad request.** The request's 12 words are checked writable (waiting for pages, as port_wait checks its key buffer) before anything moves; the key and KEY_ONLY are written together right after the wait; TAKEN is written *before* the message is taken and set back to KEY_ONLY if the take fails, so a message never leaves its channel without the program being told. A take that fails for any reason (nothing there after all, a closed peer, a buffer too small, too little room for handles) leaves the message where it is - `receive_serving` takes nothing it cannot hand over.
- **An interruption during the take is kept.** A receive whose deadline is now asks the interruption test, which consumes THREAD_INTERRUPT. If the take ends Interrupted (another thread took the message meanwhile, and the thread was asked to stop), the call returns Interrupted and puts the key back armed as it was, so neither the interruption nor the key is lost.
- **The answer's wake-up is made at once** (`send_lending(.., false)`), not deferred to k251-switch-1's `wake_and_wait`: that switch hands the CPU over inside a wait on one channel's queue, and this wait is on the port. A port form of the direct switch is a later step (below).
- **Call 107, not 106.** 106 is THROTTLE_STATES on tstates-apply-1 (K157, M7, not merged); 105 is main's highest. `git grep` on every origin TheKernel branch: no other 107. `call::LAST` = PORT_REPLY_RECEIVE (abi's test wants the highest); when tstates-apply-1 merges, its `LAST = THROTTLE_STATES` line conflicts with this one and LAST stays 107.
- **User side.** `taaj::port_reply_receive` returns `PortReceived { key, message }`. Like `reply_receive` it reports whether the answer went (`sent`), and it waits again after a signal when there is no deadline, without repeating the answer and the arming. A kernel without the call gives UnknownCall with `sent` false: nothing was done. `taaj::pool::serve_answering(threads, port, size, work)` is `pool::serve` with each thread's answer and next wait in one call. `work` gets the key with its message (or None: it receives itself) and returns `Next { answer, rearm }`. Its buffers are on the heap, since a thread's stack may be small (MaK-WSL's bug 13). It falls back to plain calls on UnknownCall. If the kernel takes the STOP key's message, the thread puts it back for the next thread.
- **Not moved onto it, on purpose:**
  - **fs (`common/serve.rs`):**
    - it holds a group's answers until the group's commit reaches the disk, then sends them all, so an answer is never next to the following wait;
    - it takes every request already waiting with port_wait at deadline now, many keys at once;
    - it mixes in WRITABLE keys for streams.
  - **registry:**
    - it has one thread;
    - it takes up to 64 keys in one wait and re-binds them all in one place (`arm`);
    - it drains init's channel before each client's request.
  - For both, one key per call would undo batching that already spreads the cost of a wait. A gain would have to be measured, not assumed. The servers that could use it as they are, `taaj::pool::serve`'s users, should move only after the boot below gives numbers.

## What changed

- `kernel/abi/src/lib.rs`: `call::PORT_REPLY_RECEIVE` (107), `call::LAST`, `PORT_REPLY_RECEIVE_REQUEST_WORDS`, `port_request` (ANSWER, RECEIVE, DEADLINE, SENT, KEY, FLAGS; REARM, TAKEN, KEY_ONLY).
- `kernel/kernel64/src/ipc.rs`: `Binding.handle`; `Port::rearm`, `arm_bound`, `bound_ready`; `port_reply_receive`.
- `kernel/kernel64/src/portreply.rs` (new, in the host-tested library): `flags_known`, `take_through`, `rearm`, `after_take`.
- `kernel/kernel64/src/syscall.rs`: dispatch, and the call in `allocates`.
- `kernel/kernel64/scripts/ipcbench-test.sh`: the new line required, and a column in the summary.
- `user/src/lib.rs`, `user/src/pool.rs`: as above.
- `user/src/bin/ipcbench.rs`: `serve_pool(.., answering, work_ns)`, POOL's two extra bytes; `ipcbench all` step 6, the pool with no work answering by plain calls and by port_reply_receive, 1 and 4 threads, each reply checked as its request's and no client served by two threads at once.
- `user/src/bin/fuzz.rs`: the call among those that may wait (WAITING, now 21).

## Bugs

Found in review of the work left uncommitted on the earlier stack (none of it had run):

1. **Call number clash.** Evidence: the work used 106; `git grep` shows `THROTTLE_STATES: u64 = 106` on origin's tstates-apply-1, battery-trip-1, device-idle-init-1 and sysinfo-temp-1. Cause: chosen from main's highest (105) without looking at unmerged branches. Fix: 107, checked free on every origin TheKernel branch. Proof: the grep; abi's `last_is_the_highest_call_number` passes with LAST = 107.
2. **Re-arming without holding the end.** Evidence (by reading): `rearm` armed any key bound in the port, given the port's SEND. Cause: it relied on the binding alone. A process the port was handed to, or a binder that has closed its handle, could keep a key armed for an end it may not bind. Fix: the bound handle must still name that end, with port_bind's right, in the caller's table (`portreply::rearm`). Proof: host test `a_key_is_armed_again_only_by_a_holder_of_its_handle`, and its mutants.
3. **A key lost on a bad request page.** Evidence (by reading): the key was taken (disarmed) and then copied out with `?`; a request page the kernel could not write lost the key for good, and that channel was never served again. port_wait checks its buffer first for exactly this reason. Fix: `check_writable_waiting` over the request before anything moves. Proof: by reading. Left: a page the program unmaps from another thread during the call - its own doing, as with port_wait.
4. **A message taken but reported as not taken.** Evidence (by reading): TAKEN was written after the take with `?`; if that write failed, the message was already out of its channel and the call returned an error. Fix: TAKEN written before the take, KEY_ONLY written back if the take fails. Proof: by reading.
5. **An interruption swallowed.** Evidence (by reading `waits::before_waiting`): a receive whose deadline is now calls the interruption test when nothing is there, and that test consumes THREAD_INTERRUPT; the earlier code then returned "key only", and the request to stop was gone. Fix: Interrupted from the take returns Interrupted and re-arms the key (`after_take`, `arm_bound`). Proof: host test `a_take_that_fails_says_the_key_alone_but_an_interruption_is_kept`, and its mutant.
6. **`serve_answering` did not compile, and ended on a client's error.** Evidence: it called `stop_of` and `port_rearm`, which exist nowhere. Any refused answer (a client that had gone, giving `sent` false) also ended the pool thread. And UnknownCall was matched only with `sent: false`, while the kernel never writes the word for an unknown call, so the fallback could not run. Fix: rewritten. A refused answer goes on with the arming and the wait; a refusal after the answer retries with neither; the fallback matches UnknownCall in any form (and the library now reports `sent` false for it); `Next.rearm` carries the channel, so the fallback can call port_bind. Proof: `cargo check`, both machines; the boot runs it on every request of step 6.
7. **The obsolete merge.** The earlier branch merged k251-switch-1 locally on top of k212-images-2. Now that main holds k251-switch-1, it was rebuilt on main: only this work, no unmerged M6 branch under it. The earlier version also called `send_lending` and `receive_serving` with their pre-switch signatures. Both now take a deferral argument; the answer passes `false` (wake now) and the take passes `None`.

## Tests

- `cd kernel/abi && cargo test --release`: 100 passed (`last_is_the_highest_call_number` with 107).
- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu portreply`: 5 new tests, all pass. They cover:
  - FLAGS other than REARM refused;
  - a take only through the bound handle naming the same end, never through a reused number, and never through another number that names that end;
  - the arming: armed, refused (another end, or the table's own refusal kept), or gone without asking the table;
  - after a take: taken, interrupted, or the key alone for every other error.
- **Mutations of `portreply`: 8 of 8 caught.** Each mutant compiled and ran the tests (checked separately):
  - flags always known;
  - take through any number;
  - take through handle 0;
  - re-arm another end;
  - re-arm a closed end as refused;
  - the table's refusal replaced;
  - Interrupted as key only;
  - the length lost.
- `kernel64`: `cargo check --release` for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`: no warnings. Clippy: nothing in the new code (114 warnings elsewhere, all there before). This was checked in a scratch copy of the tree, with empty stand-ins for the programs the kernel embeds, so the worktree's `user/target` holds none.
- `user/`: `cargo check --release` (lib, ipcbench, fuzz) for x86-64 and `aarch64-unknown-none`: no warnings. Clippy: nothing new.
- `sh -n ipcbench-test.sh`: OK. The new summary `sed` was tried on a sample line.
- Not host-tested: `serve_answering`'s loop. The user crate has no host tests, so the boot is its test.
- **Fuzzing:** the call's input is the 12-word request, from a program. `fuzz` now draws the call, one time in 4096 like the other calls that wait.
- **Not booted.**

## Not done

- **The numbers.** The boot below gives the pool's requests/s answering by plain calls and by port_reply_receive. No speed-up is claimed before then.
- **The direct switch for it.** The answer's wake-up could be handed to a port form of `wake_and_wait`; that needs the port's queue to take part in k251-switch-1's switch.
- **Production servers.** See the Design: fs and registry do not fit as they are, and `pool::serve`'s users move only after the numbers.
- **More than one key per call.** That is the form a server like fs would want, and is not designed.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Every right checked as the plain calls would; a binding never used without the caller holding its handle to that end; host tests and mutants on those decisions |
| Fast | Four kernel entries become one per request in a pool; how much that is worth is measured by the boot, not claimed |
| Reliable | No key or message lost to a bad request page or an interruption; a pool thread survives a client that has gone; it falls back to plain calls on an older kernel |
| Old tools | port_wait, port_bind and `pool::serve` are unchanged; `ipcbench all`'s earlier lines are unchanged |
| Portable | The same code on both machines |

## Testing note

**Not booted.** For MaK-WSL:

1. `make ipcbench64-test` (the PC on 1 and 2 CPUs, AArch64 on 1 and 2): passes, and every log has `ipcbench: 4 clients, no work: a pool answering by plain calls, 1 thread N requests/s, 4 threads N requests/s; by port_reply_receive, 1 thread N requests/s, 4 threads N requests/s; every reply its own request's, no client served by two threads at once: yes`. The last column of `build/ipcbench64.log.summary` gives those four numbers per machine: that is the measurement this branch is for.
2. `make ipcparts64-test` and `make fuzz64-test` pass as before (fuzz draws the new call).
3. `make test64` as usual: no server uses the call yet, so nothing else should change.

Start: `make run64`.

| Type | You should see |
|---|---|
| `with programs ipcbench all` | the earlier lines, then step 6's line above ending `: yes` |

Automated: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu portreply`; `make ipcbench64-test`.
