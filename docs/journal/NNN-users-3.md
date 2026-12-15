# Users and login (users-3: K108's third step)

*Journal entry #NNN · MaK-WSL, 2026-12-15. On `users-1`. Milestone 3. The design: `docs/design/users.md`. Being built: this entry grows with each step.*

## Why

users-1 gave the file service a user's view. users-3 is what makes users: the user list, passwords, the log-in, and the session started with the view. Step 2 (users-2, the registry's Give, TheJat-WSL) gives the session its names.

## What is new so far

- **The `users` crate** (host-tested, nothing of TheTaaJ's in it):
  - the list `/etc/users`: `NAME:NUMBER:ROLE:HASH`, the hash in the PHC string form other systems write. A home is always `home/NAME`, not kept;
  - a damaged line, a name or number twice, no administrator, or over 1000 users: the whole list is damaged, never a line passed over;
  - Argon2id at 64 MiB and 3 passes for a new password (TheJat-WSL's point 7); each line keeps its own, `outdated` says when to write it again;
  - waits after a wrong password per name, 1 s doubling to 60 s. An unknown name is refused the same way, after the same Argon2id work against a fixed hash (point 6);
  - `start`: open only if no list, old list or mark was ever there; otherwise a log-in from the list or its previous version, or damaged (point 4);
  - `add` (the first user is an administrator), `remove` (never the last administrator), `set_password`, `private_list`.

## How I checked it

- `cd users && cargo test`: 12 tests.
- The hashes agree with two other implementations: two PHC strings made on the host, one by PHP 8's `password_hash` (the reference libargon2) and one by OpenSSL 3.5's `openssl kdf ... ARGON2ID`, which agree with each other.
- Time on the host (release, one core): 8 MiB × 3 passes 14 ms, 19 MiB × 2 passes 27 ms, 64 MiB × 3 passes 144 ms.

## Testing note

- Automated: `cd users && cargo test`.
