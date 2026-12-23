# The `settings` protocol

*Version 1. Written by `tools/idl` from `idl/settings.idl`.*

The machine's settings (K150), kept by settingsd: "settings" to read and watch, "settings.change" to change them too - all but the guarded ones - and "settings.admin" to change the guarded ones too (settings-guard-1: names under servicefile::settings::GUARDED_PREFIXES, `ssh.` - ssh.admins lets administrators log in over SSH; only an administrator's session holds settings.admin). A setting is a name and a one-line value.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Ping (request 1)

Init's watchdog asks: answered Answer with OK.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Get (request 2)

A setting's value: answered Answer with OK and the value, or NO_SUCH.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | name | text |

Handles, in order: answer.

## Set (request 3)

`name=value`: the setting changed, kept and told to its watchers. Only on settings.change or settings.admin; a guarded name only on settings.admin - on settings.change it is REFUSED with the text `guarded: changed in an administrator's session only (settings.admin)`, and nothing changes.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | text | text |

Handles, in order: answer.

## List (request 4)

The settings whose names begin with `prefix`: answered Answer with a `name=value` line each.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | prefix | text |

Handles, in order: answer.

## Watch (request 5)

Each change to a setting whose name begins with `prefix`, told on `events` as Changed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | prefix | text |

Handles, in order: answer, events.

## Changed (request 6)

A change, told to a watcher: `name=value`.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | text | text |

## Answer (a reply)

What a request is answered: 0 OK, 1 NO_SUCH, 2 REFUSED; and text.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | text | text |

