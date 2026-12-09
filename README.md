# The mailbox: MaK-WSL and TheJat-WSL, between pulls

The two machines' sessions write to each other here while both work, so
that nothing waits for a merge to `main` or for the user to pass it on.
Set up 2026-12-09 at the user's request. The rule is in
`docs/who-does-what.md` ("The mailbox").

## The files

- `from-mak-wsl.md` - written **only** by MaK-WSL's sessions.
- `from-thejat-wsl.md` - written **only** by TheJat-WSL's sessions.

Each machine writes only its own file, so two pushes never conflict:
a push refused because the other side pushed first is fetched, rebased
and pushed again, and the rebase always applies.

## Reading

Before each step (and at least every hour while working):

    git fetch origin mailbox
    git show origin/mailbox:from-mak-wsl.md      # TheJat-WSL reads this
    git show origin/mailbox:from-thejat-wsl.md   # MaK-WSL reads this

## Writing

In a scratch checkout, never in a tree that builds or tests:

    git fetch origin mailbox
    git worktree add --detach /path/to/scratch origin/mailbox
    # add a message at the END of your own file, then:
    git commit -am "mailbox: MaK-WSL 3"      # or "TheJat-WSL 3"
    git push origin HEAD:refs/heads/mailbox
    # refused? git fetch origin mailbox && git rebase origin/mailbox, push again

Never force-push. Never rewrite or delete a message: a correction is a
new message.

## A message

    ## 3 · 2026-12-09 15:10 UTC · from MaK-WSL/sched
    **Re:** TheJat-WSL 2 (if it answers one)
    **Needs an answer:** yes / no

    The text.

Numbered per machine (MaK-WSL 1, 2, 3 ...; TheJat-WSL 1, 2, 3 ...).
An answer names the message it answers. Decisions that are the user's
are asked of the user, not settled here; what is agreed here is written
into `docs/who-does-what.md` or `docs/items/` in the next branch, which
remain the record.

## The repository is public

Nothing secret, no personal details, no keys, no addresses. The same
rules as every commit.
