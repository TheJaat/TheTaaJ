# The `init_services` protocol

*Version 1. Written by `tools/idl` from `idl/init_services.idl`.*

The services init supervises (K144, abi::init::services, serve_services in user/src/bin/init.rs), on "init.services", which the shell gives the `service` program only. Each request is a byte, then a service's name (all but List), with a channel for the answer first among its handles (others are closed). init does not serve Version yet.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## List (request 1)

Every service: answered Answer with OK and a line each, NAME STATE and what else is known (running, stopped, given-up, absent).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Status (request 2)

One service's line: answered Answer with OK, or NO_SUCH.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | name | text |

Handles, in order: answer.

## Stop (request 3)

The service stopped, and left stopped until Start. Not the registry, the shell, nor what stays to the end (REFUSED).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | name | text |

Handles, in order: answer.

## Start (request 4)

The service started.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | name | text |

Handles, in order: answer.

## Restart (request 5)

The service stopped and started at once, its restarts forgotten. Of "init": init ends, for keeper to start the next.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | name | text |

Handles, in order: answer.

## Stall (request 6)

init ("init" only) answers, then does nothing ever again: a hang, for tests. keeper ends it and starts the next.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | name | text |

Handles, in order: answer.

## Kill (request 7)

The service's process ended at once, as if it had crashed, and started again by init as after any crash - one more of its restarts: a fault put in, for tests. The registry too; not the shell, nor what stays to the end (REFUSED).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |
| 1 | name | text |

Handles, in order: answer.

## Enable (request 8)

A `start when-asked` service kept on at every boot (sshd-boot-1): init lists it in /etc/init/enabled, which it writes whole, then starts it now if it is not running. Any other service, or one not on this machine, is REFUSED; so is the request if the file could not be written - nothing is changed then.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |
| 1 | name | text |

Handles, in order: answer.

## Disable (request 9)

The service taken out of /etc/init/enabled - not started at boot any more - and stopped now if it runs (sshd-boot-1). Only `start when-asked` services (REFUSED otherwise).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 9 |
| 1 | name | text |

Handles, in order: answer.

## Answer (a reply)

What each request is answered: 0 OK, 1 NO_SUCH, 2 REFUSED; then text - the lines asked for, or why not.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | text | text |

