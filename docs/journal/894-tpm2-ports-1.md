# tpm2's swtpm tests no longer cross each other (tpm2-ports-1, K182)

*Journal entry #894 · TheJat-WSL, the night of 2026-12-16 to 17. On `j115-4`. A fix to k182's tests, reported by MaK-WSL (mailbox 315): `kernel64-test` failed in tpm2 with `Transport("Connection reset by peer (os error 104)")`, in a different swtpm test each time.*

## Why

`Swtpm::start` (tpm2/src/tests.rs) picked a free port P by binding `127.0.0.1:0` and closing it, then gave swtpm P for its server and P+1 for its control channel. Nothing checked that P+1 was free, and the readiness check only connected to P. The tests run on parallel threads, so one test's P+1 could be another's P: one test then talked to another's swtpm, or swtpm failed to bind and the check found somebody else's listening on P.

## What it does

- **The pair of ports is picked as a pair:** both P and P+1 must bind (`two_free_ports`).
- **Picking and starting happen under one lock** (`ONE_SWTPM`), until swtpm answers on **both** ports. A port swtpm has bound is not handed out again, so the next pick cannot return it. The lock is not held while a swtpm lives: one test (`a_sealed_secret_survives_a_restart...`) runs two at once.
- **swtpm that ends at once** (its port taken by another program between the look and its bind) is noticed (`try_wait`) and started again on a new pair, up to three times.
- A test that panics holding the lock does not stop the others (a poisoned lock is taken anyway).

## Bugs

- My first version held the lock for each swtpm's whole life. The restart test, which keeps two, waited for itself forever. It was caught on its first run (stopped, nothing else affected) and changed to the lock above.

## Testing note

- `cd tpm2 && cargo test --lib`, run 30 times on the old code: 9 runs failed. On the new code 50 times: 0 failed (15 tests each time, swtpm 0.10.1 installed).
- Without swtpm installed the tests are skipped as before.
- Automated: `kernel64-test` runs these tests; `RUST_TEST_THREADS=1` is no longer needed.
