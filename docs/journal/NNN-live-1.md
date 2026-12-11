# Live queries: a query that stays open (live-1)

*Journal entry #NNN · live-1, written on TheJat-WSL, 2026-12-08, from the night's plan the user asked for: "complete all the development and then start the night test. complete all the planned features". After query-1 (J112), whose queries it keeps open.*

## Why

A query (J112) is a snapshot. A mail reader showing "unread mail from alice" or a music player showing "rated 4 and up" needs the list to stay true without asking again every second. BFS has live queries for this: the file system tells the asker when a file starts or stops matching. J113 brings that to TheTaaJ, built the way watches (J69) are: events on a channel that the asker hands over.

## What it is

- **The protocol: LIVE (34).** Like WATCH, the request carries the channel the events will come on, and it is answered on the directory's handle with `QUERY`'s text. The answer is OK, or the query's refusal: BadQuery, NotIndexed, NotDirectory, NotSupported (a store with no indexes), Link (followed by the client).
- **Its events** (each one byte, then a path for the first two):
  - **ENTERED (6)**, a path: a file now matches.
  - **LEFT (7)**, a path: a file stopped matching, because a value changed, it was renamed or moved away, or it was removed.
  - **CURRENT (8)**: the first answer has been sent in full (one ENTERED for each match), and what follows is change.
  - **ENDED (9)**: the query cannot be answered any more (its index was removed, or its directory), and the service has dropped it.
  - **OVERFLOWED (5)**, shared with watches: events were lost because the channel was full. It is sent first, once there is room, so the client knows to ask again.
  - Paths are from the directory asked, as QUERY's are.
- **How the service keeps it** (`fileserver::live::Live`): the directory, the text, and the set of paths that match.
  - After each commit, the service checks the changes of that commit. If any concerns the directory (anything at or under it, or a rename that crosses it), the query is asked again and the difference is sent: LEFT for paths gone, then ENTERED for paths new.
  - A query whose asking fails is sent ENDED and dropped. A query whose client has gone is dropped.
- **Kept in the hold (K146)**, like watches, as `live.KEY` (the directory, a 0 byte, the text). A restarted file service asks each one again and goes on from that answer; what changed while it was gone is not told. A query that can no longer be asked has its channel closed, which the client reads as an end.
- **The limit**: WATCHES_MAX live queries per service, beside its WATCHES_MAX watches. A directory with either is kept as watched by `nodes`.
- **`taaj::files`**: `Files::live_query(dir, query) -> LiveQuery`, and `LiveQuery::next(ticks) -> Option<LiveEvent>`. LiveEvent is Entered(path), Left(path), Current, Overflowed or Ended. A closed channel reads as Ended. Dropping a LiveQuery closes it, and the service lets it go.
- **`query -l [-n COUNT] [-d DIR] QUERY...`** prints the matches, then `-- N now; changes follow`, then `+ path` and `- path` as they come (stopping after COUNT, if given).
  - On an overflow, it asks the query again and prints the difference.
  - On an end, it prints `query: the query has ended: its directory or its index is gone` and exits 1.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What is sent | The difference between the matches before and after a commit | One event per change, as BFS sends: a change that does not move a file in or out of the query would need its own test against the query. Asking again is the same code as QUERY, so it cannot disagree with it |
| When it is asked again | After a commit whose changes concern the directory | After every commit: needless work for queries on other directories. Only for changes to indexed attributes: a rename or move changes a path without touching an attribute |
| Where the events go | A channel the client hands over, as with WATCH | A new kind of handle: the watch code, overflow included, was already there to share |
| Changes taken together | Told as one difference | Told one by one: the service commits a group of requests at once, and in between the query cannot be asked |
| An index removed under it | ENDED, and the query dropped | Falling back to walking the tree: the same reason a query refuses it (J112) |
| Restart | Kept in the hold, asked again | Lost: the client would wait forever on a channel that is still open |

## How it was written

