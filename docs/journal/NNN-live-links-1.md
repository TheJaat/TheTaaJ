# live-links-1: a live query told of a change through a hard link's name outside its directory, and a rename told as a move (J113)

*Journal entry · MaK-WSL, 2026-12-24. TheTaaJ: taajfs (volume), fileserver (live, disk, mounts, nodes, protocol), the file service (serve), idl/files.idl, user's `Files`, `query`, `livecheck`, libc's fsquery. On taajfs-attrs-2 (5b9e7e94a), whose part 3 left both: J113's row said "Left: a move told as a move; a change through a hard link's name outside the directory".*

## Why

- **A hard link's other name.** A file can have a name in a live query's directory and another outside it (J109). A change made through the outside name - a value set, an attribute taken away - changes what the query finds at the inside one, and the query never heard: a change outside the directory does not concern it. taajfs-attrs-2's random test found it (Bugs below); asking the whole query again, as live-1 did, had the same gap.
- **A move told as a move.** A rename in the directory was a LEFT of the old path and an ENTERED of the new. A client cannot tell that from one file going and another coming: a mail reader loses the selection and the scroll place of a mail filed into a subfolder; a list redraws two rows. Haiku's node monitor says B_ENTRY_MOVED for this; J113's row listed it as left.

## What it is

### Part 1: the change told through the file's other names

- **`Volume::other_names(path)`** (taajfs): the other names of the file at `path`, from the root. It costs what the file is:
  - a file with no number (no hard link, no index) is known by its directory entry alone - the lookup the change's own request has just made, from the name cache;
  - a numbered one by its inode's count of names (`links`);
  - only a file with two or more names reads the names map, which holds every numbered file's names while there are indexes (`index_linked`). With no indexes there is no query to tell.
  - Empty for a directory, the root, nothing, or a name past a symbolic link.
- **`Store::other_names`** (fileserver): empty by default (a store without hard links or queries). `DiskStore` asks the volume, in a writable clone its own names under `.clones/NAME/`; `Mounts` asks the volume the path is on and gives the names back from the service's root (a stick's under its mount point).
- **`live::with_other_names(store, changes, lives)`**: the commit's changes, with a Changed added for each other name of a file Changed through one of its names, where some live query sees the other name and did not see the change. The file service calls it once per commit, before every live query is told (`tell_lives`, serve.rs).
  - **Cost.** Nothing while every live query sees the change anyway (none at all, one on the root, or one whose directory holds the name changed). Otherwise one `other_names` for each file changed - once per commit, not once per query - and, for a file with one name, no names map read.
  - A store that cannot say (a disk error) adds a Replaced of the root: every live query is asked again whole, never left wrong.
  - Watches hear nothing new: the names added go to the live queries only.
- What `Live::update` does with them is unchanged: a Changed in the directory asks the file alone (`query_file`, taajfs-attrs-2), which sets each of its names in the directory in or out.

### Part 2: MOVED

- **The protocol** (an addition to version 3, as LIST_IDS was): LIVE's `number`, unused until now, is flags. `LIVE_MOVES` (1) asks that a match renamed in the directory that still matches be told as **MOVED (10)**: the old path, a 0 byte, the new, both from the directory. Any other bit is BadRequest, so a later flag is never taken for nothing asked.
  - Asked for, never sent unasked: a client of before (`LiveQuery::next`, libc) takes an event it does not know for ENDED.
  - A service of before never read the number: it says LEFT and ENTERED, which a client asking for moves understands too.
  - `idl/files.idl`'s Live says so; `make idl` regenerated `protocols/` and `docs/protocols/files.md` (comments only: the layout is the same).
