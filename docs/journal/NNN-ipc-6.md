# Every protocol described

*Journal entry #NNN · K152, in one branch (`ipc-6`), stacked on `ipc-5`. Written on TheJat-WSL/ci. Era 24 done: the language, versions, the check, the pages, and now every protocol in it.*

## Why

`ipc-5` made the language and described the two protocols that were new (audit, settings). K152 is the rest: the file protocol first, then net, display, block, nic, init, power, the window protocol - and the registry, which the item left out and every program uses.

## What it is

Fourteen protocols in `idl/`, each written out as Rust (`protocols`), C (`protocols/include/taaj/`) and a page (`docs/protocols/`), and each layout locked in `idl/abi.lock`:

| Protocol | What it is | Described from |
|---|---|---|
| `files` | the file services: 23 requests, all one envelope (a byte, a path, a u64, data); the answers, Stat's 57 bytes, a link's | `fileserver::protocol` |
| `registry` | init's registrations and namespaces, a client's lookups, lists and narrowings | `registry::protocol` |
| `block` | the disk's drivers: a sector at a time or many through a memory object, the tests, flushing, shutting down | `abi::block`, `block_service` |
| `nic` | the network card's drivers: frames in pieces, hints, what was checked, the counters | `abi::nic`, `nic_service` |
| `power` | init to power and back, and how the machine is switched off | `abi::power`, `PowerInfo` |
| `net` | the network service: ping, UDP, TCP, the filter, network time; datagrams, connections and streams | `abi::net`, `user/src/net.rs` |
| `init` | Run: a program started | `abi::init::Run` |
| `init_services` | `service` (K144) | `user/src/bin/service.rs`, init |
| `init_power` | switching off asked (K28) | `abi::power`'s asks |
| `display` | the screen: the framebuffer, text, the pointer, keys, the settings | `abi::display` |
| `window` | a program's window: its requests, and the events it is sent | `gui::protocol` |
| `audit`, `settings` | (ipc-5) | |

**Held to what is written by hand.** A test per protocol holds the written-out code to the bytes the code really uses:

- abi's own helpers (`crash_request`, `Hint::to_message`, `Ping::to_bytes`, `Run::encode`, `PowerInfo::to_bytes`, `FramebufferInfo::to_bytes`);
- `gui::protocol`'s every request and event;
- the file protocol's 23 requests;
- the registry's messages;
- the bytes the services write in their answers.

So a hand-written layout that changes, and the description that does not, fail a test; a description that changes without its version fails `make idl-check`.

**What the services run is still the hand-written code.** They speak the same bytes - the tests say so - and each can move onto the written-out types when it next changes. Moving fs, net, the drivers and the display at once would have been a change to every service, and MaK's display among them, for no change in what goes over a channel.

**Every message out and back.** `tools/idl` now also writes a test into each protocol's module: every message encoded and decoded back the same, a request found by its first byte, a byte too many refused. The `protocols` crate is 96% covered (its floor raised from 60).

## What the language could not say, and how it is said

- **The window protocol's three sets of messages share first bytes** (a program's requests, the server's events, the "windows" channel's Open and Notify). Only the program's requests are requests; the rest are replies with their first byte as a `kind` field. Their bytes are exact; decoding them does not check `kind`.
- **init's Run and the power asks have no first byte of their own.** Run's first byte is its kind with flags; the asks are whole texts ("power off", "reboot"). They are messages with no op, so `init::Request::decode` cannot route them.
- **Big-endian fields** (nic's LISTEN frame types), **a six-byte address** (six u8s, or a u32 and a u16), **repeated records** (net's filter rules), **i32 coordinates** (u32 with the same bits): each the nearest exact type, or `bytes`, with the real layout in the comment.
- **Handles that depend on the contents** (Run's, power's description's, a connection's): in the comment, not the list.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| "Moved onto it" | Described, locked, and held to the hand-written code by tests | Every service rewritten onto the written-out types now: no change in any byte, a change to every service and to MaK's files |
| The registry | Described too | Left out, as the item's list did: every program speaks it |
| init's three channels | Three protocols | One: their first bytes overlap |
| Who described what | Four at once: block here, the other ten by three helpers in parallel, each writing only its own files and checking in a copy | One after another: the same work, three times as long |

## Bugs met

- **Main's K10 (entry 287) grew the block protocol's INFO answer** by a byte - how many requests the driver takes at once - after it was described here. The description has `depth` now, and the block protocol is version 2: K154's lock refused the old layout changed under version 1, as it should.

- **The written-out round-trip test said a byte too many was refused** for messages ending in a field that takes the rest, where it is part of that field. The check is made only where it holds.
- **`protocols` fell to 50% covered** with the new descriptions (most written-out decoders were never called). The written-out tests brought it to 96%.

## How I checked it

- **Host:** protocols, 36 tests (a round trip per protocol, and the layouts held to abi, gui and the services' bytes); fileserver 70 (the 23 requests, Stat and Link); registry 23; tools/idl 4.
- **`make idl-check`:** passes for all fourteen.
- **Coverage:** protocols 96.2%, tools/idl 76.5%, registry 100%, fileserver 88.8%.
- **No boot test:** nothing that runs on TheTaaJ changed in this branch.

## Not done

- **The services moved onto the written-out types:** each when it next changes. audit and settings already are.
- **Version (request 0) served by every service:** only auditd and settingsd answer it. The nic drivers answer it BAD_REQUEST; the others do not know it.
- **C decoders**, and a language that can say the window protocol's shared bytes, big-endian fields and arrays.

## What I learned

Describing a protocol from its code is reading every place that writes or reads it. The descriptions that took longest were the ones whose layout lived in several files at once - net's in the client, the service and abi - which is the case for the language in the first place.

## Testing note

On the host: `make idl-check`; `cargo test` in `protocols/`; the pages in `docs/protocols/`.

Automated: `make idl-check` (in `make test64`).
