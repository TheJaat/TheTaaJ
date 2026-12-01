# Ports, and services with several threads

*Journal entry #NNN · K?-port and K73, in one branch (`ipc-2`), stacked on `memory-6`. Written on TheJat-WSL/ci. Both are Era 13's.*

## Why

- **One wait for many channels.** `object_wait` joins the wait queue of every handle it is given, and checks each when it wakes: its cost grows with them, and it takes at most 256 (`WAIT_HANDLES_MAX`). The file service waits on every open file's channel, so 256 was also a limit on files open at once, for all programs together (200, after its two roots and its streams). Entry 115 named a port as the way past it.
- **One request at a time.** Every service on TheTaaJ serves its clients in turn, so the slowest request keeps the rest waiting, even with CPUs idle.

## What it is

### K?-port: ports

Three calls:

- **`PORT_CREATE` (56)** makes a port.
- **`PORT_BIND` (57)** binds a channel end to a port under a key: tell me when it has a message (`wait::READY`) or room to send (`wait::WRITABLE`). `port::UNBIND` forgets a key.
- **`PORT_WAIT` (58)** waits until a bound key is ready, and returns the ready keys.

What a wait costs grows with the keys that are ready, not with those bound. A port holds up to 4096 keys.

A key handed out **sleeps until it is bound again** (one-shot, as Linux's EPOLLONESHOT). This is what lets several threads wait on one port: a client's channel goes to one of them, and to no other until that one binds it again. A program with one thread binds a channel again once it has taken what it wanted.

`object_wait` takes a port too, ready while a key waits in it. For programs: `taaj::port_create`, `port_bind`, `port_unbind`, `port_wait`.

**The file service waits on a port.** Each channel it serves is bound under a key that says what it is: the root's two channels, each stream, each open file and directory, and room on an input stream. Each is bound again once served. So:

- **files open at once go from 200 to 768**: the service's handle table is the limit now;
- **an input stream** whose reader's channel was full is told when there is room (`WRITABLE`), where it was tried again every tick.

### K73: services with several threads

`taaj::pool::serve(threads, port, work)` starts threads that each wait on one port and call `work` with the key they are handed. With one-shot keys, a client's requests are served one at a time and in order, while other clients' are served by the other threads, on other CPUs. `Pool::stop` ends them: a stop key the threads hand on to each other as each ends.

`ipcbench` measures it: four clients, each request 50 us of work, against a server of one thread and then of four. It also checks that every reply was to its own request and that no client was ever served by two threads at once.

## How it works

The port, in the kernel (`ipc.rs`):

- Each channel keeps a list of notes, one per binding: which port, which end, what, which key. A channel that becomes ready (a message sent, a message taken, an end closed) wakes its own waiters as before, then tells the ports its notes name. A channel with no notes pays one check of an empty list.
- A port keeps its bindings by key, and a queue of keys told ready, each queued at most once. `PORT_WAIT` takes keys from the queue. Each is checked against its channel first: a key whose message was taken meanwhile is passed over and stays armed, for the next message to queue it again. A key handed out is disarmed.
- **A binding holds nothing open.** The port holds a weak reference to the channel end, and the channel a weak reference to the port. A bound end closed by its holder is forgotten the next time its key comes up, and a port that ends takes its notes off the channels.
- **Lock order:** a channel's state, then its notes, then a port's state. The port checks a channel with its own lock let go.

The file service's loop: bind on open, `port_wait` for one key, serve it, and `port_wait` with a deadline of now for the rest of a commit group (J71's grouping is kept as it was). Each key's channel is bound again unless it was closed.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Hand a key out once (one-shot) | Yes: bound again to hear of it again | Level (a ready key comes back at every wait until its channel is drained): two threads would both take one client's key, and serve its requests out of order. Edge (told once per message): a program that takes one message of several hears nothing of the rest |
| What a binding holds | Weak references, both ways | The port holding the channel open: a closed client would live on as long as the service |
| Ports for what | Channel ends: messages, room | Processes, interrupts, pressure: they have few waiters, and `object_wait` serves them |
| K73's threads | A pool in the user library, on a port | Threads in the kernel's own services: there are none; services are programs |
| The file service's threads | Not yet: one thread, on a port | Several threads over today's store: TaajFS serves one request at a time (J78 is what changes that), so threads would only queue on its lock |

