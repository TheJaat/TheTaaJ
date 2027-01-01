# rows-m5-1: K201's rest written as a decision with its design, K285 (a key held for ever after kbd restarts), intremap64's leak check explained

*TheJat-WSL, 2026-12-22. Docs only, with no code change. TheKernel and TheBootloader are as on main.*

## Why

Three things agreed by mail (TheJat-WSL 391 and 392, MaK-WSL 511) that belong in the work list, not only in the mailbox:

- **K201's rest (child memory objects shared between processes) is not to be built.** Nothing would use it: TheTaaJ has no fork (libc's is ENOSYS by design), `MAP_PRIVATE` is done per process (entry 305), and sharing a file's pages between programs is a pager's work (K88). The kernel grows only for a user (the first goal). M5 named K201 and K87; both count as done for what they were for.
- **suspend64 found a lost key-up.** In TheJat-WSL's run of j115-11, a key repeated after kbd restarted ("zJJJJ..."): the key-up came while kbd was down. MaK-WSL called it a real bug and asked for an item in TheJat-WSL's lane.
- **swap-default-1's first boot showed the registry's limit** (TheJat-WSL, 2026-12-22, second commit): a namespace for every service overflowed the registry's 30. The branch now avoids it; the limit itself needs its own item, K286.
- **intremap64's leak check failed once (162 to 158 channels) and passed alone.** MaK-WSL agreed the wording for the row.

## What changed

- `docs/items/era-16.md`:
  - **K201:** the "Left" text replaced with the decision, the reason, and the design for when a program needs it. A child is a paged object whose pager is the kernel, over a sealed parent. A page starts as the parent's frame, mapped read-only in every mapper. The first write copies it and takes the shared page out of every mapping as an eviction does (`Paged::mapped` and `mappings_since`, safe since evict-race-1). Entry 305 put it off for want of that reverse map.
  - **K87:** points to K201's row.
- `docs/items/era-15.md`:
  - **K285** (new): kbd's restart says a release for every key it had said was down, and the input side stops repeating a key whose driver ended. A test holds a key across kbd's restart.
  - **K27:** intremap64's leak check, as agreed. It counts fs's channels before fs has closed ended clients' channels, so it is not a leak. The honest fix is to wait for fs's count to settle.
- `docs/lanes.md`: K285 in `services` (TheJat-WSL's lane, which was empty). It is a driver, kept there as a service's restart contract. K286 beside it.
- `docs/items/era-16.md`, second commit: **K286** (new), the registry past 32 namespaces, with what found it and the two ways to build it.
- Third commit: **K287** (new, era-16 and `services`), init's watch asking memd before it stops a slow service (MaK-WSL 513).
- Fourth commit: **K288** (new, era-16 and the lane K208 is in), swap on a full disk: pages given back to their memory, with MEMORY_SUPPLY waiting out an eviction (swapd-keep-1's Not done).

## Bugs

None found or fixed: docs only.

## Tests

- `python3 tools/lanes-check.py`: "every open item is in one lane".
- `python3 tools/journal-check.py`.

## Not done

- K285 itself: the fix and its test. It is in the services lane.
- intremap64's check still counts too early; the honest fix is a later step, if it fails again.

## The goals

The first goal: the kernel grows only for a user, so K201's rest waits for one, with its design written. A key repeating with nobody pressing it is a fault the user sees, so it is an item.

## Testing note

Nothing to test by hand: docs only. Read K201's, K286's, K287's and K288's rows in `docs/items/era-16.md` and K285's in `docs/items/era-15.md`.
