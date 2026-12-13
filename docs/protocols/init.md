# The `init` protocol

*Version 2. Written by `tools/idl` from `idl/init.idl`.*

init's requests (abi::init, serve_request in user/src/bin/init.rs): a program started, on the channel the shell holds as "init". A Run has no fixed first byte: its first byte is `kind`, so it is written here as a message without one. init.services and init.power are protocols of their own (init_services, init_power). init does not serve Version yet.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Run (a reply)

A program started. `kind` is BUILT_IN (1) or IMAGE (2), plus REPLY 0x80, ENVIRONMENT 0x40, DESCRIPTORS 0x20 and LOG 0x10; `flags` (two bytes, little-endian, since version 2) are abi::startup's handle flags (STDOUT, SERVICES, STDIN, STDERR, KEYBOARD, SCREEN), and GROUP (1 << 10, K100): a group of processes to start the program in; and SHELL (1 << 15), which is not one: a shell asks, and init's log says so. `name` is not empty. Without ENVIRONMENT, `arguments` is the command line, words each ending in a zero byte; with it, see RunWithEnvironment. The handles vary, so none are listed: the image if IMAGE, one per flag set, the descriptors' channel if DESCRIPTORS, the group if GROUP, and last a channel for the answer if REPLY.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | flags | u16 |
| 3 | name | text8 |
| after | directory | text8 |
| after | file | text8 |
| after | arguments | bytes |

## RunWithEnvironment (a reply)

A Run whose `kind` has ENVIRONMENT (abi::init::pack): `length` is how many bytes of `rest` are the arguments; the environment follows them, NAME=value words each ending in a zero byte.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | flags | u16 |
| 3 | name | text8 |
| after | directory | text8 |
| after | file | text8 |
| after | length | u16 |
| after | rest | bytes |

## Answer (a reply)

What a Run is answered, on the request channel or (REPLY) the asker's own: "ok" with the new process's handle, or "error: " and why, with none.

| Byte | Field | Type |
|---|---|---|
| 0 | text | text |