## Bugs met

- **The AArch64 kernel's symbol table outgrew its block.** With the port, the 845 functions' names needed 65,612 bytes of a 64 KiB block, and the build stopped (`fill-symbols`). The block is 128 KiB now, in the abi and the fill script both.
- **A port could not be stopped by closing it.** A thread waiting in `PORT_WAIT` holds the port itself, so closing the handle wakes nobody. I saw it writing the pool, before a test did. `Pool::stop` sends on a channel bound under a key of its own; each thread that is handed it binds it again and ends, so the next thread gets it too.

## How I checked it

- **`echoc`** (every boot):
  - a port of 300 channels, 44 more than `object_wait` takes;
  - a send on the 298th is named, then not again until bound again, and again once bound while still ready;
  - an emptied channel is not named, and two ready keys come in one wait;
  - room to send is named;
  - a bound end that was closed is forgotten;
  - `object_wait` works on a port, and an unbound key is not named;
  - a port bound to a port is WrongType, an unknown `what` InvalidArgument.
- **`fscheck`** (every boot, against the file service): 300 files open at once, and the last of them read.
- **The fuzzer** draws PORT_WAIT with the calls that wait.
- **`ipcbench`** (`ipcbench64-test`, run beside other tests, so the round trips are noisy; the PC's are with separate tables on, `memory-6`): four clients, each request 50 us of work:

  | | 1 CPU | 2 CPUs |
  |---|---|---|
  | PC (KVM), a server of 1 thread / of 4 | 17008 / 17110 requests/s | 13320 / 31201 requests/s |
  | AArch64 (emulated), 1 thread / 4 | 7770 / 8052 | 9445 / 12606 |

  On one CPU four threads change nothing, as they should: the work is the CPU's either way. On two, the PC serves 2.3 times as many. One thread on two CPUs did worse than on one: each request a wake of a thread on the other CPU. Every reply was to its own request, and no client was served by two threads at once, in every run.
- **Boot tests by hand, all passed**, in two trees at once:
  - after the port alone: `boot64-test`, `aarch64-test`, `smp64-test`, `kill64-test`, `fuzz64-test`, `aarch64-fuzz-test`, `pipe64-test`, `handles64-test`;
  - the whole branch: `boot64-test`, `aarch64-test`, `smp64-test`, `ipcbench64-test`, `pipe64-test`, `thread64-test`, `basics64-test`, `conformance64-test`, and those that use files hardest: `fsbench64-test`, `watch64-test`, `tools64-test`, `make64-test`, `ahci64-test`, `nvme64-test`, `http64-test`.
- The full `make test64` is for the night.

## Not done

- **The file and network services with several threads.** The file service is on a port, one thread; J78 (TaajFS serving several requests at a time) is where its threads go. The network service still waits with `object_wait` over its sockets (256 at most); moving it to a port and a pool is a new item, K?-netpool, in this lane.
- **Ports for more than channels.**

## What I learned

Whether a key comes back at every wait (level) or once (edge) looks like a detail, until a second thread waits on the port. Then only "once, until asked again" serves each client in order, and the same rule serves a single thread too.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot, `echoc`) | `[echoc] a port: 300 channels in one wait; a key handed out once, again when bound again` |
| `with programs ipcbench all` | `ipcbench: 4 clients, 50 us of work a request: a server with 1 thread N requests/s, with 4 threads M requests/s; every reply its own request's, no client served by two threads at once: yes` |

Automated: `make ipcbench64-test`, `make test64`.
