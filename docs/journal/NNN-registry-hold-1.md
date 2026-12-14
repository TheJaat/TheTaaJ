# A running program keeps its services when the registry crashes (registry-hold-1: K147, K148)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `soak-faults-1`. Milestone 2 part A: every service, init and the registry included, can be restarted without losing work.*

## Why

The registry tells each program where its services are, on a channel of the program's own with only the names it was given. init starts a crashed registry again and repeats the names it made itself. The channels the registry had made for programs the shell started were lost: such a program found its channel closed. A file it had open went on, but it could ask for nothing more, and a POSIX shell running then could start no command any more. The registry's own comment said so, as a limit.

## What it is

- **Each program's names are left in the registry's hold** (K146, what the file service does with open files): its channel, its label, and what each name means. A new registry takes them back. The program keeps the same channel and notices nothing.
- **After 0.2 s.** Most programs have ended by then, and starting one costs no more than it did.
- **The registry never waits for its hold.** init answers it, and init may be waiting for the registry: the answers are read as they come, beside the clients' requests.
- **A request in hand when the registry ended** is asked again by the library (`Services::call`), twice at most.
- **A request that ended the registry twice is refused** (K148's record, as the file service has it).

## Bugs

1. **A running program lost its services when the registry crashed.** Above. Evidence: the comment in `registry.rs`, and `docs/journal`'s entry on namespaces. Proof: `inithang64-test` crashes the registry while `namesurvive` runs.
2. **Any program could end the registry for good.**
   - Evidence: `registry crash` is a test, and the registry did it for whoever asked on any channel. Five times in half a minute, and init gives up on a service: then nothing can be found or started. Seen in the code while reading for bug 1.
   - Fix: only on a channel init made, which of those who would ask is the shell's. Another's request is said in the log and not done.
   - Proof: `namesurvive` asks for it, and the test checks that it was refused.

## Not done

- A program started less than 0.2 s before the crash still loses its channel.
- `net` and the drivers have no record of the requests they died serving (K148's rest).

## Testing note

- Automated: `cd registry && cargo test` (a namespace described and made again; bytes that describe none); `make inithang64-test` (the registry crashed after init itself was started again).
- By hand: `with files namesurvive &`, `registry crash`, `write crashed yes`: it says `both namespaces answer as before`.
