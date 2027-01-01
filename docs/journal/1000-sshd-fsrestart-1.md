# sshd-fsrestart-1: sshd-test restarts the file service under sshd, then logs in again (spawn-10's kept handles, MaK-WSL's ask)

*Journal entry #1000 · TheJat-WSL, 2026-12-18. On full-1219-fix-1 (TheTaaJ f25643920, TheKernel 0c2b8b6). TheKernel: kernel64/scripts/sshd-test.sh.*

## Why

spawn-10 keeps one handle to init and one to the file service in each process, from its first start (`taaj::start::kept`). When a service has been started again, its kept handle is dead, and `kept_again` looks it up afresh. manydev64 covers that in `taaj::start` with init restarted (mailbox 387). Nothing covered:
- libc's posix_spawn path;
- a restarted file service.

sshd is long-lived and starts its sessions through libc, so a step in sshd-test covers both.

## What changed

- **sshd starts in the background:** `sshd -h /hostkey -a /authorized_keys -n 7 &`, so the shell can still take a command while it serves.
- **The restart:** after the host's six connections (once sshd has logged status 127's), the machine is typed `service restart fs`, waits for `[fs] ready` after it, then `echo fs: restarted`.
- **The seventh connection:** the host's side waits for that line, then logs in a seventh time with `echo after fs restart`. Its status must be 0 and its output exact.
- **The end:** sshd must end after seven connections.

## Bugs

None found. This adds coverage only.

## Testing note

- sshd64-test passed (x86_64). Its log has `[shell] ran "service restart fs"`, then `[fs] ready: TaajFS on the disk ...` again (mounted in 1.7 ms), `fs: restarted`, `sshd: 10.0.2.2: running "echo after fs restart"`, and `sshd: 7 connections served`.
- aarch64-sshd-test passed.
- This base's libc looks init and the file service up at every start (spawn-10 is not in it). The kept-handle path itself runs when spawn-10 and this are together, in tonight's batch (full-1220).
