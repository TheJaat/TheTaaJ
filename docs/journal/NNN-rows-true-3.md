# K209's row marked Done: netinfo-1 merged as entry 777 (rows-true-3)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-17. On `j115-7`. Rows only.*

## What changed

- **docs/items/mak-wsl.md:** K209 (routes and interfaces from a program) is marked **Done**, with entry 777 (`netinfo-1`, merged in night-c1) and what it did.
  - Both halves of the item were done there: `netinfo` shows each interface and the routing table, and `route` changes the table through net.admin.
  - The row still said "After K57", and its lane row in docs/lanes.md was still open.
- **docs/lanes.md:** K209's row is out of the network lane.

## How it was found

Every item in my lanes was checked against the commit subjects on main. Most matches were earlier steps of items not yet finished. These were read but left as they are:
- **K181:** aes-ni-1's "Not done" says the AArch64 half waits on a way for a program to learn the CPU's features (a request to MaK-WSL, arch).
- **J102** may be complete now that `pkg-rollback-1` is merged. That was MaK-WSL's step, so I asked them to mark it rather than doing it myself.

## Tests

`tools/lanes-check.py`: "141 open items; 131 rows in 14 lanes; 22 named as not in a lane", every open item in one lane.
