# The `chooser` protocol

*Version 1. Written by `tools/idl` from `idl/chooser.idl`.*

The file chooser (K279, gui::chooser): the display passes a window's request for a file on "chooser.in", a channel only the display and the chooser have (init's pair, never a name in the registry), with a channel made for that one choice. On the choice's channel the chooser opens its window and answers (display protocol Chosen, 27); the display then sends a save's end - Done or Abandoned - and closes it. A choice's channel closed before its end gives the save up.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Forward (request 1)

Display to chooser, on "chooser.in": window `window` asks for a file - `save` 1 a save, 0 an open; its title (at most 48 bytes) and suggested plain name (window protocol Choose). The handle: the choice's channel, the chooser's end.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | window | u32 |
| 5 | save | u8 |
| 6 | title | text8 |
| after | name | text |

Handles, in order: choice.

## Done (request 2)

Display to chooser, on a save's choice channel: the program wrote the file (`kept` 1) - FILE.saving is renamed over FILE in one step - or gave it up (0) - FILE.saving is removed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | kept | u8 |

## Abandoned (request 3)

Display to chooser, on a choice's channel: the window that asked has closed - a save is given up, FILE.saving removed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |

## ForwardKinds (request 4)

Display to chooser, on "chooser.in" (K279's extension rules, small-power-1): Forward for a window's ChooseKinds - the same, and the kinds of file it takes (window protocol ChooseKinds; never empty). The handle: the choice's channel, the chooser's end.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | window | u32 |
| 5 | save | u8 |
| 6 | title | text8 |
| after | name | text8 |
| after | kinds | text |

Handles, in order: choice.

