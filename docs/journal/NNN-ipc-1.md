# Channels: a call in one step, a wait for room, and no cycles

*Journal entry #NNN · K61, K64 and K66, the `ipc` lane's first three, in one branch (`ipc-1`), stacked on `memory-1`. Written on TheJat-WSL/ci.*

## Why

Three things about channels had been waiting since Era 13:

- **A request and its reply took two system calls**: a send, then a receive. Every service request on TheTaaJ is that pair. K61 makes it one.
- **A sender that found a full queue could only try again.** Each did it its own way: yield and retry, sleep a tick, give up after a while. The kernel knew the moment there was room, and told nobody. K64 lets a program wait for it.
- **Channels could leak.** End A in B's inbox and B in A's keep both alive once their owners close every handle, and nothing can ever free them. A program could make kernel memory nobody could give back. Only the one-step cycle (an end sent through its own channel) was refused. K66 refuses every cycle.

## What it is

### K61: `channel_call`

A new call, `CHANNEL_CALL` (52): send a request on a channel end, then wait for the next message at the same end, the reply. The handle needs SEND and RECEIVE. Nine words in memory say the rest: the request and its handles, as `channel_send` takes them; the reply's buffers, as `channel_receive` takes them; and a deadline. A send that fails waits for nothing; a reply that does not come by the deadline is `TimedOut`, and the request stays sent. For programs, `taaj::call`.

### K64: waiting for room

A new call, `OBJECT_WAIT_FOR` (51), is `object_wait_until` with a word per handle saying what to wait for: `wait::READY` (what `object_wait` always waited for) or `wait::WRITABLE`, a channel a send would not find full - there is room, or the peer has closed (and the send would fail at once). The channel's other end wakes the waiting senders when it takes a message, or closes. For programs, `taaj::object_wait_for` and `taaj::wait_writable`.

The user library's two writers use it:

