# The night runner survives GitHub dropping it; queue-check runs the tests that type a changed program (night-checks-2)

*MaK-WSL/sched, 2026-12-09. The user's yes (2026-12-09) to fixes from the night test of 2026-12-08: of its five branches, word-move merged (entry 356); desktop-3 and shell-4b failed; arch-riscv64 and sched-7 were never run, because the runner crashed.*

## What was missing

- **A network error the runner did not know.** While the runner waited for a fix to shell-4b, GitHub closed its ssh connection, and the runner crashed at 00:29:
  - the call was `git ls-remote origin refs/heads/shell-4b`, from `heads_of`;
  - git's error: "Connection to github.com closed by remote host.";
  - `run` tries a git call again for ten minutes only when its error matches `NETWORK_FAILED`. The pattern had "Connection closed by" (sshd's wording), but not this one (the ssh client's).

  The runner stopped, and the last two branches in the queue were never tested.
- **A report line that said more than the runner does.** When nobody pushed a fix within `--wait`, the report said "the branches after it are not run". In fact `night_queue` passes over only the branches stacked on the failed one (`after=`); branches on main are still run. On 2026-12-08 the runner went on from desktop-3 to shell-4b, as designed, against what its own report said.
- **queue-check missed the parts that type a changed program.** `tools/touched-parts.py` chooses a part only when its Makefile rule, or a file the rule names, changed:
  - shell-4b changed only sh's source (`libc/src/sh.rs`, `sh_system.rs`), so queue-check ran just boot64-test and aarch64-test;
  - `pipe-test.sh` types `sh -c 'a &'` and checked that sh refused it. With shell-4b, sh runs `&`, so pipe64-test and aarch64-pipe-test failed, both tries, in the night.

## What was done

**`tools/night-test.py`:**
- `NETWORK_FAILED` now also matches:
  - `Connection to HOST closed`;
  - `closed by remote host`;
  - `Broken pipe`;
  - `ssh: connect to host`;
  - `Operation timed out`.

  These are the ssh client's words when the connection goes. A refusal of the key ("Permission denied (publickey)") still does not match: trying again would not help, and the runner stops at once, as before.
- The report line now says what happens: "the branches stacked on it are not run; the others are".

**`tools/touched-parts.py`:** a fourth reason to choose a part. One of the scripts its rule names (`kernel/kernel64/scripts/X.sh` or `tools/X.sh`) types, at TheTaaJ's prompt, a program the branch changed:
- the typing is matched as `keys 'NAME ...'` or `with programs NAME`;
- a program's source is `user/src/bin/NAME.rs`, or `user/src/bin/NAME/`;
- sh's source is `libc/src/sh.rs` and `libc/src/sh_*.rs`.

The new rule was checked on two changes:

| The change | Parts now chosen, besides the two always run |
|---|---|
| shell-4b as it was queued (only sh's source) | pipe64-test and aarch64-pipe-test (`pipe-test.sh` types `sh`) |
| a change to `httpd` | kill64-test, lossy64-test, aarch64-lossy-test, http64-test, aarch64-http-test |

The runner's copy (`~/.cache/taaj-night/night-test.py`) is replaced with this one before tonight's run.

## Bugs

**The runner crashed on a dropped ssh connection** (the night of 2026-12-08):
- Evidence: the traceback ends `RuntimeError: git ls-remote origin refs/heads/shell-4b: Connection to github.com closed by remote host.`, at 00:29 in `run-20261208.out`. There was no "the network failed ... again in 60 s" line before it.
- Cause: `NETWORK_FAILED` lacked this wording, so `run` raised at the first failure.
- Fix: the pattern above.
- Proof: the pattern matches the night's exact message and does not match "Permission denied (publickey)", checked in Python against the compiled pattern.

**The report said branches after a failure are not run** (the same night):
- Evidence: the report's line for desktop-3, "no fix pushed for 60 min: the branches after it are not run", is followed by shell-4b's run.
- Cause: the wording. `night_queue` was right: it skips only branches with `after=` the failed one.
- Fix: the wording.

**queue-check did not run the pipe tests for a change to sh** (shell-4b):
- Evidence: shell-4b's queue-check ran boot64-test and aarch64-test only, and the night failed pipe64-test and aarch64-pipe-test on it.
- Cause: touched-parts.py looked only at what a rule names, not at what its script types.
- Fix: the fourth reason, above.
- Proof: on shell-4b's original change, it now chooses both pipe tests (table above).

## Not done: written down for TheJat-WSL (the network lane)

aarch64-lossy-test failed desktop-3 twice in the night, each time in a different way:
- first try: httpd logged "10.0.2.2 sent no request" for the first connection, and the host's first fetch failed;
- retry: all three GETs were served whole by httpd's count, but the third reached the host cut off at 868,299 of 1,048,576 bytes. That points to the close while data is still unacknowledged, under 10% loss.

The same test passed 3 of 3 in TheTaaJ-sched on main, on desktop-3 alone, and on the night tree's exact merge commit (`5e94275d`, TheKernel `b31d27f`). So it is a flaky test of TCP, not desktop-3's fault. The logs are kept in `~/diag/lossy-20261208/` on MaK-WSL.

## Testing note

How each fix was checked (the Bugs section above has the evidence):
- `NETWORK_FAILED` (`tools/night-test.py`): checked in Python against the compiled pattern. It matches the night's exact message, "Connection to github.com closed by remote host.", and does not match "Permission denied (publickey)", where the runner must stop at once.
- `tools/touched-parts.py`'s fourth reason: run on shell-4b's original change (only `libc/src/sh.rs` and `sh_system.rs`), it chooses pipe64-test and aarch64-pipe-test, whose `pipe-test.sh` types `sh`. On a change to `httpd` it chooses kill64-test, lossy64-test, aarch64-lossy-test, http64-test and aarch64-http-test.
- The night runner: the next night run uses this copy (`~/.cache/taaj-night/night-test.py`). A dropped ssh connection should give "the network failed ... again in 60 s" and a retry, not a traceback.
