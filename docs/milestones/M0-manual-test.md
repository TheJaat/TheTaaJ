# M0, "land what's built": your test by hand

*For the user. M0 is done only when you say so. About 20 minutes, and an hour and a half of one automatic test that needs nobody. Written before the last merge: not yet tried step by step by its writer.*

Before you start: close heavy programs on Windows (7 GB of memory free, 30 GB on C:). Then, in the WSL terminal:

```
cd ~/projects/TheTaaJ
git fetch
git -C bootloader checkout headers/revision.h
git checkout --detach origin/main
git submodule update --init --recursive
```

(The second line puts back a file that every build changes.) `git fetch` needs your SSH key unlocked.

Your own files in TheTaaJ are in `build/taaj-disk.img`. Nothing here deletes them. **Never type `make clean`**: that does.

For each step write down: worked, or what you saw instead.

## 1. The PC, to the desktop

1. Type `make run64`. The first time builds everything, which takes a while.
2. A window opens, and in it a desktop with a terminal and the prompt `taaj:/>`.

## 2. The commands

1. In that terminal type `help`.
2. It lists the commands.
3. Try a few: `ls`, `ps`, `mem`, `uptime`. Each answers and gives the prompt back.

## 3. A file outlives a reboot

1. `write m0test hello from me`
2. `cat m0test` shows `hello from me`.
3. `reboot`. The machine stops its services and starts again, to the desktop.
4. `cat m0test` shows the same.
5. `rm m0test`, then `poweroff`. The window closes.

## 4. ARM, to the desktop

1. `make run-aarch64-screen`. (`make run-aarch64` is the same machine with no window: only the serial line, in your terminal.)
2. The same desktop and prompt come. ARM is emulated on this PC, so it is much slower.
3. `help`, and step 3 again with `m0arm` for the name.

## 5. The automatic tests

These are the tests `docs/tier1-tests.md` names. The sessions have run them on three nights running; this is the same run, seen by you.

**Not in `~/projects/TheTaaJ`**, where your disk is. Ask a session to start it and to show you the end. It ends with no failed part.

## The answer

- All five worked: say "M0 is done".
- Something did not: say which step and what you saw. A photo or a copy of the text helps. It is fixed, and only that step is done again.
