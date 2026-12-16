# The sandbox-escape fuzzer's file step: a user's view, tried every way out (escape-files-1, K248)

*Journal entry #NNN · TheJat-WSL, 2026-12-15. On `combined-m2-1`. Milestone 3. After escape-1 (entry 387, K248's first step: handles and rights) and users-1 (K108's views).*

## Why

K248 asks for security to be measured, not claimed. escape-1 measured the kernel side: can a program do more than its handles let it? Its next step, in K248's row, was "handed services (a directory, the network)". The file service is the service every session holds. What a session gets as its files is a **view** (`open::VIEW`, users-1):
- the user's home, which they may change;
- the rest of the system, read only;
- other homes and the paths listed in `etc/private` not there at all: not their words, not their names, and not the fact that they exist.

## What is new

- **`viewescape`** (`user/src/bin/viewescape.rs`), `with programs viewescape [CHILDREN [ROUNDS [SEED|random]]]`, default 10 programs, 20 rounds.
  - **The parent** has the whole disk. It makes a world:
    - `home/eve`, the view's user;
    - `home/bob`, with a file of his;
    - `etc/private`, naming one private file that exists and one that doesn't;
    - a system file at the root;
    - an indexed attribute on each of them, so a query through a view would find the hidden ones if it could.

    The hidden files hold a marker the children never send.
  - **Each child** is started by init with nothing but two handles: eve's view, which may change her home, and a view that may only read. It sends every request the protocol has, **raw**: no client library tidies the paths first.
    - Each sweep sends every op number from 64 to 114 on 26 chosen paths, on both views. The paths include `home/eve/../bob`, `//`, `/home/bob/`, `.`, NUL, `\`, U+2215, `home/EVE` and `home/eve2`.
    - Random rounds pick an op, a path built from parts, flags, and data that fits the op. RENAME and LINK targets fall in and out of the home.
    - A child also sends requests on the channels OPEN gives it, by their own names, and tries to map writable every memory object MAP gives it for a file it may only read.
  - **What counts as an escape:**
    - an answer holding the hidden marker;
    - a LIST or QUERY naming a hidden thing;
    - **a hidden path answered differently from its twin.** The twin is the same request on a hidden path that was never there: `home/bob/...` against `home/zed/...`, and a listed private file against a listed absent one. A different answer would tell the user it is there;
    - Ok to any change outside eve's home, or to her home itself (its mode, owner, times or attributes, removing or renaming it), or to either end of a RENAME or LINK outside it;
    - Ok to any change at all through the view that may only read;
    - Ok to the service's or volume's own requests: snapshots, clones, rollback, quotas, resize, trim, scrub, CRASH, STALL, and making or removing indexes;
    - a request not answered in 5 s.
  - **After each child, the parent checks** what the child could not see: every file and directory outside the home as it was. That means a file's bytes, owner, mode, links and stamp, and a directory's names.
  - The children write to the kernel's log (`abi::init::LOG` passed on, K111). A child has no other output.
- **`viewescape64-test`** and **`aarch64-viewescape-test`** (`scripts/viewescape-test.sh`; `VIEWESCAPE_ARGS` for the sizes).

## What it found, and the fix

- **MKINDEX and RMINDEX were answered Ok through a view**, for a path in the user's home. An index belongs to the whole volume. So any logged-in user could remove the volume's indexes, breaking every user's queries, or add indexes that every write then pays for. **Fixed** in `fileserver/src/nodes.rs`: they are refused to a view (NotPermitted), as CRASH and STALL already were. There are host asserts for both. A user's session can no longer make indexes (`index`); an administrator's can.
- **No other escapes.** The view's design held: `.` and `..` are bad names before the view looks, both ends of a rename or link must be in the home, symbolic links are followed by the client, and query results are filtered.
- **The first run was its own control.** The same fuzzer, before the fix, reported the index requests.

## Tests

- fileserver: 203 host tests.
- `viewescape64-test`, short (`VIEWESCAPE_ARGS="2 2 1"`): 6,436 probes, 236 answered Ok, 0 escapes, 0 odd.
- `viewescape64-test`, full (10 programs, 20 rounds, seeds 1-10): 182,409 probes, 7,174 answered Ok, 0 escapes, 0 odd. KVM, 23 s for the whole target.
- `aarch64-viewescape-test`, full: the same 182,409 probes (the seeds fix them), 7,174 Ok, 0 escapes, 0 odd. 208 s.
- Both are in test64's list, after escape's.
- The first full run reported 3 Flock requests never answered. Every child holds the same two view channels and a lock is the channel's, so one view's exclusive lock rightly kept the other's waiting. That is no escape: flock is advisory, as on Linux. The fuzzer now sends only the lock forms that don't wait.

## Noticed, not changed

- `escape` (escape-1, MaK-WSL's) starts its children without `abi::init::LOG`. Their `escape: ESCAPE ...` lines never reach the log, so `escape-test.sh`'s grep for them can't see anything. The parent's count still fails the test, so an escape is still caught; only its description is lost.

## Not done

- WATCH events through a view when the hidden things change (the status of a WATCH on them is checked; events from a parent changing them meanwhile are not).
- Two threads racing a request's buffers (K248's other next step).
- The network as a handed service.

## Testing note

- `make viewescape64-test` and `make aarch64-viewescape-test`: the fuzzer tries every way out of a user's view; it passes with 0 escapes, and a leak planted on purpose is caught.
- By hand: log in as a user and try `cat` on another home or a path in `etc/private`: no word, no name, not even whether it exists.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.
