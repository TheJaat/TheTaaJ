# ipcbench-ways-1 (M6, K251): `ipcbench all` ends with K251's two ways compared, so ipcbench-test checks them

*Journal entry · MaK-WSL, 2026-12-24. On main (1966dc74d). TheTaaJ: ipcbench; TheKernel: ipcbench-test.sh.*

## Why

TheJat-WSL's hand-over (mail 412, section 6): "`ipcbench ways` is not in `ipcbench all`".

`ways` checks that a server answering with `channel_reply_receive` (K251) gives every answer a send and a receive give. That covers:
- 0 to 16 bytes, and 4095 to 16384;
- requests carrying handles, to a server already waiting in its receive and to one not yet;
- the same refusals.

Only ipcparts-test ran it, as its last step. ipcbench-test, which boots x86-64 and AArch64 on 1 and 2 CPUs, ran `all`, which measured `channel_reply_receive` but never checked its answers. A wrong answer on 2 CPUs, or on AArch64 alone, would have shown nowhere.

`ways` stays out of `calls`: ipcparts-test traces `calls`, and must not see `ways`' calls in its trace (the reason `ways` was kept apart).

## What changed

- **ipcbench:** `all` ends with `ways()`, after its own server has quit, so the two servers never overlap. `all`'s exit status is now `ways`' (1 if the two ways differ). The usage comment says so.
- **ipcbench-test.sh:**
  - each of its four boots must print `ways`' line: "a request with a handle to a server waiting in its receive and to one not yet, and an answer by channel_reply_receive and by a send and a receive, gave the same answers";
  - "the two ways differ" fails the test with its reason, as the other failures do.

## Bugs

None found.

## Tests

- To run when the machine is free: the x86-64 and AArch64 user checks, and ipcbench64-test (4 boots).
- **Its time on AArch64 under emulation is the open question:** that boot's limit is 60 s, and `ways` adds its 16 KiB answers. If it does not fit, the limit is raised with the time measured, not guessed.

## The goals

Every way a server can answer gives the same answers, checked on every machine and CPU count the benchmark boots.

## Testing note

Boot steps for MaK (x86_64): `make run64`, then `with programs ipcbench all`. The last lines before `done in` are `ways`' "...gave the same answers..." line. Automated: `make ipcbench64-test`.
