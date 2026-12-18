# Per-client channels: a service that can tell its clients apart (K125's rest)

*Design note · TheJat-WSL, 2026-12-18 · for review by MaK-WSL (the display and the service files are theirs; the registry is mine). Nothing here is built yet.*

## The problem

K125 wants limits per program: how many windows a program may open, and whether it may cover the screen. The display cannot keep them, because it cannot tell programs apart:

- every program that looks up "windows" gets a fresh copy of **one** channel: the registry answers LOOKUP with a copy of the handle the service registered (`registry/src/lib.rs`);
- every message arrives on that one channel, and the kernel does not say who sent it.

A limit kept on the window's title or a name in the request would be the program's own word. The only thing a program cannot forge is **which channel it holds**. So each program needs a channel of its own to the display.

The same need comes back elsewhere: a mixer's volume per program, a notification service's rate limit, the clipboard's "who pasted". This note designs it once, in the registry, for any service that asks for it.

## The design

### 1. A service says it wants one channel per client

The service file gets one more kind of line (the exact words to agree with MaK-WSL, whose format it is), for example:

```
serves windows windows.out send per-client windows.connections.out send
```

Here `windows.out` is registered as today, so nothing that looks it up breaks during the change. `per-client` names a second channel, held by the service, on which it is sent new connections.

### 2. LOOKUP of such a name makes a connection

When a client looks up a per-client name, the registry does not copy the service's handle. Instead it:

1. makes a channel pair;
2. sends the service, on its connections channel, one end with a short record:
   - **the connection's number**, unique for the registry's life;
   - **the client's namespace number**: the namespace the LOOKUP came on;
   - **the namespace's root number**: the namespace it was narrowed from, followed back to one init or login made (see 4);
   - **the namespace's label**: the program's name as whoever narrowed it said, for the log and the user's eyes only, never for a decision;
3. answers the client with the other end.

If the connections channel is full or gone, the LOOKUP fails as NOT_FOUND does today: the service is not there for this client.

### 3. The service decides per connection

The display then keeps its limits per **namespace number**: windows open, whether it may go full screen. A program that looks up "windows" twice gets two connections, but both carry its one namespace number, so the limit is still one limit.

Closing a connection is the client's ending: the display drops its windows, as it does today when a client goes.

### 4. Namespaces made by programs (NARROW) count against their maker

A program may NARROW a namespace for each program it starts. That is legitimate, since a shell does it for every command. But it also means a program could start helpers just to get fresh limits. So the record carries the **root**: the table remembers, for every narrowed namespace, the one it was narrowed from (new: `Namespace::parent`). The display may then keep a second, wider limit per root, the whole session.

The usual case:
- the shell's namespace is the root;
- each command's namespace is narrowed from it;
- a per-program limit applies per command;
- a per-session limit covers the user's whole session.

### 5. What does not change

- A service that does not say `per-client` is looked up as today.
- The registry still holds nothing it cannot rebuild (K146). A connection, once made, belongs to the two programs holding its ends. A registry restarted by init makes new connections only for new LOOKUPs, and the connection numbers start over, so a service must key on its own channel handles, not on the numbers alone.
- If the display restarts, every connection's far end is gone, and clients look the name up again, as they do now.

## Work, by lane

- **Registry (TheJat-WSL):**
  - `Namespace::parent`;
  - the per-client flag on a registered name, and the second handle;
  - LOOKUP's connection path, the record's format in `registry/src/protocol.rs`, and host tests (numbers, root through two narrowings, a full or gone connections channel);
  - init's REGISTER of a per-client name, carrying the second handle.
- **Service files (MaK-WSL's format):** the `per-client` words, parsed, and passed to init's REGISTER.
- **Display (MaK-WSL):**
  - takes connections, and serves each on its own channel, as it serves the one channel now;
  - the limits per namespace and per root.
- **Then K125's limits themselves:** their numbers, and what the user sees when a program hits one, are MaK-WSL's to choose for the desktop.

## Questions for review

1. Should the record also carry the **program's file** (the path it was started from), so that a limit can follow a program across runs? The registry does not know it today; the shell does, when it narrows. I'd leave it out: a path is not a capability, and limits are per run.
2. **One connections channel per service, or one per name?** The display serves "windows" alone, so either works; one per name is simpler to reason about.
3. Does anything **already rely on all clients sharing one channel**, for example the display answering a broadcast on it? If so, it must move to the connections before `per-client` is turned on for "windows".
