# k125-design-1: per-client channels, designed (K125's limit per program)

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1218-fix-1 (96e0168f8). Docs only: `docs/design/per-client-channels.md`, K125's row.*

## Why

K125's last part, a limit per program on windows, needs the display to tell its clients apart. Today every program that looks up "windows" gets a copy of one channel, and the kernel does not say who sent a message. The row gave the fix to the registry (the services lane, mine), and no design had been written.

## What changed

- **The note:** a service may be registered `per-client`. A LOOKUP of such a name makes a fresh channel pair: one end goes to the service, with the asker's namespace number, its root (the namespace it was narrowed from, followed back to init's or login's), and its label; the other end goes to the asker. Limits can then be kept per namespace and per root, which a program cannot forge or escape by looking up twice or narrowing.
- **The plan:** the work by lane (registry: mine; service-file words and the display: MaK-WSL's), and three questions for review.
- **K125's row** points to the note.

## Bugs

None: no code.

## Testing note

No code, so no tests. The note's claims about today's registry were checked against `registry/src/lib.rs` (LOOKUP answers with a copy of the registered handle) and `registry/src/table.rs` (a namespace has a label and a narrowed flag, and no parent yet).
