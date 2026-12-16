# A service stopped on purpose did not die of its request (crash-count-1: K148)

*Journal entry #830 · MaK-WSL, 2026-12-14. On `memory-manager-1`. Milestone 2 part A.*

## Why

Entry 297 gave the file services a record of the request in hand. A process that starts and finds one there counts a death for it, and a request with two deaths is refused until the next boot. The network service was given the record's page and did not use it (K148's rest).

## Bugs

1. **An ordinary request could be refused for good.**
   - Evidence: read in the code while giving the record to the network service. `service restart fs` ends the process wherever it is, also in the middle of a read. The next process finds that read in the record and counts a death. Twice with the same request in hand - the same file read by the same program, say - and that read is answered "refused" until the next boot. Never seen in a test: none restarts a busy service twice. A soak with faults (K214) does so all day.
   - Cause: the record cannot tell why the process ended. init can, and did not say.
   - Fix: when init has stopped a service, or it ended by SIGTERM, SIGKILL or a kill that was not its watchdog's, init takes the request out of the record before it starts the next. A watchdog's stop still counts: the request may be what hung it.
   - Proof: the host test `a_service_stopped_with_a_request_in_hand_did_not_die_of_it`.

## What else it does

- **The network service refuses a request that killed it twice**, on "net" and "net.admin". Not looked at: the sockets' and connections' own channels, and the frames from the wire. Hashing every byte that comes by would cost more than it gives.
- `net.admin` has a request for the test, Crash (23), as the file service has.

## Not done

- The drivers keep no such record (K148's rest).
- A frame from the wire that kills the network service would do so again.

## Testing note

- Automated: `cd servicefile && cargo test`; `make tcp64-test`'s `netsurvive` has the service die twice of one request, refused the third time.
