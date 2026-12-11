# A big read in few requests (cp-big-2)

*Journal entry #NNN · cp-big-2, written on TheJat-WSL, 2026-12-11. cp-big-1's Not done, in the `taajfs` lane; on cp-big-1.*

## Why

After cp-big-1, a 16 MiB `cp` wrote in three commits but still read in about a thousand requests. `Files::read`, which `cp`, `cat`, `wc` and most programs read files with, asked for a READ at a time, and a READ's answer is one message: 16,383 bytes. 16 MiB was about 1,025 requests.

## Why a read was one message

Not the store and not a cap on READ: the client's loop. A READ's answer is the message itself, so it can carry no more than a message. A bigger read was already possible: READ_INTO fills a memory object with up to READ_INTO_MAX (4 MiB) of the file in one request, as WRITE_FROM writes a megabyte from one. But READ_INTO puts each byte **at its own offset in the object**: byte N of the file at byte N of the object. A file read through it needs an object as big as the file. `Files::read_into` is for that, loading a program whole. A stream of pieces through a window could not use it.

So a protocol addition, request 108: **READ_INTO_AT**, READ_INTO with the place in the object named, as WRITE_FROM names its.

## What it is

- **READ_INTO_AT, request 108** (`LONG + 44`) of the file protocol, version 2.
  - `number` is the file's offset, and `data` is the place in the memory object: where, u64, and how many, u64, at most READ_INTO_MAX.
  - It is answered as READ_INTO: how many bytes, fewer at the end of the file.
  - A place past the object's end, longer than READ_INTO_MAX, or not 16 bytes is a BadRequest, and the object is not touched. So is READ_INTO_AT without its memory object.
  - The usual way: `idl/files.idl`, `make idl` (protocols/src/files.rs, protocols/include/taaj/files.h, docs/protocols/files.md), `idl/abi.lock` appended, `make idl-check`.
- **The file services** (`fileserver`): `serve_into_request` serves both READ_INTO and READ_INTO_AT. A request on an open file's or directory's channel goes through `Nodes::serve_into` as READ_INTO does. Its read is the store's ordinary `read`, into the window instead of a message, so every service on the common loop (`user/src/bin/common/serve.rs`: fs, packages, mnt, dev, proc) serves it.
- **The client** (`user/src/files.rs`, `Files::read`):
  - The first request is a READ, as before, so a file that fits a message is still one request.
  - When the READ comes back full, the rest goes through a window (`read_through_window`). A STAT says how much is left; the window is that, at least a message and at most READ_INTO_MAX, in one memory object mapped for reading. READ_INTO_AT fills it, and the piece is handed to the caller, until a read comes up short.
  - The window is sized from what is left because a memory object owns its frames, zeroed, from the start: a 4 MiB window for a 20 KiB file would be 4 MiB made and zeroed for nothing.
  - **A service that does not know READ_INTO_AT:** BadRequest or NotSupported on the first request, or the answer's channel closed, makes the client read on with READs from where it was. The file service from before this branch closes the answer's channel: it hands every request with a memory object that is not a WRITE_FROM to its READ_INTO code, which declines it. If the service is gone instead, the READ that follows says so.
- **The callers** get pieces of up to 4 MiB where they got 16 KiB:
  - `cat`, `wc`, `cp`, `view`, `edit` and the rest gather or count them, which any size suits.
  - **`play`** refused a sound file once the header it gathered *plus the piece* passed 64 KiB. A 4 MiB piece would have tripped that for any header longer than a message, so it now checks what it has gathered before adding the piece.
  - **`fsbench`**'s "read by messages" measured `Files::read`, which no longer reads by messages. It now reads with `read_from`, a READ a message, as its line says.

## Measured

`cpbig64-test` inside TheTaaJ: a PC under KVM, one CPU, 512 MiB, a 256 MiB disk with cache=unsafe. "Before" is cp-big-1's image and programs, built on the same tree; the same test script; alternated twice:

| | Before | After |
|---|---|---|
| Requests to read 16 MiB | about 1,025 READs | 6: a READ, a STAT, four READ_INTO_ATs of 4 MiB |
| `wc` of the file (reading alone) | **0.74 s**, 0.33 s | **0.07 s**, 0.07 s |
| `cp` of the file | **0.30 s**, 0.59 s | **0.15 s**, 0.18 s |
| Commits between the marks (cp-big-1's count) | 8, 9 | 7, 7 |
| The copy | the file, byte for byte | the file, byte for byte |

- The request counts come from the protocol and the code (16 MiB over 16,383 bytes; 4 MiB windows), not from a counter.
- The "before" times vary by more than two to one between runs. The "after" times barely vary: about 1,000 requests, each a switch to the service and back, leave room for whatever else the machine does.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to read more a request | READ_INTO_AT (108): READ_INTO with its place named | READ_INTO through an object as big as the file: 16 MiB of memory for a 16 MiB copy, a gigabyte for a gigabyte; READ's answer made bigger: a message is the kernel's (16 KiB) |
| Where the place goes | `data`: where and how many, as WRITE_FROM's | A second number field: the request's layout is the protocol's for every op |
| The first request | A READ, as before | READ_INTO_AT at once: a memory object made, mapped and lent for every small file |
| The window's size | What is left of the file (a STAT), between a message and READ_INTO_MAX | Always READ_INTO_MAX: an object's frames are made and zeroed whole, 4 MiB for a 20 KiB file |
| Requests in flight | One at a time | Two windows, one filling while the other is handed on: on one CPU nothing overlaps; reads have no commit to share; a 4 MiB request is long next to its round trip |
| An old service | Read on with READs | Refuse: a new program against an older file service, as write-whole-1 met |

## Bugs

1. **cp-big-1's journal said the reads were "about 4,000" requests.** Evidence: MESSAGE_MAX is 16 KiB (`kernel/abi`), so a READ brings 16,383 bytes and 16 MiB takes about 1,025. Cause: I took a message to be 4 KiB and did not look. Fix: corrected here; the count above is worked out from the constants.
2. **The fallback would have failed against the file service from before.** Evidence: reading its two-handle path, every request with a memory object that is not a WRITE_FROM goes to READ_INTO's code. That code declines an op it does not know, and the service then closes the answer's channel instead of answering BadRequest. Cause: I first wrote the fallback for BadRequest and NotSupported only. Fix: on the first request, an answer channel closed falls back too, before anything was built or run.
3. **`play` would have refused sound files with a header past 16 KiB.** Evidence: its check was "gathered plus this piece over 64 KiB", and a piece is now up to 4 MiB. Fix: it checks what it has gathered. Found by reading every caller of `Files::read`.
4. **`fsbench`'s "by messages" would have measured the window.** Fix: it reads with `read_from`.

## How I checked it

- `fileserver`: 112 tests, 3 new.
  - A big read through windows that start and end inside blocks, placed 7 bytes into the object: the file byte for byte, nothing outside the place touched.
  - The end: what is left, then nothing; past the end, nothing.
  - A sparse file (a hole of two blocks, then ten bytes): the hole reads as zeros over a window that held something else. A short file in a big window: the rest untouched. Not there, a directory: said so.
  - Every bad place (past the object, past the address space, longer than READ_INTO_MAX, not a place), and READ_INTO_AT without its object: BadRequest, the object untouched.
  - Through a directory's channel, its name from there.
  - The first two fail when READ_INTO_AT is served as READ_INTO ("outside the place").
- `make idl-check`.
- The measurement above: `cpbig64-test`, four runs, the copy compared byte for byte on the host each time, and `wc` counting all 16 MiB.
- Boot tests, one at a time under the lock: boot64 and aarch64 (the `touched-parts` names), tools64, cpbig64 and fsbench64 (the service's read path changed).

## Not done

- **C's `fread`** does not go through `Files::read`. `fopen` gives a file a 64 KiB buffer, and refilling it is libc's `read`, `File::read_at`: a READ of up to 16 KiB a call. A 16 MiB `fread` is still about 1,024 requests. `read_at` could use READ_INTO_AT when asked for more than a message, at the cost of an object made for each call.
- **An open file's reads** (`File::read_at`) are a READ each, for the same reason.
- **A file service with a loop of its own** would not know READ_INTO_AT, and the client would read it with READs. Every one today shares `user/src/bin/common/serve.rs` (fs, packages, mnt, dev, proc), whose stores' `read` serves it.

## What I learned

- Look up a constant instead of remembering it. "About 4,000" was in a journal, and in the task this branch came from, because a message was taken to be 4 KiB.
- A fallback has to be written against what the old code does, not what a new one would. The old file service closes the channel instead of saying "bad request".

## Testing note

- `cd fileserver && cargo test`: "112 passed". `make idl-check`: "every protocol is what idl/ says".
- cpbig64: "wc of 16 MiB (reading alone): took 0.07 s", "passed".
- boot64, aarch64, tools64, fsbench64: each "passed".
