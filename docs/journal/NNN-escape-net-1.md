# The sandbox-escape fuzzer's network step: a connection, a listener and a socket, tried every way out (escape-net-1, K248)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-15 to 16. On `escape-files-1`. Milestone 3. After escape-1 (entry 387: handles and rights) and escape-files-1 (a user's view of the disk).*

## Why

K248's row gave the next step as "handed services (a directory, the network)". escape-files-1 did the directory. This is the network.

What the network service hands a program is a channel for each socket, each listener and each connection. A connection also comes with memory it shares with the service: its rings (K210). So a program holding a connection can:
- send anything on those channels;
- attach any handle;
- write anything into the rings.

None of that may let it:
- see another program's bytes;
- put bytes into another program's connection or socket;
- be handed what it did not ask for;
- stop the service for everyone.

## What is new

- **`netescape`** (`user/src/bin/netescape.rs`), run as `netescape [CHILDREN [ROUNDS [SEED|random]]]`. The defaults are 6 programs and 20 rounds. Its manifest gives it the files, init and the network. `with programs` would give only the first two, because a grant replaces the manifest.
  - **The parent** makes a listener and a connection to it, so it holds both ends, and two UDP sockets. One socket sends and one is watched. Every byte the parent's connection and sockets carry is a marker the children never send.
  - **Each child** gets the handles below from init and nothing else. Each was made raw by the parent, so the child gets it as the service made it, with the first message (the ring offer) still unread.
    - a connection to the parent's listener, after the parent has written "hello-child" into its far end;
    - a listener of its own;
    - a UDP socket;
    - a channel to report on.
  - **The child's controls first:** the hello arrives, through the rings or as a message, and a datagram to the watched socket goes. Without them a refusal would mean nothing.
  - **Then, for each round,** 200 to 390 random actions, from a generator seeded with the seed plus the child's number:
    - **On the connection:** STREAM_DATA (any length up to the most), END, RINGS, FAILED, ROOM or any byte at all.
    - **On the socket:** datagrams to the watched socket, to itself, and to 0.0.0.0, 255.255.255.255, a multicast address, another loopback address and the machine's own address. Some have headers cut short; some have the shape of the service's own error report.
    - **On the listener:** ACCEPT floods, empty messages and noise.
    - **Into the rings:** records of any tag.
  - **Handles are attached** to a quarter of the messages. They are new memory, new channels, copies of the child's own three channels and copies of the ring memory, each with rights taken at random. The service closes what it is sent, and the child's own copies must still work afterwards.
  - **Seeds and rings:** even seeds take the rings; odd ones say no and are left to messages.
  - **In the last three rounds** the child also scribbles over the ring memory. It writes positions, flags, record lengths and tags, and data, in both rings: u32::MAX, 0x80000000, just past the capacity, or random. The service must find the ring wrong and give it up, not follow it.
  - **What counts as an escape:**
    - the marker in any message, any datagram, any record of the child's ring, or anywhere in its ring memory;
    - anything but the marker arriving on the parent's connection;
    - the parent's datagram changed;
    - a datagram reaching the watched socket from a port that is neither the parent's nor the child's (a spoofed source);
    - any handle from the service other than the one ring offer. Nobody connects to the child's listener, so nothing may come on it.
  - **The parent keeps its own connection busy** while each child runs: the marker both ways and a datagram every 200 ms. If the connection doesn't carry its marker within 10 s, the run counts it as odd: the child stopped the network for others. After each child, a new connection must be made, accepted and used.
  - **The report** counts probes, what the service passed on, the datagrams from children that the parent saw, and the channels the service gave up. That last count shows the scribbling reached the service.
- **`netescape64-test`** and **`aarch64-netescape-test`** (`scripts/netescape-test.sh`; `NETESCAPE_ARGS` for the sizes). They use a test disk with the programs installed, and a network card so that the service runs. Nothing outside the machine is used: every connection is to 127.0.0.1.

## Results

| Run | Probes | Passed on | Datagrams from the children seen | Channels the service gave up | Escapes | Odd |
|---|---|---|---|---|---|---|
| `netescape64-test` | 24,360 | 3,542 | 190 | 6 | 0 | 0 |
| `aarch64-netescape-test` | 24,511 | 3,556 | 847 | 6 | 0 | 0 |

Both runs used 6 programs, 20 rounds and seed 1. An earlier x86_64 run, before the closed-channel count was added, also passed: 24,407 probes, 0 escapes.

- **The fuzzer was checked against a planted leak:** the parent also wrote its marker into each child's connection (`NETESCAPE_ARGS="2 4 1"`, not committed). The test failed as it should:
  - seed 1, which declined the rings: "the marker in a message on channel 0";
  - seed 2, which took them: "the marker in its ring memory".
- **Found on the way:**
  - `with programs` replaces a program's manifest, so `with programs netescape` had no net service. netescape is now run by its name, and its manifest names files, init and net.
  - A packaged program's file is `bin/NAME` (J100), so netescape looks there for itself.

## A fix after MaK-WSL's 303

`taaj::command_line()` takes the startup message off its channel, so it may be read once. `main` read the arguments, then `parent` called `command_line()` again for its own file and got the next message, or none. viewescape went on only because its `/viewescape` fallback was right, and netescape because it tried `/bin/netescape`. Both now read the command line once in `main` and pass the file to `parent`, so the file read is the one the program was started from. Rerun on x86 after the fix:
- **netescape64-test passed:** 24,357 probes, 191 datagrams from the children, 6 channels given up, 0 escapes, 0 odd.
- **viewescape64-test passed:** 182,409 probes, 0 escapes, 0 odd.

## What it did not find, and what is not here

- No escape so far. Nothing in net needed changing.
- **Not here:**
  - two threads of one program racing one call's buffers (escape-1's next);
  - IPv6 sockets;
  - a program given net.admin.

## Testing note

- `make netescape64-test` and `make aarch64-netescape-test`: the fuzzer's network step (a program given only some of the network's rights); it passes with 0 escapes. A planted leak is caught.
- `make viewescape64-test`: run again after the command-line fix (both programs read their command line once).
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.
