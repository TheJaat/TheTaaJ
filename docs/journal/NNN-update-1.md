# System updates: a set switched whole, kept, rolled back (update-1)

*Journal entry #NNN · update-1, J102's first step, written on TheJat-WSL, 2026-12-12. Stacked on repo-1 (J101). The first step of J102 that needs nothing of MaK's; the kernel through A/B (K132) and init's fallback after a failed boot are not in it.*

## Why

repo-1 made `pkg update` fetch newer packages from a signed repository and put them in use. It did not make an update safe to take. The old packages were removed as soon as the new list was in place, so a new set that turned out broken left nothing to go back to. J102 says: "the previous version kept until the new one has run", and on packagefs an update is "a new `active` list, the old one kept until the new set has booted". This step does that for everything packagefs shows: the services, libc and the programs, as packages.

## What it is

- **`pkg::switch`** (new), behind a five-call `Disk` trait (read, write, rename, remove, list files), so that the host can cut it off at every step:
  - `switch(disk, new, keep)`:
    - the new set's packages are on the disk first (the caller copies them, each under `.part`, renamed);
    - with `keep`, and no set kept yet, the old list is copied to `active.previous` (written as `active.previous.new`, renamed);
    - then the new list replaces `active` (as `active.new`, renamed).
  - `rollback`: `active.previous` renamed over `active`, one step.
  - `confirm`: `active.previous` removed, one step.
  - `collect`, after each change: removes every package file (`NAME-X.Y.Z.pkg`, or a `.pkg.part` a cut copy left) that neither list names. It reads both lists first, and removes nothing if either cannot be read.
- **`pkg`:**
  - `pkg update` switches with `keep`. It says `the set before is kept (...): pkg confirm once this one has run, pkg rollback to go back`.
  - `pkg rollback` puts the kept set back, and its update's packages go.
  - `pkg confirm` lets the kept set go, and its packages go.
  - `pkg list` shows the kept set, if there is one.
  - `pkg add`, `pkg remove` and `pkg fetch` switch without keeping (as before), and they now go through `collect` too. So they never take a package a kept set needs.
- **Which set is kept:** an update made while a set is kept keeps that one, not the set in use. The set kept is always the last one confirmed. A set never confirmed is never the one to go back to: if 1 → 2 is not confirmed and 2 → 3 follows, rollback goes to 1, and 2's packages go.

