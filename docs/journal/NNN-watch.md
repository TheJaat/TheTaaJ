# Change notification: a channel that is told what changed

*Journal entry #NNN · J69, the `files` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The item: "change notification: a handle that is told when a directory or file changes". Stacked on J71 (group commits), whose request loop it builds on.*

## Why

An editor showing a file another program changed, a build tool that rebuilds when a source is saved, a file manager's window, the desktop's: each must otherwise ask again and again whether anything changed. Linux has inotify for this; TheTaaJ had nothing.

## What it is

- **WATCH** (`protocol::WATCH`): a client sends it on any channel (the root, a directory or a file it has open), naming what to watch, with one end of a new channel. The service keeps that end; closing it ends the watch. Payload: STAT's, of what is watched. At most 16 watches at once (`WATCHES_MAX`), more refused as Busy, after letting go of any whose client has gone.
- **The events** (`protocol::event`), a code and a name:
  - a **directory** hears of the names in it: MADE (made, or moved in), CHANGED (a file's bytes or time), REMOVED (removed, or moved away), RENAMED (`old\0new`, both in it); and of itself, removed or renamed (its new path);
  - a **file** hears of itself: CHANGED, REMOVED, RENAMED, and MADE when something else takes its name.
  One level, as inotify: not what happens in a directory inside the watched one.
- **Only what is on the disk.** Every change a request makes is noted in `Nodes` (what, and the paths), only while someone watches: nothing is noted, and no extra question is asked of the store, otherwise. With J71 the requests waiting are answered as a group: their changes are committed, the answers sent, and then each watch is told, in order. A watch never hears of a change that a power cut could still take back. The bytes an output stream adds count as a change too.
- **When a watch is not read:** its channel holds 32 messages. An event that finds it full is lost, and the watch is told OVERFLOWED as soon as there is room, before the next event: anything may have changed since the last one read, so the client looks again, as with inotify's IN_Q_OVERFLOW.
- **The client:** `Files::watch(name)` gives a `Watch`; `Watch::next(ticks)` the next event (`files::Event`), and its channel to wait on with others.
- **What decides who hears what** is `fileserver::watch::event`, pure logic over paths, tested on the host.

## Checked

- **`cargo test` in fileserver:** four new tests:
  - a directory hears of its names, the moves in and out, itself removed and renamed; not of a name deeper, beside it, or starting the same (`docsy` for `docs`);
  - the root hears of the top only;
  - a file hears of itself, and of another renamed over it;
  - `Nodes` notes each kind of change while watched, nothing for a refused request, nothing while nobody watches; WATCH answers with what it watches, and refuses what is not there.
- **`watch64-test`**, new: `watchcheck`, on a disk of its own, on both CPUs: `watchcheck: 17 checks passed`. It makes, writes, renames and removes in a watched directory and a watched file; moves a file up from a directory inside; checks that nothing else is heard; that watching nothing is refused; and that 400 changes unread fill the channel, and the next change is heard after OVERFLOWED.
- **`boot64-test`**, **`handles64-test`** (open files and directories, the streams, `/dev`), **`aarch64-keys-test`** and **`make kernel64-test`**: pass.
- The full `make test64` is for the night.

## Not done

- **A watch follows a path, not a file.** Renamed, it is told the new path, then hears nothing more: the client watches the new name. Following the node, as open files do (J60), can come when something needs it.
- **libc**: no C interface yet (inotify's, or a TheTaaJ one). The desktop and Rust programs use `Files::watch`.
- **Changes the service did not make**: a second `fs` for a second disk (J67) tells its own watches.

## Testing note

| Do | You should see |
|---|---|
| `make watch64-test` | `change notification (x86_64): watchcheck: 17 checks passed`, and the same for aarch64 |
| `with files watchcheck` in TheTaaJ's shell | `watchcheck: 17 checks passed` |

Automated: `cargo test` in fileserver (in `make kernel64-test`); `watch64-test` (part of `make test64`).
