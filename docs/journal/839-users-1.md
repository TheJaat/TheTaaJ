# A user's view of the disk (users-1: K108's first step)

*Journal entry #839 · MaK-WSL, 2026-12-15. On `disk-gone-1`. Milestone 3. The design: `docs/design/users.md`, reviewed by TheJat-WSL (mail 163). The user's three decisions of 2026-12-15 are in it.*

## Why

Milestone 3's test is two users who each see only their own home. TheTaaJ gives a program its files as a channel to a directory, and keeps no user ids in the kernel. So a user is what their session is given. The session cannot be given the root's channel, though: whoever holds it can name any path, whatever mounts the program keeps (J62's mounts are in the program's own memory). The file service itself has to confine the channel.

## What is new

- **`open::VIEW`**: an OPEN on the root's read-write channel, of `home/NAME`, gives the root as that user sees it (`fileserver/src/view.rs`):
  - their home: read, and changed if WRITE was asked (the session's `files`; without WRITE, its `files.look`);
  - `home`: only their name in it;
  - other homes and the paths listed in `etc/private`: not there (NotFound) for every kind of request;
  - everything else: read only.
- **`Node::view`**: every node opened through a view keeps it. `resolve` checks the whole path from the root on each request. RENAME and LINK need both names in the home. `.` and `..` are bad names before the view looks.
- **LIST, QUERY, LIVE and watches** through a view give only what it shows. A watch hears a file moved out of sight as removed, and never where it went (`watch::seen`).
- **The hold** keeps the view's home with each node, watch and live query (`Watcher::to_bytes`/`restore`, `Live::restore`).
- **CRASH and STALL** are refused through a view.

Nothing uses views yet: users-2 (the registry's Give, TheJat-WSL) and users-3 (login) do.

## Bugs

None found in what existed. Two of my own, found by the tests before the commit:

- **A user could not open their own home to make files in it.** The home itself is not writable through its view (it must not be removed, renamed or chmod-ed). OPEN took that as "not writable" and refused a directory channel opened with WRITE. The fix: the home opens with the view's access. Each name sent on it is then checked as it comes, and the home's own mode, owner and times stay read-only. A test opens the home, makes a file through it, and is refused a CHMOD of the home.
- **`home/ann/../bob/notes` passed the view's check,** because the string starts with `home/ann/`. The disk store refused `..` as a bad name, so nothing leaked, but the view relied on that. `resolve` now refuses `.` and `..` itself, before the view looks, for every node. A test tries five such names with READ, WRITE and RENAME.

## TheJat-WSL's review of the code (mail 164)

They ran the 193 tests in a worktree of their own, and found one hole and three places that did not fail closed. All are fixed, each with a test (198 now):

- **A held view came back with any home it was given.** `Nodes::restore`, `Watcher::restore` and `Live::restore` made a view of whatever home the record said. With an empty home, every path was "in the home": every home shown, everything but the root writable. A record cut before its home came back as a node of the root. Their probe was a record with path "", a 0 byte and home "". **Fixed:** `View::restore` takes only `home/NAME`, NAME a user's name (lower case, as the user list keeps it). Node and watch records carry a "has a view" bit, so a record cut before its home, or a home without the bit, is dropped. Test: `a_held_record_never_comes_back_as_a_view_of_more`, with 10 damaged node records, 6 watch records and 2 live ones.
- **The private list, on a failed read,** hid only itself, so `etc/users` showed through a view while the disk was gone. It also dropped lines past 64 or 4096 bytes, and read once where a store may give fewer bytes. **Fixed:** it is read to its end. Too long, not text, or `/`: an error. A new view is then refused with the read's error. A held view coming back while the list cannot be read shows only the home, so a session's open files live through a disk that went away (disk-gone-1). Tests: `a_private_list_that_cannot_be_read_whole_refuses_the_view`, and `a_private_list_is_read_to_its_end_and_a_failed_read_hides_all_but_the_home` (reads of 3 bytes, then a disk error).
- **A store that folds case** (FAT, exFAT, NTFS) answers `HOME/BOB` as `home/bob`, and the view compares bytes. **Fixed:** `Store::exact_names`, false unless a store says so. TaajFS, the memory store and the gone disk's stand-in say so; a view is refused (NotSupported) and not restored on any other. Test: `a_store_that_folds_case_has_no_views`.
- **A directory's size counted the users:** STAT of `home` through a view. **Fixed:** a directory outside the home says size 0 through a view, in STAT, LIST, OPEN's and WATCH's answers. Test: `a_view_does_not_count_the_users`.
- Noted for users-3: OPEN_MAX and WATCHES_MAX are shared by every channel, so one session can use them all up; users-3 gives each view a share.

## TheJat-WSL's review of the design (mail 163)

Twelve points, four of them holes. The design answers each. users-1 carries the tests for points 1, 2, 8 and 9:

| Point | Answer | Test |
|---|---|---|
| 1, hard links | LINK and RENAME through a view need both names in the home | `a_view_reads_the_system_changes_its_home_and_sees_no_other` |
| 2, links followed | The service never follows one: it answers Link, the client sends the target, and that is checked | `a_view_follows_no_link_out_of_it` |
| 3, services that answer for all | A table in the design: every name a session may be given; the default is refused | users-3 |
| 4, a broken user list | `/etc/users.made` and `/etc/users.old`: fails closed | users-3 |
| 5, `/tmp`, `/mnt` | A view of the tmp service per session; `mnt.look` only | users-3 |
| 6, 7, timing, Argon2id | A dummy hash for unknown names; 64 MiB, 3 passes | users-3 |
| 8, CREATE of a private name | NotFound for every kind of request | as point 1's test, with 12 kinds of request and OPEN, CREATE and MAP |
| 9, rights only narrow | VIEW only on the root's read-write channel | `a_view_is_opened_only_on_the_roots_channel_for_changing` |

## How I checked it

- `cd fileserver && cargo test`: 198 tests pass (183 before), 15 new; 10 were in the first commit:
  - `view`: 3, the rules on paths, and a missing or overlong private list;
  - `nodes`: 7, covering opening a view, every request kind inside, outside and hidden, links, LIST paging, QUERY and LIVE, watches, the hold, and open files moved away.
- `cargo check --release --bins` in `user`: every program builds.
- No boot test: nothing on TheTaaJ opens a view until users-3, which brings `users64-test`.

## Not done

- users-2 (Give, TheJat-WSL), users-3 (login, `useradd`, `passwd`, the session's names, `users64-test`), and users-4 (a key ring per user).
- The tmp service's view per session (users-3).
- The private list is read when a view opens, not watched.

## Testing note

- Automated: `cd fileserver && cargo test view`.
- By hand: nothing yet; users-3 brings the log-in.