- **Which file is which** (`live::follow`, `moves_told`): each match before the commit is followed through the commit's renames in the directory - its own, or a directory's above it - to where it is after. None if it went: removed, renamed out, or something renamed over it.
  - At the same path and still matching: nothing. At another path that matches: MOVED. Else LEFT.
  - What matches now and no match came to: ENTERED.
  - **The order.** LEFTs first, ENTEREDs last, and a MOVED after the MOVED of the file that was at its new path (a chain: `b` to `c` as `a` to `b`). So, applied in order, each event finds the client's answer as it says: a LEFT's or MOVED's old path in it, an ENTERED's or MOVED's new path not. A ring of moves (two files swapped through a third name, one commit) has no such order: its files are told as LEFT and ENTERED.
  - A rename over another match: that one LEFT, this one MOVED there (before: one LEFT of the renamed one's old path - right as a set, wrong about which file stays).
  - Only what the changes said: a commit asked again whole (a roll back, an overflow, the directory moved) or with no rename in it is told LEFT and ENTERED, as before.
- **Kept across a restart**: a hold's record of a live query starts with 0xFE when it tells moves (no path starts with it, as with VIEWED's 0xFF). A record kept before has neither, and its query tells no moves, as before.
- **Clients.**
  - `Files::live_query_moves` (user's `files.rs`) asks with the flag; `LiveEvent::Moved(old, new)`. `Files::live_query` is as before.
  - `query -l` asks for moves and prints `> OLD -> NEW` for one.
  - libc's `fs_open_query(..., B_LIVE_QUERY)` asks for none: Haiku's live query has no move (B_ENTRY_MOVED is the node monitor's), and one `query_update` cannot say two paths. Were one to come, it is told as B_QUERY_OVERFLOWED (ask again whole).
  - `livecheck` checks both parts on TheTaaJ (below).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the other names are found | Once per commit, for all the live queries, and only for a change some query does not see | In each `Live::update`: one lookup per query. At the request (`Nodes`): a lookup for every change while anything watches, live queries or not |
| How a file with one name is told apart | Its entry, then its inode's `links` | A names-map read for every change: the cost the row warns of. A set kept by each live query of the outside names of its files: built by walking the directory, and kept true through every rename of any directory above an outside name |
| What a query is told | A Changed of the other name, through `Live::update` as it is | A second kind of change for live queries: a second path through `worked_out` for the same question |
| A store that cannot say | Every live query asked again whole | Dropping the names: a query left wrong without a word |
| MOVED, old clients | Asked for with a flag; none sent unasked | A new code sent to all: today's clients take an unknown event for ENDED, and libc's could not say it. A new protocol version: for one flag on a request that had a spare number |
| Which events a move becomes | Matches followed through the renames; LEFT, MOVED, ENTERED in an order each applies | Pairing a LEFT with an ENTERED by name alone: a chain would then be told in an order that loses a file |
| A ring of moves | LEFT and ENTERED | MOVED through a made-up name: the client would see a path that never was |
| libc | Asks for no moves | A third opcode: Haiku's query has none, and `query_update` holds one path |

## Bugs

One, older than taajfs-attrs-2 (whose part 3 found it), fixed here.

- **Evidence.** taajfs-attrs-2's `a_live_querys_answer_worked_out_is_always_what_a_query_says`, with hard links made on the query of `d` too (they were made on the root's only): at step 261 a change to `other/c` - a hard link of `d/a` made earlier - left `d/a` out of the live answer while QUERY found it: `"d", step 261: Change { what: Changed, path: "other/c" }`, `left: {"sub/y"}`, `right: {"a", "sub/y"}`. The new `a_change_through_a_hard_links_name_outside_the_directory_is_told` failed too (`left: []`, `right: [(7, "twin")]`: no LEFT heard). Both run with `with_other_names` stubbed to give back the changes alone, as before the fix.
- **Cause.** A live query hears a change only if its path, or a rename's new path, is in its directory or above it (`Live::concerns`). A hard link's names can be anywhere, and nothing found the file's other names. Asking the whole query again (live-1) had the same gap: it was never asked.
- **Fix.** Part 1: the changes are given the file's other names (`with_other_names`) before the live queries hear them.
- **Proof.** Both tests pass with the fix; the random test makes hard links on both queries now, and on `d` 11 of its 286 changes were told through another name. The four hand mutations of part 1 below are each caught.

## Tests

The commands, on the host. A full test was running on this machine, so each was capped: `systemd-run --user --scope -q -p CPUQuota=100% -p IOWeight=10 -p MemoryMax=3G nice -n 19 ... -j 1`. No boot was run.

- **`cd taajfs && cargo test`: 431 tests of the library, 24 + 22 + 8 of `tests/`, all passed.** New: `other_names_are_a_files_names_but_the_one_asked` - none with no indexes; each other name of a file of three; none for a numbered file of one name, a file with no number, a directory, the root, nothing, a name past a symbolic link, the link itself; after a name removed and the directory of another renamed, what is left where it is now; none when one name is left.
- **`cd fileserver && cargo test`: 249 + 3 tests, all passed.** New and changed:
  - `a_change_through_a_hard_links_name_outside_the_directory_is_told`: a query on `d` and one on the root; a value out of range and back through `other/c` (LEFT and ENTERED of `d/twin`), its attribute taken away (LEFT); one `other_names` per change for both queries; none for a change both see; one, telling nothing, for a file of one name outside; none at all with only the root's query.
  - `a_live_querys_answer_worked_out_is_always_what_a_query_says`: hard links on both queries (it made them on the root's only), and run a second time on both asking for moves. Without moves: after each of 600 random steps the answer is QUERY's and the events exactly the difference (286 changes made on each, 53 and 62 telling something; on `d`, 11 told through another name). With moves: each event, applied in order to the answer before, finds it as it says, and they come to QUERY's answer; a rename of one file matching before and after is exactly one MOVED (5 MOVED on `d`, 12 on the root).
  - `a_live_query_asked_for_moves_tells_a_rename_as_a_move`: a file renamed (MOVED; the query without the flag: LEFT and ENTERED); a directory renamed (a MOVED for each match under it); two renames of one file in one commit and another file renamed then out of range (one MOVED, one LEFT); in and out of the directory (ENTERED, LEFT); over another match (LEFT of that one, then MOVED); a chain (the one ahead first); a ring (LEFT and ENTERED).
  - `a_files_other_names_are_paths_from_the_root` (mounts): the base's names, a stick's under `usb/`, none for the mount point and nothing; a writable clone's under `.clones/c/`, none for `.clones` and the root.
  - `a_view_lists_and_finds_only_what_it_shows` (nodes): LIVE with LIVE_MOVES makes a query that tells moves, kept so in the hold with its view; number 2 is BadRequest. `what_a_hold_keeps_is_read_back`: the flag read back.
  - The live query tests before this branch pass unchanged.
- **Hand mutations**, each made by a script and the source written back after, newer than the mutant's build (taajfs-attrs-2's lesson); each caught:

  | Mutation | Caught by |
  |---|---|
  | L1: `other_names` gives none for a file of two names (`links < 3`) | the hard-link test and the random test |
  | L2: other names looked for only if no live query sees the change (`any` for `all`) | the hard-link test (the random test has one query, where the two are one) |
  | L3: the other names never added | the hard-link test and the random test |
  | L4: the stub of the Bugs evidence (`with_other_names` gives back the changes alone) | the hard-link test and the random test (step 261) |
  | M1: the moves in no order (a chain's in name order) | the moves test |
  | M2: a rename over a match not seen by `follow` | the moves test and the random test |
  | M3: a ring's moves dropped, not told as LEFT and ENTERED | the moves test |
  | M4: LIVE's flag ignored | `a_view_lists_and_finds_only_what_it_shows` |
  | M5: the hold's record without the flag | `what_a_hold_keeps_is_read_back` |
- `make idl`, `make idl-check`: passed.
- `cargo clippy --all-targets` of taajfs and fileserver: none on a line this branch added (each warning checked by line against the diff).
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins` and `cd libc && RUSTC_BOOTSTRAP=1 cargo check --release` (x86_64): no warnings or errors.
- `python3 tools/journal-check.py`, `python3 tools/lanes-check.py`: passed.

### Boot tests to run (not run here)

- **`make live64-test`** (both CPUs): `livecheck` has 12 more checks - a file of two names, one in `lcheck` and one in `lout`: its second name made (quiet), values set through the outside name (ENTERED, LEFT of `h`), the inside name removed (quiet); a query asked with moves hearing `n` renamed into `sub` and back as one Moved each, while the query without hears LEFT and ENTERED. The script reads `livecheck: N checks passed` for any N: no change to it.
- **`make query64-test`**: `query` now asks LIVE with LIVE_MOVES; the test does not run `query -l`, but `query` is rebuilt.
- libc's fsquery and `clib`'s live query (in `cprogs64`'s tests): unchanged on the wire (no flag), rebuilt.

## Not done

- **A change to a file's set of names** (a name made or removed elsewhere) is not told through its other names: it changes no attribute, size or time, so what a query finds at the other names is the same - except through `name` when the plan's index read finds the file by another of its names, which then `name`'s own term refuses: still no change to the answer.
- **libc's live query tells no moves** (Design decisions). A C program that wants them would need an opcode of TheTaaJ's own (`B_ENTRY_MOVED` and two paths in `query_update`).
- taajfs-attrs-2's journal (same branch line, unnumbered) still lists both as Not done; this entry is what did them.

## Testing note

- On TheTaaJ: `query -l -d /docs 'rating > 3'` in one shell; in another, `mv /docs/a /docs/sub/a` on a matching file prints `> /docs/a -> /docs/sub/a` (it printed `- ` and `+ ` lines before). `ln /docs/b /other/b` then `attr set -t int32 /other/b rating 5` prints `+ /docs/b`.
- Automated: `cd fileserver && cargo test live other_names` and `cd taajfs && cargo test other_names` on the host; `make live64-test` runs `livecheck` on TheTaaJ (both CPUs) with the hard-link and moves checks.

## Refreshed onto main (2026-12-26, main 831046758)

Merged TheTaaJ's main (831046758, night-r5-1) into this branch, and the kernel's main as TheTaaJ's main points at it (TheKernel e5ffca9) into live-links-1's kernel, on MaK-WSL, so the coming stack test meets fewer conflicts.

- **Conflicts.** None in the code. TheKernel merged cleanly (this branch's kernel change is `attrs-test.sh` alone); TheTaaJ's only conflict was the kernel pointer, set to the merged kernel. No protocol or TaajFS version collides with main: main's TaajFS ends at version 22 (`VERSION_RECORD`), this branch's 23 and 24 follow; `make idl-check` passed.
- **A bug found in the first boot after the merge, older than it** (taajfs-attrs-2's part 2, which this branch holds; under that journal's Bugs, part 4): clib's attribute checks still expected the one-block limits (E2BIG at 5000 bytes, ENOSPC at 4070), and `boot64-test` failed with `library: 3 of 722 checks failed`. Fixed in `libc/programs/clib.c`: E2BIG at `XATTR_SIZE_MAX + 1`, ENOSPC when values of `XATTR_SIZE_MAX` fill the 69424 bytes, each then taken away.
- **Host tests after the merge:** taajfs 435 + 24 + 22 + 8 passed; fileserver 251 + 7 + 3 passed.
- **Builds:** `make user64 kernel64 iso64 cprogs64 libc64 user-aarch64 kernel-aarch64`: no new warnings.
- **Boots** (each under the test lock): `live64-test` passed (x86_64 and AArch64, `livecheck: 33 checks passed` on each); `attrs64-test` passed; `query64-test` passed; `boot64-test` failed (the bug above), then passed with the fix (`library: 723 checks, all passed`).
