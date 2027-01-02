# The `software` protocol

*Version 1. Written by `tools/idl` from `idl/software.idl`.*

The Software window's changes (K236, appstore-1; docs/design/software-window.md), served by softwared on "software.admin" - an administrator's alone (session::ADMIN_ONLY). Each request is a change `pkg` can make, checked by the service itself: names well formed, bound to what the window showed (the index's and the details' SHA-256s, the versions, the set kept), every package fetched described by the repository and holding to it. One change at a time. Every request is answered Answer on the channel it carries - PROGRESS as it goes, then one last. The first PROGRESS of a change is "started"; a change whose channel is closed by then (its window gave up waiting) is dropped, nothing done. The window gives up after 5 minutes with no answer of any kind, so a long change keeps saying PROGRESS. Statuses: 0 OK (done; the text says what, a line a package), 1 PROGRESS (more follow: the text is the step, `done` of `total`), 2 FAILED (not done, nothing changed: the text says why), 3 UNREACHABLE (the repository could not be reached: nothing changed), 4 REFUSED (something did not check, or what the window showed has changed: nothing changed), 5 BAD (no request of this protocol, or a name, version or digest not well formed). `names` and `from` are "NAME X.Y.Z" pairs separated by single spaces, at most 64; `index`, `details` and `set` SHA-256s in 64 lowercase hex digits.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Refresh (request 1)

The kept source's index taken, as `pkg update SOURCE` takes it (checked, what was seen of its repository moved on, kept), and its `details` with it. Nothing is installed or updated. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Install (request 2)

The packages named put in use as one change, fetched from the kept index: every package the install fetches - those chosen and each that comes with them, at the index's versions. Refused if the kept index is not `index` or its kept details not `details` (the words the page showed), if what the service works out itself is not exactly `names`, or if any is in use or would update one in use. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | index | text8 |
| after | details | text8 |
| after | names | text |

Handles, in order: answer.

## Remove (request 3)

The packages named, at the versions in use, no longer in use, as one change. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | names | text |

Handles, in order: answer.

## Update (request 4)

The packages named, at the index's newer versions, put in use as one change, the set before kept (J102) until Confirm: `names` every package fetched, `from` the versions in use that the window showed for those it replaces; `index` and `details` as for Install. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | index | text8 |
| after | details | text8 |
| after | from | text16 |
| after | names | text |

Handles, in order: answer.

## Confirm (request 5)

The set an update kept let go, its snapshot deleted (`pkg confirm`) - if `set` is the SHA-256 of that set's list. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | set | text8 |

Handles, in order: answer.

## Rollback (request 6)

The set an update kept put back in use (`pkg rollback`) - if `set` is the SHA-256 of that set's list. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | set | text8 |

Handles, in order: answer.

## Answer (a reply)

What a request is answered, as it goes and last.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | done | u64 |
| 9 | total | u64 |
| 17 | text | text |

