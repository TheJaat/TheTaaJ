# Either machine: whoever is free

*Part of the work list. The rules, who is doing what now, and what waits for the user are in [`docs/who-does-what.md`](../who-does-what.md); the lanes in [`docs/lanes.md`](../lanes.md).*


| # | Item | Size | Notes |
|---|---|---|---|
| E1 | `fsck` for TaajFS: check and repair a damaged disk | M | **Done (entry 282)**: `taajfs::check` checks every block (both slots, checks, bounds, loops, sizes, links) and the free map against the tree; repair by copy-on-write commits (damaged entries removed, the map rebuilt, the other slot taken if the root is lost); `tfstool fsck IMAGE [--repair] [--upgrade]`, run on the host |
| E2 | Services that crash on one "poisoned" request again and again: give up on that request | S | Era 23's K148 **Done (entry 297, K148)** |
| E3 | A watchdog for the shell, init and the registry | S | Era 23's K145 and K147 The registry's part done (entry 297, K145); init's is K147; the shell answers no requests, so there is nothing to ask it **init: done in `init-hang-1`** - a hung init is stopped by keeper and started again. Nothing is left: the shell answers no requests **State (rows-true-mak-1, agreed with TheJat-WSL in mailbox 290/292/194, 2026-12-15)**: **Complete** (agreed): services-2 (297), services-4 (299), `init-hang-1`: the shell, init and the registry watched and restarted. Left only a new init hanging before its first ALIVE. In TheJat-WSL's lane: to be marked Done when it is taken out of that lane (mailbox 293) |
| E4 | A redirected file written in one commit, not one per message | S | **Done by J71 (entry 226)**: what waits on an output stream is added in one commit, and with the requests waiting with it |
| E5 | Swap to a disk file | L | Later; with Era 16's K89. **Done (entry 307)**: `swapd` and its protocol (`idl/swap.idl`), `taaj::swap::Swap`: a paged object whose pages the kernel sends to swapd before it drops them, kept in /var/swap and read back when touched; `swap64-test`, `aarch64-swap-test` (160 MiB on a 192 MiB machine). Swap for every program's own memory is K208 |
| E6 | TheKernel standalone (not needing `heap`, `virtio`, `console`, `user/` from the parent) | M | |
| E7 | The 32-bit kernel booted again, or retired officially | S | Decide with the user |
| E8 | Users' documentation: a "how to use TheTaaJ" page for the website | S | **Done (entry 145)**: `docs/using-taaj.md`, linked from the README - what is on `main`; kept up to date by the steps that change what a user sees |
