# The file chooser kept to the session's own view, and started in its home (chooser-session-1)

*Journal entry #862 · MaK-WSL/sched, the night of 2026-12-16. On `k267-users-1`. The night's list, item 6 (K279: the chooser starts at the user's home). Doing it showed a security hole in the same service, fixed first. The user's standing order for the night: develop, test each branch, push, no merges; "build as per the OS goals".*

## Bugs

1. **A user could open or overwrite any file on the disk through the file chooser.**
   - **Evidence:**
     - The chooser (K279) is one service for the whole machine, holding the whole disk (`grant files.out send`).
     - A user's session (K108) is given `windows` (USER_NAMES in `shell/login.rs`), so a user's programs open windows. Their Open and Save go through the display to that one chooser.
     - Nothing in the chooser looked at who was at the keyboard.
     - **Control (the second boot of `chooser-test.sh` below, run with the view taken out):** with bob at the keyboard, edit's Ctrl+O, up to `/home`, `ann`, Enter, `secret.txt`, Enter gave:
       ```
       [chooser] choice 1: picked /home/ann/secret.txt
       [edit] opened secret.txt through the chooser: 2 lines, 13 bytes
       ```
       Ann's home is mode 700 and isn't in bob's view at all. The same way leads to `/etc/private`, or to a save over a system file.
   - **Cause:** chooser-1 was built before K108's users existed. Its doc said where it starts is "the top at first: there are no users' homes until K108". When users came, the chooser's reach was never cut down to the user's.
   - **Fix:**
     - **`users::session` (new, host-tested):** `/var/session`, one line, `user home/NAME` or `admin home/NAME`. Parsing is strict: anything else isn't a session.
     - **The log-in (`shell/login.rs`):** writes it when a session starts and removes it when it ends.
       - A user's session isn't started if it can't be written, because the chooser would then not know to keep them in.
       - A file left by a crash only keeps the chooser to that user's view until the next log-in.
       - `/var` is read-only in a user's view: a user can read who they are, not change it.
     - **The chooser:** for each choice, reads the file.
       - For a user, it opens their view: `open::VIEW` on their home, exactly what their session's `files` is. It lists, opens, saves and later renames the save through that view. A save remembers the view it was picked through.
       - An administrator's choices, and a machine with nobody logged in, use the whole disk, as their shells do.
       - A session file that can't be read, or a view that can't be opened, refuses the choice. A user never gets the whole disk.
   - **Proof:** below.

## K279's rest: the starting folder

A new session's first choice starts in its home, and after that the folder last used in that session; a different session starts in its own home again. The chooser's doc no longer says there are no homes.

## Tests

| Test | Result | What it showed |
|---|---|---|
| `users` host tests | 13 passed | `session::format`/`parse` round trip; nothing else is a session (`user home/Bob`, `user /home/bob`, two lines, `root ...`, `user etc`, ...) |
| `chooser64-test` | passed (87 s) | A new second boot: `/var/session` says bob, `/home/ann/secret.txt` and `/home/bob/mine.txt` on the disk. Both choices `starting in /home/bob`; the walk to ann's file goes nowhere (`choice 1: cancelled`, no line naming her file); `mine.txt` opened through bob's view. The first boot (machine, no session) unchanged |
| the control | **failed**, as it must | With the view taken out of the chooser: `picked /home/ann/secret.txt`, and edit opened it |
| `users64-test` | passed (155 s) | `cat /var/session` says `user home/bob` in bob's session and `admin home/ann` in ann's |
| `chooser-view64-test`, `chooser-media64-test` | passed (18 s, 23 s) | The other choosers' paths, no session |

## Not done here

- **Two sessions at once** (a log-in on two terminals) share the one chooser. The file says the last one to start. That fails safe while a user's session is the latest, and over-grants in one case: an administrator logs in after a user, and the user's still-open programs choose through the whole disk. A chooser per session (started by the log-in, holding the session's `files`) would end that; it needs the display to route choices by session. Written up as a follow-up for the desktop lane.

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.