- `write_to_stream` (pipes, a program's output to a file) waited by yielding 64 times and then sleeping a tick at a time. It now waits until there is room.
- `write_to_display` yielded until its second of patience ran out. It now waits for room until then.

### K66: no cycles

A send that would close a cycle is refused with `InvalidArgument`, as the one-step cycle always was. Before a channel end travels, the kernel follows what its channel holds: the ends in its inboxes, the channels those belong to, and what they hold. If the channel the end is being sent on is among them, the end would keep itself alive, and it does not go. Chains are allowed, as deep as anyone likes: `echoc`'s chain of 2000 nested channels still builds, and is still destroyed without recursion.

## How it works

The cycle search:

```rust
fn reaches(from: &Arc<Shared>, to: &Arc<Shared>) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = vec![Arc::clone(from)];
    while let Some(channel) = next.pop() {
        if Arc::ptr_eq(&channel, to) {
            return true;
        }
        if channel.carried.load(Ordering::Relaxed) == 0 || !seen.insert(Arc::as_ptr(&channel) as usize) {
            continue;
        }
        let state = channel.state.lock();
        for message in state.queued() { /* push the channel of each end it carries */ }
    }
    false
}
```

Each channel counts the ends waiting in its inboxes (`carried`), so the search passes a channel that holds none without locking it. A message with no channel ends in it, which is nearly every message, does no search at all.

The search and the send must be one step. Otherwise two sends could each search, each find no cycle, and close one between them: A's end into B while B's end goes into A. So a send that carries channel ends takes one lock, `NESTING`, for both. Lock order: the handle table, then `NESTING`, then a channel's state. The search locks the channels it visits one at a time, never two at once.

Waiting for room is a second pair of wait queues beside the readers', `writable[end]`. A receive wakes the queue of the end that sent to it. A closing end wakes the queue of its peer. `Waitable::Writable` is ready unless `can_send` says `QueueFull`.

`channel_call` is `send` and then a receive that can give up at a deadline. The receive without one is unchanged.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K66: how | A rule that stops cycles forming: a search at send time | A cycle collector: it must find, while channels keep changing, sets of channels that only hold each other. That is much more code, and it runs on its own schedule. A rule is checked where the cycle would form, and costs nothing unless a message carries channel ends |
| K66: which rule | Refuse only a send that closes a cycle | Refuse sending any end whose channel holds ends (one level only, no search): simpler, but it would forbid chains, which programs may use. `echoc` builds one |
| K66: the race | One lock for every send that carries channel ends | A lock per channel, taken in address order along the search: many locks for a rare case |
| K64: how to say "writable" | A new call with a word per handle | A bit in the handle: a handle's high half is its generation, all 32 bits of it. A blocking send: a program waiting for room on one channel and a message on another needs one wait for both |
| K61: the switch | Send, then wait, in the kernel | Switching straight to the server's waiting thread, on this CPU, and back: that is the scheduler's (`sched.rs`, the `sched` lane's). It is a new item, K?-handoff |

## Bugs met

- My first rule for K66 was the simpler one, no end may travel while its channel holds ends. Before testing it I saw that `echoc`'s chain of 2000 nested channels breaks that rule on its second link. A deep chain is legal and harmless, so I replaced the rule with the search.
- My first check of a three-channel cycle in `echoc` did not make a cycle: the three edges all pointed into channel 2. The kernel rightly let the send through. I fixed the test: 1 holds 2's end, 2 holds 3's, and then 3's must not take 1's.

## How I checked it

- **Host:** the kernel library's tests, one new (`queued` sees what waits at both ends): 267 pass.
- **`echoc`** (in `boot64-test`), new checks from ring 3:
  - a full channel is not writable, and is once a message is taken;
  - an unknown wait is `InvalidArgument`;
  - a cycle of two channels and one of three are refused, and a chain between them is let through;
  - `channel_call` to `echod` gets its reply.
- **The fuzzer** draws the two new calls with those that may wait.
- **`ipcbench`** (`ipcbench64-test`), three runs each of this branch and of the one below it (`memory-1`), to tell a change from noise. Medians of a round trip of 16 bytes:

  | | PC (KVM), 1 CPU | PC (KVM), 2 CPUs | AArch64 (emulated), 1 CPU | AArch64 (emulated), 2 CPUs |
  |---|---|---|---|---|
  | Two programs, two channels, before (three runs) | 2747, 2782, 2690 ns | 23436, 12709, 22370 ns | 54288 ns ... | 60992 ns ... |
  | The same, after | 3362, 2780, 2767 ns | 21616, 21569, 21893 ns | 55376 ns ... | 79376 ns ... |
  | One channel, a send and a receive (after) | 2930, 3228, 2927 ns | 21998, 21729, 22122 ns | 54912-69040 ns | 65200-73824 ns |
  | One channel, `channel_call` (after) | 3677, 2838, 2880 ns | 21413, 21660, 22169 ns | 55984-66464 ns | 62688-73856 ns |

  The first run after looked slower on one CPU (3362 ns, and the call 3677 ns). The two runs that followed did not: it was noise. So channels cost what they did, with the cycle check and the second wait queue. A call is as fast as a send and a receive: one system call fewer saves little next to two switches. On two CPUs most of the 21 us is waking a thread on the other CPU, which is what K?-handoff is for.
- **Boot tests by hand, all passed:** `boot64-test`, `aarch64-test`, `smp64-test`, `pipe64-test`, `handles64-test`, `kill64-test`, `fuzz64-test`, `aarch64-fuzz-test`, `ipcbench64-test` (three times).
- The full `make test64` is for the night.

## Not done

- **K?-handoff**, for the `sched` lane: `channel_call` switching straight to the server's waiting thread, on the caller's CPU, and back. This is what makes a call cheap on more than one CPU. Today the server is woken on whichever CPU idles.
- **`poll`'s POLLOUT** for a pipe's write end is still always ready (libc's `poll.rs`). With K64 it could be told the truth.
- **The other retry loops**: `wm`, `init`, `net`, `ipcbench`'s own sends still yield and retry. Each can move to `wait_writable`; some are the desktop lane's files.

## What I learned

A rule that stops a leak forming is far smaller than a collector that finds one afterwards. But it must forbid exactly the leak and no more. My first rule also forbade chains, and an older test showed it before any boot did.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot, `echoc`) | `[echoc] cycles of two and three channels refused; a chain let through` and `[echoc] a request and its reply in one call` |
| `with programs ipcbench all` | `ipcbench: round trip, two programs, one channel: send and receive median ... ns, ...; channel_call median ... ns, ...` - the two about the same |

Host checks: `cd kernel/kernel64 && cargo test --lib`.

Automated: `make test64`.