The packages service needed no change. It already reads `active` whenever it changes and at every boot. `active.previous` is only pkg's.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What "has run" means | `pkg confirm`, said by a person (or a later script) | The packages service confirming at its start, as the directive allowed: then a set that boots far enough to start that service, but is broken after, could not be rolled back. The two-boot test (update, reboot, *then* roll back) needs the old set kept across a boot. The service also has the disk read-only (`files.look`), on purpose: it shows packages, it does not manage them |
| The kept set's form | A second list, `active.previous`, beside `active` | A copy of the packages, or a directory per set: the packages are already kept whole, one file each; only which ones changes |
| Rollback | One RENAME of `active.previous` over `active` | Writing `active` anew from `previous`, then removing it: two steps, and a cut between leaves both lists the same set (harmless, but not one step). The mutant below shows the tests tell |
| The set kept by a second update | The older, last confirmed one | The one in use: an unconfirmed set would become the fallback |
| Clean-up | `collect`: every package file no list names, after each change | Removing only the files the change replaced (repo-1's way): a cut between the switch and the removal left those files for ever |
| A list not understood | Nothing collected | Collecting by the list that can be read: a damaged `active.previous` would let its packages go before anyone chose to |
| `confirm` with a damaged `active.previous` | It is removed, said as a set of nothing | Refused: it could never be put back, so keeping it only blocks the clean-up |
| `pkg add`/`remove` while a set is kept | They switch without keeping, and the kept set stays as it was | Each becoming a new kept set: a rollback after `pkg add` would then go back to the set before the add, not before the update |
| A TaajFS snapshot before the switch | Not in this step | snap-3's request 109: TaajFS has no snapshot call on this base to name in the record (Not done) |

## Bugs

None showed in this step. The host tests and all three boot tests (update64, and packages64 and repo64 again) passed on their first runs. That is not evidence on its own, so I checked that the tests can fail: nine mutants of `pkg::switch` (below), each caught.

One expectation changed, and it is not a bug: repo-test.sh's last check said no older hello may be left on the disk. With J102, the update from `two` keeps the set it replaced, hello 1.0.0 among it, until `pkg confirm`. The check now wants hello 1.0.0 there and hello 2.0.0 (never confirmed) gone.

## How I checked it

- **Host:** `cd pkg && cargo test --features audited`: 52 tests pass, six of them new in `switch::tests`:
  - `update_rollback_and_confirm`: both sets' packages kept while a set is kept; the rollback, then its update's packages collected; a second rollback refused; confirm, then the old set's packages collected; nothing but packages touched.
  - `the_set_kept_is_the_last_confirmed`: 1 → 2 → 3 keeps 1, and 2's packages go. A `pkg add`-like change keeps nothing of its own and takes nothing of 1's.
  - `nothing_collected_past_a_list_not_understood`: a damaged `active.previous` or `active` stops the clean-up. Confirm lets a damaged one go.
  - `cut_during_an_update`, `cut_during_a_rollback_and_a_confirm`, `cut_during_a_change_while_a_set_is_kept`. A disk in memory is cut at every step the change takes: a write left half done, a RENAME or a remove not made, everything after failed. After each cut:
    - the old set or the new one is in use, never anything else;
    - every package of the set in use, and of the set kept, is whole;
    - with the new set in use after an update, the old one is kept;
    - the next command's clean-up leaves no `.part`;
    - the change made again ends exactly as one never cut (the same files).
  - Clippy (1.100) is clean in the files I changed.
- **Coverage:** pkg 99.7% (floor 99).
- **Mutants:** 9 of 9 caught, by the `switch` tests alone:
  - the new list put in place before the old one is kept;
  - the kept list written in place, not renamed;
  - the list written in place;
  - a second update replacing the kept set;
  - the kept set not pinned by the clean-up;
  - the clean-up going on past a list it cannot read;
  - cut copies (`.pkg.part`) left;
  - everything in /packages collected (the trusted keys too);
  - rollback in two steps (write, then remove).
- **Boot:** `make update64-test` passes under the test lock: three boots of one disk each for x86_64 and AArch64. On both:

| Boot | Started with (the packages service, before anything was typed) | Typed, and what it said | The disk's /packages after (read by the host) |
|---|---|---|---|
| 1 | base 1.0.0, hello 1.0.0 | `pkg update /repo`: hello 2.0.0 and base 1.1.0 fetched and in use; `the set before is kept (base 1.0.0, hello 1.0.0)`; `pkg list` shows it kept | active, active.previous, both bases, both hellos |
| 2 | **base 1.1.0, hello 2.0.0** | `pkg rollback`: `back to the set before the update: base 1.0.0, hello 1.0.0`; the service shows that set at once | active, base-1.0.0, hello-1.0.0 |
| 3 | **base 1.0.0, hello 1.0.0** | `pkg rollback` refused (`no set is kept`); `pkg update /repo` again; `pkg confirm`: `the set before (base 1.0.0, hello 1.0.0) let go, 2 package files removed`; `pkg list` shows no kept set | active, base-1.1.0, hello-2.0.0 |

- **Again, the tests this changes:** `make packages64-test` (pkg add, replace and remove now go through `collect`) and `make repo64-test` (updates now keep a set) pass on both CPUs.

## Not done

- **The kernel through A/B** (K132, Era 21): MaK's. The kernel is not a package yet.
- **init falling back by itself** after a new set fails to boot: init's (MaK's file). The pieces are here: a set kept, and `pkg rollback`. init would run the rollback when a boot does not reach a mark, and a successful boot would run `pkg confirm`.
- **A TaajFS snapshot before the switch** (snap-3's request 109): this base has no snapshot call. Once there is one, `pkg update` would take it before the switch and name it in a record beside `active.previous`.
- **An update record:** who updated, when, from which index. The seen record (`/packages/seen/NAME`, repo-1) holds the index's sequence, but nothing links a kept set to it.
- **Cuts on the machine itself:** the cut tests are on the host, at every step, with the RENAME as TaajFS makes it (one step). On the machine, the boot test reboots between steps, not in the middle of one.

## Testing note

- `cd pkg && cargo test --features audited switch` runs the switching tests, the cut ones among them.
- `make update64-test` boots each CPU three times on one disk: update, reboot, rollback, reboot, update again and confirm. Logs: `build/update64.log.x86_64.1` … `.aarch64.3`.
- `make repo64-test` (repo-1) now expects hello 1.0.0 still on the disk at its end: it is in the set its first update kept.
