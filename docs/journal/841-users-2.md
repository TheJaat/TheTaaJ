# A session's names: GIVE in the registry (users-2: K108's second step)

*Journal entry #841 · TheJat-WSL, 2026-12-15. On `users-1`. Milestone 3. The design: `docs/design/users.md`, section 2.*

## Why

users-1 made the file service's view of one user's home: two channels, `files` and `files.look`, that reach only what that user may. A program finds its channels by name, through the registry. Its NARROW can only hand on names that are already registered, and a view's channels are registered nowhere: they are made for one log-in. So `login` needs a way to make a namespace whose `files` is the view's: a NARROW that also brings handles.

## What is new

- **GIVE (request 8)**, on a client's channel: a count, the label, that many names each meaning a handle sent with it (after the reply's channel), then pairs narrowed as NARROW's (`registry/src/protocol.rs`, `idl/registry.idl`, and the Rust, C and page written from it). It is 8, not 7: 7 is init's WITHDRAW.
- **Who may send it:** a namespace init made with `registry.give` among its names, which will be `login`'s (users-3). The name is not a service, so it is never found or listed. NARROW and GIVE refuse it under any name, and a namespace a client asked for never may give. The right to give is never given on.
- **The handles** (`user/src/bin/registry.rs`, `given_rights`):
  - at most 7, and exactly as many as the names for them;
  - each must hold SEND and DUPLICATE, and none of RECEIVE, KILL, DEBUG or POWER: the sending end of a channel, not a process, the machine, or the receiving end of someone else's channel;
  - a client's copy carries SEND, READ and WRITE of what the giver had;
  - refused, every handle that came is closed.
- **How long they live** (`registry/src/table.rs`): the table holds each under a name of its own, "#N". That is not a valid name, so init can neither register nor withdraw one, and no request names it. A namespace narrowed from the session (the shell's `ls`) means the same handle. When a namespace goes, `release` hands back the handles no namespace means any more, and the program closes them.
- **The hold:** a session's namespace is kept with copies of its given handles, numbered within it ("#0", "#1"), and made again by a registry started anew (`describe`, `given_of`, `restore_given`).
- **The client:** `Services::give` (`user/src/services.rs`). The handles are always moved: the registry's if sent, closed if not. So it is asked once, not again of a new registry as the other requests are.

Nothing sends GIVE yet: login (users-3) will.

## Tests

On the host, in the `registry` crate (35 tests, 8 new: 6 of the table, 2 of the messages):
- login gives a session its view and narrowed names; the view, not the root's `files`, is found; the right to give is not;
- only a namespace init made with the name may give: not the shell, not a narrowed one, not a session, not login once init makes it again without the name;
- a bad giving hands every handle back: a bad label or name, the right to give as a name, a name login does not have, a name twice, eight handles, no room;
- a given handle lives while a namespace means it: the session goes, `ls` keeps the read-only half, and each is let go when its last namespace goes;
- init cannot touch a given handle by its table name;
- a session is kept with its handles and made again, the same; a description naming a handle that did not come, or with the right to give in it, makes nothing.

`protocols`' 46 tests and `make idl-check` pass. registry, init and shell build for x86_64 with no warnings. No boot test until users-3 logs a user in.

## Testing note

- Automated: the host tests above (`registry`, `protocols`) and `make idl-check`. No boot test of its own: users-3 logs a user in. (Added at merge, 2026-12-16, by MaK-WSL: the testing notes need the section. The words are from the Tests section above.)
