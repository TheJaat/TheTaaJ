# A packet for an outside security review (security-1: K250, MaK-WSL's part)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, Track C's wave 4. One new document, `docs/security/review-packet.md`; no code.*

## Why

K250 asks for an outside security review. A reviewer new to TheTaaJ needs one place that says what we protect, from whom, what must be correct for that (the trusted computing base), how capabilities work, what to read first, what we already know is weak, how to build and test, and what we want answered. The security chapter (`documentation/16-security.md`) explains each mechanism; the packet is the reviewer's map of them.

## What it holds

1. What TheTaaJ is.
2. The threat model: attackers, what they can do, what stops them, what is out of scope.
3. The trusted computing base, by file.
4. The capability model in one page.
5. What to read first, in order, by file.
6. Crypto: which library for what.
7. How to build and run the tests.
8. Known weak spots and open items, each with its file and state - including K248/K249 (`escape-1`, TheJat-WSL), to be updated when it is merged.
9. The questions we want answered.
10. How findings are handled.

Every file it names was checked to exist on `main` (or names the branch it is on).

## Bugs

- **Found while writing it: every program that `uses system` could copy all of memory.** HIBERNATE_SNAPSHOT (branch `power-3`, not merged) asked the system handle for no right, and top, ps, temp, energy and sysinfo all hold that handle. Fixed on `power-3` (DEBUG, served as `system.debug` to `hibernate` alone; that branch's journal has the evidence and the proof). The packet's weak-spots table records it.

## Testing note

No code: nothing to boot. `python3 tools/ready-check.py` for the journal's form.
