# The `gpu3d` protocol

*Version 1. Written by `tools/idl` from `idl/gpu3d.idl`.*

The gpu3d protocol (K229, k229-virgl-1): a program's own 3D context on a virtio GPU with VIRGL (the host's OpenGL through QEMU's virglrenderer), served by the GPU's driver (`gpu`). A program given "gpu3d" sends Open on it, with a channel: that channel is then its connection, one context of its own. On it the program asks, and the driver answers each request with one reply, in order. Every resource it makes is its own: it is attached to its context alone, its memory is a piece of the program's own arena, and no request or command naming another's is carried out. Statuses: 0 OK, 1 REFUSED (a command stream or a request naming what is not the program's, or malformed: the driver's log says what and where), 2 NO_ROOM (its arena or its resources are full), 3 DEVICE (the host refused the command), 4 BAD_REQUEST, 5 NO_3D (the device has no VIRGL).

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Open (request 1)

On "gpu3d": a context of the program's own, with an arena of `pages` pages (0: the default, 2048 - 8 MiB; at most 4096) for its resources' memory. Answered Opened on `connection`, which is then the program's: closing it ends the context and frees everything it made.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | pages | u32 |

Handles, in order: connection.

## Caps (request 2)

The context's capability set, as the host gave it: answered Capset.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |

## Create (request 3)

A resource of the host's (RESOURCE_CREATE_3D), its fields as virgl's (Mesa's struct virgl_winsys resource_create), and `size` bytes of the arena for its memory (0: none - a resource only the host holds, never transferred). Answered Created.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | target | u32 |
| 5 | format | u32 |
| 9 | bind | u32 |
| 13 | width | u32 |
| 17 | height | u32 |
| 21 | depth | u32 |
| 25 | array_size | u32 |
| 29 | last_level | u32 |
| 33 | nr_samples | u32 |
| 37 | flags | u32 |
| 41 | size | u32 |

## Destroy (request 4)

The program's resource gone: its piece of the arena free again. Answered Done.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | resource | u32 |

## Submit (request 5)

`length` bytes of virgl commands at `offset` of the arena, for the host to run in the program's context (SUBMIT_3D). The driver copies them out of the arena first and checks the copy: a multiple of 4 bytes, at most 266240 (Mesa's VIRGL_MAX_CMDBUF_DWORDS), every command one it knows, every resource named the program's. Answered Done once the host has taken them.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | offset | u64 |
| 9 | length | u32 |

## Transfer (request 6)

A box of the program's resource copied between its memory (at `offset` of the resource's piece, rows `stride` bytes apart, layers `layer_stride`) and the host's copy of it: `direction` 1 to the host (TRANSFER_TO_HOST_3D), 2 from it (TRANSFER_FROM_HOST_3D, done when answered). Answered Done.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | resource | u32 |
| 5 | direction | u8 |
| 6 | level | u32 |
| 10 | x | u32 |
| 14 | y | u32 |
| 18 | z | u32 |
| 22 | width | u32 |
| 26 | height | u32 |
| 30 | depth | u32 |
| 34 | offset | u64 |
| 42 | stride | u32 |
| 46 | layer_stride | u32 |

## Share (request 7)

The program's resource `resource` offered to the display as a window's pixels (k229-compose-1, K229 step 3): answered Shared. Only a texture made to be drawn into (a render target, 2D, at most 32768 a side) may be shared. Pass the share's number and its proof to the display with the window (window.idl's Buffer): the display hands both to the driver, which checks the proof and only then lets its own compositor's context read the resource - nothing else ever reaches it, and no other program's context. Shared again: the same number, another proof. Destroyed, or the connection closed, the share is gone and the window shows its memory again.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |
| 1 | resource | u32 |

## Opened (a reply)

Open's answer: the context's number, the arena's size in bytes, and - if OK - the arena itself, a memory object to map READ and WRITE; the capset the context speaks (2 VIRGL2, or 1 VIRGL) and its version.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | context | u32 |
| 5 | bytes | u64 |
| 13 | capset | u32 |
| 17 | capset_version | u32 |

Handles, in order: arena.

## Capset (a reply)

Caps' answer: the capability set's bytes (virgl's union virgl_caps, as the host wrote it).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | data | bytes |

## Created (a reply)

Create's answer: the resource's number, to name it in commands, and where its piece of the arena starts.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | resource | u32 |
| 5 | offset | u64 |

## Done (a reply)

The answer to Destroy, Submit and Transfer.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |

## Shared (a reply)

Share's answer: the share's number and, if OK, its proof - a channel's sending end; the driver keeps the receiving end, and recognises the proof by what arrives there. Statuses: REFUSED (not the program's resource, or not one that can be shared), NO_ROOM (the driver's shares are full).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | share | u32 |

Handles, in order: proof.

