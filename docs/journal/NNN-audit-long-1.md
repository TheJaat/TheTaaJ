# audit-long-1: a long audit record stopped the audit log for good

*Journal entry · TheJat-WSL, 2026-12-22. On main 3eef8ec80. One program's change: user/src/bin/auditd.rs.*

## Why

boot64-test failed twice on hostkey-1 (K185 step 7, the machine's host key in keyd) with "running programs left processes, threads or channels behind": the last `ps` had one thread less, and auditd "ended (0)". After boot64 makes init start again, the log showed, at a new tab's shell:

    [process] 66 "auditd" exited with code 0
    [init] auditd ended with code 0 - restarting it
    ... (5 times)
    [init] auditd ended (code 0) 5 times in 30 s - giving up on it

The registry tells the audit log who was given what (`tell` in registry.rs): one record, "registry: " followed by its line, which for a shell is every name the shell may have. auditd received each message into a buffer of `1 + LINE_MAX * 2` bytes, 401. hostkey-1 put `keyring.host` among the shell's names, and the record grew from 391 bytes to 404. A message that does not fit stays queued (`BufferTooSmall`, abi), and auditd took any failed receive as its end and returned 0. Each auditd started again found the same record first and ended the same way, so init gave up on the audit log.

On main the record is 391 bytes, 10 to spare. MaK's settings-guard-1 adds `settings.admin` to the shell's names (406 bytes) and would have failed the same way. So would any later name, or a longer line from init.

## Design

auditd receives into a buffer of `MESSAGE_MAX` (the kernel's largest message, 16 KiB), made once before the loop, so any message the kernel carries fits. `servicefile::audit::clean` still cuts each record's text to `LINE_MAX` (200) bytes, at a character; a cut text now ends with `...` (`audit::CUT`), so a reader of the log sees there was more (MaK's question).

A failed receive can now only mean the channel itself is gone. auditd says so ("[audit] could not read a request: ...") and ends with 3 instead of a silent 0.

The registry is left alone. It may say more than an audit line holds, and the log keeps the first 200 characters, which is what a reader of /var/log/audit saw before.

## What changed

- user/src/bin/auditd.rs: the receive buffer is `MESSAGE_MAX`, allocated once; a failed receive is printed and ends auditd with 3.
- servicefile/src/audit.rs: `CUT`, and `clean` ends a cut text with it; servicefile/src/tests.rs checks 201 bytes, 150 two-byte characters and exactly 200.

## Bugs

- **auditd:** a record longer than its buffer stopped the audit log until the next boot. It held in practice only while the shell's names were few enough; one name more broke it. Any holder of audit.in (init, the registry) could stop it with one long record.

## Not done

- No test sends a record of a chosen length: only init and the registry hold audit.in, and no check program can. boot64-test's leak check is what found it, and is what shows it fixed (below).

## Testing note

- Under the lock, fix10, x86_64:
  - hostkey-1 (8d9696f38, TheKernel db23f0d) **without** the fix: `boot64-test` failed twice (runs at 01:46 and 02:07), each with auditd ending 5 times after init's restart and the leak check failing. The registry's line was 404 bytes.
  - hostkey-1 **with** the fix (af52fa45f): `boot64-test` passed. The registry's line was the same 404 bytes, auditd was started once ("[audit] ready" once) and never ended.
  - audit-long-1 itself (main plus the fix): `boot64-test` and `basics64-test` passed, auditd started once.
- The cut mark, on the host: servicefile's 35 tests pass.
