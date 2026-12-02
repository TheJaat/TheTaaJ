# The kernel's log behind a right, and one copy per message

*Journal entry #NNN · K111 and K62, in one branch (`ipc-4`), stacked on `services-6`. Written on TheJat-WSL/ci. K203, planned with them, moved to `net-6` (the user, 2026-12-02): see the end.*

## Why

- **K111.** Any process could write the kernel's log (`DEBUG_WRITE`): the serial console, and since K136 the system log. A program could fill it, or write lines that look like the kernel's.
- **K62.** A message was copied twice: from the sender into a buffer the kernel allocated, and from there into the receiver. Most messages are a service's answer to a client already waiting for it, where the middle copy and its allocation buy nothing.

## What it is

### K111: the right to write the kernel's log

A process may write the kernel's log only if it was given the right when it started:

- **who starts with it:** the processes the kernel starts (keeper, the kernel's self-test programs);
- **how it is passed on:** a process another starts gets it only if that one has it and asks for it to be passed on (`abi::startup::LOG`, and `abi::init::LOG` in a request to init);
- **otherwise:** `DEBUG_WRITE` is refused (AccessDenied). A write of nothing asks whether one may (`taaj::may_log`).

Who passes it on:
- keeper passes it to init, and init to every service and helper it starts;
- the shell asks init to pass it to the programs it runs - the window programs say what they do there;
- libc's `posix_spawn` and `taaj::start` pass it on only if the program asking has it (`Given::no_log` keeps it from a child).

It is a right given at start, not a handle as the item first said: the display is started with all eight of its startup handles already.

`logcheck` (`with programs logcheck`) says it may write the log, then starts a copy of itself without the right, which may not and whose write is refused.

### K62: one copy per message

- **Receiving:** a thread blocked in `receive` with nothing waiting leaves a note at its end - its process, its buffer, its room.
- **Sending:** a message with no handles, sent to that end while its inbox is empty, is copied straight from the sender's pages into the receiver's buffer (`process::copy_between`):
  - both processes' pages are held while it is done, taken in the order of their numbers, so two copying each other's way cannot wait on each other;
  - the pieces are on the stack: nothing is allocated, and the message is never queued;
  - the receiver is woken with the length.
- **Everything else is queued as before:** a message with handles, a receiver not waiting, one waiting elsewhere (a port), a copy that fails.
- **No message is lost:** a receiver interrupted while a copy into it is under way waits for it to finish, and an end that closes forgets its note.

### The numbers

ipcbench (`ipcbench64-test`), each branch alone on the machine, one after the other; median of a round trip of 16 bytes between two programs:

| Machine | `services-6` (before) | `ipc-4` | |
|---|---|---|---|
| PC, first | 6.4 µs | **5.0 µs** | 22% faster |
| PC, second | 28.8 µs | 28.6 µs | the same |
| AArch64 (emulated), first | 67.5 µs | **56.5 µs** | 16% faster |
| AArch64 (emulated), second | 76.6 µs | **67.1 µs** | 12% faster |

On the second PC configuration the round trip did not change: whatever dominates it there, it is not this copy. Why is not measured here.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K111's form | A right given at start | A handle: a ninth startup handle the display does not have room for |
| Who keeps it | Every service, and every program the shell runs | Only the services: the window programs say what they do in the log, and the user's tests read it |
| K62's reach | Messages with no handles, to a receiver blocked in receive | Every message: moving handles straight into another table while holding both would mean two handle tables locked at once, for the few messages that carry them |
| Two processes' pages at once | Locked in the order of their process numbers | One after the other: the receiver's pages could be unmapped by another of its threads between |
| Pieces | On the stack: a message is 16 KiB at most | A list allocated with the locks held: not allowed there |

## Bugs met

- **Every program the shell ran was refused ("error: unknown request").** `Run::decode` took only the old bits of `kind`, and the shell now set LOG there. It takes LOG now.

## How I checked it

- **Boot tests, all passed:** boot64 and aarch64 (`logcheck`), gui64 and edit64 (the window programs still log), conformance64, pipe64, handles64, debug64, ipcbench64, basics64, log64, kill64, net64.
- **unsafe-check:** passed.

## Not done

- **K203, the network service on a pool of threads** - moved to `net-6`. Its sockets and connections are one TCP/IP stack every request changes, so a pool around one lock would run one thread at a time. The real gain is serving connections apart, which belongs with `net-6`'s TCP work, where netbench can measure it.
- **One copy for messages with handles**, and for a receiver waiting through a port.

## What I learned

The one-copy path is mostly the cases it refuses. Copying straight across was a page walk in each process. Most of the work was in making sure that a refusal - handles, no receiver, a bad buffer, an interrupted receive - falls back to the queue without losing or doubling a message.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `with programs logcheck` | `may write the kernel log: yes`, then the child's `no; its write refused: yes` |
| `with programs ipcbench all` | round trips as above |

Automated: `make boot64-test`, `make ipcbench64-test`, `make test64`.