From the bottom: `fileserver::live` with its tests (a first answer, the difference after changes, the bytes kept in a hold); the LIVE arm in `nodes`; the service's `Liver`s beside its `Watcher`s, with `send_event` split into `send_on` so both share the overflow; the client; `query -l`; `livecheck` and its boot test.

## Bugs

### 1. livecheck's overflow check came to nothing on x86_64

- **Evidence.** The first `make live64-test`: AArch64 passed, x86_64 said `livecheck: FAILED - heard Left("n"), not Overflowed`.
- **Cause (first).** The check changed one file's rating back and forth 200 times. The service takes requests that arrive together as one group and commits once, and a live query is told the difference after a commit. On x86_64, some pairs came to no change at all.
- **Fix (first).** It brings 64 different files into the query instead, which no grouping can cancel. The same failure came back.
- **Cause (second).** A count of the events waiting showed 34, not 32. The service answers a request before it tells the queries, so on x86_64 livecheck started reading while the last events were still being sent. Once there was room, the overflow was said, during the reading. That is right: it is said as soon as it can be.
- **Fix.** The check accepts the overflow said either while the waiting events are read or before the next change's own, and still requires that one was said.
- **Proof.** `make live64-test` passes on both CPUs.

## How I checked it

- **`cargo test` in `fileserver/`: 92 tests** (3 new):
  - a live query's first answer, then the differences after values change, a rename in its directory, moves out and in, and a removal; a change elsewhere is not even asked about, and a change that moves nothing says nothing;
  - one whose directory is moved away ends (NotFound), and one whose index is removed ends (NotIndexed);
  - the bytes a hold keeps are read back.
- `make idl-check`; `cargo test` in `taajfs/` (199, unchanged).
- **`make live64-test`** (new, in test64 after query64-test), on x86_64 and AArch64. `livecheck` (run as `with files livecheck`) makes `/lcheck` and `/lout`, indexes `rating`, and asks `rating > 3` on `/lcheck`. It hears, in order:

| Done | Heard |
|---|---|
| asked, with `a` rated 5 and `b` rated 1 | ENTERED a, CURRENT |
| `b` rated 9 | ENTERED b |
| `a` rated 0 | LEFT a |
| `/lout/c` rated 8 | nothing |
| `b` moved to `sub/b` | LEFT b, ENTERED sub/b |
| `/lout/c` moved in, then out | ENTERED c, then LEFT c |
| `sub/b` removed | LEFT sub/b |
| `n` written with no rating, then rated 4 | nothing, then ENTERED n |
| a second query, `rating == 4` on `/` | ENTERED lcheck/n, CURRENT |
| `rating >`, `nothing == 1`, and a query on a file | refused: BadQuery, NotIndexed, NotDirectory |
| 64 files rated 6, none read | at most a channel's worth, and OVERFLOWED |
| `n` rated 0 | LEFT n |
| the index removed, then `a` rated 7 | ENDED |

  It says `livecheck: 21 checks passed` on both, and removes everything it made. Then on the host, `tfstool fsck` passes on each disk, and `tfstool indexes` shows no `rating` left behind.

## Not done

- **`query -l` is not driven by the boot test.** livecheck uses the same client calls, but the program's printing was checked by building it, not by a boot.
- **A query is asked again whole** after each commit that concerns its directory. That is right, but slow for a large answer under a busy directory. Working out the difference from the changes alone would need each change tested against the query.
- **Paths, not numbers.** A file renamed is told as LEFT and ENTERED, not as a move.
- **No C API.** Haiku's `fs_open_live_query` would sit on LIVE.

## What I learned

- Sharing the watch's channel and overflow code made the new part small. The one thing the watch did not have was a store to ask again, so `tell_lives` takes the store.
- A test of "events were lost" must not depend on how many changes the service takes together, nor on how fast the reader starts. Both differed between the two CPUs.

## Testing note

- `make live64-test`: "live64-test passed". Its logs are `build/live64.log.x86_64` and `.aarch64`, with each disk's `fsck` beside them.
- On TheTaaJ: `index make -t int32 rating`, then `query -l 'rating > 3'` in one shell, and `attr set -t int32 FILE rating 5` in another.
