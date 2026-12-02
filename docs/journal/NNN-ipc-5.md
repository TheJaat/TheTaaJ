# An interface description language, versions, an ABI check, and pages

*Journal entry #NNN · K151, K153, K154 and K155, in one branch (`ipc-5`), stacked on `ipc-4`. Written on TheJat-WSL/ci. Era 24's first half; moving the protocols onto it is K152, `ipc-6`. The four are one commit: each is a part of the same tool.*

## Why

Every protocol in TheTaaJ was bytes laid out by hand on both sides: a first byte, fields at offsets each side counted for itself, written in Rust in the service and again in the client, in C again in libc. Nothing said in one place what a message is, and nothing noticed when one side changed a layout the other still used.

- **K151:** a language to say it once, and code written from it.
- **K153:** versions, so a service can tell an old client from a new one, and the kernel an old program from a new one.
- **K154:** a check that a layout already released is not changed under the same version.
- **K155:** the pages a person reads, written from the same source.

## What it is

### The language (K151)

`idl/NAME.idl`, a protocol each:

```
# The audit log (K113) ...
protocol audit 1

# The records kept from number `from` on; answered Answer ...
request Read 3
    from: u64
    handle answer

reply Answer
    status: u8
    text: text
```

- **A protocol** has a name and a version.
- **A request** has a first byte (1-255) that says what it is.
- **A reply** has no byte of its own.
- **Fields** come one after another, little-endian:
  - `u8` `u16` `u32` `u64` `i64`;
  - `text8` and `bytes8`, a length in a byte then that many bytes;
  - `text` and `bytes`, the rest of the message (the last field only).
- **Handles** are named, in order, beside the bytes.
- **Comments** just before a line say what it is.

`tools/idl` reads them and writes each out three ways:

- **Rust**, `protocols/src/NAME.rs`, in the new `protocols` crate (`no_std`): a type per message with `encode` and `decode`, its first byte (`OP_...`) and its handles' count; and a `Request` with every request, read by its first byte. The fields are put and got by `protocols::wire`, by hand once.
- **C**, `protocols/include/taaj/NAME.h`: the version, each request's byte, and an `..._encode` per message, on `taaj/wire.h`.
- **A page** (K155), `docs/protocols/NAME.md`: each message byte by byte, with what the file says of it.

The first two described are mine and new: **audit** (K113) and **settings** (K150). They are laid out byte for byte as they were - a test holds the written-out code to the bytes the services spoke - and `auditd` and `settingsd` now read their requests and write their answers through it.

### Versions (K153)

- **Every protocol has request 0, `Version`**: the client's version, answered with the service's (a byte, 0, then a u16). `auditd` and `settingsd` answer it. A service that serves several versions answers the one it will speak.
- **The system calls have a version too** (`abi::SYSCALLS_VERSION`, now 1). Every program states it as it starts (`call::ABI_VERSION`, 60, in `taaj::set_startup`, which Rust and C programs both run).
  - The kernel notes it per process, for the day a call answers older programs the older way.
  - A program built for newer calls than the kernel knows is refused, and ends saying so.

### The ABI check (K154)

- **The lock:** `idl/abi.lock` keeps every released layout, a line per message: `audit 1 Read 3 from:u64 &answer`. `make idl` writes the protocols out and adds the layouts of each new version.
- **`make idl-check`** - in `make test64`, and a new line in "Before merging" - fails if:
  - what is written out is not what `idl/` says;
  - a layout in the lock changed while its protocol's version stayed;
  - a C header does not compile.

```
idl: audit Read: was `audit 1 Read 3 from:u64 &answer`, now `audit 1 Read 3 from:u32 &answer`, and the version is still 1: a new version is needed (K154)
```

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The language | Our own, small: what TheTaaJ's protocols use | FIDL or Cap'n Proto: their tools, their wire formats, and much TheTaaJ does not need |
| Fields | Fixed numbers, a length-prefixed or trailing text or bytes | Structures, arrays, unions: no protocol uses them yet |
| Written-out code | Committed, and checked to be what `idl/` says | Written at every build: a protocol's code would then be in nobody's tree to read, and every crate would need the tool to build |
| Where the version is said | Request 0 of every protocol, asked when a client wants to know | In every message: a byte more in each, for a question asked once |
| The system calls' version | Stated by each program as it starts | An ELF note read by the loader: every program's link would change; this is one call in the start code all programs share |
| The ABI lock | The released layouts, a line each | A hash per protocol: when it fails, it cannot say what changed |

## Bugs met

- **`VERSION` was two things.** It was the protocol's version and the Version request's byte, in Rust and in C. The bytes are `OP_...` now.
- **A field right after the `protocol` line** went into the Version request every protocol has. It is refused.
- **`make idl` did nothing:** the directory `idl/` was the target. Both targets are phony.
- **Handles after a `text` field were refused** as if they were bytes after it. They are not in the bytes.

## How I checked it

- **Host:**
  - `tools/idl`, 4 tests: a protocol read; every mistake with its line; the Rust, C and page written; a released layout changed without a new version refused, and allowed with one.
  - `protocols`, 4 tests: messages encoded and decoded the same; the written-out bytes are the services' own; what is not a message refused; every field type.
  - Coverage: tools/idl 76%, protocols 60% (floors set there).
- **`make idl-check`** passes, and fails when a released layout is changed under its version (tried, then put back).
- **Boot tests, all passed:** boot64, aarch64 (the audit and settings steps, through the written-out code), conformance64, basics64, log64, tcc64 (C programs state the system calls' version too); unsafe-check.

## Not done

- **K152** (`ipc-6`): the other protocols - files, net, display, block, nic, init, power, the window protocol, the registry - moved onto the language.
- **Decoding in C:** the headers only encode.
- **A service serving two versions at once:** none has two yet.

## What I learned

The check is the part that matters. A language that writes code is a convenience; a lock on what was released turns "I changed a field" from something a client finds at run time into something `make` refuses.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `audit`, `setting get time.zone` | as before: the services speak the written-out protocols, byte for byte the same |

On the host: `make idl` (writes `protocols/`, `docs/protocols/`), `make idl-check`. Change a field's type in `idl/audit.idl` and run `make idl-check`: it says the layout changed and a new version is needed.

Automated: `make idl-check`, `cargo test` in `tools/idl/` and `protocols/`, `make test64`.
