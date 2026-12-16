# Tab completes users' names, for an administrator only (k267-users-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `pkgboot-kept-1`. The night's list, item 5: K267's last part. The user's standing order for the night: develop, test each branch, push, no merges.*

## Why

K267 asked for completion of "options and arguments per program, variables, users and services". shell-6 and shell-9/13 built everything but users. This branch adds them, under the K108 decisions: users see the system read-only, and one user's shell is not shown the others.

## What changed

- **`lineedit::complete`:**
  - A new kind, `users` (`1 users` in a description). `Sources::users()` gives nothing by default.
  - Built-in descriptions for the user commands:
    - `userdel` and `passwd`: one user's name;
    - `useradd`: `--admin` (a new name has nothing to complete);
    - `users`: nothing.
- **The shell (`users_for_tab` in `shell/login.rs`):**
  - `/etc/users` is read once, with no retries: a Tab must not wait on a slow disk, as the log-in may.
  - Only the names leave it, and the bytes read (hashes among them) are wiped.
  - Through a user's view the list isn't there, so a user's Tab offers no names. Only an administrator's shell, or the first one before any user exists, sees them, which is exactly who may run these commands.

## Bugs

1. **The first build failed:** `duplicate definitions with name user_names`. `login.rs` already had a `user_names` (the registry names for a session). Renamed mine to `users_for_tab`. Caught before anything ran.

## Tests

| Test | Result | What it showed |
|---|---|---|
| `lineedit` host tests | 61 + 67 passed | New: `userdel ` offers `ann bea bob`, `passwd b` offers `bea bob`, one name only, `useradd -` offers `--admin`; a source that may not read the list (a user's shell) offers nothing |
| `users64-test` | passed (185 s) | In ann's administrator session the test now types `passwd b` and Tab: the shell ran `passwd bob ` and changed bob's password, which the rest of the test relies on |
| `boot64-test` | passed (569 s) | The shell's own Tab checks (shell-6, -9) |

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
