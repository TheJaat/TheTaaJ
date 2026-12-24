# login-dummy-1: a shell's start hashes nothing for the log-in - power64's second boot ran out of its minute

*Journal entry · MaK-WSL, 2026-12-24. On main (1966dc74d). The users crate (`Logins`); the shell's log-in is unchanged.*

## Why

power64-test's `pc-reboot` failed in round 3's full test, in its rerun, and in every diagnosis run: "the second boot did not get as far as the shell".
- **Main fails too:** 6 of 6 runs on main 1966dc74d, alone on the machine.
- **The kernel from before r2-test-1 fails too:** 4 of 4, with main's user programs.
- It passed in round 2's full test (2026-12-23 20:23Z), failed in m5-full (11:59Z), and failed in every run since 01:57Z on 2026-12-24. That is the same code; only the host's load changed (rustc and full tests beside it).

## Bugs

1. **Every console shell made an Argon2id hash at start that nothing used.**
   - **Evidence:**
     - Trace lines with the tick, in the test tree only (not committed). The second boot's shell got as far as "before log_in" (tick ~650-830) and no further within the budget, three runs of three.
     - In the first boot the same step took 267 ticks, 2.7 s: from tick 901 to the first lookup inside `log_in`, at 1168.
     - Between the two, only `Logins::new(users::NEW_PARAMS)` runs. It hashed "no user has this password" with the new-password settings: 64 MiB of memory, 3 passes.
     - The other services' late lines (the DHCP address, the terminal told its size) were missing too, because the machine's two CPUs were busy with it.
   - **Cause:**
     - `Logins` kept a hash to check unknown names against, so that a refusal takes as long whether the name is there or not (K108).
     - It was made when `Logins` was made, at every shell's start, though with no users made (the usual case) no name is ever asked for.
     - On a busy host the 64 MiB pass took longer than the test's minute for two boots.
     - The earlier "a key unsticks it" was a coincidence of timing: runs that kept the machine 90 s or more all got there.
   - **Why the second boot took so much longer than the first** (2.7 s, against more than 40 s) is not found. Both boots had the same memory map and free frames. It is worth a look as its own question: one program's 64 MiB of first touches on a 512 MiB machine with swapd running.
   - **Fix:**
     - `Logins` keeps only the parameters.
     - An unknown name's password is hashed at its attempt with them: one Argon2id run, as a user's `check` makes one.
     - The time a refusal takes is the same as before, and a start costs nothing.
   - **Proof:** Tests.
2. **aarch64-clang-test read packages' line only at the start of a line.**
   - **Evidence:** round 3's full test and its rerun, with this fix in: "the libc package is not in use at /system". The log had `taaj:/> with re[packages] in use at /system: libc 0.1.0, libc-dev 0.1.0`.
   - **Cause:** the shell is ready sooner now, so the test types its first line while packages is still saying its own. The line came inside the echo, and clang-test.sh's two checks were anchored with `^`.
   - **Fix:** both checks match packages' line anywhere in a line (TheKernel, clang-test.sh), as check-boot.sh's cprimes count was made to (2026-11-25). The line's text is its own, so it matches nothing else.
   - **Proof:** `make aarch64-clang-test` on round 3's tree with the fix: passed, its log again `taaj:/> [packages] in use at /system: libc 0.1.0, libc-dev 0.1.0`.

## Tests

- **Host:**
  - users: 30 tests pass, among them the new `logins_hash_nothing_until_an_unknown_name_is_tried`. It makes `Logins` with parameters Argon2id refuses, which `Hash::new` would panic on, so the old code fails it.
  - `an_unknown_name_is_answered_as_a_wrong_password` and the wait tests pass unchanged.
  - users clippy: the 3 warnings it had before, no new one.
- **power64-test**, the repository's own test unchanged, on round 3's tree (night-r3-1 with nmi-tables-1) plus this fix: 6 runs of 6 pass on a loaded host (load ~10 of 16 CPUs). The second boot's `log_in` reached its first lookup in the same tick it began. Without the fix, the same tree and host failed 3 of 3, and main 6 of 6.

## The goals

A boot does no work that nothing asks for: the shell's prompt comes when its services are there, and not 2.7 s of CPU later (K259, boot in about a second).

## Testing note

Automated: `cd users && cargo test`; `make power64-test`, several times, best with the host busy.
